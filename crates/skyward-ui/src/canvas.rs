use crate::color::{Rgba, blend_over, blend_px, mix_run};
use crate::font::{Face, SUBPIXELS};
use ab_glyph::{Font, GlyphId, PxScale, ScaleFont};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread::ThreadId;

/// Whether a preview has asked for the texts drawn on any thread: the
/// recovery asks for none, and keeps none.
static WATCHING: AtomicBool = AtomicBool::new(false);

/// What is kept of the texts drawn, for each thread a preview has asked
/// for its texts on.
static WATCHED: Mutex<Vec<(ThreadId, Watched)>> = Mutex::new(Vec::new());

fn watches() -> MutexGuard<'static, Vec<(ThreadId, Watched)>> {
    WATCHED
        .lock()
        .expect("no thread stops while it notes a text")
}

/// Note what a text drawn did, where a preview watches this thread's.
fn watched(note: impl FnOnce(&mut Watched)) {
    if !WATCHING.load(Ordering::Relaxed) {
        return;
    }
    let me = std::thread::current().id();
    if let Some((_, mine)) = watches().iter_mut().find(|(thread, _)| *thread == me) {
        note(mine);
    }
}

/// What a preview is told of the texts drawn: by it, it tells of a
/// translation too long for its place.
#[derive(Default)]
pub struct Watched {
    /// The texts that did not fit the room they were given, and were cut
    /// short with an ellipsis.
    pub cut: BTreeSet<String>,
    /// The texts set smaller than their place sets them, to fit it, and
    /// the smallest part of their size each was set at.
    pub smaller: BTreeMap<String, f32>,
    /// Every text drawn, with where its ink lies.
    pub drawn: Vec<Drawn>,
}

/// A text drawn, and the box its ink lies in on a canvas `canvas` wide and
/// tall: from the baseline up to the height of its capitals.
pub struct Drawn {
    pub text: String,
    pub canvas: (u32, u32),
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// Keep what is drawn of texts on this thread from now on, for
/// [`take_watched`].
pub fn watch_texts() {
    let me = std::thread::current().id();
    let mut watches = watches();
    watches.retain(|(thread, _)| *thread != me);
    watches.push((me, Watched::default()));
    WATCHING.store(true, Ordering::Relaxed);
}

/// What was drawn of texts on this thread since this was last asked.
pub fn take_watched() -> Watched {
    let mut taken = Watched::default();
    watched(|mine| taken = std::mem::take(mine));
    taken
}

/// A straight-alpha RGBA8 raster target. All primitives are antialiased via
/// signed-distance coverage so the same code produces crisp output on the
/// device framebuffer and in host PNG previews.
///
/// A canvas may hold only a band of its rows, and of those only some
/// columns, for a page drawn a part at a time: everything is drawn where it
/// lies on the whole, and only what falls in the part held is written.
#[derive(Clone)]
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    /// The rows held, rows `top..bottom`, top to bottom; of each, the
    /// `span` columns from column `left`.
    pub data: Vec<u8>,
    top: u32,
    bottom: u32,
    left: u32,
    span: u32,
}

/// How a layer covers a stretch of pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Clear,
    Solid,
    Partial,
}

/// A page kept at a half, a quarter, an eighth of its size: what the page
/// shrinking into its icon — or growing out of one — is drawn from, so a
/// frame of the move samples a copy small enough to sit in the cache rather
/// than the page whole, and takes the mean of the pixels it leaves out
/// rather than one of them, which is what stops fine lines flickering as
/// they are passed over.
///
/// The copies are made as the move asks for them, each from the one above
/// it: a move that never grows small never pays for the small copies, and
/// the page itself is handed back while it is no more than twice the size
/// wanted.
#[derive(Clone, Default)]
pub struct Ladder {
    steps: Vec<Canvas>,
}

impl Ladder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The copies made so far, each half the one before.
    pub fn steps(&self) -> &[Canvas] {
        &self.steps
    }

    /// The copy of `page` to draw `want` pixels wide: the coarsest still at
    /// least that wide, so a pixel of it stands for at most two of the
    /// page's — or none where the page itself is not twice that wide, and
    /// the page is the copy to draw.
    pub fn at(&mut self, page: &Canvas, want: f32) -> Option<&Canvas> {
        if want * 2.0 > page.w as f32 {
            return None;
        }
        let mut k = 0;
        while (page.w >> (k + 2)) >= 64 && (page.w >> (k + 2)) as f32 >= want {
            k += 1;
        }
        while self.steps.len() <= k {
            let next = self.steps.last().unwrap_or(page).halve();
            self.steps.push(next);
        }
        Some(&self.steps[k])
    }
}

/// Pixels `x0..x1` of a row, all covered the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub x0: u16,
    pub x1: u16,
    pub cover: Cover,
}

/// Canvases at least this big leave their memory for the next ones, up to
/// so many kept: memory freshly mapped costs a page fault, the kernel
/// clearing the page, for every 4 KiB as it is first written, which costs
/// more than drawing the page.
const KEEP_BYTES: usize = 1 << 20;
const KEEP: usize = 6;

static KEPT: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());

/// Memory for `n` bytes of pixels, as it was left: the smallest kept that
/// was written that far, whose pages are mapped already; else the smallest
/// with room for them; else new.
fn kept(n: usize) -> Vec<u8> {
    let kept = if n >= KEEP_BYTES {
        let mut kept = KEPT.lock().expect("no one panics holding the kept memory");
        let best = |fits: &dyn Fn(&Vec<u8>) -> bool| {
            kept.iter()
                .enumerate()
                .filter(|(_, v)| fits(v))
                .min_by_key(|(_, v)| v.capacity())
                .map(|(i, _)| i)
        };
        let best = best(&|v| v.len() >= n).or_else(|| best(&|v| v.capacity() >= n));
        best.map(|i| kept.swap_remove(i))
    } else {
        None
    };
    kept.unwrap_or_else(|| Vec::with_capacity(n))
}

// Drawing primitives take geometry plus style as plain arguments.
#[allow(clippy::too_many_arguments)]
impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Self::filled(
            w,
            h,
            Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
        )
    }

    /// A canvas every pixel of which is `color`.
    pub fn filled(w: u32, h: u32, color: Rgba) -> Self {
        Self::band(w, h, 0..h, 0..w, color)
    }

    /// A canvas `w` × `h` that holds only rows `rows` of it, and of those
    /// only columns `cols`, every pixel of them `color`.
    pub fn band(
        w: u32,
        h: u32,
        rows: std::ops::Range<u32>,
        cols: std::ops::Range<u32>,
        color: Rgba,
    ) -> Self {
        let (top, bottom) = (rows.start.min(h), rows.end.clamp(rows.start.min(h), h));
        let (left, right) = (cols.start.min(w), cols.end.clamp(cols.start.min(w), w));
        let span = right - left;
        let n = (span * (bottom - top) * 4) as usize;
        let mut data = kept(n);
        data.clear();
        if n > 0 {
            // One pixel, then all written so far copied after itself.
            data.extend_from_slice(&[color.r, color.g, color.b, color.a]);
            while data.len() < n {
                data.extend_from_within(..data.len().min(n - data.len()));
            }
        }
        Self {
            w,
            h,
            data,
            top,
            bottom,
            left,
            span,
        }
    }

    /// A canvas `w` × `h` that holds rows `rows` of it whole, as whatever
    /// its memory held before: for drawing into a part at a time, where
    /// what is not drawn yet is never shown.
    pub fn unfilled(w: u32, h: u32, rows: std::ops::Range<u32>) -> Self {
        let (top, bottom) = (rows.start.min(h), rows.end.clamp(rows.start.min(h), h));
        let n = (w * (bottom - top) * 4) as usize;
        let mut data = kept(n);
        if data.len() >= n {
            data.truncate(n);
        } else {
            data.resize(n, 0);
        }
        Self {
            w,
            h,
            data,
            top,
            bottom,
            left: 0,
            span: w,
        }
    }

    /// Keep memory for `n` canvases `w` × `h`, written to once, for the
    /// first canvases drawn on to take without the kernel mapping it a page
    /// at a time as they are.
    pub fn keep_ready(w: u32, h: u32, n: usize) {
        let canvases = Vec::from_fn(n, |_| Canvas::new(w, h));
        drop(canvases);
    }

    /// The rows the canvas holds.
    pub fn held(&self) -> std::ops::Range<u32> {
        self.top..self.bottom
    }

    /// The columns of the rows held the canvas holds.
    pub fn cols(&self) -> std::ops::Range<u32> {
        self.left..self.left + self.span
    }

    /// Whether the canvas holds all of itself.
    pub fn whole(&self) -> bool {
        self.held() == (0..self.h) && self.cols() == (0..self.w)
    }

    /// Write the canvas, which holds all of itself, as a PNG of what the
    /// panel shows of it: each pixel's color, without its alpha, which the
    /// panel does not show.
    pub fn write_png(&self, to: impl std::io::Write) -> anyhow::Result<()> {
        assert!(
            self.whole(),
            "a picture is made of a canvas that holds all of itself"
        );
        let rgb: Vec<u8> = self
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, _]| [r, g, b])
            .collect();
        let mut png = png::Encoder::new(to, self.w, self.h);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        let mut writer = png.write_header()?;
        writer.write_image_data(&rgb)?;
        writer.finish()?;
        Ok(())
    }

    /// Take on the rows `band` holds, the same columns of them as this
    /// canvas holds, which run on from this canvas's last row or up to its
    /// first.
    pub fn join(&mut self, band: &Canvas) {
        assert_eq!(
            (band.w, band.h, band.cols()),
            (self.w, self.h, self.cols()),
            "a band joins a canvas of its size, in its columns"
        );
        let (mine, theirs) = (self.held(), band.held());
        if theirs.start == mine.end {
            self.data.extend_from_slice(&band.data);
            self.bottom = theirs.end;
        } else {
            assert_eq!(
                theirs.end, mine.start,
                "a band joins where the rows held end or begin"
            );
            self.data.splice(0..0, band.data.iter().copied());
            self.top = theirs.start;
        }
    }

    /// Take what `band` holds in place of this canvas's own, where it holds
    /// the same.
    pub fn replace(&mut self, band: &Canvas) {
        assert_eq!(
            (band.w, band.h),
            (self.w, self.h),
            "a band replaces part of a canvas of its size"
        );
        let (rows, cols) = (
            self.rows(band.top as i32, band.held().end as i32),
            self.columns(band.left as i32, (band.left + band.span) as i32),
        );
        if cols.0 >= cols.1 {
            return;
        }
        let n = (cols.1 - cols.0) as usize * 4;
        for y in rows.0..rows.1.min(band.held().end as i32) {
            let (to, from) = (self.at(cols.0, y), band.at(cols.0, y));
            self.data[to..to + n].copy_from_slice(&band.data[from..from + n]);
        }
    }

    /// Copy the whole `src` canvas into this canvas with its top-left at `(dst_x, dst_y)`.
    pub fn blit_at(&mut self, src: &Canvas, dst_x: u32, dst_y: u32) {
        assert!(self.whole() && src.whole(), "blit_at requires whole canvases");
        if dst_x >= self.w || dst_y >= self.h || src.w == 0 || src.h == 0 {
            return;
        }
        let copy_w = src.w.min(self.w - dst_x) as usize;
        let copy_h = src.h.min(self.h - dst_y);
        let row_bytes = copy_w * 4;
        for row in 0..copy_h {
            let from = (row * src.w) as usize * 4;
            let to = (((dst_y + row) * self.w + dst_x) as usize) * 4;
            self.data[to..to + row_bytes].copy_from_slice(&src.data[from..from + row_bytes]);
        }
    }

    /// The rows of `y0..y1` this canvas holds.
    #[inline]
    fn rows(&self, y0: i32, y1: i32) -> (i32, i32) {
        let held = self.held();
        (y0.max(held.start as i32), y1.min(held.end as i32))
    }

    /// The columns of `x0..x1` this canvas holds.
    #[inline]
    fn columns(&self, x0: i32, x1: i32) -> (i32, i32) {
        (
            x0.max(self.left as i32),
            x1.min((self.left + self.span) as i32),
        )
    }

    /// Where the pixel (`x`, `y`) of a row and column held starts in `data`.
    #[inline]
    fn at(&self, x: i32, y: i32) -> usize {
        (((y - self.top as i32) * self.span as i32 + x - self.left as i32) * 4) as usize
    }

    #[inline]
    fn px(&mut self, x: i32, y: i32) -> Option<&mut [u8]> {
        if x < self.left as i32
            || x >= (self.left + self.span) as i32
            || y < self.top as i32
            || y >= self.bottom as i32
        {
            return None;
        }
        let i = self.at(x, y);
        Some(&mut self.data[i..i + 4])
    }

    /// Make this canvas, which holds all of itself, `h` tall: the rows it
    /// keeps as they were, any it gains clear.
    pub fn resize(&mut self, h: u32) {
        assert!(
            self.whole(),
            "only a canvas holding all of itself is resized"
        );
        self.h = h;
        self.bottom = h;
        self.data.resize((self.w * h * 4) as usize, 0);
    }

    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, color: Rgba, cov: f32) {
        if let Some(p) = self.px(x, y) {
            blend_over(p, color, cov);
        }
    }

    pub fn clear(&mut self, color: Rgba) {
        for px in self.data.as_chunks_mut::<4>().0 {
            *px = [color.r, color.g, color.b, color.a];
        }
        self.covered(0.0, 0.0, self.w as f32, self.h as f32);
    }

    /// The texts drawn in this box are under a colour now: a preview
    /// watching the texts drawn is no longer told of them.
    fn covered(&self, x: f32, y: f32, w: f32, h: f32) {
        let size = (self.w, self.h);
        let under = |d: &Drawn| {
            d.canvas == size && d.left >= x && d.right <= x + w && d.top >= y && d.bottom <= y + h
        };
        watched(|w| w.drawn.retain(|drawn| !under(drawn)));
    }

    /// Overwrite a pixel-aligned rectangle with `color`.
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        self.covered(x, y, w, h);
        let (x0, x1) = self.columns(x.floor().max(0.0) as i32, (x + w).ceil().max(0.0) as i32);
        let (y0, y1) = self.rows(y.floor().max(0.0) as i32, (y + h).ceil().max(0.0) as i32);
        if x0 >= x1 {
            return;
        }
        let px = [color.r, color.g, color.b, color.a];
        for row in y0..y1 {
            let (start, end) = (self.at(x0, row), self.at(x1, row));
            self.data[start..end].as_chunks_mut::<4>().0.fill(px);
        }
    }

    /// Paint rows `y0..y1` with a colour computed per pixel centre.
    pub fn shade_rows(&mut self, y0: u32, y1: u32, paint: impl Fn(f32, f32) -> Rgba) {
        let (y0, y1) = self.rows(y0 as i32, y1 as i32);
        let (x0, x1) = self.columns(0, self.w as i32);
        for y in y0..y1 {
            for x in x0..x1 {
                let c = paint(x as f32 + 0.5, y as f32 + 0.5);
                self.blend(x, y, c, 1.0);
            }
        }
    }

    /// Overwrite row `y`, which the canvas holds, with `paint(x)` for every
    /// column `x` it holds.
    pub fn paint_row(&mut self, y: u32, paint: impl Fn(usize) -> Rgba) {
        let start = self.at(self.left as i32, y as i32);
        let row = &mut self.data[start..start + (self.span * 4) as usize];
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let c = paint(self.left as usize + x);
            *p = [c.r, c.g, c.b, c.a];
        }
    }

    /// Dim this opaque canvas toward black, keeping `level` of its light.
    pub fn dim(&mut self, level: f32) {
        let keep = (level.clamp(0.0, 1.0) * 256.0).round() as u32;
        if keep >= 256 {
            return;
        }
        if keep == 0 {
            // Nothing of its light kept: the whole of it goes black, which
            // is a fill rather than a multiply a pixel.
            for p in self.data.as_chunks_mut::<4>().0 {
                *p = [0, 0, 0, 255];
            }
            return;
        }
        for p in self.data.as_chunks_mut::<4>().0 {
            *p = darken(*p, keep);
        }
    }

    /// Turn this canvas's colours over — black to white and the rest of the
    /// way round — leaving each pixel's alpha where it was, so a picture
    /// drawn in ink over transparency becomes the same picture in light.
    /// The colours are held straight, not multiplied into the alpha, so the
    /// two swap without the transparency having to be taken out and put back.
    pub fn invert(&mut self) {
        for p in self.data.as_chunks_mut::<4>().0 {
            p[0] = 255 - p[0];
            p[1] = 255 - p[1];
            p[2] = 255 - p[2];
        }
    }

    /// This canvas at one `n`th of its width and height: each pixel the mean
    /// of the `n` × `n` it comes from, the colours weighted by their alpha so
    /// a see-through edge does not drag the colour down with it.
    ///
    /// Drawn `n` times the size and shrunk, a face gets edges that thin out
    /// over a fraction of a dp instead of a whole one: the shapes here cover
    /// a pixel by however much of it falls inside them, which smooths an edge
    /// across one pixel and no finer. Pictures laid on from the tree are
    /// bilinear-sampled and already come out smooth this way; the minute
    /// ring and the numerals do not, and these are what the oversampling
    /// serves.
    pub fn shrink(&self, n: u32) -> Canvas {
        let n = n.max(1);
        let (w, h) = (self.w / n, self.h / n);
        let area = n * n;
        let mut out = Canvas::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
                for dy in 0..n {
                    for dx in 0..n {
                        let i = self.at((x * n + dx) as i32, (y * n + dy) as i32);
                        let p = &self.data[i..i + 4];
                        let alpha = p[3] as u32;
                        r += p[0] as u32 * alpha;
                        g += p[1] as u32 * alpha;
                        b += p[2] as u32 * alpha;
                        a += alpha;
                    }
                }
                // A clear cell contributes no colour and no weight, so a
                // fully clear block divides by one rather than nought and
                // comes out clear.
                let w = a.max(1);
                let q = [
                    (r / w) as u8,
                    (g / w) as u8,
                    (b / w) as u8,
                    (a / area) as u8,
                ];
                let o = out.at(x as i32, y as i32);
                out.data[o..o + 4].copy_from_slice(&q);
            }
        }
        out
    }

    /// This canvas at half its width and height: each pixel the mean of the
    /// four it comes from, the colours weighted by their alpha so a
    /// see-through edge does not drag the colour down with it.
    ///
    /// The pair of rows read together, and the four pixels of each step
    /// beside one another, so a page is walked once from top to bottom: a
    /// page shrunk to draw it small costs a pass over its memory rather
    /// than a sample of it per pixel.
    fn halve(&self) -> Canvas {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut out = Canvas::unfilled(w, h, 0..h);
        if self.w < 2 || self.h < 2 || !self.whole() {
            return out;
        }
        let src_row = self.w as usize * 4;
        let dst_row = w as usize * 4;
        for y in 0..h as usize {
            let top = &self.data[(y * 2) * src_row..(y * 2 + 1) * src_row];
            let bottom = &self.data[(y * 2 + 1) * src_row..(y * 2 + 2) * src_row];
            let dst = &mut out.data[y * dst_row..(y + 1) * dst_row];
            let (t, b) = (top.as_chunks::<4>().0, bottom.as_chunks::<4>().0);
            for (x, d) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *d = mean4(t[x * 2], t[x * 2 + 1], b[x * 2], b[x * 2 + 1]);
            }
        }
        out
    }

    /// `src` stretched over this canvas to `w` × `h`, its top-left corner at
    /// this canvas's: each pixel takes the bilinear sample of the four of
    /// `src` around where it falls, its edges repeating the last row and
    /// column. A small copy of a page spread this way fills the screen as
    /// the soft picture the lock screen shows behind itself.
    pub fn blit_scaled(&mut self, src: &Canvas, w: f32, h: f32) {
        if src.w == 0 || src.h == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let (sx, sy) = (src.w as f32 / w, src.h as f32 / h);
        let (x0, x1) = self.columns(0, self.w as i32);
        let (y0, y1) = self.rows(0, self.h as i32);
        // Where a sample falls between the pixels of `src`, and which four
        // those are: worked out once along each axis, in 1/256ths, and read
        // two channels a multiply as a page is elsewhere.
        let near = |v: f32, n: u32| -> (u32, u32, u16) {
            let v = v.clamp(0.0, (n - 1) as f32);
            let i = v.floor() as u32;
            (
                i,
                (i + 1).min(n - 1),
                ((v - i as f32) * 256.0).round() as u16,
            )
        };
        let cols: Vec<(u32, u32, u16)> = (x0..x1)
            .map(|x| near((x as f32 + 0.5) * sx - 0.5, src.w))
            .collect();
        let rows: Vec<(u32, u32, u16)> = (y0..y1)
            .map(|y| near((y as f32 + 0.5) * sy - 0.5, src.h))
            .collect();
        let pixels = src.data.as_chunks::<4>().0;
        let wide = src.w as usize;
        for (y, &(sy0, sy1, fy)) in (y0..y1).zip(rows.iter()) {
            let (row0, row1) = (sy0 as usize * wide, sy1 as usize * wide);
            let fy = fy as u32;
            let start = self.at(x0, y);
            let line = &mut self.data[start..start + (x1 - x0) as usize * 4];
            for (&(sx0, sx1, fx), d) in cols.iter().zip(line.as_chunks_mut::<4>().0) {
                let mut px = sample4(pixels, row0, row1, sx0, sx1, fx, fy);
                px[3] = 255;
                *d = px;
            }
        }
    }

    /// `src` drawn with its top-left corner at (`x`, `y`), `w` × `h` across
    /// this canvas, its transparency kept: a picture with soft edges mixes
    /// with what lies under it by its own alpha, where `blit_scaled` covers
    /// its box whole. Each pixel takes the bilinear sample of the four of
    /// `src` about where it falls, so a picture laid at the size it was
    /// drawn is copied alike.
    pub fn draw_image(&mut self, src: &Canvas, x: f32, y: f32, w: f32, h: f32) {
        if src.w == 0 || src.h == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        // An image drawn at its own size — the clock's face, laid where it
        // stands — is laid rather than sampled: four of its pixels read for
        // every one of the screen's, in floating point, is what makes a
        // still picture cost more than the page it is drawn on.
        if src.whole() && (w - src.w as f32).abs() < 0.5 && (h - src.h as f32).abs() < 0.5 {
            self.lay(src, x.round() as i32, y.round() as i32, 1.0);
            return;
        }
        let (sx, sy) = (src.w as f32 / w, src.h as f32 / h);
        let (x0, x1) = self.columns(x.floor() as i32, (x + w).ceil() as i32);
        let (y0, y1) = self.rows(y.floor() as i32, (y + h).ceil() as i32);
        // Where a sample falls between the pixels of `src`, and which four
        // those are.
        let near = |v: f32, n: u32| {
            let v = v.clamp(0.0, (n - 1) as f32);
            let (i, f) = (v.floor() as u32, v.fract());
            (i, (i + 1).min(n - 1), f)
        };
        let px = |x: u32, y: u32| {
            let i = ((y * src.w + x) * 4) as usize;
            [
                src.data[i],
                src.data[i + 1],
                src.data[i + 2],
                src.data[i + 3],
            ]
        };
        for row in y0..y1 {
            let (sy0, sy1, fy) = near((row as f32 + 0.5 - y) * sy - 0.5, src.h);
            for col in x0..x1 {
                let (sx0, sx1, fx) = near((col as f32 + 0.5 - x) * sx - 0.5, src.w);
                let (a, b, c, d) = (px(sx0, sy0), px(sx1, sy0), px(sx0, sy1), px(sx1, sy1));
                let sample = |k: usize| {
                    let top = a[k] as f32 + (b[k] as f32 - a[k] as f32) * fx;
                    let bottom = c[k] as f32 + (d[k] as f32 - c[k] as f32) * fx;
                    top + (bottom - top) * fy
                };
                let cover = sample(3);
                if cover < 1.0 {
                    continue;
                }
                let i = self.at(col, row);
                let dst = &mut self.data[i..i + 4];
                if cover >= 255.0 {
                    dst[0] = sample(0).round().clamp(0.0, 255.0) as u8;
                    dst[1] = sample(1).round().clamp(0.0, 255.0) as u8;
                    dst[2] = sample(2).round().clamp(0.0, 255.0) as u8;
                    dst[3] = 255;
                } else {
                    // Straight alpha: colour as `src` holds it, mixed over
                    // what is there by the cover.
                    let a = cover / 255.0;
                    for (k, d) in dst.iter_mut().enumerate().take(3) {
                        *d = (sample(k) * a + *d as f32 * (1.0 - a))
                            .round()
                            .clamp(0.0, 255.0) as u8;
                    }
                    dst[3] = 255;
                }
            }
        }
    }

    /// Draw the opaque page `src` into (`x`, `y`, `w`, `h`) at `alpha`, mixed
    /// over what is already here. The caller keeps `w:h` at `src`'s own
    /// ratio, so the page grows without ever changing shape. This is how a
    /// page comes out of the desktop icon: small and clear at first, then
    /// filling the screen as it becomes whole.
    ///
    /// `radius` rounds the corners of what is drawn, in the pixels `w` and
    /// `h` are given in: a page is a card, and a card shrinking back into
    /// its icon keeps its corners round on a phone whose screen is round.
    /// Nought leaves them square. A page filling the screen wants nought
    /// whatever the phone: it is the screen then, and its corners are the
    /// screen's rather than its own, which the copy below gives.
    ///
    /// Sampling is bilinear with fixed-point weights worked out once per
    /// column and row, rather than for every pixel. A page drawn at its own
    /// size and strength is copied whole, so the last frames of the move
    /// cost one copy rather than a screen of samples.
    pub fn draw_scaled_alpha(
        &mut self,
        src: &Canvas,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        alpha: f32,
        radius: f32,
    ) {
        if src.w == 0 || src.h == 0 || w <= 0.0 || h <= 0.0 || alpha <= 0.0 {
            return;
        }
        if alpha >= 0.999
            && x.abs() < 0.5
            && y.abs() < 0.5
            && (w - src.w as f32).abs() < 0.5
            && (h - src.h as f32).abs() < 0.5
        {
            self.put(src, 0);
            return;
        }
        let r = radius.min(w * 0.5).min(h * 0.5);
        let rounded = r > 0.5;
        let strength = (alpha.clamp(0.0, 1.0) * 256.0).round() as u32;
        // The page drawn at its own size is copied a row at a time rather
        // than sampled: the last frames of a move — and the first of going
        // back — are one pass over the page, not a screen of samples, and
        // only the rows the corners reach ask for the mask. A page within a
        // couple of pixels of its own size is taken as it: the two pixels
        // are not to be seen, and the frames that end a move are the ones
        // drawn most nearly whole.
        if (w - src.w as f32).abs() <= 2.0 && (h - src.h as f32).abs() <= 2.0 {
            self.put_at(src, x.round() as i32, y.round() as i32, strength, r);
            return;
        }
        let (sx, sy) = (src.w as f32 / w, src.h as f32 / h);
        let (x0, x1) = self.columns(x.floor() as i32, (x + w).ceil() as i32);
        let (y0, y1) = self.rows(y.floor() as i32, (y + h).ceil() as i32);
        // Which source pixels a sample lies between, and how far, in
        // 1/256ths. Worked out once along each axis, not at every pixel.
        let near = |v: f32, n: u32| -> (u32, u32, u16) {
            let v = v.clamp(0.0, (n - 1) as f32);
            let i = v.floor() as u32;
            (
                i,
                (i + 1).min(n - 1),
                ((v - i as f32) * 256.0).round() as u16,
            )
        };
        let cols: Vec<(u32, u32, u16)> = (x0..x1)
            .map(|col| near((col as f32 + 0.5 - x) * sx - 0.5, src.w))
            .collect();
        let rows: Vec<(u32, u32, u16)> = (y0..y1)
            .map(|row| near((row as f32 + 0.5 - y) * sy - 0.5, src.h))
            .collect();
        let pixels = src.data.as_chunks::<4>().0;
        let cover = |col: i32, row: i32| corner_cover(col, row, x, y, w, h, r);
        // A page filling the screen is drawn a block of 4 × 4 pixels at a
        // time: the sixteen of a block lie within a pixel or two of one
        // another — less than a dp on a panel this size — and a sample of
        // each is what makes the middle of a move cost sixteen times what
        // it must. The block shows one sample, which while the page is moving
        // is finer than the eye follows; the frames that come to rest are
        // copied whole above, so nothing stands still drawn coarsely.
        // (Was 3 × 3: measured on the host zoom bench, the late zoom frames
        // fell ~a third — the 90%-size draw 62 → 40 ms, the 1250 ms frame
        // 78 → 53 ms — for one coarser sample per block mid-move.)
        const BLOCK: usize = 4;
        let block = BLOCK as f32;
        if (x1 - x0) as u64 * (y1 - y0) as u64 > 600_000 {
            let cols: Vec<(i32, u32, u32, u16)> = (x0..x1)
                .step_by(BLOCK)
                .map(|col| {
                    let (a, b, f) = near((col as f32 + block / 2.0 - x) * sx - 0.5, src.w);
                    (col, a, b, f)
                })
                .collect();
            let rows: Vec<(i32, u32, u32, u16)> = (y0..y1)
                .step_by(BLOCK)
                .map(|row| {
                    let (a, b, f) = near((row as f32 + block / 2.0 - y) * sy - 0.5, src.h);
                    (row, a, b, f)
                })
                .collect();
            let wide = (x1 - x0) as usize;
            let n = wide * 4;
            for &(row, sy0, sy1, fy) in &rows {
                let (row0, row1) = (sy0 as usize * src.w as usize, sy1 as usize * src.w as usize);
                let fy = fy as u32;
                let start = self.at(x0, row);
                {
                    let line = &mut self.data[start..start + n];
                    for &(col, sx0, sx1, fx) in &cols {
                        let a = if rounded {
                            (strength * cover(col, row)) >> 8
                        } else {
                            strength
                        };
                        if a == 0 {
                            continue;
                        }
                        let pixel = sample4(pixels, row0, row1, sx0, sx1, fx, fy);
                        let k = (col - x0) as usize;
                        let under = [
                            line[k * 4],
                            line[k * 4 + 1],
                            line[k * 4 + 2],
                            line[k * 4 + 3],
                        ];
                        let out = if a >= 256 {
                            pixel
                        } else {
                            mix2(u32::from_ne_bytes(under), u32::from_ne_bytes(pixel), a)
                                .to_ne_bytes()
                        };
                        for d in 0..BLOCK {
                            let at = (k + d) * 4;
                            if at < n {
                                line[at..at + 4].copy_from_slice(&out);
                            }
                        }
                    }
                }
                // The rest of the block's rows are the first one again.
                for d in 1..BLOCK {
                    if row + (d as i32) < y1 {
                        let to = self.at(x0, row + d as i32);
                        self.data.copy_within(start..start + n, to);
                    }
                }
            }
            return;
        }
        for (row, &(sy0, sy1, fy)) in (y0..y1).zip(rows.iter()) {
            // Whether this row reaches into the corners at all.
            let py = row as f32 + 0.5;
            let corner = rounded && (py < y + r || py > y + h - r);
            // The two source rows it stands between, as places in the array
            // of pixels rather than in the bytes.
            let (row0, row1) = (sy0 as usize * src.w as usize, sy1 as usize * src.w as usize);
            let fy = fy as u32;
            // Where the row starts here, worked out once rather than a
            // multiply for every pixel of it.
            let start = self.at(x0, row);
            let line = &mut self.data[start..start + (x1 - x0) as usize * 4];
            // A row clear of the corners is drawn at one strength all the
            // way across, so the choice is made once rather than for every
            // pixel: an opaque page over the one below writes its samples
            // alone, and a fading one mixes them.
            if !corner && strength >= 256 {
                for (&(sx0, sx1, fx), d) in cols.iter().zip(line.as_chunks_mut::<4>().0) {
                    *d = sample4(pixels, row0, row1, sx0, sx1, fx, fy);
                }
                continue;
            }
            if !corner {
                for (&(sx0, sx1, fx), d) in cols.iter().zip(line.as_chunks_mut::<4>().0) {
                    let pixel = sample4(pixels, row0, row1, sx0, sx1, fx, fy);
                    *d = mix2(u32::from_ne_bytes(*d), u32::from_ne_bytes(pixel), strength)
                        .to_ne_bytes();
                }
                continue;
            }
            // The corners: the round is asked how much of each pixel it
            // leaves, and a pixel it does not touch is left alone.
            for (col, (&(sx0, sx1, fx), d)) in
                (x0..x1).zip(cols.iter().zip(line.as_chunks_mut::<4>().0))
            {
                let a = (strength * cover(col, row)) >> 8;
                if a == 0 {
                    continue;
                }
                let pixel = sample4(pixels, row0, row1, sx0, sx1, fx, fy);
                *d = if a >= 256 {
                    pixel
                } else {
                    mix2(u32::from_ne_bytes(*d), u32::from_ne_bytes(pixel), a).to_ne_bytes()
                };
            }
        }
    }

    /// Copy the opaque `src` over this canvas with its top-left corner at
    /// (`dx`, `dy`), mixed by `strength` 256ths, or copied whole where it is
    /// 256: the page drawn at its own size, a row at a time, the corners of
    /// it rounded to `r` where the round reaches them.
    fn put_at(&mut self, src: &Canvas, dx: i32, dy: i32, strength: u32, r: f32) {
        let (x0, x1) = self.columns(dx, dx + src.w as i32);
        let (y0, y1) = self.rows(dy, dy + src.h as i32);
        if x0 >= x1 {
            return;
        }
        let n = (x1 - x0) as usize * 4;
        let srow = src.w as usize * 4;
        let (top, foot) = (dy as f32, dy as f32 + src.h as f32);
        for row in y0..y1 {
            let from = (row - dy) as usize * srow + (x0 - dx) as usize * 4;
            let source = &src.data[from..from + n];
            let at = self.at(x0, row);
            let line = &mut self.data[at..at + n];
            // A row clear of the corners is copied whole at one strength;
            // only those the round reaches ask each pixel how much of it
            // shows.
            let py = row as f32 + 0.5;
            let corner = r > 0.5 && (py < top + r || py > foot - r);
            if !corner {
                if strength >= 256 {
                    line.copy_from_slice(source);
                } else {
                    for (s, d) in source
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(line.as_chunks_mut::<4>().0)
                    {
                        *d = mix2(u32::from_ne_bytes(*d), u32::from_ne_bytes(*s), strength)
                            .to_ne_bytes();
                    }
                }
                continue;
            }
            for (k, (s, d)) in source
                .as_chunks::<4>()
                .0
                .iter()
                .zip(line.as_chunks_mut::<4>().0)
                .enumerate()
            {
                let cover = corner_cover(
                    x0 + k as i32,
                    row,
                    dx as f32,
                    top,
                    src.w as f32,
                    src.h as f32,
                    r,
                );
                let a = (strength * cover) >> 8;
                if a == 0 {
                    continue;
                }
                *d = if a >= 256 {
                    *s
                } else {
                    mix2(u32::from_ne_bytes(*d), u32::from_ne_bytes(*s), a).to_ne_bytes()
                };
            }
        }
    }

    /// The picture `bytes` holds as a PNG, as pixels: eight bits a channel,
    /// a palette or greys turned to red, green and blue, and transparency
    /// kept.
    pub fn from_png(bytes: &[u8]) -> anyhow::Result<Canvas> {
        Self::from_png_bounded(bytes, u32::MAX, u64::MAX)
    }

    /// The largest picture a wallpaper of the owner's own may be, on a side
    /// and in all: a bigger one is refused before any pixel is decoded,
    /// rather than decoded into memory the phone may not hold. A phone
    /// photograph fits; a picture claiming a hundred megapixels does not.
    pub const WALLPAPER_MAX_SIDE: u32 = 4096;
    pub const WALLPAPER_MAX_PIXELS: u64 = 16_777_216;

    /// The picture `bytes` holds as a PNG, as pixels — refusing one wider or
    /// taller than `max_side`, or holding more than `max_pixels` pixels in
    /// all, before any pixel is decoded. The size is read from the header
    /// first, so a picture that claims a vast size is turned away without
    /// the buffer for it ever being made.
    pub fn from_png_bounded(
        bytes: &[u8],
        max_side: u32,
        max_pixels: u64,
    ) -> anyhow::Result<Canvas> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info()?;
        let (w, h) = (reader.info().width, reader.info().height);
        anyhow::ensure!(
            w <= max_side && h <= max_side,
            "the picture is {w} by {h}, wider or taller than {max_side} on a side"
        );
        anyhow::ensure!(
            w as u64 * h as u64 <= max_pixels,
            "the picture holds more than {max_pixels} pixels"
        );
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf)?;
        let (w, h) = (info.width, info.height);
        let channels = match info.color_type {
            png::ColorType::Rgba => 4,
            png::ColorType::Rgb => 3,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Grayscale => 1,
            png::ColorType::Indexed => anyhow::bail!("a palette the decoder did not expand"),
        };
        anyhow::ensure!(
            buf.len() >= w as usize * h as usize * channels,
            "the picture is shorter than its size says"
        );
        let mut out = Canvas::new(w, h);
        for (at, px) in out.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let i = at * channels;
            let (r, g, b, a) = match channels {
                4 => (buf[i], buf[i + 1], buf[i + 2], buf[i + 3]),
                3 => (buf[i], buf[i + 1], buf[i + 2], 255),
                2 => (buf[i], buf[i], buf[i], buf[i + 1]),
                _ => (buf[i], buf[i], buf[i], 255),
            };
            *px = [r, g, b, a];
        }
        Ok(out)
    }

    /// `src` drawn to fill `w` × `h` as a wallpaper fills a screen: kept in
    /// proportion, enlarged until it covers both, and what runs past an edge
    /// cut off from the middle — never squeezed to fit. A picture wider
    /// than the screen loses its sides, a taller one its top and bottom.
    pub fn covering(src: &Canvas, w: u32, h: u32) -> Canvas {
        if src.w == 0 || src.h == 0 || w == 0 || h == 0 {
            return Canvas::filled(w.max(1), h.max(1), Rgba::rgb(0, 0, 0));
        }
        let (want, have) = (w as f32 / h as f32, src.w as f32 / src.h as f32);
        let part = if have > want {
            let cw = ((src.h as f32 * want).round() as u32).clamp(1, src.w);
            src.crop((src.w - cw) / 2, 0, cw, src.h)
        } else {
            let ch = ((src.w as f32 / want).round() as u32).clamp(1, src.h);
            src.crop(0, (src.h - ch) / 2, src.w, ch)
        };
        let mut out = Canvas::new(w, h);
        out.blit_scaled(&part, w as f32, h as f32);
        out
    }

    /// Clear every pixel of this canvas that falls outside the rounded
    /// rectangle at (`x`, `y`) of `w` × `h` and corner `r`, leaving what
    /// lies inside untouched. A band drawn on a canvas of its own is cut
    /// to its frame this way: whatever runs past the frame's sides and
    /// corners is gone by the time it is laid down.
    pub fn mask_round(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        assert!(
            self.whole(),
            "a frame is cut from a canvas that holds all of itself"
        );
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0, h / 2.0);
        let r = r.min(hx).min(hy);
        let row = self.w as usize * 4;
        for (y, line) in self.data.chunks_exact_mut(row).enumerate() {
            let fy = y as f32 + 0.5;
            for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                if rr_sdf(x as f32 + 0.5, fy, cx, cy, hx, hy, r) > 0.0 {
                    *px = [0, 0, 0, 0];
                }
            }
        }
    }

    /// Lay `layer`, whose top-left corner goes at (`x`, `y`), over this
    /// opaque canvas at `alpha` of its strength.
    pub fn lay(&mut self, layer: &Canvas, x: i32, y: i32, alpha: f32) {
        let rows = layer.h as i32;
        self.lay_rows(layer, x, y, rows, alpha);
    }

    /// [`lay`] of the layer's first `rows` rows alone: a panel drawn whole
    /// and shown a part of, pulled down from the top. Laid from where it
    /// stands rather than cropped to a copy of itself, which is a screen of
    /// pixels copied for every frame of the pull.
    pub fn lay_rows(&mut self, layer: &Canvas, x: i32, y: i32, rows: i32, alpha: f32) {
        assert!(layer.whole(), "a layer laid holds all of itself");
        if alpha <= 0.0 || rows <= 0 {
            return;
        }
        let strength = (alpha * 256.0).round() as u32;
        let lw = layer.w as i32;
        let (from, to) = self.columns(x, x + lw);
        let (x0, x1) = (from - x, to - x);
        if x0 >= x1 {
            return;
        }
        let (first, last) = self.rows(y, y + rows.min(layer.h as i32));
        for py in first..last {
            let ly = py - y;
            let src = &layer.data[((ly * lw + x0) * 4) as usize..((ly * lw + x1) * 4) as usize];
            let start = self.at(x + x0, py);
            let dst = &mut self.data[start..start + src.len()];
            if src.as_chunks::<4>().0.iter().fold(255, |all, s| all & s[3]) == 255 {
                // Where the layer is opaque and whole, it goes over as it
                // stands; short of whole, each pixel mixes at the same
                // strength.
                if strength >= 256 {
                    dst.copy_from_slice(src);
                } else {
                    for (s, d) in src
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(dst.as_chunks_mut::<4>().0)
                    {
                        *d = mix(*d, *s, strength);
                    }
                }
                continue;
            }
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0)
            {
                if s[3] == 0 {
                    continue;
                }
                let a = ((s[3] as u32 + (s[3] as u32 >> 7)) * strength) >> 8;
                for k in 0..3 {
                    d[k] = ((s[k] as u32 * a + d[k] as u32 * (256 - a) + 128) >> 8) as u8;
                }
                // The layer's own shape carries its alpha, and where it is
                // laid on nothing — a face blitted onto a bare canvas — the
                // mix above has coloured a pixel that would still read as
                // clear. Over a page, which is opaque, this stays 255 and
                // costs the branch only.
                if d[3] != 255 {
                    d[3] = if a >= 256 {
                        255
                    } else {
                        ((a * 255 + d[3] as u32 * (256 - a) + 128) >> 8).min(255) as u8
                    };
                }
            }
        }
    }

    /// Lay `layer`, all of it opaque, over this canvas at `alpha` with its
    /// top-left corner at (`x`, `y`): a screen drawn whole — the charging
    /// screen, a page blurred for the power menu — each of its pixels mixed
    /// rather than each row of it first asked whether it is opaque. Asking
    /// reads the screen a second time to learn what the caller already
    /// knows.
    pub fn lay_opaque(&mut self, layer: &Canvas, x: i32, y: i32, alpha: f32) {
        assert!(layer.whole(), "a layer laid holds all of itself");
        if alpha <= 0.0 {
            return;
        }
        let strength = (alpha * 256.0).round() as u32;
        let lw = layer.w as i32;
        let (from, to) = self.columns(x, x + lw);
        let (x0, x1) = (from - x, to - x);
        if x0 >= x1 {
            return;
        }
        let (first, last) = self.rows(y, y + layer.h as i32);
        for py in first..last {
            let ly = py - y;
            let src = &layer.data[((ly * lw + x0) * 4) as usize..((ly * lw + x1) * 4) as usize];
            let start = self.at(x + x0, py);
            let dst = &mut self.data[start..start + src.len()];
            if strength >= 256 {
                dst.copy_from_slice(src);
                continue;
            }
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0)
            {
                *d = mix2(u32::from_ne_bytes(*d), u32::from_ne_bytes(*s), strength).to_ne_bytes();
            }
        }
    }

    /// [`lay_opaque`] of the layer's rows `src_y..src_y + rows` alone: a
    /// list drawn whole once and known to be opaque throughout — its
    /// background was filled over every pixel — shown a part of as it is
    /// swiped, without asking each row whether it is opaque first.
    pub fn lay_opaque_slice(
        &mut self,
        layer: &Canvas,
        x: i32,
        y: i32,
        src_y: i32,
        rows: i32,
        alpha: f32,
    ) {
        assert!(layer.whole(), "a layer laid holds all of itself");
        if alpha <= 0.0 || rows <= 0 || src_y < 0 || src_y >= layer.h as i32 {
            return;
        }
        let strength = (alpha * 256.0).round() as u32;
        let lw = layer.w as i32;
        let (from, to) = self.columns(x, x + lw);
        let (x0, x1) = (from - x, to - x);
        if x0 >= x1 {
            return;
        }
        let rows = rows.min(layer.h as i32 - src_y);
        let (first, last) = self.rows(y, y + rows);
        for py in first..last {
            let ly = py - y + src_y;
            let src = &layer.data[((ly * lw + x0) * 4) as usize..((ly * lw + x1) * 4) as usize];
            let start = self.at(x + x0, py);
            let dst = &mut self.data[start..start + src.len()];
            if strength >= 256 {
                dst.copy_from_slice(src);
                continue;
            }
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0)
            {
                *d = mix2(u32::from_ne_bytes(*d), u32::from_ne_bytes(*s), strength).to_ne_bytes();
            }
        }
    }

    /// Where `layer` was laid with its top-left corner at (`x`, `y`), show
    /// `now` instead, `level` of the way: as if `now` had been laid there
    /// over what `layer` covered. `now` is as big as `layer` and covers
    /// wholly wherever `layer` does.
    pub fn relay(&mut self, layer: &Canvas, now: &Canvas, x: i32, y: i32, level: f32) {
        assert_eq!(
            (layer.w, layer.h),
            (now.w, now.h),
            "the two layers are one size"
        );
        assert!(
            self.whole() && layer.whole() && now.whole(),
            "layers are laid again whole on a whole canvas"
        );
        if level <= 0.0 {
            return;
        }
        let (k, k8) = (level.min(1.0), (level.min(1.0) * 256.0).round() as i32);
        let (lw, sw) = (layer.w as i32, self.w as i32);
        let (x0, x1) = ((-x).max(0), (sw - x).min(lw));
        for ly in 0..layer.h as i32 {
            let py = y + ly;
            if py < 0 || py >= self.h as i32 || x0 >= x1 {
                continue;
            }
            let (from, to) = (((ly * lw + x0) * 4) as usize, ((ly * lw + x1) * 4) as usize);
            let start = ((py * sw + x + x0) * 4) as usize;
            let dst = &mut self.data[start..start + to - from];
            let (was, is) = (
                layer.data[from..to].as_chunks::<4>().0,
                now.data[from..to].as_chunks::<4>().0,
            );
            if was.iter().fold(255, |all, p| all & p[3]) == 255 {
                // Where the layer was opaque, the pixel moves towards the
                // new layer's, except where the two layers are the same,
                // so what lies over them stays.
                for ((was, is), d) in was.iter().zip(is).zip(dst.as_chunks_mut::<4>().0) {
                    *d = mix(*d, *is, if was == is { 0 } else { k8 as u32 });
                }
                continue;
            }
            let pairs = was.iter().zip(is);
            for ((was, is), d) in pairs.zip(dst.as_chunks_mut::<4>().0) {
                if was == is {
                    continue;
                }
                if was[3] == 255 {
                    for c in 0..3 {
                        let o = d[c] as i32;
                        d[c] = (o + (((is[c] as i32 - o) * k8 + 128) >> 8)) as u8;
                    }
                    continue;
                }
                // What lay under the layer comes back from what it made
                // of it.
                let (wa, na) = (was[3] as f32 / 255.0, is[3] as f32 / 255.0);
                for c in 0..3 {
                    let o = d[c] as f32;
                    let under = (o - was[c] as f32 * wa) / (1.0 - wa);
                    let target = is[c] as f32 * na + under * (1.0 - na);
                    d[c] = (o + (target - o) * k).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    /// Show a page sliding over another, as pages open and go back: the
    /// page `front` in front, standing `at` pixels from the left edge with
    /// its left corners rounded to `radius`, over the page `behind`,
    /// standing `shift` pixels left of where it rests, darkened by `dim`
    /// (black laid over it, 0 to 1), and black past its right edge. Both
    /// pages are as big as this canvas, and each of its pixels is written
    /// once.
    pub fn slide(
        &mut self,
        front: &Canvas,
        behind: &Canvas,
        at: i32,
        shift: i32,
        dim: f32,
        radius: f32,
    ) {
        assert!(
            (front.w, front.h) == (self.w, self.h) && (behind.w, behind.h) == (self.w, self.h),
            "the pages are one size"
        );
        assert!(
            self.whole() && front.whole() && behind.whole(),
            "pages slide whole"
        );
        let (w, h) = (self.w as i32, self.h as i32);
        let (at, shift) = (at.clamp(0, w), shift.clamp(0, w));
        let keep = ((1.0 - dim.clamp(0.0, 1.0)) * 256.0).round() as u32;
        let row = w as usize * 4;
        // Left of the front page's edge only the page behind shows; at the
        // edge, where the front page's corners round off, both do. The page
        // behind reaches the first `reach` columns, black past them.
        let plain = (at - 1).max(0) as usize;
        let reach = (w - shift) as usize;
        let lit = plain.min(reach);
        for y in 0..h {
            let rows = y as usize * row..(y as usize + 1) * row;
            let line = self.data[rows.clone()].as_chunks_mut::<4>().0;
            let ahead = front.data[rows.clone()].as_chunks::<4>().0;
            let back = behind.data[rows].as_chunks::<4>().0;
            for (d, s) in line[..lit].iter_mut().zip(&back[shift as usize..]) {
                *d = darken(*s, keep);
            }
            line[lit..plain].fill([0, 0, 0, 255]);
            let mut x = plain as i32;
            while x < w {
                let cover = front_cover(x, y, at, h, radius);
                if cover >= 1.0 {
                    break;
                }
                let k = x as usize;
                let under = if k >= reach {
                    [0, 0, 0, 255]
                } else {
                    darken(back[k + shift as usize], keep)
                };
                // A pixel the front page covers at all lies right of its
                // edge.
                line[k] = if cover <= 0.0 {
                    under
                } else {
                    let over = ahead[(x - at) as usize];
                    let a = (cover * 256.0).round() as u32;
                    let mix =
                        |f: u8, b: u8| ((f as u32 * a + b as u32 * (256 - a) + 128) >> 8) as u8;
                    [
                        mix(over[0], under[0]),
                        mix(over[1], under[1]),
                        mix(over[2], under[2]),
                        255,
                    ]
                };
                x += 1;
            }
            if x < w {
                line[x as usize..].copy_from_slice(&ahead[(x - at) as usize..(w - at) as usize]);
            }
        }
    }

    /// Show a page rising over another from the foot of the screen, as a
    /// phone opens an app from its desktop: the page `front` with its top
    /// edge on row `at` and its top corners rounded to `radius`, over the
    /// page `behind`, black laid over it `dim` deep. Back down again is the
    /// same move with `at` further along. Both pages are as big as this
    /// canvas, and each of its pixels is written once.
    pub fn rise(&mut self, front: &Canvas, behind: &Canvas, at: i32, dim: f32, radius: f32) {
        assert!(
            (front.w, front.h) == (self.w, self.h) && (behind.w, behind.h) == (self.w, self.h),
            "the pages are one size"
        );
        assert!(
            self.whole() && front.whole() && behind.whole(),
            "pages rise whole"
        );
        let (w, h) = (self.w as i32, self.h as i32);
        let at = at.clamp(0, h);
        let keep = ((1.0 - dim.clamp(0.0, 1.0)) * 256.0).round() as u32;
        let row = w as usize * 4;
        for y in 0..h {
            let rows = y as usize * row..(y as usize + 1) * row;
            let line = self.data[rows.clone()].as_chunks_mut::<4>().0;
            let back = behind.data[rows].as_chunks::<4>().0;
            // Above the page in front only the page behind shows, darkened.
            if y < at {
                for (d, s) in line.iter_mut().zip(back) {
                    *d = darken(*s, keep);
                }
                continue;
            }
            // The page's own row, which stands as many rows above this one as
            // the page has come up: its foot is on row `at`.
            let from = (y - at) as usize;
            let ahead = front.data[from * row..(from + 1) * row].as_chunks::<4>().0;
            // Its own row, whole once past the corners it rounds off.
            if (y - at) as f32 >= radius {
                line.copy_from_slice(ahead);
                continue;
            }
            for (x, d) in line.iter_mut().enumerate() {
                let cover = rise_cover(x as i32, y, at, w, radius);
                let over = ahead[x];
                let under = darken(back[x], keep);
                *d = if cover >= 1.0 {
                    over
                } else if cover <= 0.0 {
                    under
                } else {
                    let a = (cover * 256.0).round() as u32;
                    let mix =
                        |f: u8, b: u8| ((f as u32 * a + b as u32 * (256 - a) + 128) >> 8) as u8;
                    [
                        mix(over[0], under[0]),
                        mix(over[1], under[1]),
                        mix(over[2], under[2]),
                        255,
                    ]
                };
            }
        }
    }

    /// Show a page leaving by the top of the screen, as a phone goes back
    /// from an app to its desktop: the page `front` with its foot on row
    /// `at` and its bottom corners rounded to `radius`, over the page
    /// `behind`, black laid over it `dim` deep. At the screen's height the
    /// page stands whole; at nothing it is gone and only `behind` shows.
    /// [`Canvas::rise`] is this move the other way about, and the two are
    /// what a finger at the foot of the screen drags between. Both pages
    /// are as big as this canvas, and each of its pixels is written once.
    pub fn lift(&mut self, front: &Canvas, behind: &Canvas, at: i32, dim: f32, radius: f32) {
        assert!(
            (front.w, front.h) == (self.w, self.h) && (behind.w, behind.h) == (self.w, self.h),
            "the pages are one size"
        );
        assert!(
            self.whole() && front.whole() && behind.whole(),
            "pages lift whole"
        );
        let (w, h) = (self.w as i32, self.h as i32);
        let at = at.clamp(0, h);
        let keep = ((1.0 - dim.clamp(0.0, 1.0)) * 256.0).round() as u32;
        let row = w as usize * 4;
        for y in 0..h {
            let rows = y as usize * row..(y as usize + 1) * row;
            let line = self.data[rows.clone()].as_chunks_mut::<4>().0;
            let back = behind.data[rows].as_chunks::<4>().0;
            // Below the page's foot only the page behind shows, darkened.
            if y >= at {
                for (d, s) in line.iter_mut().zip(back) {
                    *d = darken(*s, keep);
                }
                continue;
            }
            // The page's own row, which stands as far below this one as the
            // page has left to go: its foot is on row `at`.
            let from = (y + h - at) as usize;
            let ahead = front.data[from * row..(from + 1) * row].as_chunks::<4>().0;
            // Its own row, whole once past the corners it rounds off.
            if (at - y) as f32 >= radius {
                line.copy_from_slice(ahead);
                continue;
            }
            for (x, d) in line.iter_mut().enumerate() {
                let cover = lift_cover(x as i32, y, at, w, radius);
                let over = ahead[x];
                let under = darken(back[x], keep);
                *d = if cover >= 1.0 {
                    over
                } else if cover <= 0.0 {
                    under
                } else {
                    let a = (cover * 256.0).round() as u32;
                    let mix =
                        |f: u8, b: u8| ((f as u32 * a + b as u32 * (256 - a) + 128) >> 8) as u8;
                    [
                        mix(over[0], under[0]),
                        mix(over[1], under[1]),
                        mix(over[2], under[2]),
                        255,
                    ]
                };
            }
        }
    }

    /// A copy of the `w` × `h` pixels from (`x`, `y`), which lie in the rows
    /// this canvas holds.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Canvas {
        let (held, cols) = (self.held(), self.cols());
        assert!(
            cols.start <= x && x + w <= cols.end && held.start <= y && y + h <= held.end,
            "the part cropped lies in what is held"
        );
        let mut out = Canvas::new(w, h);
        let part = w as usize * 4;
        for (k, dst) in out.data.chunks_exact_mut(part).enumerate() {
            let at = self.at(x as i32, (y as usize + k) as i32);
            dst.copy_from_slice(&self.data[at..at + part]);
        }
        out
    }

    /// Copy the opaque `strip`, as wide as this canvas, over it with its top
    /// row at `y`; rows past either edge are left out.
    pub fn put(&mut self, strip: &Canvas, y: i32) {
        assert_eq!(strip.w, self.w, "a strip spans the canvas");
        assert!(
            self.whole() && strip.whole(),
            "a strip is put whole on a whole canvas"
        );
        let first = (-y).clamp(0, strip.h as i32);
        let last = (self.h as i32 - y).clamp(first, strip.h as i32);
        if first == last {
            return;
        }
        let row = self.w as usize * 4;
        let dst = (y + first) as usize * row;
        let n = (last - first) as usize * row;
        self.data[dst..dst + n]
            .copy_from_slice(&strip.data[first as usize * row..first as usize * row + n]);
    }

    /// Copy rows `from..to` of the opaque `src`, as wide as this canvas,
    /// over it with the first of them at `y`; rows past either edge, of
    /// either canvas, are left out. Those that land on this canvas are rows
    /// `src` holds.
    pub fn put_rows(&mut self, src: &Canvas, from: i32, to: i32, y: i32) {
        assert_eq!(src.w, self.w, "the rows span the canvas");
        assert!(self.whole(), "rows are put on a whole canvas");
        // Rows asked for above `src`'s top are left out, the rest landing
        // where they would have.
        let skip = (-from).max(0);
        let (from, to, y) = (from + skip, to.min(src.h as i32), y + skip);
        let n = (to - from).max(0);
        let first = (-y).clamp(0, n);
        let last = (self.h as i32 - y).clamp(first, n);
        if first == last {
            return;
        }
        let held = src.held();
        assert!(
            held.start as i32 <= from + first && from + last <= held.end as i32,
            "the rows put are held"
        );
        assert_eq!(src.cols(), 0..src.w, "the rows put are held whole");
        let row = self.w as usize * 4;
        let (dst, at) = ((y + first) as usize * row, src.at(0, from + first));
        let len = (last - first) as usize * row;
        self.data[dst..dst + len].copy_from_slice(&src.data[at..at + len]);
    }

    /// Each row as runs of clear, solid and partly covered pixels, for
    /// laying the canvas over something that keeps changing.
    pub fn runs(&self) -> Vec<Vec<Run>> {
        assert!(self.whole(), "runs are found on a whole canvas");
        let w = self.w as usize;
        let cover = |a: u8| match a {
            0 => Cover::Clear,
            255 => Cover::Solid,
            _ => Cover::Partial,
        };
        self.data
            .chunks_exact(w * 4)
            .map(|row| {
                let px = row.as_chunks::<4>().0;
                let mut runs = Vec::new();
                let (mut start, mut now) = (0, cover(px[0][3]));
                let mut x = 1;
                while x < w {
                    // Sixteen pixels as clear, or as solid, as the run goes
                    // on are passed over at once.
                    let same = match now {
                        Cover::Clear => Some(0),
                        Cover::Solid => Some(255),
                        Cover::Partial => None,
                    };
                    if let Some(a) = same.filter(|_| x + 16 <= w)
                        && px[x..x + 16].iter().all(|p| p[3] == a)
                    {
                        x += 16;
                        continue;
                    }
                    let c = cover(px[x][3]);
                    if c != now {
                        runs.push(Run {
                            x0: start as u16,
                            x1: x as u16,
                            cover: now,
                        });
                        (start, now) = (x, c);
                    }
                    x += 1;
                }
                runs.push(Run {
                    x0: start as u16,
                    x1: w as u16,
                    cover: now,
                });
                runs
            })
            .collect()
    }

    /// Drop everything below row `h`, for pages measured after drawing.
    pub fn crop_height(mut self, h: u32) -> Canvas {
        let h = h.min(self.h);
        let held = self.held();
        self.data
            .truncate((self.span * (h.clamp(held.start, held.end) - held.start) * 4) as usize);
        self.top = self.top.min(h);
        self.bottom = self.bottom.min(h);
        self.h = h;
        self
    }

    /// A rounded rectangle in one colour.
    pub fn fill_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Rgba) {
        if color.a == 255 {
            self.covered(x, y, w, h);
        }
        self.fill_round_rect_graded(x, y, w, h, r, &|_| color);
    }

    /// A rounded rectangle shading from top to bottom, each row in the
    /// colour `grade` gives for the height of its centre. How far each row
    /// reaches is worked out from the outline: the run it covers wholly is
    /// written straight, and only the pixels the outline crosses are worked
    /// out one by one.
    pub fn fill_round_rect_graded(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        grade: &dyn Fn(f32) -> Rgba,
    ) {
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0, h / 2.0);
        let r = r.min(hx).min(hy);
        let (x0, x1) = self.columns((x - 1.0).floor() as i32, (x + w + 1.0).ceil() as i32);
        let (y0, y1) = self.rows((y - 1.0).floor() as i32, (y + h + 1.0).ceil() as i32);
        if x0 >= x1 {
            return;
        }
        // A pixel centre half a pixel inside the outline is covered wholly,
        // and one half a pixel outside not at all.
        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let qy = (fy - cy).abs() - (hy - r);
            let Some(outer) = round_reach(hx, r, qy, 0.5) else {
                continue;
            };
            let color = grade(fy);
            let lo = ((cx - outer - 0.5).floor() as i32).max(x0);
            let hi = (((cx + outer - 0.5).ceil() as i32) + 1).min(x1).max(lo);
            let (a, b) = match round_reach(hx, r, qy, -0.5) {
                Some(inner) => centred(cx, inner, lo, hi),
                None => (hi, hi),
            };
            for px in (lo..a).chain(b..hi) {
                let cov = (0.5 - rr_sdf(px as f32 + 0.5, fy, cx, cy, hx, hy, r)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
            self.span(py, a, b, color);
        }
    }

    /// Lay `color` wholly over pixels `a..b` of row `y`, which lie on the
    /// canvas in a row it holds.
    fn span(&mut self, y: i32, a: i32, b: i32, color: Rgba) {
        if a >= b {
            return;
        }
        let (start, end) = (self.at(a, y), self.at(b, y));
        let run = self.data[start..end].as_chunks_mut::<4>().0;
        if color.a == 255 {
            run.fill([color.r, color.g, color.b, 255]);
        } else if run.iter().fold(255, |all, p| all & p[3]) == 255 {
            // Over opaque pixels each colour byte is the same mix, divided
            // by 255 with a shift and an add, exactly for the sums a mix
            // makes; red and blue together, then green.
            let a = color.a as u32;
            let lit_rb = (color.r as u32 | (color.b as u32) << 16) * a + 0x007f_007f;
            let lit_g = color.g as u32 * a + 0x7f;
            let by255 = |y: u32| ((y + 0x0001_0001 + ((y >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
            for p in run {
                let v = u32::from_le_bytes(*p);
                let rb = by255(lit_rb + (v & 0x00ff_00ff) * (255 - a));
                let g = by255(lit_g + ((v >> 8) & 0xff) * (255 - a)) & 0xff;
                *p = (rb | (g << 8) | 0xff00_0000).to_le_bytes();
            }
        } else {
            for p in run {
                blend_px(p, color, color.a as u32);
            }
        }
    }

    /// The shadow a disc standing on the page casts under a light from
    /// above: brightest where it leaves the piece's own foot and fading out
    /// over `sigma` — a Gaussian's half, so it is half of `ink` at the edge
    /// itself — and taken by how much of it the piece leaves in the light.
    /// Under the piece nearly all of it shows; at the sides a quarter, and
    /// above nothing, where the piece still covers it. `ink` is how dark it
    /// would be where the piece stands, if the piece were not over it.
    pub fn shadow_circle(&mut self, cx: f32, cy: f32, r: f32, sigma: f32, ink: f32) {
        let reach = SHADOW_REACH * sigma;
        let (x0, x1) = self.columns(
            (cx - r - reach).floor() as i32,
            (cx + r + reach).ceil() as i32,
        );
        let (y0, y1) = self.rows(
            (cy - r - reach).floor() as i32,
            (cy + r + reach).ceil() as i32,
        );
        if x0 >= x1 {
            return;
        }
        // How strong it is a whole number of pixels out, read between.
        let spread = sigma * std::f32::consts::SQRT_2;
        let level: Vec<f32> = (0..reach.ceil() as usize + 2)
            .map(|d| 0.5 * erfc(d as f32 / spread))
            .collect();
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - cy;
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let d = dx.hypot(dy);
                let out = d - r;
                if out < 0.0 || out >= reach {
                    continue;
                }
                let (i, k) = (out as usize, out.fract());
                let lit = level[i] + (level[i + 1] - level[i]) * k;
                // The piece stands between the light and its own shadow: all
                // of the shadow shows under it, almost none at the sides, and
                // none of it above, where the piece has not moved off the page
                // at all.
                let seen = (0.5 + 0.5 * dy / d).powi(3);
                let a = ink * lit * seen;
                if a > 0.0 {
                    self.blend(px, py, Rgba::rgb(0, 0, 0), a);
                }
            }
        }
    }

    /// The soft shadow a rounded rectangle lifted off the page casts: its
    /// shape blurred by a Gaussian of deviation `sigma`, in `color` where
    /// the shape is whole. Only what lies outside the rectangle is laid,
    /// the rectangle being drawn over the rest: half the colour at its
    /// edge, fading with the distance from it as the blur has it.
    #[allow(clippy::too_many_arguments)]
    pub fn shadow_round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        sigma: f32,
        color: Rgba,
    ) {
        self.shadow_rr(x, y, w, h, r, sigma, color, false);
    }

    /// The same shadow cast under a light from above, as the clock's dial
    /// casts it: all of it under the foot, little at the sides, none above,
    /// where the rectangle itself stands between the light and the page.
    ///
    /// An even fade all round — what `shadow_round_rect` lays — reads as a
    /// thing hovering over the page with light coming from nowhere; the eye
    /// takes an edge lit above and dark below for a surface lying on it.
    #[allow(clippy::too_many_arguments)]
    pub fn shadow_round_rect_lit(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        sigma: f32,
        color: Rgba,
    ) {
        self.shadow_rr(x, y, w, h, r, sigma, color, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn shadow_rr(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        sigma: f32,
        color: Rgba,
        lit: bool,
    ) {
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0, h / 2.0);
        let r = r.min(hx).min(hy);
        let reach = SHADOW_REACH * sigma;
        let (x0, x1) = self.columns((x - reach).floor() as i32, (x + w + reach).ceil() as i32);
        let (y0, y1) = self.rows((y - reach).floor() as i32, (y + h + reach).ceil() as i32);
        if x0 >= x1 {
            return;
        }
        // How strong it is a whole number of pixels out, read between.
        let spread = sigma * std::f32::consts::SQRT_2;
        let level: Vec<f32> = (0..reach.ceil() as usize + 2)
            .map(|d| 0.5 * erfc(d as f32 / spread))
            .collect();
        let strength_at = |d: f32| -> u32 {
            if !(0.0..reach).contains(&d) {
                return 0;
            }
            let (i, k) = (d as usize, d.fract());
            let cov = level[i] + (level[i + 1] - level[i]) * k;
            (color.a as f32 * cov.clamp(0.0, 1.0)).round() as u32
        };
        // A row clear of the corners sees only the sides, and the distance to
        // a side is the same however far down the row: so the band beside a
        // card's sides is worked out once here — how much of the shadow each
        // pixel of it takes — and laid on every such row. A card is mostly
        // these rows, and its shadow mostly this.
        let band: Option<Vec<(usize, u32)>> = (!lit).then(|| {
            let (a, b) = centred(cx, hx - 0.5, x0, x1);
            let at = |px: i32| {
                let strength = strength_at((px as f32 + 0.5 - cx).abs() - hx);
                (strength > 0).then_some(((px - x0) as usize, strength))
            };
            (x0..a).chain(b..x1).filter_map(at).collect()
        });
        // Between the corners the distance to the card is the same however
        // far across the row goes: a run laid at one strength, rather than a
        // square root and a sample at every pixel of it.
        let (mid_lo, mid_hi) = (
            ((cx - hx + r - 0.5).ceil() as i32).max(x0),
            (((cx + hx - r - 0.5).floor() as i32) + 1).min(x1),
        );
        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let qy = (fy - cy).abs() - (hy - r);
            if qy <= 0.0 {
                if let Some(band) = band.as_ref() {
                    let start = self.at(x0, py);
                    let line = &mut self.data[start..start + (x1 - x0) as usize * 4];
                    let px = line.as_chunks_mut::<4>().0;
                    for &(k, strength) in band {
                        blend_px(&mut px[k], color, strength);
                    }
                    continue;
                }
            } else if !lit && mid_lo < mid_hi {
                let strength = strength_at(qy - r);
                if strength > 0 {
                    let start = self.at(mid_lo, py);
                    let line = &mut self.data[start..start + (mid_hi - mid_lo) as usize * 4];
                    mix_run(line.as_chunks_mut::<4>().0, color, strength);
                }
            }
            // The pixels wholly inside are left for the rectangle. A row
            // past the top or the foot has none: the run between the
            // corners is already laid above, so what is left to sample is
            // the corners either side of it — naming the row's end as the
            // inside run instead would leave the right corner unlaid and
            // cut the shadow off square at that corner's centre. A light's
            // shadow lays no such run, so its row is sampled whole.
            let (a, b) = match round_reach(hx, r, qy, -0.5) {
                Some(inner) => centred(cx, inner, x0, x1),
                None if lit => (x1, x1),
                None => (mid_lo, mid_hi),
            };
            // Where a row is laid as one run between the corners, the
            // corners only are sampled; a light's shadow, which varies with
            // where the row stands, is sampled whole.
            let (lo_end, hi_start) = if lit {
                (a, b)
            } else {
                (a.min(mid_lo).max(x0), b.max(mid_hi).min(x1))
            };
            for px in (x0..lo_end).chain(hi_start..x1) {
                let d = rr_sdf(px as f32 + 0.5, fy, cx, cy, hx, hy, r).max(0.0);
                if d >= reach {
                    continue;
                }
                let (i, k) = (d as usize, d.fract());
                let mut cov = level[i] + (level[i + 1] - level[i]) * k;
                if lit {
                    // How much of the shadow this pixel can see, by where it
                    // stands against the rectangle: the whole of it below the
                    // foot, an eighth at the sides, none of it above — the
                    // same reading the dial's round shadow takes.
                    let lean = ((fy - cy) / (hy + d)).clamp(-1.0, 1.0);
                    cov *= (0.5 + 0.5 * lean).powi(3);
                }
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    /// The outline of a rounded rectangle, `t` wide, centred on its edge.
    /// Each row looks only at the pixels the outline crosses on either side
    /// of the middle it leaves clear, and writes straight those it covers
    /// wholly.
    pub fn stroke_round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        t: f32,
        color: Rgba,
    ) {
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0, h / 2.0);
        let r = r.min(hx).min(hy);
        let half = t / 2.0;
        let pad = half + 1.0;
        let (x0, x1) = self.columns((x - pad).floor() as i32, (x + w + pad).ceil() as i32);
        let (y0, y1) = self.rows((y - pad).floor() as i32, (y + h + pad).ceil() as i32);
        if x0 >= x1 {
            return;
        }
        // A pixel centre no further than half the width less half a pixel
        // from the edge, either way, is covered wholly; one further than
        // half the width and half a pixel not at all.
        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let qy = (fy - cy).abs() - (hy - r);
            let reach = |by: f32| round_reach(hx, r, qy, by);
            let Some(outer) = reach(half + 0.5) else {
                continue;
            };
            let lo = ((cx - outer - 0.5).floor() as i32).max(x0);
            let hi = (((cx + outer - 0.5).ceil() as i32) + 1).min(x1).max(lo);
            let clear = reach(-half - 0.5).map_or((lo, lo), |k| centred(cx, k, lo, hi));
            let whole = match reach(half - 0.5).filter(|_| half >= 0.5) {
                Some(k) => {
                    let (a, b) = centred(cx, k, lo, hi);
                    match reach(0.5 - half) {
                        Some(k) => {
                            let (c, d) = centred(cx, k, a, b);
                            [(a, c), (d, b)]
                        }
                        None => [(a, b), (b, b)],
                    }
                }
                None => [(lo, lo), (lo, lo)],
            };
            let mut skip = [whole[0], clear, whole[1]];
            skip.sort_unstable_by_key(|s| s.0);
            let mut px = lo;
            for (from, to) in skip.into_iter().chain([(hi, hi)]) {
                while px < from.min(hi) {
                    let d = rr_sdf(px as f32 + 0.5, fy, cx, cy, hx, hy, r);
                    let cov = (0.5 - (d.abs() - half)).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend(px, py, color, cov);
                    }
                    px += 1;
                }
                px = px.max(to);
            }
            for (a, b) in whole {
                self.span(py, a, b, color);
            }
        }
    }

    /// A disc: each row's run inside it written straight, its edge pixel by
    /// pixel.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: Rgba) {
        let (x0, x1) = self.columns((cx - r - 1.0).floor() as i32, (cx + r + 1.0).ceil() as i32);
        let (y0, y1) = self.rows((cy - r - 1.0).floor() as i32, (cy + r + 1.0).ceil() as i32);
        if x0 >= x1 {
            return;
        }
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - cy;
            // Pixels whose centres lie half a pixel inside are covered
            // wholly.
            let inside = (r - 0.5) * (r - 0.5) - dy * dy;
            let (a, b) = if r >= 0.5 && inside >= 0.0 {
                let half = inside.sqrt();
                let a = ((cx - half - 0.5).ceil() as i32).clamp(x0, x1);
                (a, (((cx + half - 0.5).floor() as i32) + 1).clamp(a, x1))
            } else {
                (x1, x1)
            };
            for px in (x0..a).chain(b..x1) {
                let dx = px as f32 + 0.5 - cx;
                let cov = (0.5 - ((dx * dx + dy * dy).sqrt() - r)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
            self.span(py, a, b, color);
        }
    }

    /// A ring `t` wide: in each row only the pixels near it are looked at.
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, t: f32, color: Rgba) {
        let (x0, x1) = self.columns((cx - r - t).floor() as i32, (cx + r + t).ceil() as i32);
        let (y0, y1) = self.rows((cy - r - t).floor() as i32, (cy + r + t).ceil() as i32);
        if x0 >= x1 {
            return;
        }
        // Pixels this far or nearer the centre are clear of the ring.
        let hole = r - t / 2.0 - 1.0;
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - cy;
            let clear = hole * hole - dy * dy;
            let (a, b) = if hole > 0.0 && clear > 0.0 {
                let half = clear.sqrt();
                (
                    ((cx - half).ceil() as i32).clamp(x0, x1),
                    ((cx + half).floor() as i32).clamp(x0, x1),
                )
            } else {
                (x1, x1)
            };
            for px in (x0..a).chain(b.max(a)..x1) {
                let dx = px as f32 + 0.5 - cx;
                let d = (dx * dx + dy * dy).sqrt() - r;
                let cov = (0.5 - (d.abs() - t / 2.0)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    /// The part of the ring about (`cx`, `cy`) from radius `r0` out to `r1`
    /// that lies within `half` radians either side of straight up, cut
    /// square along those two lines; with `r0` 0, a slice.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_sector(&mut self, cx: f32, cy: f32, r0: f32, r1: f32, half: f32, color: Rgba) {
        let (s, k) = (half.sin(), half.cos());
        let (x0, x1) = self.columns(
            (cx - r1 * s - 1.0).floor() as i32,
            (cx + r1 * s + 1.0).ceil() as i32,
        );
        let (y0, y1) = self.rows((cy - r1 - 1.0).floor() as i32, (cy + 1.0).ceil() as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                let r = dx.hypot(dy);
                // How far out past the ring's edges or the cut on its side,
                // whichever is furthest.
                let d = (r - r1).max(r0 - r).max(dx.abs() * k + dy * s);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    /// Round-capped arc stroke. Angles are in radians in screen space (0 points
    /// right, positive turns clockwise because y grows downward); the arc runs
    /// from `start` through `sweep` radians.
    pub fn stroke_arc(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        start: f32,
        sweep: f32,
        t: f32,
        color: Rgba,
    ) {
        let tau = std::f32::consts::TAU;
        let (sx, sy) = (cx + r * start.cos(), cy + r * start.sin());
        let end = start + sweep;
        let (ex, ey) = (cx + r * end.cos(), cy + r * end.sin());
        let (x0, x1) = self.columns((cx - r - t).floor() as i32, (cx + r + t).ceil() as i32);
        let (y0, y1) = self.rows((cy - r - t).floor() as i32, (cy + r + t).ceil() as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
                let (dx, dy) = (x - cx, y - cy);
                let rel = (dy.atan2(dx) - start).rem_euclid(tau);
                let d = if rel <= sweep {
                    ((dx * dx + dy * dy).sqrt() - r).abs()
                } else {
                    let a = ((x - sx).powi(2) + (y - sy).powi(2)).sqrt();
                    let b = ((x - ex).powi(2) + (y - ey).powi(2)).sqrt();
                    a.min(b)
                };
                let cov = (0.5 - (d - t / 2.0)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    /// Ellipse outline using a first-order distance estimate, which is accurate
    /// for the thin strokes icons use.
    pub fn stroke_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, t: f32, color: Rgba) {
        let (x0, x1) = self.columns((cx - rx - t).floor() as i32, (cx + rx + t).ceil() as i32);
        let (y0, y1) = self.rows((cy - ry - t).floor() as i32, (cy + ry + t).ceil() as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                let (x, y) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                let f = (x / rx).powi(2) + (y / ry).powi(2) - 1.0;
                let gx = 2.0 * x / (rx * rx);
                let gy = 2.0 * y / (ry * ry);
                let d = f.abs() / (gx * gx + gy * gy).sqrt().max(1e-6);
                let cov = (0.5 - (d - t / 2.0)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    /// A line `t` across whose edge falls away over `feather` either side of
    /// it rather than stopping: the mark a fine rod leaves on the page it
    /// stands over, once the light has blurred it. Where `line` goes from
    /// covered to clear within a pixel, this one walks a smoothstep over a
    /// band several dp wide, so it has no outline and — when the feather is
    /// wider than the core — no solid middle either.
    pub fn soft_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        t: f32,
        feather: f32,
        color: Rgba,
    ) {
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = (vx * vx + vy * vy).max(1e-6);
        let core = t / 2.0;
        if feather <= 0.0 {
            self.line(x0, y0, x1, y1, t, color);
            return;
        }
        let reach = core + feather;
        let (top, bottom) = self.rows(
            (y0.min(y1) - reach).floor() as i32,
            (y0.max(y1) + reach).ceil() as i32,
        );
        for py in top..bottom {
            let fy = py as f32 + 0.5;
            let Some((lo, hi)) = near_segment(x0, y0, x1, y1, fy, reach + 0.5) else {
                continue;
            };
            let (lo, hi) = self.columns((lo - 0.5).floor() as i32, ((hi - 0.5).ceil() as i32) + 1);
            for px in lo..hi {
                let wx = px as f32 + 0.5 - x0;
                let wy = fy - y0;
                let s = ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0);
                let d = (wx - vx * s).hypot(wy - vy * s);
                let cov = fall(d, core, feather);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    /// A round mark whose edge falls away the way [`soft_line`]'s does: a
    /// disc of `r` fading out over `feather` beyond it.
    ///
    /// [`soft_line`]: Canvas::soft_line
    pub fn soft_disc(&mut self, cx: f32, cy: f32, r: f32, feather: f32, color: Rgba) {
        if feather <= 0.0 {
            self.fill_circle(cx, cy, r, color);
            return;
        }
        let reach = r + feather;
        let (top, bottom) = self.rows((cy - reach).floor() as i32, (cy + reach).ceil() as i32);
        let (left, right) = self.columns((cx - reach).floor() as i32, (cx + reach).ceil() as i32);
        for py in top..bottom {
            let dy = py as f32 + 0.5 - cy;
            for px in left..right {
                let dx = px as f32 + 0.5 - cx;
                let cov = fall(dx.hypot(dy), r, feather);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    /// A line `t` wide with round ends. Each row looks only at the pixels
    /// whose centres lie near enough the line for it to cover them, and
    /// writes straight those it covers wholly.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, t: f32, color: Rgba) {
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = (vx * vx + vy * vy).max(1e-6);
        // A pixel centre this near the line is covered at all, and this near
        // wholly.
        let (outer, inner) = (t / 2.0 + 0.5, t / 2.0 - 0.5);
        let (top, bottom) = self.rows(
            (y0.min(y1) - outer).floor() as i32,
            (y0.max(y1) + outer).ceil() as i32,
        );
        for py in top..bottom {
            let fy = py as f32 + 0.5;
            let Some((lo, hi)) = near_segment(x0, y0, x1, y1, fy, outer) else {
                continue;
            };
            let (lo, hi) = self.columns((lo - 0.5).ceil() as i32, ((hi - 0.5).floor() as i32) + 1);
            if lo >= hi {
                continue;
            }
            let (a, b) = match near_segment(x0, y0, x1, y1, fy, inner).filter(|_| inner > 0.0) {
                Some((a, b)) => {
                    let a = ((a - 0.5).ceil() as i32).clamp(lo, hi);
                    (a, (((b - 0.5).floor() as i32) + 1).clamp(a, hi))
                }
                None => (hi, hi),
            };
            for px in (lo..a).chain(b..hi) {
                let wx = px as f32 + 0.5 - x0;
                let wy = fy - y0;
                let s = ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0);
                let dx = wx - vx * s;
                let dy = wy - vy * s;
                let d = (dx * dx + dy * dy).sqrt();
                let cov = (0.5 - (d - t / 2.0)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
            self.span(py, a, b, color);
        }
    }

    /// Antialiased fill of a convex polygon (points in either winding).
    pub fn fill_convex(&mut self, pts: &[(f32, f32)], color: Rgba) {
        if pts.len() < 3 {
            return;
        }
        let n = pts.len() as f32;
        let (cx, cy) = pts
            .iter()
            .fold((0.0, 0.0), |(sx, sy), &(x, y)| (sx + x / n, sy + y / n));
        // Per edge: unit normal pointing out of the polygon and its offset.
        let edges: Vec<(f32, f32, f32)> = (0..pts.len())
            .map(|i| {
                let (ax, ay) = pts[i];
                let (bx, by) = pts[(i + 1) % pts.len()];
                let (ex, ey) = (bx - ax, by - ay);
                let len = (ex * ex + ey * ey).sqrt().max(1e-6);
                let (mut nx, mut ny) = (ey / len, -ex / len);
                if nx * (cx - ax) + ny * (cy - ay) > 0.0 {
                    nx = -nx;
                    ny = -ny;
                }
                (nx, ny, nx * ax + ny * ay)
            })
            .collect();
        let minx = pts.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor() as i32 - 1;
        let maxx = pts.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil() as i32 + 1;
        let (minx, maxx) = self.columns(minx, maxx);
        let miny = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor() as i32 - 1;
        let maxy = pts.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil() as i32 + 1;
        let (miny, maxy) = self.rows(miny, maxy);
        for py in miny..maxy {
            for px in minx..maxx {
                let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
                let d = edges
                    .iter()
                    .map(|&(nx, ny, c)| nx * x + ny * y - c)
                    .fold(f32::MIN, f32::max);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    pub fn text_width(&self, face: &Face, text: &str, px: f32) -> f32 {
        let scale = face.scale(px);
        let sf = face.font.as_scaled(scale);
        let mut w = 0.0;
        let mut prev: Option<GlyphId> = None;
        for ch in text.chars() {
            let (id, advance) = face.glyph(ch, scale);
            if let Some(p) = prev {
                w += sf.kern(p, id);
            }
            w += advance;
            prev = Some(id);
        }
        w
    }

    /// Draw a run of text with its baseline at `(x, baseline)`. `px` is the em
    /// size. Returns the advance width; truncates with an ellipsis past `max_w`.
    pub fn text(
        &mut self,
        face: &Face,
        text: &str,
        x: f32,
        baseline: f32,
        px: f32,
        color: Rgba,
        max_w: Option<f32>,
    ) -> f32 {
        self.text_with(face, text, x, baseline, px, Ink::Solid(color), max_w)
    }

    /// [`Canvas::text`] with the ink colour chosen per pixel, for gradient
    /// lettering.
    pub fn text_paint(
        &mut self,
        face: &Face,
        text: &str,
        x: f32,
        baseline: f32,
        px: f32,
        paint: &dyn Fn(f32, f32) -> Rgba,
        max_w: Option<f32>,
    ) -> f32 {
        self.text_with(face, text, x, baseline, px, Ink::Paint(paint), max_w)
    }

    fn text_with(
        &mut self,
        face: &Face,
        text: &str,
        x: f32,
        baseline: f32,
        px: f32,
        ink: Ink,
        max_w: Option<f32>,
    ) -> f32 {
        let scale = face.scale(px);
        let sf = face.font.as_scaled(scale);
        let (ell, ell_w) = face.glyph('…', scale);
        // A text that fits is drawn whole; one that does not ends in "…".
        let limit = max_w
            .filter(|&m| self.text_width(face, text, px) > m)
            .map(|m| x + m);
        let chars: Vec<char> = text.chars().collect();
        let mut pen = x;
        let mut prev: Option<GlyphId> = None;
        for (i, &ch) in chars.iter().enumerate() {
            let (id, aw) = face.glyph(ch, scale);
            if let Some(p) = prev {
                pen += sf.kern(p, id);
            }
            if let Some(lim) = limit {
                let more = i + 1 < chars.len();
                if pen + aw + if more { ell_w } else { 0.0 } > lim {
                    self.glyph(face, ell, scale, pen, baseline, ink);
                    pen += ell_w;
                    watched(|w| {
                        w.cut.insert(text.to_string());
                    });
                    break;
                }
            }
            self.glyph(face, id, scale, pen, baseline, ink);
            pen += aw;
            prev = Some(id);
        }
        watched(|w| {
            let (text, canvas) = (text.to_string(), (self.w, self.h));
            w.drawn.push(Drawn {
                text,
                canvas,
                left: x,
                right: pen,
                top: baseline - face.cap(px),
                bottom: baseline,
            });
        });
        pen - x
    }

    /// Text whose ink is vertically centred on `cy` (by the reference ideograph).
    pub fn text_vc(
        &mut self,
        face: &Face,
        text: &str,
        x: f32,
        cy: f32,
        px: f32,
        color: Rgba,
        max_w: Option<f32>,
    ) -> f32 {
        let (top, bottom) = face.ink(px);
        self.text(face, text, x, cy - (top + bottom) / 2.0, px, color, max_w)
    }

    /// Text whose ink top sits at `top_y`.
    pub fn text_top(
        &mut self,
        face: &Face,
        text: &str,
        x: f32,
        top_y: f32,
        px: f32,
        color: Rgba,
        max_w: Option<f32>,
    ) -> f32 {
        let (top, _) = face.ink(px);
        self.text(face, text, x, top_y - top, px, color, max_w)
    }

    /// Text centred horizontally on `cx` and vertically on `cy`.
    pub fn text_center(&mut self, face: &Face, text: &str, cx: f32, cy: f32, px: f32, color: Rgba) {
        let w = self.text_width(face, text, px);
        self.text_vc(face, text, cx - w / 2.0, cy, px, color, None);
    }

    /// Text centred on (`cx`, `cy`) in a room `max_w` wide, as a button's
    /// label is: one wider than the room at `px` is set as much smaller
    /// as fits it.
    #[allow(clippy::too_many_arguments)]
    pub fn text_center_in(
        &mut self,
        face: &Face,
        text: &str,
        cx: f32,
        cy: f32,
        px: f32,
        color: Rgba,
        max_w: f32,
    ) {
        self.text_center(
            face,
            text,
            cx,
            cy,
            self.fitting(face, text, px, max_w),
            color,
        );
    }

    /// The size `text` is set at in a room `max_w` wide: `px`, or as much
    /// smaller as fits it there.
    pub fn fitting(&self, face: &Face, text: &str, px: f32, max_w: f32) -> f32 {
        let w = self.text_width(face, text, px);
        if w <= max_w {
            return px;
        }
        let part = max_w / w;
        watched(|w| {
            let least = w.smaller.entry(text.to_string()).or_insert(part);
            *least = least.min(part);
        });
        px * part
    }

    /// Glyph `id` with its pen position at (`x`, `baseline`), from its ink
    /// drawn for the nearest quarter of a pixel.
    fn glyph(&mut self, face: &Face, id: GlyphId, scale: PxScale, x: f32, baseline: f32, ink: Ink) {
        let quarter = |v: f32| {
            let q = (v * SUBPIXELS).round();
            (
                (q / SUBPIXELS).floor() as i32,
                q.rem_euclid(SUBPIXELS) as u8,
            )
        };
        let ((ix, qx), (iy, qy)) = (quarter(x), quarter(baseline));
        let Some(art) = face.ink_of(id, scale, qx, qy) else {
            return;
        };
        let (ox, oy) = (ix + art.x, iy + art.y);
        let (from, to) = self.columns(ox, ox + art.w as i32);
        let (x0, x1) = (from - ox, to - ox);
        if x0 >= x1 {
            return;
        }
        let (first, last) = self.rows(oy, oy + art.h as i32);
        for py in first..last {
            let gy = py - oy;
            let covs =
                &art.cov[(gy * art.w as i32 + x0) as usize..(gy * art.w as i32 + x1) as usize];
            let start = self.at(ox + x0, py);
            let row = self.data[start..start + covs.len() * 4]
                .as_chunks_mut::<4>()
                .0;
            for (k, (&c, p)) in covs.iter().zip(row).enumerate() {
                if c == 0 {
                    continue;
                }
                let color = match ink {
                    Ink::Solid(color) => color,
                    Ink::Paint(paint) => paint((ox + x0 + k as i32) as f32 + 0.5, py as f32 + 0.5),
                };
                blend_px(p, color, (color.a as u32 * c as u32 + 127) / 255);
            }
        }
    }
}

/// How text is inked: one colour, or one chosen per pixel.
#[derive(Clone, Copy)]
enum Ink<'a> {
    Solid(Rgba),
    Paint(&'a dyn Fn(f32, f32) -> Rgba),
}

impl Drop for Canvas {
    /// The canvas's memory is kept for the next canvases, in place of the
    /// least kept once so many are: the biggest serve the most.
    fn drop(&mut self) {
        if self.data.capacity() >= KEEP_BYTES {
            let data = std::mem::take(&mut self.data);
            let mut kept = KEPT.lock().expect("no one panics holding the kept memory");
            if kept.len() < KEEP {
                kept.push(data);
            } else if let Some(least) = kept
                .iter_mut()
                .min_by_key(|v| v.capacity())
                .filter(|v| v.capacity() < data.capacity())
            {
                *least = data;
            }
        }
    }
}

/// The mean of four pixels, the colours weighted by their alpha: what one
/// pixel of a page shrunk by half stands for. Four opaque pixels — the
/// whole of most pages — are simply averaged, without a divide.
#[inline]
fn mean4(p: [u8; 4], q: [u8; 4], r: [u8; 4], s: [u8; 4]) -> [u8; 4] {
    if p[3] == 255 && q[3] == 255 && r[3] == 255 && s[3] == 255 {
        let at =
            |k: usize| ((p[k] as u32 + q[k] as u32 + r[k] as u32 + s[k] as u32 + 2) >> 2) as u8;
        return [at(0), at(1), at(2), 255];
    }
    let a = p[3] as u32 + q[3] as u32 + r[3] as u32 + s[3] as u32;
    let under = a.max(1);
    let at = |k: usize| {
        ((p[k] as u32 * p[3] as u32
            + q[k] as u32 * q[3] as u32
            + r[k] as u32 * r[3] as u32
            + s[k] as u32 * s[3] as u32)
            / under) as u8
    };
    [at(0), at(1), at(2), (a / 4) as u8]
}

/// How much of the pixel (`col`, `row`) a rounded rect covers, in 1/256ths:
/// wholly inside or outside of the corners, and one pixel of edge where the
/// round passes through. Only the corner squares ask, so a row clear of both
/// draws whole; the square root is paid for by the pixel the edge crosses
/// and no other.
#[inline]
fn corner_cover(col: i32, row: i32, x: f32, y: f32, w: f32, h: f32, r: f32) -> u32 {
    let (px, py) = (col as f32 + 0.5, row as f32 + 0.5);
    let dx = if px < x + r {
        px - (x + r)
    } else if px > x + w - r {
        px - (x + w - r)
    } else {
        return 256;
    };
    let dy = if py < y + r {
        py - (y + r)
    } else if py > y + h - r {
        py - (y + h - r)
    } else {
        return 256;
    };
    let (d2, inner, outer) = (dx * dx + dy * dy, (r - 1.0) * (r - 1.0), r * r);
    if d2 >= outer {
        return 0;
    }
    if d2 <= inner {
        return 256;
    }
    ((r - d2.sqrt()).clamp(0.0, 1.0) * 256.0) as u32
}

/// The bilinear sample of `pixels` where the two columns and the two rows
/// name meet, `fx` and `fy` 256ths along: a page drawn small is read from
/// four of its pixels at a time, and this is the four.
#[inline]
fn sample4(
    pixels: &[[u8; 4]],
    row0: usize,
    row1: usize,
    sx0: u32,
    sx1: u32,
    fx: u16,
    fy: u32,
) -> [u8; 4] {
    let a = u32::from_ne_bytes(pixels[row0 + sx0 as usize]);
    let b = u32::from_ne_bytes(pixels[row0 + sx1 as usize]);
    let c = u32::from_ne_bytes(pixels[row1 + sx0 as usize]);
    let d = u32::from_ne_bytes(pixels[row1 + sx1 as usize]);
    lerp2(lerp2(a, b, fx as u32), lerp2(c, d, fx as u32), fy).to_ne_bytes()
}

/// The four channels of `a` and `b`, `f` 256ths of the way from the one to
/// the other, a pair at a time: red with blue in one multiply and green with
/// alpha in the other, so a sample costs four multiplies rather than twelve.
#[inline]
fn lerp2(a: u32, b: u32, f: u32) -> u32 {
    let n = 256 - f;
    let rb = (((a & 0x00ff_00ff) * n + (b & 0x00ff_00ff) * f + 0x0080_0080) >> 8) & 0x00ff_00ff;
    let ga = ((((a >> 8) & 0x00ff_00ff) * n + ((b >> 8) & 0x00ff_00ff) * f + 0x0080_0080) >> 8)
        & 0x00ff_00ff;
    rb | (ga << 8)
}

/// The pixel `s` laid over `d` at `a` 256ths, a pair of channels at a time.
/// Both are opaque pages, so the alpha each carries is the same 255 and is
/// left as it falls.
#[inline]
fn mix2(d: u32, s: u32, a: u32) -> u32 {
    let n = 256 - a;
    let rb = (((s & 0x00ff_00ff) * a + (d & 0x00ff_00ff) * n + 0x0080_0080) >> 8) & 0x00ff_00ff;
    let ga = ((((s >> 8) & 0x00ff_00ff) * a + ((d >> 8) & 0x00ff_00ff) * n + 0x0080_0080) >> 8)
        & 0x00ff_00ff;
    rb | (ga << 8)
}

/// The pixel `s` laid over the pixel `d` `a` 256ths of the way, `d`'s
/// alpha kept: red and blue mixed in one multiply, then green.
#[inline]
fn mix(d: [u8; 4], s: [u8; 4], a: u32) -> [u8; 4] {
    let (dv, sv) = (u32::from_le_bytes(d), u32::from_le_bytes(s));
    let rb = (((sv & 0x00ff_00ff) * a + (dv & 0x00ff_00ff) * (256 - a) + 0x0080_0080) >> 8)
        & 0x00ff_00ff;
    let g = ((((sv >> 8) & 0xff) * a + ((dv >> 8) & 0xff) * (256 - a) + 0x80) >> 8) & 0xff;
    (rb | (g << 8) | (dv & 0xff00_0000)).to_le_bytes()
}

/// The opaque pixel `p` keeping `keep` 256ths of its light: its red and
/// blue scaled in one multiply, then its green.
#[inline]
fn darken(p: [u8; 4], keep: u32) -> [u8; 4] {
    let v = u32::from_le_bytes(p);
    let rb = (((v & 0x00ff_00ff) * keep) >> 8) & 0x00ff_00ff;
    let g = ((((v >> 8) & 0xff) * keep) >> 8) & 0xff;
    (rb | (g << 8) | 0xff00_0000).to_le_bytes()
}

/// How much of pixel (`x`, `y`) a page whose left edge stands at `front`
/// covers, its left corners rounded to `radius` at the top and the foot of
/// a screen `h` tall.
fn front_cover(x: i32, y: i32, front: i32, h: i32, radius: f32) -> f32 {
    let (px, py, half) = (x as f32 + 0.5, y as f32 + 0.5, h as f32 / 2.0);
    let qx = front as f32 + radius - px;
    let qy = (py - half).abs() - (half - radius);
    let d = if qx > 0.0 && qy > 0.0 {
        qx.hypot(qy) - radius
    } else {
        qx.max(qy) - radius
    };
    (0.5 - d).clamp(0.0, 1.0)
}

/// How much of pixel (`x`, `y`) a page whose top edge stands on row `at`
/// covers, its top corners rounded to `radius`: the same test as
/// [`front_cover`], taken down the screen rather than across it.
fn rise_cover(x: i32, y: i32, at: i32, w: i32, radius: f32) -> f32 {
    let (px, py, half) = (x as f32 + 0.5, y as f32 + 0.5, w as f32 / 2.0);
    let qx = (px - half).abs() - (half - radius);
    let qy = at as f32 + radius - py;
    let d = if qx > 0.0 && qy > 0.0 {
        qx.hypot(qy) - radius
    } else {
        qx.max(qy) - radius
    };
    (0.5 - d).clamp(0.0, 1.0)
}

/// How much of pixel (`x`, `y`) a page whose foot stands on row `at`
/// covers, its bottom corners rounded to `radius`: the same test as
/// [`rise_cover`], taken up the screen rather than down it.
fn lift_cover(x: i32, y: i32, at: i32, w: i32, radius: f32) -> f32 {
    let (px, py, half) = (x as f32 + 0.5, y as f32 + 0.5, w as f32 / 2.0);
    let qx = (px - half).abs() - (half - radius);
    let qy = py + radius - at as f32;
    let d = if qx > 0.0 && qy > 0.0 {
        qx.hypot(qy) - radius
    } else {
        qx.max(qy) - radius
    };
    (0.5 - d).clamp(0.0, 1.0)
}

/// How far either way from the middle a row of a rounded rectangle `hx`
/// half wide with corners `r` round reaches, for its outline moved `by`
/// outwards; `qy` is how far the row lies past where the corners start to
/// round. Nothing if the row misses it.
fn round_reach(hx: f32, r: f32, qy: f32, by: f32) -> Option<f32> {
    let rr = r + by;
    if rr <= 0.0 {
        // Corners sharper than the move: a plain rectangle.
        (qy <= rr).then_some(hx + by)
    } else if qy <= 0.0 {
        Some(hx + by)
    } else if qy < rr {
        Some(hx - r + (rr * rr - qy * qy).sqrt())
    } else {
        None
    }
}

/// The pixels of `lo..hi` whose centres lie no further than `reach` from
/// `cx` either way: the first, and one past the last.
fn centred(cx: f32, reach: f32, lo: i32, hi: i32) -> (i32, i32) {
    let a = ((cx - reach - 0.5).ceil() as i32).clamp(lo, hi);
    (a, (((cx + reach - 0.5).floor() as i32) + 1).clamp(a, hi))
}

/// What a mark lays down at `d` from its middle, having `core` either side
/// of it and thinning out `feather` beyond: all of it well inside, none of
/// it past the feather, a smoothstep from one to the other. That band is
/// what a hard edge becomes once the light has blurred it, and when the
/// feather is wider than the core the middle no longer reaches the full
/// value either — which is how an edge reads as soft rather than merely
/// outlined.
fn fall(d: f32, core: f32, feather: f32) -> f32 {
    let k = ((core + feather - d) / (2.0 * feather)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// Where along the row at height `y` points lie within `reach` of the
/// segment from (`x0`, `y0`) to (`x1`, `y1`): the round end about either
/// point, or beside the segment between them. The three meet, so together
/// they make one run.
fn near_segment(x0: f32, y0: f32, x1: f32, y1: f32, y: f32, reach: f32) -> Option<(f32, f32)> {
    let end = |ex: f32, ey: f32| {
        let dy = y - ey;
        (dy.abs() <= reach).then(|| {
            let half = (reach * reach - dy * dy).sqrt();
            (ex - half, ex + half)
        })
    };
    let (vx, vy) = (x1 - x0, y1 - y0);
    let len = (vx * vx + vy * vy).sqrt();
    let wy = y - y0;
    // Beside the segment: no further from its line than `reach`, and
    // between the lines across its two ends. Each is `lo` ≤ k u + `at` ≤
    // `hi` for u = x - x0, which bounds u from both sides, or holds for
    // all of the row or none of it.
    let between = |k: f32, at: f32, lo: f32, hi: f32| -> Option<(f32, f32)> {
        if k.abs() < 1e-6 {
            return (lo <= at && at <= hi).then_some((f32::MIN, f32::MAX));
        }
        let (a, b) = ((lo - at) / k, (hi - at) / k);
        Some((a.min(b), a.max(b)))
    };
    let side = (len > 1e-6)
        .then(|| {
            // Distance from the line: (u vy - wy vx) / len; how far along
            // it: (u vx + wy vy) / len.
            let across = between(vy, -wy * vx, -reach * len, reach * len)?;
            let along = between(vx, wy * vy, 0.0, len * len)?;
            let (lo, hi) = (across.0.max(along.0), across.1.min(along.1));
            (lo <= hi).then_some((x0 + lo, x0 + hi))
        })
        .flatten();
    [end(x0, y0), end(x1, y1), side]
        .into_iter()
        .flatten()
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// How many deviations out a shadow reaches: beyond, under a 255th of its
/// colour is left.
pub const SHADOW_REACH: f32 = 3.0;

/// The complementary error function, for `x` from 0 on, by a rational
/// approximation good to 1.5e-7.
fn erfc(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_74 + t * (1.421_413_8 + t * (-1.453_152 + t * 1.061_405_4))));
    poly * (-x * x).exp()
}

/// `c` with every pixel the mean of the `reach` pixels either side of it,
/// past an edge counting the edge pixel again, three times over, which is
/// close to a Gaussian of that spread.
pub fn soften(c: &mut Canvas, reach: usize) {
    if reach == 0 || c.w == 0 || c.h == 0 {
        return;
    }
    let (w, h) = (c.w as usize, c.h as usize);
    let width = (2 * reach + 1) as u32;
    let mut a = c.data.clone();
    let mut b = vec![0u8; a.len()];
    for _ in 0..3 {
        // Along each row, then down each column: the running sum of the
        // window either side of the pixel.
        for y in 0..h {
            let row = y * w * 4;
            for ch in 0..4 {
                let mut sum = a[row + ch] as u32 * (reach as u32 + 1);
                for k in 1..=reach {
                    sum += a[row + k.min(w - 1) * 4 + ch] as u32;
                }
                for x in 0..w {
                    b[row + x * 4 + ch] = ((sum + width / 2) / width) as u8;
                    let gone = a[row + x.saturating_sub(reach) * 4 + ch] as u32;
                    let come = a[row + (x + reach + 1).min(w - 1) * 4 + ch] as u32;
                    sum = sum - gone + come;
                }
            }
        }
        for x in 0..w {
            for ch in 0..4 {
                let mut sum = b[x * 4 + ch] as u32 * (reach as u32 + 1);
                for k in 1..=reach {
                    sum += b[k.min(h - 1) * w * 4 + x * 4 + ch] as u32;
                }
                for y in 0..h {
                    a[y * w * 4 + x * 4 + ch] = ((sum + width / 2) / width) as u8;
                    let gone = b[y.saturating_sub(reach) * w * 4 + x * 4 + ch] as u32;
                    let come = b[(y + reach + 1).min(h - 1) * w * 4 + x * 4 + ch] as u32;
                    sum = sum - gone + come;
                }
            }
        }
    }
    c.data = a;
}

impl Canvas {
    /// The rounded rectangle at (`x`, `y`) of size `w` by `h` and radius `r`,
    /// blurred: what lies under it taken one pixel in `step`, softened `blur`
    /// either side three times over, and stretched back over the rectangle at
    /// `fill` of its strength, so what is under reads through as its colours
    /// without its edges.
    ///
    /// Nothing is written outside the rectangle: its corners keep the page as
    /// it was, which is what lets a rounded bar stand over a page.
    #[allow(clippy::too_many_arguments)]
    pub fn frost_round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        step: u32,
        blur: usize,
        fill: f32,
    ) {
        if fill <= 0.0 || w < 1.0 || h < 1.0 {
            return;
        }
        let step = step.max(1);
        // The samples come from a little beyond the rectangle, so the blur has
        // something to reach past its edge for: without it the edge pixel
        // smears along it.
        let pad = (step * (blur as u32 + 1)) as f32;
        let rx = (x - pad).max(0.0) as u32;
        let ry = (y - pad).max(0.0) as u32;
        let rx1 = ((x + w + pad).ceil() as u32).min(self.w);
        let ry1 = ((y + h + pad).ceil() as u32).min(self.h);
        if rx1 <= rx || ry1 <= ry {
            return;
        }
        let (rw, rh) = (rx1 - rx, ry1 - ry);
        let (sw, sh) = (rw.div_ceil(step), rh.div_ceil(step));
        let mut small = Canvas::new(sw, sh);
        for j in 0..sh {
            let sy = (ry + (j * step).min(rh - 1)) as usize;
            for i in 0..sw {
                let sx = (rx + (i * step).min(rw - 1)) as usize;
                let from = (sy * self.w as usize + sx) * 4;
                let to = ((j * sw + i) * 4) as usize;
                small.data[to..to + 4].copy_from_slice(&self.data[from..from + 4]);
            }
        }
        soften(&mut small, blur);
        let sample = |i: u32, j: u32| {
            let k = ((j * sw + i) * 4) as usize;
            [
                small.data[k],
                small.data[k + 1],
                small.data[k + 2],
                small.data[k + 3],
            ]
        };

        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0, h / 2.0);
        let r = r.min(hx).min(hy).max(0.0);
        // The rows and columns wholly inside the straight edges: everything on
        // them is covered, and only the four corners are a shape.
        let (straight_top, straight_bottom) = (y + r, y + h - r);
        let (straight_left, straight_right) = (x + r, x + w - r);
        let (px0, px1) = self.columns(x.floor() as i32, (x + w).ceil() as i32);
        let (py0, py1) = self.rows(y.floor() as i32, (y + h).ceil() as i32);
        for py in py0..py1 {
            let fy = py as f32 + 0.5;
            let across = fy >= straight_top && fy <= straight_bottom;
            for px in px0..px1 {
                let fx = px as f32 + 0.5;
                let cover = if across || (fx >= straight_left && fx <= straight_right) {
                    1.0
                } else {
                    (0.5 - rr_sdf(fx, fy, cx, cy, hx, hy, r)).clamp(0.0, 1.0)
                };
                if cover <= 0.0 {
                    continue;
                }
                // Where the sample falls between the small copy's pixels, and
                // which four those are.
                let u = ((fx - rx as f32) / step as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
                let v = ((fy - ry as f32) / step as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
                let (i0, j0) = (u.floor() as u32, v.floor() as u32);
                let (i1, j1) = ((i0 + 1).min(sw - 1), (j0 + 1).min(sh - 1));
                let (fu, fv) = (u - i0 as f32, v - j0 as f32);
                let (a, b, c, d) = (
                    sample(i0, j0),
                    sample(i1, j0),
                    sample(i0, j1),
                    sample(i1, j1),
                );
                let mut out = [0u8; 4];
                for ch in 0..4 {
                    let top = a[ch] as f32 + (b[ch] as f32 - a[ch] as f32) * fu;
                    let bottom = c[ch] as f32 + (d[ch] as f32 - c[ch] as f32) * fu;
                    out[ch] = (top + (bottom - top) * fv).round().clamp(0.0, 255.0) as u8;
                }
                let color = Rgba {
                    r: out[0],
                    g: out[1],
                    b: out[2],
                    a: 255,
                };
                self.blend(px, py, color, cover * fill);
            }
        }
    }
}

fn rr_sdf(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let dx = (px - cx).abs() - (hx - r);
    let dy = (py - cy).abs() - (hy - r);
    let ox = dx.max(0.0);
    let oy = dy.max(0.0);
    (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0) - r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture wider than the wallpaper may be is refused before any
    /// pixel is decoded: the header alone claims 8192 by 8192, and the
    /// bound turns it away without the buffer for it ever being made. A
    /// small picture decodes the same way it always did.
    #[test]
    fn a_wallpaper_too_wide_is_refused_before_it_is_decoded() {
        // A PNG header alone, claiming 8192 by 8192: no picture data
        // follows, because the bound is read from the header first.
        let huge: [u8; 33] = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 32, 0, 0, 0, 32, 0,
            8, 2, 0, 0, 0, 253, 200, 93, 14,
        ];
        assert!(
            Canvas::from_png_bounded(
                &huge,
                Canvas::WALLPAPER_MAX_SIDE,
                Canvas::WALLPAPER_MAX_PIXELS
            )
            .is_err(),
            "a picture wider than the wallpaper may be is refused"
        );
        // A whole one-pixel red picture decodes, as the unbounded call
        // decodes it too.
        let tiny: [u8; 69] = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207,
            192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
            130,
        ];
        let picture = Canvas::from_png_bounded(
            &tiny,
            Canvas::WALLPAPER_MAX_SIDE,
            Canvas::WALLPAPER_MAX_PIXELS,
        )
        .expect("a one-pixel picture decodes");
        assert_eq!((picture.w, picture.h), (1, 1));
        assert_eq!(Canvas::from_png(&tiny).unwrap().data, picture.data);
    }

    /// A page drawn scaled keeps the corners round to the radius it is
    /// given, the way a card shrinking into its icon does, and leaves them
    /// square when it is given none.
    #[test]
    fn a_scaled_page_keeps_its_corners_round() {
        let (w, h) = (60, 60);
        let page = Canvas::filled(w, h, Rgba::rgb(255, 255, 255));
        let mut c = Canvas::filled(w, h, Rgba::rgb(0, 0, 0));
        c.draw_scaled_alpha(&page, 10.0, 10.0, 40.0, 40.0, 1.0, 12.0);
        let at = |x: u32, y: u32| c.data[((y * w + x) * 4) as usize];
        assert_eq!(
            at(11, 11),
            0,
            "the corner outside the round keeps what lay under it"
        );
        assert_eq!(at(30, 30), 255, "the page lies down inside the round");
        assert_eq!(at(10, 30), 255, "and reaches the edge between the corners");

        // No radius asked for: the corners are the rect's own again, and
        // nothing of it is left out.
        let mut c = Canvas::filled(w, h, Rgba::rgb(0, 0, 0));
        c.draw_scaled_alpha(&page, 10.0, 10.0, 40.0, 40.0, 1.0, 0.0);
        assert_eq!(
            c.data[((11 * w + 11) * 4) as usize],
            255,
            "square corners leave nothing out"
        );
    }

    #[test]
    fn the_frost_smears_what_lies_under_it_and_leaves_the_corners() {
        let (w, h) = (60, 60);
        // Upright stripes, two pixels of ink and two of paper: what a bar
        // standing over a page of text is, at its simplest.
        let mut c = Canvas::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = if (x / 2) % 2 == 0 { 0 } else { 255 };
                c.fill_rect(x as f32, y as f32, 1.0, 1.0, Rgba::rgb(v, v, v));
            }
        }
        let before = c.data.clone();
        let at = |c: &Canvas, x: usize, y: usize| c.data[(y * w as usize + x) * 4] as i32;
        let step = |c: &Canvas, y: usize| {
            (10..50)
                .map(|x| (at(c, x, y) - at(c, x + 1, y)).abs())
                .max()
                .unwrap_or(0)
        };
        let was = step(&c, 30);

        c.frost_round_rect(10.0, 10.0, 40.0, 40.0, 20.0, 2, 2, 1.0);

        assert!(
            step(&c, 30) < was / 2,
            "the stripes under the bar are smeared into one another"
        );
        // The corners of the rectangle are outside its round: they keep the
        // page as it was, which is what lets the bar stand over it.
        let corner = (11 * w as usize + 11) * 4;
        assert_eq!(
            &c.data[corner..corner + 4],
            &before[corner..corner + 4],
            "a corner is left alone"
        );
        // And nothing beyond the rectangle was touched.
        let outside = (5 * w as usize + 5) * 4;
        assert_eq!(
            &c.data[outside..outside + 4],
            &before[outside..outside + 4],
            "outside the bar is left alone"
        );
    }

    #[test]
    fn a_picture_holds_the_colors_the_panel_shows() {
        let mut c = Canvas::filled(3, 2, Rgba::rgb(243, 243, 243));
        c.data[..4].copy_from_slice(&[10, 20, 30, 0]);
        c.data[20..24].copy_from_slice(&[200, 100, 50, 128]);
        let mut png = Vec::new();
        c.write_png(&mut png).unwrap();
        let mut read = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; read.output_buffer_size()];
        let info = read.next_frame(&mut pixels).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (3, 2, png::ColorType::Rgb)
        );
        assert_eq!(
            &pixels[..3],
            &[10, 20, 30],
            "the color whatever the alpha, as the panel shows it"
        );
        assert_eq!(&pixels[15..18], &[200, 100, 50]);
        assert_eq!(&pixels[3..6], &[243, 243, 243]);
    }

    #[test]
    fn turning_a_picture_over_swaps_its_ink_for_light_and_leaves_its_alpha() {
        let mut c = Canvas::filled(2, 1, Rgba::rgb(0, 0, 0));
        c.data[..4].copy_from_slice(&[0, 0, 0, 128]);
        c.data[4..8].copy_from_slice(&[240, 30, 90, 255]);
        c.invert();
        assert_eq!(
            &c.data[..4],
            &[255, 255, 255, 128],
            "black to white, the half cover still half"
        );
        assert_eq!(
            &c.data[4..8],
            &[15, 225, 165, 255],
            "each channel turned over on its own"
        );
    }

    #[test]
    fn a_ladder_halves_a_page_as_the_move_asks_and_hands_the_page_back_while_it_is_small_enough() {
        // A page of four greys, two by two, so its half is the one pixel.
        let mut c = Canvas::new(2, 2);
        c.data[..4].copy_from_slice(&[10, 20, 30, 255]);
        c.data[4..8].copy_from_slice(&[30, 40, 50, 255]);
        c.data[8..12].copy_from_slice(&[50, 60, 70, 255]);
        c.data[12..16].copy_from_slice(&[70, 80, 90, 255]);
        let mut ladder = Ladder::new();
        assert!(
            ladder.at(&c, 1.5).is_none(),
            "wanted nearly whole, the page itself is the copy"
        );
        assert!(ladder.steps().is_empty(), "and nothing was made for it");
        let half = ladder.at(&c, 1.0).expect("a copy half the page's width");
        assert_eq!((half.w, half.h), (1, 1), "half across and half down");
        assert_eq!(
            &half.data[..4],
            &[40, 50, 60, 255],
            "each channel the mean of the four"
        );
        // One white pixel among three clear ones: white over a quarter of the
        // area, the colour of the clear ones never counted — as `shrink` has it.
        let mut c = Canvas::new(2, 2);
        c.data[..4].copy_from_slice(&[255, 255, 255, 255]);
        let mut clear_beside = Ladder::new();
        let half = clear_beside.at(&c, 1.0).expect("a half");
        assert_eq!(&half.data[..4], &[255, 255, 255, 63]);
    }

    #[test]
    fn a_ladder_makes_the_step_the_size_wanted_and_no_finer() {
        let page = Canvas::filled(512, 256, Rgba::rgb(9, 9, 9));
        let mut ladder = Ladder::new();
        let size = |ladder: &mut Ladder, want| ladder.at(&page, want).map(|c| (c.w, c.h));
        assert_eq!(
            size(&mut ladder, 400.0),
            None,
            "no copy for a page drawn at nearly its own size"
        );
        assert_eq!(
            size(&mut ladder, 200.0),
            Some((256, 128)),
            "a half, the coarsest still wider than 200"
        );
        assert_eq!(
            size(&mut ladder, 100.0),
            Some((128, 64)),
            "a quarter, made from the half"
        );
        assert_eq!(
            ladder.steps().len(),
            2,
            "two copies made, the second from the first"
        );
        assert_eq!(
            size(&mut ladder, 200.0),
            Some((256, 128)),
            "and a step already made is not made again"
        );
    }

    #[test]
    fn a_picture_shrunk_takes_the_mean_of_the_pixels_it_comes_from() {
        // One white pixel under three clear ones: a quarter of the area, and
        // white — the clear pixels' colour is never counted.
        let mut c = Canvas::new(2, 2);
        c.data[..4].copy_from_slice(&[255, 255, 255, 255]);
        let half = c.shrink(2);
        assert_eq!(
            (half.w, half.h),
            (1, 1),
            "half the width and half the height"
        );
        assert_eq!(
            &half.data[..4],
            &[255, 255, 255, 63],
            "white over a quarter of it"
        );
        // Four opaque greys: the plain mean of them, channel by channel.
        let mut c = Canvas::new(2, 2);
        c.data[..4].copy_from_slice(&[10, 20, 30, 255]);
        c.data[4..8].copy_from_slice(&[30, 40, 50, 255]);
        c.data[8..12].copy_from_slice(&[50, 60, 70, 255]);
        c.data[12..16].copy_from_slice(&[70, 80, 90, 255]);
        let half = c.shrink(2);
        assert_eq!(
            &half.data[..4],
            &[40, 50, 60, 255],
            "each channel the mean of the four"
        );
    }

    #[test]
    fn a_soft_line_lays_half_at_its_middle_and_none_past_its_feather() {
        let mut c = Canvas::filled(2, 24, Rgba::rgb(255, 255, 255));
        // A hair's width laid across the middle, blown out four pixels either
        // side of it: no pixel of it is ever whole.
        c.soft_line(0.0, 12.0, 2.0, 12.0, 1.0, 4.0, Rgba::rgb(0, 0, 0));
        let g = greys(&c);
        assert!(
            (127..=128).contains(&g[11]),
            "half covered at the middle: {}",
            g[11]
        );
        assert!(
            (127..=128).contains(&g[12]),
            "half covered at the middle: {}",
            g[12]
        );
        assert!(
            g[13] > g[12] && g[14] > g[13] && g[15] > g[14],
            "fades outward: {:?}",
            &g[11..16]
        );
        assert_eq!(g[16], 255, "nothing past the feather");
        assert_eq!(g[0], 255, "and nothing on the far side either");
    }

    #[test]
    fn a_disc_shadow_lies_under_the_piece_and_not_above_it() {
        let mut c = Canvas::filled(200, 200, Rgba::rgb(250, 250, 250));
        c.shadow_circle(100.0, 100.0, 60.0, 10.0, 0.32);
        let under = c.px(100, 162).expect("on the canvas")[0];
        let side = c.px(162, 100).expect("on the canvas")[0];
        let over = c.px(100, 38).expect("on the canvas")[0];
        assert!(under < 230, "the shadow shows under the piece: {under}");
        assert!(
            side > under + 12,
            "and much less of it at the sides: {side}"
        );
        assert_eq!(
            over, 250,
            "above it the piece is between the light and the page"
        );
        assert_eq!(
            c.px(100, 100).expect("on the canvas")[0],
            250,
            "the piece's own ground is left to it"
        );
        assert_eq!(
            c.px(100, 199).expect("on the canvas")[0],
            250,
            "and it fades out long before the edge"
        );
    }

    #[test]
    fn a_shadow_fades_out_from_its_edge_as_the_stock_list_of_choices_casts_one() {
        assert!((erfc(0.0) - 1.0).abs() < 1e-6);
        assert!((erfc(1.0) - 0.157_299_2).abs() < 1e-6);
        assert!(erfc(3.0) < 3e-5);
        // The 17 Ultra's list over its grey page, 3 pixels a dp: the grey
        // it took on 0, 10, 20 … 60 pixels out from its right edge.
        let mut c = Canvas::filled(400, 300, Rgba::rgb(243, 243, 243));
        c.shadow_round_rect(
            50.0,
            50.0,
            200.0,
            200.0,
            72.0,
            32.1,
            Rgba::rgb(0, 0, 0).with_alpha(27),
        );
        let stock = [230.0, 233.1, 235.9, 238.2, 239.9, 241.0, 242.2];
        for (k, want) in stock.into_iter().enumerate() {
            let got = c.px(250 + 10 * k as i32, 150).expect("on the canvas")[0] as f32;
            assert!(
                (got - want).abs() <= 1.5,
                "{} px out: {got}, the stock list {want}",
                10 * k
            );
        }
        assert_eq!(
            c.px(150, 150).expect("on the canvas")[0],
            243,
            "inside is left for the rectangle"
        );
        assert_eq!(
            c.px(360, 150).expect("on the canvas")[0],
            243,
            "it reaches no further than three deviations"
        );
    }

    /// The even shadow wraps every corner alike: above the top edge and
    /// below the foot, the right corner darkens as the left one does. The
    /// rows past the card have no inside run to sample round, and the
    /// right corner of those rows was once left unlaid, so the shadow
    /// above the card ended in a hard vertical cut at the corner's centre
    /// instead of fading round it — the stray block at a menu card's
    /// top-right.
    #[test]
    fn a_shadow_wraps_the_right_corners_as_it_wraps_the_left() {
        let mut c = Canvas::filled(600, 500, Rgba::rgb(243, 243, 243));
        c.shadow_round_rect(
            100.0,
            100.0,
            300.0,
            200.0,
            72.0,
            32.0,
            Rgba::rgb(0, 0, 0).with_alpha(27),
        );
        // Mirror pairs about the card's centre (x = 250): above the top
        // edge, below the foot, and out at the corners themselves.
        for (x, y) in [(115, 90), (85, 80), (130, 65), (115, 310), (85, 320), (130, 335)] {
            let left = c.px(x, y).expect("on the canvas")[0] as i32;
            let right = c.px(499 - x, y).expect("on the canvas")[0] as i32;
            assert!(left < 243, "the shadow shows at ({x}, {y}): {left}");
            assert!(
                (left - right).abs() <= 1,
                "the right corner matches the left at ({x}, {y}): left {left}, right {right}"
            );
        }
    }

    /// A shadow cast under a light from above: none of it above what casts it,
    /// all of it under the foot, a trace of it at the sides. The even one is
    /// laid beside it to show the difference the light makes.
    #[test]
    fn a_shadow_from_above_keeps_to_the_foot_of_what_casts_it() {
        let ink = Rgba::rgb(0, 0, 0).with_alpha(200);
        let (x, y, w, h, r) = (100.0, 150.0, 200.0, 60.0, 30.0);
        let mut lit = Canvas::filled(400, 400, Rgba::rgb(243, 243, 243));
        lit.shadow_round_rect_lit(x, y, w, h, r, 16.0, ink);
        let mut even = Canvas::filled(400, 400, Rgba::rgb(243, 243, 243));
        even.shadow_round_rect(x, y, w, h, r, 16.0, ink);
        let at = |c: &mut Canvas, x: i32, y: i32| c.px(x, y).expect("on the canvas")[0];

        assert_eq!(at(&mut lit, 200, 130), 243, "nothing of it above the top");
        assert!(
            at(&mut even, 200, 130) < 243,
            "the even one puts a halo there"
        );
        let foot = at(&mut lit, 200, 214);
        assert!(foot < 180, "under the foot it is at its darkest: {foot}");
        let side = at(&mut lit, 70, 180);
        assert!(
            foot < side && side <= 243,
            "foot {foot}, side {side}: the light reaches the sides"
        );
    }

    /// A canvas two pixels wide whose row k is grey k.
    fn graded(h: u32) -> Canvas {
        let mut c = Canvas::new(2, h);
        for (k, row) in c.data.chunks_mut(8).enumerate() {
            let g = k as u8;
            row.copy_from_slice(&[g, g, g, 255, g, g, g, 255]);
        }
        c
    }

    /// The grey of each row of `c`.
    fn greys(c: &Canvas) -> Vec<u8> {
        c.data.chunks(8).map(|row| row[0]).collect()
    }

    #[test]
    fn rows_land_where_asked_and_are_cut_at_either_canvas_edge() {
        let src = graded(10);
        let mut c = Canvas::new(2, 4);
        c.put_rows(&src, 2, 5, 1);
        assert_eq!(greys(&c), [0, 2, 3, 4]);
        let mut c = Canvas::new(2, 4);
        c.put_rows(&src, -2, 3, 0);
        assert_eq!(
            greys(&c),
            [0, 0, 0, 1],
            "rows above the source's top are not there to copy"
        );
        let mut c = Canvas::new(2, 4);
        c.put_rows(&src, 6, 10, -1);
        assert_eq!(
            greys(&c),
            [7, 8, 9, 0],
            "rows above this canvas's top are left out"
        );
    }

    #[test]
    fn a_layer_laid_again_in_place_shows_what_the_other_would_have_over_the_same_ground() {
        // A pixel of card and one of a black word on it, over a field that
        // is not one grey; then the card darker, opaque as the settings'
        // cards are and see-through as the About page's dark ones are.
        let card = |grey: u8, a: u8| {
            let mut c = Canvas::new(2, 1);
            c.data.copy_from_slice(&[grey, grey, grey, a, 0, 0, 0, 255]);
            c
        };
        for (was, is) in [
            (card(255, 255), card(225, 255)),
            (card(255, 36), card(255, 62)),
        ] {
            let ground =
                |c: &mut Canvas| c.data.copy_from_slice(&[20, 20, 20, 255, 90, 90, 90, 255]);
            let (mut shown, mut wanted) = (Canvas::new(2, 1), Canvas::new(2, 1));
            ground(&mut shown);
            ground(&mut wanted);
            shown.lay(&was, 0, 0, 1.0);
            wanted.lay(&is, 0, 0, 1.0);
            let before = shown.data.clone();
            shown.relay(&was, &is, 0, 0, 1.0);
            for (k, (&got, &want)) in shown.data.iter().zip(&wanted.data).enumerate() {
                assert!(got.abs_diff(want) <= 1, "byte {k}: {got} for {want}");
            }
            assert_eq!(shown.data[4..7], before[4..7], "the word is as it was");
            let mut half = Canvas::new(2, 1);
            half.data.copy_from_slice(&before);
            half.relay(&was, &is, 0, 0, 0.5);
            let mid = (before[0] as f32 + wanted.data[0] as f32) / 2.0;
            assert!(
                (half.data[0] as f32 - mid).abs() <= 1.0,
                "half way: {} for {mid}",
                half.data[0]
            );
        }
    }

    /// A page `w` × `h` whose column x is grey `base` + 10 x.
    fn columns(w: u32, h: u32, base: u8) -> Canvas {
        let mut c = Canvas::new(w, h);
        for (i, p) in c.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let g = base + 10 * (i as u32 % w) as u8;
            *p = [g, g, g, 255];
        }
        c
    }

    /// The grey of each pixel along row `y`.
    fn row_greys(c: &Canvas, y: u32) -> Vec<u8> {
        (0..c.w)
            .map(|x| c.data[((y * c.w + x) * 4) as usize])
            .collect()
    }

    #[test]
    fn a_page_slid_over_another_shows_the_one_behind_shifted_and_darkened() {
        let (front, behind) = (columns(10, 4, 100), columns(10, 4, 0));
        let mut c = Canvas::new(10, 4);
        c.slide(&front, &behind, 4, 2, 0.5, 0.0);
        assert_eq!(
            row_greys(&c, 1),
            [10, 15, 20, 25, 100, 110, 120, 130, 140, 150]
        );
        c.slide(&front, &behind, 6, 1, 0.5, 0.0);
        assert_eq!(
            row_greys(&c, 2),
            [5, 10, 15, 20, 25, 30, 100, 110, 120, 130]
        );
        // The page behind, shifted far left, is black past its right edge.
        c.slide(&front, &behind, 8, 3, 0.0, 0.0);
        assert_eq!(row_greys(&c, 0), [30, 40, 50, 60, 70, 80, 90, 0, 100, 110]);
    }

    #[test]
    fn a_page_sliding_rounds_its_leading_corners() {
        let behind = Canvas::new(20, 20);
        let mut c = Canvas::new(20, 20);
        c.slide(&columns(20, 20, 50), &behind, 5, 0, 0.0, 6.0);
        let at = |x: u32, y: u32| c.data[((y * 20 + x) * 4) as usize];
        assert_eq!(at(5, 10), 50, "the edge is straight between the corners");
        assert_eq!(at(4, 10), 0);
        for y in [0, 19] {
            assert_eq!(at(5, y), 0, "the corner's tip is cut away");
            assert_eq!(at(5 + 6, y), 50 + 60, "past the corner the page is whole");
        }
        assert!(
            at(6, 2) > 0 && at(6, 2) < 60,
            "the curve is smoothed: {}",
            at(6, 2)
        );
    }

    #[test]
    fn a_page_rising_covers_the_one_below_it_from_the_foot() {
        let mut behind = Canvas::new(2, 4);
        for row in behind.data.chunks_mut(8) {
            row.copy_from_slice(&[9, 9, 9, 255, 9, 9, 9, 255]);
        }
        let mut c = Canvas::new(2, 4);
        // The page has come up two rows: its top stands on the screen's
        // third, so the screen's first two show the page below, darkened.
        c.rise(&graded(4), &behind, 2, 0.0, 0.0);
        assert_eq!(
            greys(&c),
            [9, 9, 0, 1],
            "the page's first rows stand below the page left"
        );
        // Up whole, the page covers the screen.
        c.rise(&graded(4), &behind, 0, 0.0, 0.0);
        assert_eq!(greys(&c), [0, 1, 2, 3]);
    }

    #[test]
    fn a_page_lifted_away_leaves_the_one_below_it_whole() {
        let mut behind = Canvas::new(2, 4);
        for row in behind.data.chunks_mut(8) {
            row.copy_from_slice(&[9, 9, 9, 255, 9, 9, 9, 255]);
        }
        let mut c = Canvas::new(2, 4);
        c.lift(&graded(4), &behind, 2, 0.0, 0.0);
        assert_eq!(
            greys(&c),
            [2, 3, 9, 9],
            "the page's own last rows stand, the page under it below"
        );
        // Lifted clear, only the page below is left.
        c.lift(&graded(4), &behind, 0, 0.0, 0.0);
        assert_eq!(greys(&c), [9, 9, 9, 9]);
        // The page below goes on darkening as far as it is asked to.
        c.lift(&graded(4), &behind, 2, 0.5, 0.0);
        assert_eq!(greys(&c)[2], 4);
    }

    #[test]
    fn a_page_lifting_rounds_the_corners_it_leaves_by() {
        let behind = Canvas::new(20, 20);
        let mut c = Canvas::new(20, 20);
        c.lift(&columns(20, 20, 50), &behind, 20, 0.0, 6.0);
        let at = |x: u32, y: u32| c.data[((y * 20 + x) * 4) as usize];
        assert_eq!(at(6, 19), 110, "past the corner the page is whole");
        assert_eq!(at(0, 19), 0, "the corner's tip is cut away");
        assert_eq!(at(10, 19), 150, "the foot is straight between the corners");
        assert_eq!(at(0, 0), 50, "the top of the page is untouched");
    }

    #[test]
    fn a_crop_copies_the_part_asked_for() {
        let src = graded(6);
        let part = src.crop(1, 2, 1, 3);
        assert_eq!((part.w, part.h), (1, 3));
        assert_eq!(
            part.data.chunks(4).map(|p| p[0]).collect::<Vec<_>>(),
            [2, 3, 4]
        );
    }

    #[test]
    fn a_rounded_frame_cuts_away_the_corners_it_does_not_hold() {
        let mut c = Canvas::filled(40, 30, Rgba::rgb(255, 0, 0));
        c.mask_round(0.0, 0.0, 40.0, 30.0, 10.0);
        let at = |x: usize, y: usize| c.data[(y * 40 + x) * 4 + 3];
        assert_eq!(at(0, 0), 0, "the corner lies outside the frame");
        assert_eq!(at(39, 29), 0, "and so does the one across it");
        assert_eq!(at(20, 15), 255, "the middle is left as it was");
        assert_eq!(at(20, 0), 255, "so is the top edge between the corners");
        assert_eq!(at(0, 15), 255, "and the left edge between them");
    }

    #[test]
    fn blit_at_copies_rows_into_offset_pane() {
        let mut dst = Canvas::filled(6, 4, Rgba::rgb(0, 0, 0));
        let src = Canvas::filled(2, 2, Rgba::rgb(90, 120, 150));
        dst.blit_at(&src, 3, 1);
        let at = |x: usize, y: usize| (y * 6 + x) * 4;
        assert_eq!(dst.data[at(3, 0)], 0);
        assert_eq!(dst.data[at(3, 1)..at(3, 1) + 4], [90, 120, 150, 255]);
        assert_eq!(dst.data[at(4, 2)..at(4, 2) + 4], [90, 120, 150, 255]);
        assert_eq!(dst.data[at(5, 2)], 0);
    }
}
