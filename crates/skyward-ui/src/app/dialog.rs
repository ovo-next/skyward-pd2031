//! The sheets that rise from the foot of the panel when something has to be
//! said and answered: a darkened or softened page behind one card, a line of
//! words and rows of keys. The timer's end and the power menu both use the
//! card; they keep their own grounds — the timer darkens the page, the power
//! menu softens it — so the same shape reads as two different things.

use super::*;
use crate::widgets::{SHEET_KEY_BETWEEN, SHEET_KEY_H, SHEET_KEY_PAD, SHEET_KEY_RADIUS};

/// How long the card takes to rise and to fall back to the foot.
pub(super) const RISE_MS: u64 = 240;
pub(super) const FALL_MS: u64 = 180;
/// What is left of a darkened page under the card: the stock sheet darkens a
/// white page to 179 of 255. The power menu keeps its own, softer ground.
pub(super) const DIM: f32 = 0.70;

// The stock sheet, measured off a 1080 by 2400 panel: 33 px at either side,
// a 109 px corner, its words 77 px in, its keys 66 px in, the card's foot
// 78 px off the panel's, and the card 508 px tall for a title, one line
// and one row of keys.
const SIDE: f32 = 12.6;
const FOOT: f32 = 29.7;
const RADIUS: f32 = 41.5;
const PAD_X: f32 = 29.5;
const TITLE_CY: f32 = 38.0;
/// The title's words come out 48.5 px apiece at 1080 wide, the body's 42.
const TITLE_PX: f32 = 18.5;
const BODY_CY: f32 = 71.0;
const BODY_PX: f32 = 16.0;
const LINE: f32 = 23.5;
const BODY_TO_KEYS: f32 = 44.0;
/// The keys start this far below the card's top when there is no body, as
/// on the power menu, which is only a title and a stack of whole-row keys.
const KEYS_NO_BODY: f32 = 72.0;
const BTN_BOTTOM: f32 = 25.5;
/// The gap between whole rows of keys.
const BTN_ROW_GAP: f32 = 12.0;
/// How far the line a card asks for words stands above the keys below it.
const FIELD_GAP: f32 = 12.0;
/// How far a card that asks for words stands off the keyboard it brings up:
/// the stock card's own foot would leave a band of dark page between the
/// two, which reads as a gap in the card rather than as the panel's edge.
const KEYBOARD_FOOT: f32 = 9.0;
/// The ring the keys put round the one the volume keys are on: the light
/// the pages shine is a wash, but a key is too small for one to be seen
/// under its word, so here the light is its edge.
const CURSOR_DP: f32 = 2.0;

/// How far a motion has come at `ms` into `span`, easing out as it goes: the
/// card's rise, and the page going black behind it on the way down.
pub(super) fn eased(ms: u64, span: u64) -> f32 {
    1.0 - (1.0 - (ms as f32 / span as f32).min(1.0)).powi(2)
}

/// How far a thing has come down at `ms` into `span`, from rest and gathering
/// pace as it falls. The card goes back to the foot this way rather than
/// easing out: it stays in sight while the page behind it goes black, and
/// only leaves the panel when the black is nearly whole.
fn fell(ms: u64, span: u64) -> f32 {
    let t = (ms as f32 / span as f32).min(1.0);
    t * t
}

/// A sheet's keys, a row at a time: one key fills the row, two share it.
/// The power menu is four whole rows; a confirmation is one row of two with
/// whole rows of other ways out beneath it.
pub(super) type SheetRows = Vec<Vec<(Text, Action)>>;

/// Where everything on the card sits, before the rise is added.
pub(super) struct SheetGeom {
    pub card: Rect,
    pub lines: Vec<String>,
    /// The line a card that asks for words holds, under its title; none on a
    /// card that only says something.
    pub field: Option<Rect>,
    pub rows: Vec<Vec<Rect>>,
}

/// Lay out a card for `body` and `rows`, shared by the dark sheet and the
/// soft power menu so the two read the same. `out` is only used to measure
/// words; a pixel-sized canvas answers the same as the panel's own.
pub(super) fn sheet_geom(t: &Theme, f: &Fonts, body: &str, rows: &SheetRows, field: bool) -> SheetGeom {
    let m = &t.m;
    let w = m.w as f32 - 2.0 * m.dp(SIDE);
    let x = m.dp(SIDE);
    let probe = Canvas::new(1, 1);
    let lines = crate::widgets::wrap(&probe, &f.label, body, m.dp(BODY_PX), w - 2.0 * m.dp(PAD_X));
    let keys_top = if lines.is_empty() {
        m.dp(KEYS_NO_BODY)
    } else {
        m.dp(BODY_CY + (lines.len() - 1) as f32 * LINE + BODY_TO_KEYS)
    };
    // A card that asks for a word holds the line under its title: the keys'
    // own width and height, so the two read as one column. It brings the
    // panel's keyboard up with it, and stands clear of it rather than on it.
    let asked = if field { m.dp(SHEET_KEY_H) + m.dp(FIELD_GAP) } else { 0.0 };
    let count = rows.len().max(1);
    let keys_h = count as f32 * m.dp(SHEET_KEY_H) + (count as f32 - 1.0) * m.dp(BTN_ROW_GAP);
    let h = keys_top + asked + keys_h + m.dp(BTN_BOTTOM);
    let (kb, foot) = if field {
        (crate::widgets::keyboard_height(t), m.dp(KEYBOARD_FOOT))
    } else {
        (0.0, m.dp(FOOT))
    };
    let y = m.h as f32 - kb - foot - h;
    let inner = w - 2.0 * m.dp(SHEET_KEY_PAD);
    let line = field.then(|| Rect::new(x + m.dp(SHEET_KEY_PAD), y + keys_top, inner, m.dp(SHEET_KEY_H)));
    let rects = rows.iter().enumerate().map(|(ri, row)| {
        let ry = y + keys_top + asked + ri as f32 * (m.dp(SHEET_KEY_H) + m.dp(BTN_ROW_GAP));
        if row.len() >= 2 {
            let each = (inner - m.dp(SHEET_KEY_BETWEEN)) / 2.0;
            vec![
                Rect::new(x + m.dp(SHEET_KEY_PAD), ry, each, m.dp(SHEET_KEY_H)),
                Rect::new(x + m.dp(SHEET_KEY_PAD) + each + m.dp(SHEET_KEY_BETWEEN), ry, each, m.dp(SHEET_KEY_H)),
            ]
        } else {
            vec![Rect::new(x + m.dp(SHEET_KEY_PAD), ry, inner, m.dp(SHEET_KEY_H))]
        }
    }).collect();
    SheetGeom { card: Rect::new(x, y, w, h), lines, field: line, rows: rects }
}

/// Draw the card, its words and its keys at `off` below their resting place.
/// The ground under it — dimmed or softened — is the caller's to lay first,
/// so the same card can stand over either without knowing which.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_sheet(
    out: &mut Canvas,
    t: &Theme,
    f: &Fonts,
    lang: crate::lang::Lang,
    title: Text,
    rows: &SheetRows,
    geom: &SheetGeom,
    off: f32,
    chosen: Option<usize>,
) {
    let m = &t.m;
    let y = geom.card.y + off;
    out.shadow_round_rect(
        geom.card.x,
        y,
        geom.card.w,
        geom.card.h,
        m.dp(RADIUS),
        m.dp(16.0),
        t.pal.shadow,
    );
    out.fill_round_rect(
        geom.card.x,
        y,
        geom.card.w,
        geom.card.h,
        m.dp(RADIUS),
        t.pal.card,
    );
    let cx = geom.card.x + geom.card.w / 2.0;
    out.text_center(
        &f.heading,
        lang.pick(title),
        cx,
        y + m.dp(TITLE_CY),
        m.dp(TITLE_PX),
        t.pal.text,
    );
    for (i, line) in geom.lines.iter().enumerate() {
        out.text_top(
            &f.label,
            line,
            geom.card.x + m.dp(PAD_X),
            y + m.dp(BODY_CY + i as f32 * LINE),
            m.dp(BODY_PX),
            t.pal.info,
            None,
        );
    }
    let mut k = 0usize;
    for (rects, labels) in geom.rows.iter().zip(rows.iter()) {
        for (rect, (label, _)) in rects.iter().zip(labels.iter()) {
            let at = Rect::new(rect.x, rect.y + off, rect.w, rect.h);
            out.fill_round_rect(at.x, at.y, at.w, at.h, m.dp(SHEET_KEY_RADIUS), t.pal.track);
            // The key the volume keys are on is ringed, not darkened: a wash
            // over a key already paler than the card reads as a key pressed
            // by a finger, which is another thing entirely.
            if chosen == Some(k) {
                out.stroke_round_rect(at.x, at.y, at.w, at.h, m.dp(SHEET_KEY_RADIUS), m.dp(CURSOR_DP), t.pal.accent);
            }
            out.text_center(
                &f.label,
                lang.pick(*label),
                at.x + at.w / 2.0,
                at.y + at.h / 2.0,
                m.row_title_px,
                t.pal.info,
            );
            k += 1;
        }
    }
}

/// The rise of a sheet, as a share: none at the foot, all in its place. It
/// comes up easing out and goes back down from rest, so a fall it shares
/// with the page going black keeps the card in sight a moment longer.
pub(super) fn shown_sheet(since: u64, closing: Option<u64>, now: u64) -> f32 {
    match closing {
        Some(at) => 1.0 - fell(now.saturating_sub(at), FALL_MS),
        None => eased(now.saturating_sub(since), RISE_MS),
    }
}

/// How far below their resting place the card and its keys sit while the
/// sheet is on its way up or down. A finger landing early finds them there.
pub(super) fn sheet_off(t: &Theme, shown: f32) -> f32 {
    (1.0 - shown) * (t.m.h as f32 - t.m.dp(FOOT))
}

/// The action of the key under (x, y), if any, on a card shown by `shown`.
#[allow(clippy::too_many_arguments)]
pub(super) fn sheet_hit(t: &Theme, f: &Fonts, rows: &SheetRows, body: &str, field: bool, shown: f32, x: f32, y: f32) -> Option<Action> {
    let geom = sheet_geom(t, f, body, rows, field);
    let off = sheet_off(t, shown);
    for (rects, labels) in geom.rows.iter().zip(rows.iter()) {
        for (rect, (_, action)) in rects.iter().zip(labels.iter()) {
            if Rect::new(rect.x, rect.y + off, rect.w, rect.h).contains(x, y) {
                return Some(*action);
            }
        }
    }
    None
}

/// Whether (x, y) falls outside the card shown by `shown`.
#[allow(dead_code)]
pub(super) fn sheet_miss(
    t: &Theme,
    f: &Fonts,
    rows: &SheetRows,
    body: &str,
    shown: f32,
    x: f32,
    y: f32,
) -> bool {
    let geom = sheet_geom(t, f, body, rows, false);
    let off = sheet_off(t, shown);
    !Rect::new(geom.card.x, geom.card.y + off, geom.card.w, geom.card.h).contains(x, y)
}

/// The words a card takes, where it asks for some: what has been typed, the
/// hint that stands in its place while there are none — a card that asks for
/// a name says what the name would be by itself — and what its return key
/// says it does.
pub(super) struct SheetField {
    pub(super) text: Line,
    pub(super) hint: Text,
    pub(super) enter: Text,
}

/// One ordinary sheet: what it says, the keys it offers and when it came up.
/// `closing` is set when a key is pressed; the sheet stays until it has
/// fallen back to the foot, so the page behind comes up with it.
pub(super) struct Sheet {
    pub(super) title: Text,
    pub(super) body: String,
    pub(super) rows: SheetRows,
    /// The line of words the card takes, on a card that asks for one.
    pub(super) field: Option<SheetField>,
    /// The card's keyboard put away with its hide key, as a page's
    /// keyboard is: the card stays where it stood, a pill at the
    /// foot (or a touch on the line itself) brings the keys back.
    /// The sheet's own flag, not the page's `keyboard_hidden`, so
    /// hiding here never leaves the page under it keyless, nor the
    /// other way round.
    keys_hidden: bool,
    /// The key the volume keys are on, once they have been pressed. None
    /// while the card is the finger's: a light on it before anyone asked
    /// for one reads as a key already chosen.
    pub(super) chosen: Option<usize>,
    since: u64,
    pub(super) closing: Option<u64>,
}

impl Sheet {
    pub(super) fn new(title: Text, body: String, rows: SheetRows, now: u64) -> Self {
        Self { title, body, rows, field: None, keys_hidden: false, chosen: None, since: now, closing: None }
    }

    /// A card that asks for words: no body, a line for them, and the keys
    /// that answer it. The keyboard comes up with the card, so the two move
    /// as one and nothing has to jump when a finger reaches the line.
    pub(super) fn asking(title: Text, rows: SheetRows, field: SheetField, now: u64) -> Self {
        Self { title, body: String::new(), rows, field: Some(field), keys_hidden: false, chosen: None, since: now, closing: None }
    }

    /// How many keys the card offers, a row at a time.
    fn keys(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }

    fn shown(&self, now: u64) -> f32 {
        shown_sheet(self.since, self.closing, now)
    }

    fn done(&self, now: u64) -> bool {
        self.closing.is_some_and(|at| now >= at + FALL_MS)
    }

    /// Whether the card is on its way up or down, so the panel has to be
    /// drawn again: its place is read from the clock, and nothing else
    /// would ask for the frames in between. The frame it lands on counts
    /// too — that is the one that settles it, and the card otherwise stays
    /// over the page to take touches nothing can see.
    pub(super) fn moving(&self, now: u64) -> bool {
        match self.closing {
            Some(at) => now <= at + FALL_MS,
            None => now <= self.since + RISE_MS,
        }
    }

    /// The word a key answers, or none when the touch is off a key.
    fn touched(&self, t: &Theme, f: &Fonts, x: f32, y: f32, shown: f32) -> Option<Action> {
        sheet_hit(t, f, &self.rows, &self.body, self.field.is_some(), shown, x, y)
    }

    /// The keyboard's key under (x, y), where the card brings one up. It
    /// stands where the panel's keyboard always stands — the card is what
    /// moves, never the keys — so it is measured from the panel's foot, not
    /// from the card's own place.
    fn keyboard_at(&self, t: &Theme, f: &Fonts, lang: crate::lang::Lang, layer: crate::widgets::Layer, x: f32, y: f32) -> Option<Action> {
        if self.keys_hidden {
            return None;
        }
        let field = self.field.as_ref()?;
        let top = t.m.h as f32 - crate::widgets::keyboard_height(t);
        // A pixel of canvas, to measure the keys' words by: the same answer
        // as the panel's own, and nothing is kept of it.
        let mut probe = Canvas::new(1, 1);
        let keys = crate::widgets::keyboard(&mut probe, t, f, lang, top, layer, &[], lang.pick(field.enter), None);
        keys.into_iter().find(|(rect, _)| rect.contains(x, y)).map(|(_, cap)| Action::Type(cap))
    }

    /// The pill at the foot that brings the keys back once the hide
    /// key has put them away: the page keyboard's pill, in the same
    /// place and shape, standing in the room the keys left.
    fn pill_rect(t: &Theme) -> Rect {
        let m = &t.m;
        let pill_w = m.dp(118.0);
        let pill_h = m.dp(36.0);
        Rect::new(
            (m.w as f32 - pill_w) / 2.0,
            m.h as f32 - pill_h - m.dp(18.0),
            pill_w,
            pill_h,
        )
    }
}

impl App {
    /// Put a sheet over the page. The page keeps its ground: unlike the power
    /// menu there is no blurred copy to keep, only a darkening while it stands.
    pub(super) fn show_sheet(&mut self, title: Text, body: String, rows: SheetRows, now: u64) {
        self.sheet = Some(Sheet::new(title, body, rows, now));
        self.dirty = true;
        self.stir(now);
    }

    /// A key was pressed: let the sheet fall back, then let the page brighten.
    /// The caller does the work the key stands for.
    pub(super) fn close_sheet(&mut self, now: u64) {
        if let Some(sheet) = self.sheet.as_mut()
            && sheet.closing.is_none()
        {
            sheet.closing = Some(now);
            self.dirty = true;
        }
    }

    /// Put the browser's prompt over the page. It stands while
    /// the WPE bundle downloads, unpacks and launches, and its
    /// body is rewritten as the work moves. The pages drive it —
    /// they own the work — so this is public, unlike the stock
    /// sheets the app shows itself.
    pub fn show_browser_prompt(
        &mut self,
        title: Text,
        body: String,
        rows: Vec<Vec<(Text, Action)>>,
        now: u64,
    ) {
        self.show_sheet(title, body, rows, now);
    }

    /// Rewrite the browser prompt's body in place, without
    /// re-animating the card: the work's progress is a line of
    /// text, not a new sheet. Nothing happens where no sheet
    /// stands.
    pub fn set_browser_prompt_body(&mut self, body: String) {
        if let Some(sheet) = self.sheet.as_mut() {
            sheet.body = body;
            self.dirty = true;
        }
    }

    /// Put the browser prompt away.
    pub fn close_browser_prompt(&mut self, now: u64) {
        self.close_sheet(now);
    }

    /// Whether the browser prompt stands.
    pub fn browser_prompt_open(&self) -> bool {
        self.sheet.is_some()
    }

    /// The sheet takes the finger while it stands; a touch on one of its keys
    /// closes it and does that key's work.
    pub(super) fn sheet_touch(&mut self, ev: Touch, f: &Fonts, now: u64) -> Vec<Effect> {
        let Touch::Down(_, x, y) = ev else { return Vec::new() };
        let t = self.theme();
        let shown = self.sheet.as_ref().map_or(0.0, |s| s.shown(now));
        // A card that asks for words keeps the panel's keyboard under it: a
        // finger on a key types into the line and leaves the card standing,
        // where a finger on one of the card's own keys answers and puts it
        // away. The hide key puts the card's keyboard away instead of
        // typing — it must not reach the page's `hide_keyboard`, whose
        // flag this card never reads — and while the keys are away, the
        // pill at the foot or the line itself brings them back, as on a
        // page.
        if self.sheet.as_ref().is_some_and(|s| s.field.is_some() && s.keys_hidden) {
            let geom = self.sheet.as_ref().map(|s| sheet_geom(&t, f, &s.body, &s.rows, true));
            let on_pill = Sheet::pill_rect(&t).contains(x, y);
            let on_field = geom.as_ref().and_then(|g| g.field).is_some_and(|rect| {
                Rect::new(rect.x, rect.y + sheet_off(&t, shown), rect.w, rect.h).contains(x, y)
            });
            if on_pill || on_field {
                if let Some(sheet) = self.sheet.as_mut() {
                    sheet.keys_hidden = false;
                }
                self.dirty = true;
                self.stir(now);
                return Vec::new();
            }
        }
        if let Some(action) = self.sheet.as_ref().and_then(|s| s.keyboard_at(&t, f, self.state.lang, self.state.layer, x, y)) {
            if action == Action::Type(crate::widgets::Cap::Hide) {
                if let Some(sheet) = self.sheet.as_mut() {
                    sheet.keys_hidden = true;
                }
                self.dirty = true;
                self.stir(now);
                return Vec::new();
            }
            return self.act(action, now);
        }
        let Some(action) = self.sheet.as_ref().and_then(|s| s.touched(&t, f, x, y, shown)) else {
            return Vec::new();
        };
        self.close_sheet(now);
        self.act(action, now)
    }

    /// Back and power answer the sheet's keys: power takes the one the
    /// volume keys are on, or the first when they have not been pressed,
    /// and back always the first, as it answers the timer's 确定 today.
    /// Other keys do nothing while the card stands.
    pub(super) fn sheet_key(&mut self, key: Key, now: u64) -> Vec<Effect> {
        if !matches!(key, Key::Back | Key::Power) {
            return Vec::new();
        }
        let chosen = self.sheet.as_ref().and_then(|s| s.chosen);
        let Some(action) = self.sheet.as_ref().and_then(|s| {
            let pick = if key == Key::Power {
                chosen.unwrap_or(0)
            } else {
                0
            };
            s.rows.iter().flatten().nth(pick).map(|(_, a)| *a)
        }) else {
            return Vec::new();
        };
        self.close_sheet(now);
        self.act(action, now)
    }

    /// A volume key while a sheet stands: the first press puts the light on
    /// the first key, each after moves it down the rows or up them, round
    /// from end to end. It answers whether it took the key, so the page
    /// under the card does not move its own light instead.
    pub(super) fn sheet_volume(&mut self, down: bool, now: u64) -> bool {
        let Some(sheet) = self.sheet.as_mut() else {
            return false;
        };
        if sheet.closing.is_some() {
            return false;
        }
        let n = sheet.keys();
        if n == 0 {
            return false;
        }
        sheet.chosen = Some(match sheet.chosen {
            None => 0,
            Some(k) => {
                if down {
                    (k + 1) % n
                } else {
                    (k + n - 1) % n
                }
            }
        });
        self.dirty = true;
        self.stir(now);
        true
    }

    /// The sheet over everything else: the page darkens as the card rises and
    /// brightens as it falls, without being blurred at any point.
    pub(super) fn compose_sheet(&mut self, out: &mut Canvas, f: &Fonts, now: u64) {
        let Some(sheet) = self.sheet.as_ref() else {
            return;
        };
        let shown = sheet.shown(now);
        if shown <= 0.0 {
            return;
        }
        let t = self.theme();
        let lang = self.state.lang;
        let layer = self.state.layer;
        let held: Vec<Cap> = self.state.key_held().into_iter().collect();
        // While the phone is being seen off, the black-out takes the ground
        // over from the card: the card falls as the page goes black, and the
        // card itself keeps its colour the whole way down.
        if self.power_exit.is_none() {
            out.dim(1.0 - (1.0 - DIM) * shown);
        }
        let geom = sheet_geom(&t, f, &sheet.body, &sheet.rows, sheet.field.is_some());
        let off = sheet_off(&t, shown);
        let chosen = sheet.chosen;
        paint_sheet(out, &t, f, lang, sheet.title, &sheet.rows, &geom, off, chosen);
        // The line the card asks for, and the keyboard it brought up with
        // it. The keys are drawn after the card, so a card on its way up
        // comes from behind them rather than over them.
        if let Some(field) = &sheet.field {
            let rect = geom.field.expect("a card that asks for words holds a line for them");
            let at = Rect::new(rect.x, rect.y + off, rect.w, rect.h);
            let radius = t.m.dp(SHEET_KEY_RADIUS);
            crate::widgets::field_in(out, &t, f, at, radius, t.pal.track, &field.text, lang.pick(field.hint));
            if sheet.keys_hidden {
                // The hide key put the keys away: the card stays
                // where it stood and the page keyboard's pill
                // stands at the foot in their place, chevron and
                // word, to bring them back.
                let m = &t.m;
                let rect = Sheet::pill_rect(&t);
                out.fill_round_rect(rect.x, rect.y, rect.w, rect.h, rect.h / 2.0, t.pal.card);
                let (cx, cy) = (rect.x + m.dp(30.0), rect.y + rect.h / 2.0);
                out.line(cx - m.dp(7.0), cy + m.dp(3.0), cx, cy - m.dp(4.0), m.dp(2.0), t.pal.text);
                out.line(cx, cy - m.dp(4.0), cx + m.dp(7.0), cy + m.dp(3.0), m.dp(2.0), t.pal.text);
                out.text_center(
                    &f.body,
                    lang.pick(texts::keyboard::SHOW),
                    rect.x + rect.w / 2.0 + m.dp(14.0),
                    cy,
                    m.sub_px,
                    t.pal.text,
                );
            } else {
                let top = t.m.h as f32 - crate::widgets::keyboard_height(&t);
                crate::widgets::keyboard(out, &t, f, lang, top, layer, &held, lang.pick(field.enter), None);
            }
        }
    }

    /// When the card has reached the foot again it is gone and the page is
    /// left as it was.
    pub(super) fn settle_sheet(&mut self, now: u64) {
        if self.sheet.as_ref().is_some_and(|s| s.done(now)) {
            self.sheet = None;
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::*;

    const W: u32 = 1080;
    const H: u32 = 2400;
    const PPD: f32 = 2.625;
    const TITLE: Text = texts::desk::COMING_SOON;
    const OK: Text = texts::common::OK;

    fn geom(app: &App, t: &Theme, f: &Fonts) -> SheetGeom {
        let s = app.sheet.as_ref().unwrap();
        sheet_geom(t, f, &s.body, &s.rows, s.field.is_some())
    }

    /// At its place the card sits near the foot with a margin at either
    /// side; on the first frame it is a whole card's height lower.
    #[test]
    fn the_card_rises_from_the_foot_and_sits_inside_the_panel() {
        let f = fonts();
        let i = info();
        let t = crate::Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.show_sheet(
            TITLE,
            "时长为1分钟的计时已结束".to_string(),
            vec![vec![(OK, Action::TimerDoneOk)]],
            0,
        );
        let g = geom(&app, &t, &f);
        assert_eq!(g.card.x, t.m.dp(SIDE), "the stock sheet's side margin");
        assert!(
            (g.card.x + g.card.w - (W as f32 - t.m.dp(SIDE))).abs() < 0.01,
            "and the same at the other"
        );
        assert!(
            g.card.y + g.card.h < H as f32,
            "the card leaves the gesture bar clear"
        );
        assert_eq!(g.rows.len(), 1, "one row");
        assert_eq!(g.rows[0].len(), 1, "one key in it");
        assert!(
            app.sheet.as_ref().unwrap().shown(0) < 0.01
                && app.sheet.as_ref().unwrap().shown(RISE_MS) == 1.0,
            "it rises over its time"
        );

        // The card's white reaches much lower once it has risen.
        let mut ink = |now| {
            let mut c = Canvas::new(W, H);
            app.compose(&mut c, &f, &i, "15:25", "11月18日 周二", now);
            grey_at(&c, W as f32 / 2.0, (H - 300) as f32)
        };
        assert!(ink(0) < 250, "the card has not got there yet");
        assert_eq!(ink(RISE_MS), 255, "and then it has");
    }

    /// A touch on the key does its work; the sheet stays for its fall and is
    /// gone once the fall is over, without waiting for another frame.
    #[test]
    fn its_key_answers_once_and_the_sheet_falls_back() {
        let f = fonts();
        let i = info();
        let t = crate::Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.show_sheet(
            TITLE,
            "时长为1分钟的计时已结束".to_string(),
            vec![vec![(OK, Action::TimerDoneOk)]],
            0,
        );
        let g = geom(&app, &t, &f);
        let key = g.rows[0][0];
        let at = (key.x + key.w / 2.0, key.y + key.h / 2.0);

        app.touch(Touch::Down(0, at.0, at.1), &f, RISE_MS + 1);
        assert!(app.sheet.as_ref().unwrap().closing.is_some(), "the key sends it back down");
        assert_eq!(app.sheet.as_ref().unwrap().shown(RISE_MS + 1), 1.0, "still all the way up that frame");
        assert!(app.sheet.as_ref().unwrap().shown(RISE_MS + 1 + FALL_MS * 3 / 4) < 0.5);
        app.tick(RISE_MS + 1 + FALL_MS);
        assert!(app.sheet.is_none(), "and then it is gone");
        let _ = i;
    }

    /// Two keys share a row evenly and neither falls under the other.
    #[test]
    fn two_keys_sit_side_by_side_with_a_gap() {
        let f = fonts();
        let t = crate::Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.show_sheet(
            TITLE,
            "先说清楚再做".to_string(),
            vec![vec![(OK, Action::TimerDoneOk), (OK, Action::ClockGo)]],
            0,
        );
        let g = geom(&app, &t, &f);
        assert_eq!(g.rows.len(), 1);
        assert_eq!(g.rows[0].len(), 2);
        assert!(
            g.rows[0][0].x + g.rows[0][0].w < g.rows[0][1].x,
            "a gap between them"
        );
        assert!(
            g.rows[0][1].x + g.rows[0][1].w < g.card.x + g.card.w,
            "and a margin at the card's edge"
        );
    }

    /// The card is the stock one, to the pixel, on a 1080 by 2400 panel: 508
    /// px of it for a line of words, its foot 78 px off the panel's, its keys
    /// 139 px tall and 66 px in from its edge, their feet 67 px above its own.
    #[test]
    fn the_card_keeps_the_stock_sheets_measurements() {
        let f = fonts();
        let t = crate::Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.show_sheet(
            TITLE,
            "时长为1分钟的计时已结束".to_string(),
            vec![vec![(OK, Action::TimerDoneOk), (OK, Action::ClockGo)]],
            0,
        );
        let g = geom(&app, &t, &f);
        assert_eq!(g.lines.len(), 1, "one line of words");
        assert!(
            (g.card.h - 508.0).abs() < 0.5,
            "the card is 508 px tall, not {}",
            g.card.h
        );
        assert!(
            (g.card.y + g.card.h - 2322.0).abs() < 0.5,
            "its foot sits 78 px off the panel's, not {}",
            g.card.y + g.card.h
        );
        let key = g.rows[0][0];
        assert!(
            (key.x - g.card.x - 65.6).abs() < 0.5,
            "the key stands 66 px in, not {}",
            key.x - g.card.x
        );
        assert!(
            (key.h - 139.1).abs() < 0.5,
            "and is 139 px tall, not {}",
            key.h
        );
        let foot = g.card.y + g.card.h - (key.y + key.h);
        assert!(
            (foot - 66.9).abs() < 0.6,
            "its foot is 67 px above the card's, not {foot}"
        );
        let gap = g.rows[0][1].x - (key.x + key.w);
        assert!(
            (gap - 32.8).abs() < 0.6,
            "33 px stand between the two keys, not {gap}"
        );
    }

    /// The light the volume keys put on a key is its ring, and there is none
    /// until a key has been pressed: a card come up with one of its keys
    /// ringed reads as one already answered.
    #[test]
    fn a_key_is_ringed_only_once_the_keys_have_asked_for_it() {
        let f = fonts();
        let i = info();
        let t = crate::Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.state.volume_keys = true;
        app.show_sheet(
            TITLE,
            "先说清楚再做".to_string(),
            vec![vec![(OK, Action::TimerDoneOk), (OK, Action::ClockGo)]],
            0,
        );
        assert_eq!(
            app.sheet.as_ref().unwrap().chosen,
            None,
            "nothing is lit as the card comes up"
        );
        let g = geom(&app, &t, &f);
        // The key's own left edge at its middle: the ring, when there is one,
        // is blue there; the card's white and the key's grey are not.
        let edge = |app: &mut App, k: usize| {
            let mut c = Canvas::new(W, H);
            app.compose(&mut c, &f, &i, "15:25", "11月18日 周二", RISE_MS);
            let r = g.rows[0][k];
            let o = (((r.y + r.h / 2.0) as u32 * c.w + (r.x + 1.0) as u32) * 4) as usize;
            (c.data[o], c.data[o + 2])
        };
        let (r, b) = edge(&mut app, 0);
        assert!(
            b as i16 <= r as i16 + 20,
            "no ring before a key is pressed: {r},{b}"
        );
        // A volume key puts it on the first, the next moves it to the second.
        app.volume(true, RISE_MS);
        assert_eq!(app.sheet.as_ref().unwrap().chosen, Some(0));
        let (r, b) = edge(&mut app, 0);
        assert!(
            b as i16 > r as i16 + 20,
            "the first key wears the ring: {r},{b}"
        );
        app.volume(true, RISE_MS);
        assert_eq!(app.sheet.as_ref().unwrap().chosen, Some(1));
        let (r, b) = edge(&mut app, 0);
        assert!(
            b as i16 <= r as i16 + 20,
            "and the first gives it up: {r},{b}"
        );
        let (r, b) = edge(&mut app, 1);
        assert!(b as i16 > r as i16 + 20, "the second wears it now: {r},{b}");
    }

    /// A confirmation's keys can stack: a row of two, then whole rows below,
    /// without any of them overlapping.
    #[test]
    fn keys_can_stack_as_rows_of_two_and_one() {
        let f = fonts();
        let t = crate::Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.show_sheet(
            TITLE,
            "要继续吗？".to_string(),
            vec![
                vec![(OK, Action::TimerDoneOk), (OK, Action::SheetCancel)],
                vec![(OK, Action::RebootTo(crate::app::Target::Recovery))],
                vec![(OK, Action::RebootTo(crate::app::Target::Bootloader))],
            ],
            0,
        );
        let g = geom(&app, &t, &f);
        assert_eq!(g.rows.len(), 3, "three rows");
        assert_eq!(g.rows[0].len(), 2, "the first is a pair");
        assert_eq!(g.rows[1].len(), 1, "then whole rows");
        assert_eq!(g.rows[2].len(), 1);
        assert!(
            g.rows[0][0].y + g.rows[0][0].h < g.rows[1][0].y,
            "a gap between the rows"
        );
        assert!(g.rows[1][0].y + g.rows[1][0].h < g.rows[2][0].y);
        assert!(
            g.rows[2][0].y + g.rows[2][0].h < g.card.y + g.card.h,
            "all inside the card"
        );
    }

    /// A card that asks for words: its keyboard's hide key puts the
    /// keys away (the card itself stays), and the pill at the foot
    /// — or the line itself — brings them back, as on a page.
    #[test]
    fn the_asking_cards_hide_key_puts_its_keyboard_away_and_back() {
        let f = fonts();
        let t = crate::Theme::light(W, H, PPD);
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        let field = SheetField { text: "".into(), hint: OK, enter: OK };
        app.sheet = Some(Sheet::asking(
            TITLE,
            vec![vec![(OK, Action::SheetCancel), (OK, Action::SetHomeTitle)]],
            field,
            0,
        ));
        let now = RISE_MS + 1;
        // Where the hide key stands, measured as the card measures it.
        let top = t.m.h as f32 - crate::widgets::keyboard_height(&t);
        let mut probe = Canvas::new(1, 1);
        let keys = crate::widgets::keyboard(
            &mut probe, &t, &f, app.state.lang, top, app.state.layer, &[], "OK", None,
        );
        let hide = keys
            .iter()
            .find(|(_, cap)| *cap == crate::widgets::Cap::Hide)
            .map(|(rect, _)| (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0))
            .expect("the keyboard carries a hide key");
        app.touch(Touch::Down(0, hide.0, hide.1), &f, now);
        assert!(app.sheet.as_ref().unwrap().keys_hidden, "the hide key hides");
        assert!(
            app.sheet.as_ref().unwrap().closing.is_none(),
            "and the card itself stays"
        );
        assert!(
            !app.state.keyboard_hidden,
            "the page's own flag is untouched"
        );
        // The pill brings the keys back.
        let pill = Sheet::pill_rect(&t);
        app.touch(Touch::Down(0, pill.x + pill.w / 2.0, pill.y + pill.h / 2.0), &f, now);
        assert!(!app.sheet.as_ref().unwrap().keys_hidden, "the pill recalls");
        // Hide again; this time the line itself recalls.
        app.touch(Touch::Down(0, hide.0, hide.1), &f, now);
        assert!(app.sheet.as_ref().unwrap().keys_hidden, "hidden again");
        let line = geom(&app, &t, &f).field.expect("the card holds a line");
        app.touch(Touch::Down(0, line.x + line.w / 2.0, line.y + line.h / 2.0), &f, now);
        assert!(!app.sheet.as_ref().unwrap().keys_hidden, "the line recalls too");
    }
}
