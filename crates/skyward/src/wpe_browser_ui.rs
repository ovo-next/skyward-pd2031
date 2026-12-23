//! The browser on the panel: Skyward's own status bar and
//! chrome over the launcher's snapshot frames, touches routed
//! between chrome, keyboard and page, and the pinyin keyboard
//! shared between the address bar and the page's fields.
//!
//! The pages' `App` is not involved while this stands, except
//! for what must stay the phone's: the status bar's contents
//! (clock, battery, WLAN — redrawn live on every change, the
//! frozen-strip lesson from the NetSurf round), the hardware
//! keys (screenshot chord, power, volume — forwarded to the
//! app by the loop), and the overlays (power menu, lock,
//! sheet) that draw over the browser and take its touches
//! until they go. Everything else — chrome, keyboard,
//! candidate bar, gestures — is drawn and answered here, into
//! the same canvas the loop presents and screenshots, so a
//! screenshot taken in the browser holds browser, chrome and
//! status bar together.
//!
//! Leaving is the close button, a swipe up from the bottom
//! edge, a side-edge swipe with nowhere back to go, or the
//! back key likewise — never the power key, which keeps its
//! own work. Leaving sends `QUIT`, waits a short grace, then
//! ends the process group; a launcher that ends on its own is
//! a crash, said with its log's path and a retry.

use crate::wpe_browser::{BOTTOM_EDGE_DP, BrowserEvent, BrowserPrefs, Cmd, Hit, Layout, NamedKey, SIDE_EDGE_DP, SWIPE_DP, Session, TouchPhase, mobile_url, normalize_url};
use crate::wpe_test::FrameKind;
use skyward_ui::app::Touch;
use skyward_ui::fling::Fling;
use skyward_ui::geom::Rect;
use skyward_ui::lang::{Lang, tri};
use skyward_ui::pinyin::{self, Pinyin, PinyinKey};
use skyward_ui::widgets::{self, Bar, Cap, Layer};
use skyward_ui::{Canvas, Fonts, Rgba, Theme};
use std::path::Path;
use std::time::Instant;

/// Candidate bar height, in dp, over the keyboard.
const CANDIDATE_DP: f32 = 48.0;
/// How long `QUIT` is given before the process group is ended.
const QUIT_GRACE_MS: u64 = 900;
/// How long the launcher may take to say READY or show a first
/// frame before the session is called failed: WebKit starting
/// on this phone is seconds, not tens of them.
const READY_TIMEOUT_MS: u64 = 25_000;
/// How long an event-pipe EOF may stand with the launcher
/// still running before it is called broken.
const EOF_GRACE_MS: u64 = 600;
/// A held backspace starts repeating after this, then every
/// repeat interval.
const REPEAT_DELAY_MS: u64 = 420;
const REPEAT_EVERY_MS: u64 = 60;
/// The present cadence, microseconds: the panel's 60 Hz
/// period. New frames are read and presented on this fixed
/// grid, newest only — a frame arriving early waits for its
/// slot, frames arriving faster than the grid coalesce
/// unread, and a slot missed by a slow turn resyncs instead
/// of bursting catch-up presents. There is no vsync handle
/// in this loop to align to (the surface presents when
/// drawn), so the grid is the pacing: steady 16.7 ms steps
/// rather than presents chasing every launcher frame at
/// whatever phase it landed, which is what swung the rate
/// and flickered.
const PRESENT_EVERY_US: u64 = 16_667;
/// A/B switch (media26-nogrid): when false, frame reads are
/// not gated to the fixed grid above — a new frame is read
/// and presented as soon as the loop sees it, leaving the
/// surface's flip/vsync wait as the only pacing. The grid's
/// phase owes nothing to the panel's vsync, so grid + flip
/// double-pacing may quantise presents to the next vsync
/// (38 fps presented median, 17.6 ms present, 22.7 ms frame
/// age on 2026-12-14) and coalesce launcher frames unread.
/// Risk: the grid was added to cure flicker from presents
/// chasing launcher frames at arbitrary phase; with it off
/// that flicker may return. Flip back to true to restore
/// media25 pacing exactly.
const PRESENT_GRID: bool = false;
/// Presents between `browser present-skyward` timing lines.
const LOG_EVERY_PRESENTS: u64 = 300;

/// What the keyboard is typing into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Url,
    Page,
}

/// What a finger down is doing, until it lifts.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Finger {
    Idle,
    Viewport,
    /// One finger on a pinch-zoomed page: drag pans the visual
    /// viewport, a still tap goes to the page mapped through
    /// the zoom. Nothing is forwarded until the tap is sure.
    Pan { start_x: f32, start_y: f32, last_x: f32, last_y: f32, moved: bool },
    /// Two fingers pinch-zooming: the page touch was cancelled
    /// when the second finger landed, so the page never sees
    /// the gesture jump between fingers (the flicker), and
    /// the standing frame is presented scaled live instead.
    Pinch,
    /// A finger on the settings sheet.
    Sheet { x: f32, y: f32 },
    Button(usize),
    UrlBar,
    Keyboard,
    Candidate { start_x: f32, start_scroll: i32, moved: bool, last_x: f32, last_at: u64, vel: f32 },
    EdgeBottom { start_y: f32 },
    EdgeSide { left: bool, start_x: f32, x: f32, y: f32 },
    Ignored,
}

/// What one poll found, for the loop to act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The browser stands.
    Standing,
    /// The user left and the launcher is gone: back to the
    /// pages, nothing to say.
    Closed,
    /// The launcher ended or broke on its own: the string is
    /// why, for the prompt, with the log's path in it.
    Crashed(String),
}

/// The browser standing on the panel.
pub struct Browser {
    session: Session,
    layout: Layout,
    lang: Lang,
    dirty: bool,
    finger: Finger,
    last_pos: (f32, f32),
    button_pressed: Option<usize>,
    /// Address-bar editing: the text as typed. `url_fresh`
    /// stands until the first key: the address as it was is
    /// selected whole, so typing replaces it and backspace
    /// clears it, as an address bar behaves.
    url_edit: Option<String>,
    url_fresh: bool,
    keyboard: Option<Target>,
    layer: Layer,
    pinyin: Pinyin,
    /// Pinyin as each target last left it: the address bar
    /// starts in letters (addresses are Latin), a page field
    /// in pinyin (searches are not).
    url_pinyin: bool,
    page_pinyin: bool,
    pressed: Option<Cap>,
    /// The candidate bar gliding on after a flick, in pixels of
    /// candidate scroll.
    candidate_fling: Option<Fling>,
    key_rects: Vec<(Rect, Cap)>,
    candidate_rects: Vec<(Rect, Candidate)>,
    key_down_at: u64,
    last_repeat_at: u64,
    /// The viewport height the launcher was last told: the
    /// whole viewport, or what the keyboard leaves visible.
    told_h: u32,
    closing_since: Option<u64>,
    eof_since: Option<u64>,
    started: Instant,
    caret_phase: bool,
    /// A frame read whole and not yet drawn: the next draw
    /// presents it and starts the next present slot.
    frame_pending: bool,
    /// When the next frame may be read and presented, on the
    /// monotonic millisecond clock the loop passes in, in
    /// microseconds so the 16.7 ms grid does not quantise to
    /// 16 or 17. Zero until the first present: the first
    /// frame shows at once, not at a slot.
    next_present_us: u64,
    /// The pending frame's read cost and age as read, and
    /// when, for the timing log's age at present.
    pending_read_ms: f64,
    pending_age_ms: Option<f64>,
    pending_read_at: u64,
    /// The pending frame's form and file size, for the log.
    pending_kind: FrameKind,
    pending_bytes: u64,
    /// Timing since the last log line: presents, and the
    /// read, blit and age sums and peaks over them.
    presents: u64,
    log_presents: u64,
    log_read_ms: f64,
    log_read_peak_ms: f64,
    log_blit_ms: f64,
    log_blit_peak_ms: f64,
    log_age_ms: f64,
    log_age_peak_ms: f64,
    log_aged: u64,
    log_coalesced: u64,
    log_retries: u64,
    /// The rest of the timing log's decomposition, since the
    /// last line: the gap between presents (production
    /// starvation shows here, not in any cost), the wait a
    /// frame stood unread before its read began (age minus
    /// the read itself, which age alone confounds), the whole
    /// draw's cost beside the blit's (chrome, status bar and
    /// text stand in the difference), early reads taken ahead
    /// of the grid, presents that redrew the whole chrome,
    /// and the frames' forms and sizes. The f8abf61a windows
    /// swung 8-60 fps with read peaks of 150 ms and age peaks
    /// twice that; these fields say which of production,
    /// queueing, reading or drawing a bad window was.
    last_present_ms: u64,
    log_gap_ms: f64,
    log_gap_peak_ms: f64,
    log_gaps: u64,
    log_wait_ms: f64,
    log_wait_peak_ms: f64,
    log_draw_ms: f64,
    log_draw_peak_ms: f64,
    log_early: u64,
    log_chrome: u64,
    log_full: u64,
    log_delta: u64,
    log_ppm: u64,
    log_bytes: u64,
    /// First present of the current log window (ms), for
    /// presented fps — what the user sees, not render count.
    log_window_start_ms: u64,
    /// The user's browser choices and whether they changed
    /// since the pages last took them to keep.
    prefs: BrowserPrefs,
    prefs_dirty: bool,
    /// Zoom/desktop changed in the sheet: relaunch on the
    /// same page once the sheet closes (the launcher reads
    /// those from its environment at spawn).
    restart_pending: bool,
    restart: bool,
    sheet_open: bool,
    /// The visual (pinch) zoom over the standing frame:
    /// viewport point = frame point * view_scale + (ox, oy).
    /// 1.0/0/0 is the page as rendered; the default zoom
    /// setting is the launcher's own page zoom underneath.
    view_scale: f32,
    view_ox: f32,
    view_oy: f32,
    /// The primary viewport finger and where it stands, and
    /// the pinch in progress: both fingers' places, and the
    /// transform as the gesture began.
    primary_id: Option<u32>,
    primary_pos: (f32, f32),
    pinch: Option<PinchState>,
    /// The chrome (buttons, title, address, keyboard) needs
    /// drawing again; a frame-only present skips it and
    /// redraws just the status bar over the blit.
    chrome_stale: bool,
    last_uri: String,
    /// A page touch held back until it proves itself a scroll
    /// or a tap: (x, y, down-at-ms). Forwarding every jitter
    /// move at once turns a tap on a small desktop link into
    /// a scroll in the engine and the click never fires —
    /// the desktop page that "cannot be clicked". Within the
    /// slop the down stands unsent; lifting sends down+up
    /// whole, travelling past the slop sends down then the
    /// moves, and holding still flushes it for long-press.
    pending_touch: Option<(f32, f32, u64)>,
}

/// A pinch as it began, so each move recomputes the
/// transform from the gesture's start rather than
/// accumulating rounding.
#[derive(Debug, Clone, Copy)]
struct PinchState {
    a_id: u32,
    b_id: u32,
    a: (f32, f32),
    b: (f32, f32),
    start_dist: f32,
    start_scale: f32,
    start_center: (f32, f32),
    start_o: (f32, f32),
}

/// The zoom steps the settings sheet offers, in percent.
const ZOOM_STEPS: [u32; 6] = [50, 75, 100, 125, 150, 200];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Candidate {
    Phrase,
    /// A word candidate by its place in the bar's list.
    Word(usize),
    Char(char),
}

impl Browser {
    /// Launch the browser on the verified bundle at `root`,
    /// over a panel of `w`×`h` at `px_per_dp`.
    pub fn launch(root: &Path, w: u32, h: u32, px_per_dp: f32, lang: Lang, prefs: BrowserPrefs, start_url: Option<&str>, audio_on: bool) -> anyhow::Result<Browser> {
        let layout = Layout::new(w, h, px_per_dp);
        let session = Session::spawn(root, w, layout.viewport_h, prefs, start_url, audio_on)?;
        Ok(Browser {
            told_h: layout.viewport_h,
            session,
            layout,
            lang,
            dirty: true,
            finger: Finger::Idle,
            last_pos: (0.0, 0.0),
            button_pressed: None,
            url_edit: None,
            url_fresh: false,
            keyboard: None,
            layer: Layer::Letters,
            pinyin: Pinyin::new(),
            url_pinyin: false,
            page_pinyin: true,
            pressed: None,
            candidate_fling: None,
            key_rects: Vec::new(),
            candidate_rects: Vec::new(),
            key_down_at: 0,
            last_repeat_at: 0,
            closing_since: None,
            eof_since: None,
            started: Instant::now(),
            caret_phase: false,
            frame_pending: false,
            next_present_us: 0,
            pending_read_ms: 0.0,
            pending_age_ms: None,
            pending_read_at: 0,
            pending_kind: FrameKind::Full,
            pending_bytes: 0,
            presents: 0,
            log_presents: 0,
            log_read_ms: 0.0,
            log_read_peak_ms: 0.0,
            log_blit_ms: 0.0,
            log_blit_peak_ms: 0.0,
            log_age_ms: 0.0,
            log_age_peak_ms: 0.0,
            log_aged: 0,
            log_coalesced: 0,
            log_retries: 0,
            last_present_ms: 0,
            log_gap_ms: 0.0,
            log_gap_peak_ms: 0.0,
            log_gaps: 0,
            log_wait_ms: 0.0,
            log_wait_peak_ms: 0.0,
            log_draw_ms: 0.0,
            log_draw_peak_ms: 0.0,
            log_early: 0,
            log_chrome: 0,
            log_full: 0,
            log_delta: 0,
            log_ppm: 0,
            log_bytes: 0,
            log_window_start_ms: 0,
            prefs,
            prefs_dirty: false,
            restart_pending: false,
            restart: false,
            sheet_open: false,
            view_scale: 1.0,
            view_ox: 0.0,
            view_oy: 0.0,
            primary_id: None,
            primary_pos: (0.0, 0.0),
            pinch: None,
            chrome_stale: true,
            last_uri: String::new(),
            pending_touch: None,
        })
    }

    pub fn event_fd(&self) -> std::os::unix::io::RawFd {
        self.session.event_fd()
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.chrome_stale = true;
    }

    /// Choices changed in the sheet, for the pages to keep
    /// in the settings file; taken once.
    pub fn take_prefs(&mut self) -> Option<BrowserPrefs> {
        if self.prefs_dirty {
            self.prefs_dirty = false;
            Some(self.prefs)
        } else {
            None
        }
    }

    /// A relaunch was asked for (zoom/desktop changed): the
    /// page to reopen on, taken once.
    pub fn take_restart(&mut self) -> Option<String> {
        if self.restart {
            self.restart = false;
            Some(self.session.state.uri.clone())
        } else {
            None
        }
    }

    /// Milliseconds until the next present slot, for the
    /// loop's wait: waking at the slot instead of a fixed
    /// 12 ms poll is what stops a frame that landed just
    /// after a slot waiting a whole extra poll period.
    pub fn present_due_in_ms(&self, now: u64) -> u64 {
        if !PRESENT_GRID {
            // media34: 0 here made the UI loop poll every 1 ms for
            // the whole browser session, spinning a core against
            // WPE render/readback (presented ~30 fps, recovery
            // laggy). media35 log: wait_ms (frame standing unread)
            // averaged 10-14 ms at the 4 ms cap, presented 8-53
            // fps variable; the event fd wakes the loop on a frame
            // notice, so this cap only bounds a missed/coalesced
            // notice. 2 ms halves that worst-case added latency;
            // an empty poll is a pipe drain + stat, not a spin.
            return 2;
        }
        if self.frame_pending || self.next_present_us == 0 {
            return 0;
        }
        let now_us = now.saturating_mul(1000);
        self.next_present_us.saturating_sub(now_us).div_ceil(1000)
    }

    /// Whether the panel wants drawing again at `now`: anything
    /// changed, or the address caret blinking.
    pub fn needs_draw(&mut self, now: u64) -> bool {
        if self.candidate_fling.is_some() {
            self.dirty = true;
            self.chrome_stale = true;
        }
        if self.url_edit.is_some() {
            let phase = (now / 530).is_multiple_of(2);
            if phase != self.caret_phase {
                self.caret_phase = phase;
                self.dirty = true;
                self.chrome_stale = true;
            }
        }
        self.dirty
    }

    fn keyboard_h(&self) -> f32 {
        match self.keyboard {
            None => 0.0,
            Some(_) => {
                let theme = Theme::light(self.layout.w, self.layout.h, self.layout.px_per_dp);
                self.layout.dp(CANDIDATE_DP) + widgets::keyboard_height(&theme)
            }
        }
    }

    fn visible_h(&self) -> u32 {
        self.layout.visible_viewport_h(self.keyboard_h())
    }

    /// Show or hide the keyboard for `target`, telling the
    /// launcher the viewport height that leaves visible so
    /// the page reflows above the keys.
    fn set_keyboard(&mut self, target: Option<Target>) {
        if self.keyboard == target {
            return;
        }
        // Each target keeps its own pinyin setting; the buffer
        // does not travel between them.
        match self.keyboard {
            Some(Target::Url) => self.url_pinyin = self.pinyin.enabled,
            Some(Target::Page) => self.page_pinyin = self.pinyin.enabled,
            None => {}
        }
        self.pinyin.clear();
        self.keyboard = target;
        self.layer = Layer::Letters;
        self.pressed = None;
        if let Some(target) = target {
            self.pinyin.enabled = match target {
                Target::Url => self.url_pinyin,
                Target::Page => self.page_pinyin,
            };
        }
        self.chrome_stale = true;
        let visible = self.visible_h();
        if visible != self.told_h {
            self.told_h = visible;
            self.session.send(Cmd::Resize { w: self.layout.w, h: visible });
        }
        self.dirty = true;
    }

    /// Leave the browser: `QUIT`, a grace, then the group.
    pub fn close(&mut self, now: u64) {
        if self.closing_since.is_none() {
            self.cancel_finger(now);
            self.closing_since = Some(now);
            self.session.append_log("[skyward] browser close requested (QUIT sent)");
            self.session.send(Cmd::Quit);
            self.dirty = true;
        }
    }

    /// A finger the page held is let go of: an overlay took
    /// the panel, or the browser is leaving, and the page
    /// must not be left mid-touch.
    pub fn cancel_finger(&mut self, now: u64) {
        // A down still held in the tap slop was never sent;
        // dropping it needs no Cancel on the wire.
        let held = self.pending_touch.take().is_some();
        if self.finger == Finger::Viewport && !held {
            let (x, y) = self.last_pos;
            let (vx, vy) = self.layout.viewport_xy(x, y, self.told_h);
            self.session.send(Cmd::Touch { phase: TouchPhase::Cancel, id: 0, x: vx, y: vy, time_ms: now });
        }
        self.finger = Finger::Idle;
        self.pinch = None;
        self.primary_id = None;
        self.button_pressed = None;
        self.pressed = None;
    }

    /// The back key: keyboard away first, then the page back,
    /// then out of the browser.
    pub fn hardware_back(&mut self, now: u64) {
        if self.keyboard.is_some() {
            self.url_edit = None;
            self.set_keyboard(None);
        } else if self.session.state.can_back {
            self.session.send(Cmd::Back);
            self.dirty = true;
        } else {
            self.close(now);
        }
    }

    /// One turn: events in, a frame where one landed, the
    /// launcher's end where it ended, a held backspace
    /// repeating, and the grace and timeouts kept.
    pub fn poll(&mut self, now: u64) -> Outcome {
        // The frame read is gated to the present grid: at a
        // slot (or with no frame standing yet, so the first
        // frame and a recovery from a torn read are never held
        // back) the newest frame at the stream path is read;
        // between slots only events drain, and frames the
        // launcher replaces meanwhile coalesce unread. A frame
        // already read and awaiting its draw is not replaced
        // by a second read in the same slot.
        let due = !PRESENT_GRID || now.saturating_mul(1000) >= self.next_present_us;
        let read_frame = (due && !self.frame_pending) || self.session.frame.is_none();
        let polled = self.session.poll_gated(read_frame);
        self.log_coalesced += polled.coalesced;
        if polled.early_read {
            self.log_early += 1;
        }
        if polled.new_frame {
            self.frame_pending = true;
            self.pending_read_at = now;
            if let Some(read) = polled.frame_read {
                self.pending_read_ms = read.read_ms;
                self.pending_age_ms = read.age_ms;
                self.pending_kind = read.kind;
                self.pending_bytes = read.bytes;
                self.log_retries += read.retries;
            }
            self.dirty = true;
        }
        for event in &polled.events {
            match event {
                BrowserEvent::Focus { editable, .. } => {
                    if *editable {
                        // The address bar keeps the keyboard
                        // while it is being edited, whatever the
                        // page's focus does under it.
                        if self.url_edit.is_none() {
                            self.set_keyboard(Some(Target::Page));
                        }
                    } else if self.keyboard == Some(Target::Page) {
                        self.set_keyboard(None);
                    }
                }
                BrowserEvent::State { .. } | BrowserEvent::Error(_) | BrowserEvent::Ready => {
                    self.dirty = true;
                    self.chrome_stale = true;
                    // A new page stands unzoomed visually; the
                    // default zoom is the launcher's page zoom.
                    if self.session.state.uri != self.last_uri {
                        self.last_uri = self.session.state.uri.clone();
                        self.view_scale = 1.0;
                        self.view_ox = 0.0;
                        self.view_oy = 0.0;
                        // No in-page mobile redirect here:
                        // media27 sent a desktop host landed
                        // on in mobile mode to its mobile
                        // twin from this event, and ovo got a
                        // black screen — a keep-path host
                        // (Baidu search) bouncing m<->www
                        // with fresh query params defeats a
                        // per-address once-guard and the page
                        // reloads forever, viewport black.
                        // Tiles, the search form, typed
                        // addresses and session restore still
                        // land mobile via mobile_url; a deep
                        // desktop link tapped in-page stands
                        // desktop and is clickable (tap slop).
                    }
                }
                BrowserEvent::Snapshot { .. } | BrowserEvent::Heartbeat { .. } => {}
            }
        }
        // A held page touch flushes after a still moment, so
        // long-press and text selection still reach the page.
        if let Some((x, y, since)) = self.pending_touch
            && now.saturating_sub(since) >= 300
        {
            self.pending_touch = None;
            self.viewport_touch(TouchPhase::Down, x, y, now);
        }
        if polled.eof && self.eof_since.is_none() {
            self.eof_since = Some(now);
        }
        // A flicked candidate bar glides on, stopping at its ends.
        if let Some(fling) = self.candidate_fling {
            let (x, done) = fling.at(now);
            let held = x.clamp(0.0, self.candidate_scroll_max());
            if held.round() as i32 != self.pinyin.scroll {
                self.pinyin.scroll = held.round() as i32;
                self.dirty = true;
            }
            if done || (held - x).abs() > 0.5 {
                self.candidate_fling = None;
            }
        }
        // A held backspace repeats.
        if self.pressed == Some(Cap::Backspace) && now.saturating_sub(self.key_down_at) >= REPEAT_DELAY_MS && now.saturating_sub(self.last_repeat_at) >= REPEAT_EVERY_MS {
            self.last_repeat_at = now;
            self.cap(Cap::Backspace);
        }
        if let Some(code) = polled.exited {
            if self.closing_since.is_some() {
                return Outcome::Closed;
            }
            let how = match (code, polled.exited_signal) {
                (Some(code), _) => self.lang.among(format!("退出码 {code}"), format!("結束碼 {code}"), format!("exit code {code}")),
                (None, Some(sig)) => {
                    let name = match sig { 6 => "SIGABRT", 9 => "SIGKILL", 11 => "SIGSEGV", 15 => "SIGTERM", _ => "signal" };
                    self.lang.among(format!("信号 {sig} {name}"), format!("訊號 {sig} {name}"), format!("signal {sig} {name}"))
                }
                (None, None) => self.lang.pick(tri("被信号结束", "被訊號結束", "ended by a signal")).to_string(),
            };
            return Outcome::Crashed(self.crash_words(&how));
        }
        if let Some(since) = self.closing_since
            && now.saturating_sub(since) >= QUIT_GRACE_MS
        {
            self.session.kill_group_why("quit-grace-expired");
            return Outcome::Closed;
        }
        if self.closing_since.is_none() {
            if let Some(since) = self.eof_since
                && now.saturating_sub(since) >= EOF_GRACE_MS
            {
                self.session.kill_group_why("event-eof-grace-expired");
                let how = self.lang.pick(tri("事件通道已关闭", "事件通道已關閉", "the event channel closed")).to_string();
                return Outcome::Crashed(self.crash_words(&how));
            }
            if !self.session.state.ready && self.session.frame.is_none() && self.started.elapsed().as_millis() as u64 >= READY_TIMEOUT_MS {
                self.session.kill_group_why("ready-timeout");
                let how = self.lang.pick(tri("启动超时，没有画面", "啟動逾時，沒有畫面", "it did not start in time and showed nothing")).to_string();
                return Outcome::Crashed(self.crash_words(&how));
            }
        }
        if self.closing_since.is_none() && self.session.heartbeat_stale(std::time::Duration::from_secs(20)) {
            self.session.append_log("[skyward] browser heartbeat stale >20s; launcher main loop stalled, ending session cleanly");
            self.session.kill_group_why("heartbeat-stale");
            let how = self.lang.pick(tri("进程无响应（心跳停止）", "進程無響應（心跳停止）", "the process stopped responding (heartbeat lost)")).to_string();
            return Outcome::Crashed(self.crash_words(&how));
        }
        Outcome::Standing
    }

    fn crash_words(&self, how: &str) -> String {
        let log = self.session.log_path.display();
        self.lang.among(
            format!("浏览器进程已结束（{how}）。\n日志：{log}"),
            format!("瀏覽器進程已結束（{how}）。\n日誌：{log}"),
            format!("The browser process ended ({how}).\nLog: {log}"),
        )
    }

    // -----------------------------------------------------------------
    // Touch.

    /// A touch at `at` (monotonic ms). Gives whether the motor
    /// should click: a chrome button taken, a key pressed.
    pub fn touch(&mut self, touch: Touch, at: u64) -> bool {
        self.chrome_stale = true;
        match touch {
            Touch::Down(id, x, y) => {
                // The sheet takes every finger while it stands.
                if self.sheet_open {
                    self.finger = Finger::Sheet { x, y };
                    return false;
                }
                // A second finger on the page starts a pinch
                // where pinch is on: the page touch is
                // cancelled first, so the page never sees two
                // fingers fight over one touch id — that fight
                // was the flicker, and no zoom ever came of it
                // because every move went to the page as a
                // scroll jump instead.
                if self.prefs.pinch
                    && matches!(self.finger, Finger::Viewport | Finger::Pan { .. })
                    && self.primary_id.is_some_and(|primary| primary != id)
                    && self.layout.hit(x, y) == Hit::Viewport
                    && self.keyboard.is_none()
                {
                    if self.finger == Finger::Viewport && self.pending_touch.take().is_none() {
                        let (px, py) = self.primary_pos;
                        self.viewport_touch(TouchPhase::Cancel, px, py, at);
                    }
                    let a = self.primary_pos;
                    self.pinch = Some(PinchState {
                        a_id: self.primary_id.unwrap(),
                        b_id: id,
                        a,
                        b: (x, y),
                        start_dist: dist(a, (x, y)).max(1.0),
                        start_scale: self.view_scale,
                        start_center: ((a.0 + x) / 2.0, (a.1 + y) / 2.0 - self.layout.viewport_y),
                        start_o: (self.view_ox, self.view_oy),
                    });
                    self.finger = Finger::Pinch;
                    self.dirty = true;
                    return false;
                }
                if self.pinch.is_some() {
                    return false;
                }
                self.primary_id = Some(id);
                self.primary_pos = (x, y);
                self.down(x, y, at)
            }
            Touch::Move(id, x, y) => {
                if let Some(pinch) = &mut self.pinch {
                    if id == pinch.a_id {
                        pinch.a = (x, y);
                    } else if id == pinch.b_id {
                        pinch.b = (x, y);
                    } else {
                        return false;
                    }
                    let pinch = *pinch;
                    let (scale, ox, oy) = pinch_transform(&pinch, self.layout.w as f32, self.layout.viewport_h as f32, self.layout.viewport_y);
                    self.view_scale = scale;
                    self.view_ox = ox;
                    self.view_oy = oy;
                    self.dirty = true;
                    return false;
                }
                if self.primary_id.is_some_and(|primary| primary != id) {
                    return false;
                }
                self.primary_pos = (x, y);
                self.moved(x, y, at);
                false
            }
            Touch::Up(id) => {
                if let Some(pinch) = self.pinch {
                    if id == pinch.a_id || id == pinch.b_id {
                        // The zoom stands as pinched; the
                        // finger still down is ignored until
                        // it lifts, so it cannot jump the page.
                        self.pinch = None;
                        self.finger = Finger::Ignored;
                        self.primary_id = None;
                        if self.view_scale < 1.01 {
                            self.view_scale = 1.0;
                            self.view_ox = 0.0;
                            self.view_oy = 0.0;
                        }
                        self.dirty = true;
                    }
                    return false;
                }
                if self.primary_id.is_some_and(|primary| primary != id) {
                    return false;
                }
                self.primary_id = None;
                self.up(at)
            }
        }
    }

    fn down(&mut self, x: f32, y: f32, at: u64) -> bool {
        self.last_pos = (x, y);
        if self.closing_since.is_some() {
            self.finger = Finger::Ignored;
            return false;
        }
        let layout = self.layout;
        // The bottom edge is the exit gesture's, keyboard or
        // not: it stands under the keys' own bottom padding.
        if y >= layout.h as f32 - layout.dp(BOTTOM_EDGE_DP) {
            self.finger = Finger::EdgeBottom { start_y: y };
            return false;
        }
        if self.keyboard.is_some() {
            let kb_top = layout.h as f32 - self.keyboard_h();
            if y >= kb_top + layout.dp(CANDIDATE_DP) {
                self.finger = Finger::Keyboard;
                if let Some(cap) = self.key_at(x, y) {
                    self.pressed = Some(cap);
                    self.key_down_at = at;
                    self.last_repeat_at = at;
                    self.cap(cap);
                    self.dirty = true;
                    return true;
                }
                return false;
            }
            if y >= kb_top {
                self.candidate_fling = None;
                self.finger = Finger::Candidate {
                    start_x: x,
                    start_scroll: self.pinyin.scroll,
                    moved: false,
                    last_x: x,
                    last_at: at,
                    vel: 0.0,
                };
                return false;
            }
        }
        match layout.hit(x, y) {
            Hit::Button(which) => {
                self.finger = Finger::Button(which);
                self.button_pressed = Some(which);
                self.dirty = true;
                false
            }
            Hit::UrlBar => {
                self.finger = Finger::UrlBar;
                false
            }
            Hit::Viewport => {
                // A side edge begins a swipe back; a tap there
                // is still the page's, sent when it lifts
                // without travelling.
                let edge = layout.dp(SIDE_EDGE_DP);
                if x < edge || x > layout.w as f32 - edge {
                    self.finger = Finger::EdgeSide { left: x < edge, start_x: x, x, y };
                    return false;
                }
                if self.view_scale > 1.01 {
                    self.finger = Finger::Pan { start_x: x, start_y: y, last_x: x, last_y: y, moved: false };
                    return false;
                }
                self.finger = Finger::Viewport;
                // Held back within the tap slop (see
                // `pending_touch`): a tap must reach the page
                // as a click, not as a jitter scroll.
                self.pending_touch = Some((x, y, at));
                false
            }
            Hit::Status | Hit::Title => {
                self.finger = Finger::Ignored;
                false
            }
        }
    }

    fn moved(&mut self, x: f32, y: f32, at: u64) {
        self.last_pos = (x, y);
        match self.finger {
            Finger::Viewport => {
                if let Some((dx, dy, _)) = self.pending_touch {
                    if dist((dx, dy), (x, y)) <= self.layout.dp(6.0) {
                        return;
                    }
                    self.pending_touch = None;
                    self.viewport_touch(TouchPhase::Down, dx, dy, at);
                }
                self.viewport_touch(TouchPhase::Move, x, y, at)
            }
            Finger::Pan { start_x, start_y, last_x, last_y, moved } => {
                let moved = moved || dist((start_x, start_y), (x, y)) > self.layout.dp(8.0);
                if moved {
                    self.view_ox += x - last_x;
                    self.view_oy += y - last_y;
                    let (ox, oy) = clamp_offset(self.view_scale, self.view_ox, self.view_oy, self.layout.w as f32, self.layout.viewport_h as f32);
                    self.view_ox = ox;
                    self.view_oy = oy;
                    self.dirty = true;
                }
                self.finger = Finger::Pan { start_x, start_y, last_x: x, last_y: y, moved };
            }
            Finger::EdgeBottom { start_y } => {
                if start_y - y >= self.layout.dp(SWIPE_DP) {
                    self.finger = Finger::Ignored;
                    self.close(at);
                }
            }
            Finger::EdgeSide { left, start_x, x: down_x, y: down_y } => {
                let travel = if left { x - start_x } else { start_x - x };
                if travel >= self.layout.dp(SWIPE_DP) {
                    self.finger = Finger::Ignored;
                    // Back where the page can go back, out of
                    // the browser where it cannot: the pages'
                    // edge swipe, one level further.
                    if self.keyboard.is_some() {
                        self.url_edit = None;
                        self.set_keyboard(None);
                    } else if self.session.state.can_back {
                        self.session.send(Cmd::Back);
                        self.dirty = true;
                    } else {
                        self.close(at);
                    }
                } else if travel.abs() > self.layout.dp(8.0) && self.finger != Finger::Viewport {
                    // Travelling, but not as a swipe back: it
                    // was the page's after all — a scroll
                    // starting at the edge. Hand it over whole.
                    self.finger = Finger::Viewport;
                    self.viewport_touch(TouchPhase::Down, down_x, down_y, at);
                    self.viewport_touch(TouchPhase::Move, x, y, at);
                }
            }
            Finger::Candidate { start_x, start_scroll, last_x, last_at, vel, .. } => {
                let dx = start_x - x;
                if dx.abs() > self.layout.dp(6.0) {
                    // Scroll speed, smoothed, for the glide on lift:
                    // the finger moving left scrolls candidates on.
                    let dt = at.saturating_sub(last_at).max(1) as f32 / 1000.0;
                    let vel = vel * 0.6 + ((last_x - x) / dt) * 0.4;
                    self.finger = Finger::Candidate {
                        start_x,
                        start_scroll,
                        moved: true,
                        last_x: x,
                        last_at: at,
                        vel,
                    };
                    let max = self.candidate_scroll_max();
                    self.pinyin.scroll = (start_scroll as f32 + dx).clamp(0.0, max) as i32;
                    self.dirty = true;
                }
            }
            Finger::Keyboard => {
                // Sliding off a key lets it go; sliding onto
                // another does not press it — keys answer the
                // finger that came down on them.
                if let Some(cap) = self.pressed
                    && self.key_at(x, y) != Some(cap)
                {
                    self.pressed = None;
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    fn up(&mut self, at: u64) -> bool {
        let (x, y) = self.last_pos;
        let finger = std::mem::replace(&mut self.finger, Finger::Idle);
        match finger {
            Finger::Viewport => {
                if let Some((dx, dy, _)) = self.pending_touch.take() {
                    // A tap whole: down and up at the point
                    // touched, no jitter between them.
                    self.viewport_touch(TouchPhase::Down, dx, dy, at);
                    self.viewport_touch(TouchPhase::Up, dx, dy, at);
                } else {
                    self.viewport_touch(TouchPhase::Up, x, y, at);
                }
                false
            }
            Finger::Pan { start_x, start_y, moved, .. } => {
                if !moved {
                    // A tap on the zoomed page, mapped through
                    // the zoom to the frame point it shows.
                    self.viewport_touch(TouchPhase::Down, start_x, start_y, at);
                    self.viewport_touch(TouchPhase::Up, start_x, start_y, at);
                }
                false
            }
            Finger::Sheet { x: down_x, y: down_y } => self.sheet_tap(down_x, down_y),
            Finger::Pinch => false,
            Finger::EdgeSide { x: down_x, y: down_y, .. } => {
                // A tap at the edge is the page's.
                self.viewport_touch(TouchPhase::Down, down_x, down_y, at);
                self.viewport_touch(TouchPhase::Up, down_x, down_y, at);
                false
            }
            Finger::Button(which) => {
                self.button_pressed = None;
                self.dirty = true;
                if self.layout.hit(x, y) == Hit::Button(which) {
                    return self.button(which, at);
                }
                false
            }
            Finger::UrlBar => {
                if self.layout.hit(x, y) == Hit::UrlBar {
                    self.edit_url();
                    return true;
                }
                false
            }
            Finger::Keyboard => {
                self.pressed = None;
                self.dirty = true;
                false
            }
            Finger::Candidate { moved, vel, last_at, .. } => {
                if moved
                    && at.saturating_sub(last_at) <= 40
                    && vel.abs() >= self.layout.dp(50.0)
                {
                    // Lifted still moving: the candidates glide on
                    // and stop at either end, ticked in `poll`.
                    let vel = vel.clamp(-self.layout.dp(8000.0), self.layout.dp(8000.0));
                    self.candidate_fling = Some(Fling::new(
                        at,
                        self.pinyin.scroll as f32,
                        vel,
                        self.layout.px_per_dp * 160.0,
                    ));
                }
                if !moved {
                    self.candidate_at(x, y);
                }
                false
            }
            Finger::EdgeBottom { .. } | Finger::Ignored | Finger::Idle => false,
        }
    }

    /// A touch into the page, viewport-local. Tapping the page
    /// while editing the address puts the editing away first;
    /// whether the keyboard then stays is the page focus's to
    /// say, through its FOCUS event.
    fn viewport_touch(&mut self, phase: TouchPhase, x: f32, y: f32, at: u64) {
        if phase == TouchPhase::Down && self.url_edit.is_some() {
            self.url_edit = None;
            if self.keyboard == Some(Target::Url) {
                self.set_keyboard(None);
            }
        }
        // Through the visual zoom: the frame point under the
        // finger, which at scale 1 is the viewport point.
        let fx = (x - self.view_ox) / self.view_scale;
        let fy = (y - self.layout.viewport_y - self.view_oy) / self.view_scale + self.layout.viewport_y;
        let (vx, vy) = self.layout.viewport_xy(fx, fy, self.told_h);
        self.session.send(Cmd::Touch { phase, id: 0, x: vx, y: vy, time_ms: at });
    }

    fn button(&mut self, which: usize, at: u64) -> bool {
        let state = &self.session.state;
        match which {
            0 if state.can_back => {
                self.session.send(Cmd::Back);
            }
            1 if state.can_forward => {
                self.session.send(Cmd::Forward);
            }
            2 => {
                if state.loading {
                    self.session.send(Cmd::Stop);
                } else {
                    self.session.send(Cmd::Reload);
                }
            }
            3 => {
                self.close(at);
            }
            4 => {
                self.sheet_open = !self.sheet_open;
                if !self.sheet_open && self.restart_pending {
                    self.restart_pending = false;
                    self.restart = true;
                }
            }
            _ => return false,
        }
        self.dirty = true;
        true
    }

    /// The settings sheet's rectangle: four rows at the
    /// panel's foot.
    fn sheet_rect(&self) -> (f32, f32, f32, f32) {
        let h = self.layout.dp(64.0 * 4.0 + 16.0);
        (0.0, self.layout.h as f32 - h, self.layout.w as f32, h)
    }

    fn close_sheet(&mut self) {
        self.sheet_open = false;
        if self.restart_pending {
            self.restart_pending = false;
            self.restart = true;
        }
        self.dirty = true;
        self.chrome_stale = true;
    }

    /// A tap on the sheet (or outside it, which closes it).
    /// Zoom and desktop choices stand in the sheet until it
    /// closes, then the session relaunches on the same page
    /// with them; pinch applies at once.
    fn sheet_tap(&mut self, x: f32, y: f32) -> bool {
        let (sx, sy, sw, _sh) = self.sheet_rect();
        self.dirty = true;
        self.chrome_stale = true;
        if y < sy {
            self.close_sheet();
            return false;
        }
        let row = ((y - sy - self.layout.dp(8.0)) / self.layout.dp(64.0)) as usize;
        let _ = sx;
        match row {
            0 => {
                // Default zoom: − value + at the row's right.
                let at = ZOOM_STEPS.iter().position(|&z| z == self.prefs.zoom_percent).unwrap_or(2);
                let next = if x > sw * 0.85 {
                    ZOOM_STEPS[(at + 1).min(ZOOM_STEPS.len() - 1)]
                } else if x > sw * 0.55 && x <= sw * 0.70 {
                    ZOOM_STEPS[at.saturating_sub(1)]
                } else {
                    return false;
                };
                if next != self.prefs.zoom_percent {
                    self.prefs.zoom_percent = next;
                    self.prefs_dirty = true;
                    self.restart_pending = true;
                }
                true
            }
            1 => {
                self.prefs.pinch = !self.prefs.pinch;
                self.prefs_dirty = true;
                true
            }
            2 => {
                self.prefs.desktop = !self.prefs.desktop;
                self.prefs_dirty = true;
                self.restart_pending = true;
                true
            }
            _ => {
                self.close_sheet();
                false
            }
        }
    }

    fn edit_url(&mut self) {
        if self.url_edit.is_some() {
            // An edit the hide key left standing: the keys come
            // back to the text as it was, not to the address whole.
            self.set_keyboard(Some(Target::Url));
            self.dirty = true;
            return;
        }
        let uri = &self.session.state.uri;
        self.url_edit = Some(if uri.ends_with("/start.html") { String::new() } else { uri.clone() });
        self.url_fresh = true;
        self.set_keyboard(Some(Target::Url));
        self.dirty = true;
    }

    fn key_at(&self, x: f32, y: f32) -> Option<Cap> {
        self.key_rects.iter().find(|(rect, _)| rect.contains(x, y)).map(|(_, cap)| *cap)
    }

    fn candidate_at(&mut self, x: f32, y: f32) {
        let Some((_, candidate)) = self.candidate_rects.iter().find(|(rect, _)| rect.contains(x, y)) else {
            return;
        };
        let text = match candidate {
            Candidate::Phrase => self.pinyin.take_phrase(),
            Candidate::Word(at) => self.pinyin.take_candidate_at(*at),
            Candidate::Char(ch) => Some(self.pinyin.take_candidate(*ch).to_string()),
        };
        if let Some(text) = text {
            self.insert(&text);
        }
        self.dirty = true;
    }

    fn candidate_scroll_max(&self) -> f32 {
        // The chips as last drawn run to this x; what stands
        // past the panel's edge is how far they may slide.
        let right = self.candidate_rects.iter().map(|(rect, _)| rect.x + rect.w + self.pinyin.scroll as f32).fold(0.0f32, f32::max);
        (right - self.layout.w as f32 + self.layout.dp(12.0)).max(0.0)
    }

    // -----------------------------------------------------------------
    // Keys and text.

    /// Committed text to the keyboard's target.
    fn insert(&mut self, text: &str) {
        match self.keyboard {
            Some(Target::Url) => {
                if let Some(edit) = &mut self.url_edit {
                    if self.url_fresh {
                        *edit = text.to_string();
                        self.url_fresh = false;
                    } else {
                        edit.push_str(text);
                    }
                }
            }
            Some(Target::Page) => {
                self.session.send(Cmd::Insert(text.to_string()));
            }
            None => {}
        }
        self.dirty = true;
    }

    fn backspace(&mut self) {
        match self.keyboard {
            Some(Target::Url) => {
                if let Some(edit) = &mut self.url_edit {
                    if self.url_fresh {
                        edit.clear();
                        self.url_fresh = false;
                    } else {
                        edit.pop();
                    }
                }
            }
            Some(Target::Page) => {
                self.session.send(Cmd::Key(NamedKey::Backspace));
            }
            None => {}
        }
        self.dirty = true;
    }

    fn enter(&mut self) {
        match self.keyboard {
            Some(Target::Url) => {
                if let Some(edit) = self.url_edit.take()
                    && let Some(url) = normalize_url(&edit)
                {
                    self.session.state.loading = true;
                    self.session.state.progress_permille = 0;
                    self.session.send(Cmd::Load(mobile_url(&url, self.prefs.desktop)));
                }
                self.set_keyboard(None);
            }
            Some(Target::Page) => {
                // Enter submits the form; the keyboard goes
                // with it. Where the field keeps focus and the
                // launcher says so again, FOCUS brings it back.
                self.session.send(Cmd::Key(NamedKey::Enter));
                self.set_keyboard(None);
            }
            None => {}
        }
        self.dirty = true;
    }

    /// One keyboard cap, as the pages' own typing handles it:
    /// pinyin first where it is on, the language key toggling
    /// it (committing the buffer as Latin on the way off), the
    /// rest straight to the target.
    fn cap(&mut self, cap: Cap) {
        if cap == Cap::Hide {
            // The hide key puts the keyboard and candidate bar
            // away; `set_keyboard` tells the launcher the full
            // viewport height again, so the page reflows whole.
            // An address being edited stays as typed, caret and
            // all: tapping the address pill brings the keys back
            // to it. A page field brings them back through its
            // FOCUS event when tapped again.
            self.set_keyboard(None);
            self.dirty = true;
            return;
        }
        if cap == Cap::Lang {
            if self.pinyin.enabled {
                let raw = self.pinyin.take_raw();
                self.pinyin.enabled = false;
                if !raw.is_empty() {
                    self.insert(&raw);
                }
            } else {
                self.pinyin.enabled = true;
            }
            self.dirty = true;
            return;
        }
        if self.pinyin.enabled {
            match pinyin::pinyin_key(&mut self.pinyin, cap, self.layer) {
                PinyinKey::Buffered => {
                    self.dirty = true;
                    return;
                }
                PinyinKey::Insert(text) => {
                    self.insert(&text);
                    // A digit or symbol that committed a
                    // candidate still goes in itself, after it.
                    if let Cap::Char(ch) = cap
                        && !matches!(self.layer, Layer::Letters | Layer::Shifted)
                    {
                        self.insert(&ch.to_string());
                    }
                    self.dirty = true;
                    return;
                }
                PinyinKey::Pass => {}
            }
        }
        match cap {
            Cap::Char(ch) => {
                let ch = if self.layer == Layer::Shifted { ch.to_ascii_uppercase() } else { ch };
                self.insert(&ch.to_string());
                if self.layer == Layer::Shifted {
                    self.layer = Layer::Letters;
                }
            }
            Cap::Space => self.insert(" "),
            Cap::Backspace => self.backspace(),
            Cap::Enter => self.enter(),
            Cap::Shift => {
                self.layer = if self.layer == Layer::Shifted { Layer::Letters } else { Layer::Shifted };
            }
            Cap::Show(layer) => self.layer = layer,
            Cap::Lang | Cap::Hide => unreachable!("handled above"),
        }
        self.dirty = true;
    }

    // -----------------------------------------------------------------
    // Drawing.

    /// Draw the whole panel: status bar live from `bar`, the
    /// chrome, the snapshot in the viewport, and the keyboard
    /// with its candidate bar where it stands.
    pub fn draw(&mut self, canvas: &mut Canvas, theme: &Theme, fonts: &Fonts, bar: &Bar, toast: Option<&str>, now: u64) {
        let draw_began = Instant::now();
        self.dirty = false;
        let layout = self.layout;
        let w = layout.w as f32;
        // Where a frame stands it covers the viewport whole —
        // scaled to it where the readback came smaller — and
        // the chrome fill below covers the rest of the panel,
        // so the full-panel clear and the white viewport fill
        // (two whole-screen fills a present) are skipped: the
        // blit is the only full-frame copy. They stand where
        // no frame does, under the loading words.
        let mut blit_ms = 0.0;
        if self.session.frame.is_none() {
            canvas.clear(theme.pal.bg);
            canvas.fill_rect(0.0, layout.viewport_y, w, layout.viewport_h as f32, Rgba::rgb(255, 255, 255));
        }
        // The viewport first, so chrome and keyboard stand over
        // its edges where they meet.
        match &self.session.frame {
            Some(frame) => {
                // The frame fills the viewport's width, its
                // height by its own aspect: a scaled-down
                // readback (810x1440) upscales to the whole
                // 1080x1920 viewport, a keyboard-shortened
                // frame (1080x1044, or its scaled twin) stands
                // at its own height above the keys, and a
                // taller frame crops at the panel's foot as it
                // always did. Aspect is preserved either way,
                // so touches land where the page shows.
                let view_h = ((layout.w as u64 * frame.h as u64 + frame.w as u64 / 2) / frame.w.max(1) as u64) as u32;
                if view_h < layout.viewport_h {
                    // The band under a short frame is no
                    // frame's: paint it, or the last frame's
                    // foot would stand there stale. (The
                    // keyboard covers most of it where it
                    // stands; it is drawn after either way.)
                    canvas.fill_rect(0.0, layout.viewport_y + view_h as f32, w, (layout.viewport_h - view_h) as f32, Rgba::rgb(255, 255, 255));
                }
                let began = Instant::now();
                // Through the visual zoom: the frame scaled
                // and offset, clipped by the panel; chrome
                // drawn after covers what spills over it.
                let dst_w = (layout.w as f32 * self.view_scale).round() as u32;
                let dst_h = (view_h as f32 * self.view_scale).round() as u32;
                frame.blit_rgba_scaled(
                    &mut canvas.data,
                    layout.w,
                    layout.h,
                    self.view_ox.round() as i32,
                    (layout.viewport_y + self.view_oy).round() as i32,
                    dst_w,
                    dst_h,
                );
                blit_ms = began.elapsed().as_secs_f64() * 1000.0;
            }
            None => {
                let text = if let Some(error) = &self.session.state.error {
                    error.clone()
                } else if self.session.state.ready {
                    self.lang.pick(tri("正在加载…", "正在載入…", "Loading…")).to_string()
                } else {
                    self.lang.pick(tri("浏览器启动中…", "瀏覽器啟動中…", "The browser is starting…")).to_string()
                };
                canvas.text_center(&fonts.body, &text, w / 2.0, layout.viewport_y + layout.viewport_h as f32 / 3.0, layout.dp(19.0), theme.pal.subtitle);
            }
        }
        // A frame-only present at scale 1: the chrome stands
        // as last drawn (nothing it shows changed), so only
        // the live status bar is redrawn over the blit.
        // Zoomed, the blit spills over the chrome and the
        // whole chrome is drawn again below.
        if self.session.frame.is_some()
            && !self.chrome_stale
            && !self.sheet_open
            && toast.is_none()
            && self.keyboard.is_none()
            && self.url_edit.is_none()
            && self.view_scale == 1.0
            && self.view_oy == 0.0
        {
            // Clear the status band first: its icons and text are
            // alpha-blended, so drawing over the last present every
            // frame (up to 60 a second while a page scrolls or a
            // video plays) piles the ink up black and leaves the old
            // clock, traffic and battery standing as ghosts under
            // the new. The full path clears the whole chrome; the
            // frame-only path must clear at least this band.
            canvas.fill_rect(0.0, 0.0, w, layout.status_h, theme.pal.bg);
            widgets::status_bar(canvas, theme, fonts, bar, theme.pal.status, false);
            self.presented(now, blit_ms, draw_began.elapsed().as_secs_f64() * 1000.0, false);
            return;
        }
        self.chrome_stale = false;
        // Chrome: its own ground, a hairline under it, the
        // loading progress along its foot.
        canvas.fill_rect(0.0, 0.0, w, layout.viewport_y, theme.pal.bg);
        canvas.fill_rect(0.0, layout.viewport_y - layout.dp(0.5), w, layout.dp(0.5), theme.pal.hairline);
        let state = self.session.state.clone();
        for which in 0..5 {
            self.draw_button(canvas, theme, which, &state);
        }
        // The title, between reload and close.
        let (tx, ty, tw, th) = layout.title_rect();
        let title = if state.title.is_empty() {
            self.lang.pick(tri("浏览器", "瀏覽器", "Browser")).to_string()
        } else {
            state.title.clone()
        };
        canvas.text_vc(&fonts.heading, &title, tx + layout.dp(4.0), ty + th / 2.0, layout.dp(19.0), theme.pal.text, Some((tw - layout.dp(8.0)).max(0.0)));
        // The address pill.
        let (ux, uy, uw, uh) = layout.url_rect();
        canvas.fill_round_rect(ux, uy, uw, uh, uh / 2.0, theme.pal.search);
        let (shown, ink) = match &self.url_edit {
            Some(edit) if !edit.is_empty() => (edit.clone(), theme.pal.text),
            Some(_) => (self.lang.pick(tri("输入网址或搜索", "輸入網址或搜尋", "Enter an address or search")).to_string(), theme.pal.placeholder),
            None if state.uri.ends_with("/start.html") || state.uri.is_empty() => (self.lang.pick(tri("输入网址或搜索", "輸入網址或搜尋", "Enter an address or search")).to_string(), theme.pal.placeholder),
            None => (state.uri.clone(), theme.pal.text),
        };
        let text_x = ux + layout.dp(22.0);
        let room = (uw - layout.dp(44.0)).max(0.0);
        // Editing shows the tail, where the caret stands; a
        // settled address shows its head, where the host is.
        let shown = if self.url_edit.is_some() {
            tail_fitting(canvas, fonts, &shown, layout.dp(18.0), room)
        } else {
            shown
        };
        let end = canvas.text_vc(&fonts.body, &shown, text_x, uy + uh / 2.0, layout.dp(18.0), ink, Some(room));
        if self.url_edit.is_some() && self.caret_phase {
            let cx = if self.url_fresh { text_x } else { end + layout.dp(2.0) };
            canvas.fill_rect(cx, uy + uh / 2.0 - layout.dp(12.0), layout.dp(2.0), layout.dp(24.0), theme.pal.accent);
        }
        if state.loading {
            let share = (state.progress_permille as f32 / 1000.0).clamp(0.05, 1.0);
            canvas.fill_rect(0.0, layout.viewport_y - layout.dp(3.0), w * share, layout.dp(3.0), theme.pal.accent);
        }
        // An error the page reported, over the viewport's head.
        if let Some(error) = &state.error
            && self.session.frame.is_some()
        {
            let eh = layout.dp(46.0);
            canvas.fill_rect(0.0, layout.viewport_y, w, eh, theme.pal.danger_soft);
            canvas.text_vc(&fonts.body, error, layout.dp(16.0), layout.viewport_y + eh / 2.0, layout.dp(16.0), theme.pal.danger, Some(w - layout.dp(32.0)));
        }
        // The status bar, live: the loop redraws this whole
        // canvas whenever the clock or a reading changes, frame
        // or no frame.
        widgets::status_bar(canvas, theme, fonts, bar, theme.pal.status, false);
        if self.keyboard.is_some() {
            self.draw_keyboard(canvas, theme, fonts);
        }
        if self.sheet_open {
            self.draw_sheet(canvas, theme, fonts);
        }
        if let Some(text) = toast {
            widgets::toast(canvas, theme, fonts, text, None);
        }
        if self.keyboard.is_none() {
            self.key_rects.clear();
            self.candidate_rects.clear();
        }
        self.presented(now, blit_ms, draw_began.elapsed().as_secs_f64() * 1000.0, true);
    }

    /// A draw has presented the canvas: where it carried a
    /// frame not yet shown, that present counts, the next
    /// slot is set on the fixed grid, and the timing line is
    /// due every [`LOG_EVERY_PRESENTS`] presents. A draw for
    /// the chrome alone — a key press, the clock turning —
    /// re-blits the standing frame but moves no slot, so
    /// input stays immediate without pulling the frame
    /// cadence off its grid. A grid fallen behind (a slow
    /// turn, a page that stalled) resyncs to now rather than
    /// bursting the presents it missed.
    fn presented(&mut self, now: u64, blit_ms: f64, draw_ms: f64, chrome: bool) {
        if !self.frame_pending {
            return;
        }
        self.frame_pending = false;
        let now_us = now.saturating_mul(1000);
        self.next_present_us = if PRESENT_GRID { present_slot(self.next_present_us, now_us) } else { 0 };
        self.presents += 1;
        if self.log_presents == 0 {
            self.log_window_start_ms = now;
        }
        self.log_presents += 1;
        self.log_read_ms += self.pending_read_ms;
        self.log_read_peak_ms = self.log_read_peak_ms.max(self.pending_read_ms);
        self.log_blit_ms += blit_ms;
        self.log_blit_peak_ms = self.log_blit_peak_ms.max(blit_ms);
        self.log_draw_ms += draw_ms;
        self.log_draw_peak_ms = self.log_draw_peak_ms.max(draw_ms);
        if chrome {
            self.log_chrome += 1;
        }
        match self.pending_kind {
            FrameKind::Full => self.log_full += 1,
            FrameKind::Delta => self.log_delta += 1,
            FrameKind::Ppm => self.log_ppm += 1,
        }
        self.log_bytes += self.pending_bytes;
        if self.last_present_ms > 0 && now > self.last_present_ms {
            let gap = (now - self.last_present_ms) as f64;
            self.log_gap_ms += gap;
            self.log_gap_peak_ms = self.log_gap_peak_ms.max(gap);
            self.log_gaps += 1;
        }
        self.last_present_ms = now;
        if let Some(age) = self.pending_age_ms {
            // Age as read already includes the read itself
            // (mtime to read-complete); what is left of it is
            // how long the frame stood unread, which is the
            // queueing the grid and the loop are answerable
            // for, apart from the read's own cost.
            let wait = (age - self.pending_read_ms).max(0.0);
            self.log_wait_ms += wait;
            self.log_wait_peak_ms = self.log_wait_peak_ms.max(wait);
            let age = age + now.saturating_sub(self.pending_read_at) as f64;
            self.log_age_ms += age;
            self.log_age_peak_ms = self.log_age_peak_ms.max(age);
            self.log_aged += 1;
        }
        if self.log_presents < LOG_EVERY_PRESENTS {
            return;
        }
        let n = self.log_presents as f64;
        let (frame_w, frame_h) = self.session.frame.as_ref().map_or((0, 0), |f| (f.w, f.h));
        let line = format!(
            "browser present-skyward presents={} presented_fps={:.1} read_ms={:.2}/{:.2} blit_ms={:.2}/{:.2} age_ms={} coalesced={} retries={} frame={}x{} viewport={}x{} gap_ms={:.1}/{:.1} wait_ms={} draw_ms={:.2}/{:.2} early={} chrome={} kinds={}/{}/{} bytes_kib={} grid={}",
            self.presents,
            if now > self.log_window_start_ms { (self.log_presents.saturating_sub(1)) as f64 * 1000.0 / (now - self.log_window_start_ms) as f64 } else { 0.0 },
            self.log_read_ms / n,
            self.log_read_peak_ms,
            self.log_blit_ms / n,
            self.log_blit_peak_ms,
            if self.log_aged > 0 {
                format!("{:.1}/{:.1}", self.log_age_ms / self.log_aged as f64, self.log_age_peak_ms)
            } else {
                "unknown".to_string()
            },
            self.log_coalesced,
            self.log_retries,
            frame_w,
            frame_h,
            self.layout.w,
            self.layout.viewport_h,
            if self.log_gaps > 0 { self.log_gap_ms / self.log_gaps as f64 } else { 0.0 },
            self.log_gap_peak_ms,
            if self.log_aged > 0 {
                format!("{:.1}/{:.1}", self.log_wait_ms / self.log_aged as f64, self.log_wait_peak_ms)
            } else {
                "unknown".to_string()
            },
            self.log_draw_ms / n,
            self.log_draw_peak_ms,
            self.log_early,
            self.log_chrome,
            self.log_full,
            self.log_delta,
            self.log_ppm,
            self.log_bytes / self.log_presents.max(1) / 1024,
            if PRESENT_GRID { "on" } else { "off" },
        );
        eprintln!("{line}");
        let _ = skyward_sys::kmsg(&line);
        self.log_presents = 0;
        self.log_read_ms = 0.0;
        self.log_read_peak_ms = 0.0;
        self.log_blit_ms = 0.0;
        self.log_blit_peak_ms = 0.0;
        self.log_age_ms = 0.0;
        self.log_age_peak_ms = 0.0;
        self.log_aged = 0;
        self.log_coalesced = 0;
        self.log_retries = 0;
        self.log_gap_ms = 0.0;
        self.log_gap_peak_ms = 0.0;
        self.log_gaps = 0;
        self.log_wait_ms = 0.0;
        self.log_wait_peak_ms = 0.0;
        self.log_draw_ms = 0.0;
        self.log_draw_peak_ms = 0.0;
        self.log_early = 0;
        self.log_chrome = 0;
        self.log_full = 0;
        self.log_delta = 0;
        self.log_ppm = 0;
        self.log_bytes = 0;
    }

    fn draw_button(&self, canvas: &mut Canvas, theme: &Theme, which: usize, state: &crate::wpe_browser::PageState) {
        let layout = self.layout;
        let (x, y, bw, bh) = layout.button_rect(which);
        let (cx, cy) = (x + bw / 2.0, y + bh / 2.0);
        if self.button_pressed == Some(which) {
            canvas.fill_circle(cx, cy, layout.dp(29.0), theme.pal.button_press);
        }
        let enabled = match which {
            0 => state.can_back,
            1 => state.can_forward,
            _ => true,
        };
        let ink = if enabled { theme.pal.text } else { theme.pal.chevron };
        let s = layout.dp(12.5);
        let stroke = layout.dp(2.6);
        match which {
            // Back and forward chevrons.
            0 => {
                canvas.line(cx + s * 0.6, cy - s, cx - s * 0.6, cy, stroke, ink);
                canvas.line(cx - s * 0.6, cy, cx + s * 0.6, cy + s, stroke, ink);
            }
            1 => {
                canvas.line(cx - s * 0.6, cy - s, cx + s * 0.6, cy, stroke, ink);
                canvas.line(cx + s * 0.6, cy, cx - s * 0.6, cy + s, stroke, ink);
            }
            // Reload: an arc and its arrowhead; stop while a
            // page loads: a cross.
            2 if state.loading => {
                canvas.line(cx - s * 0.7, cy - s * 0.7, cx + s * 0.7, cy + s * 0.7, stroke, ink);
                canvas.line(cx + s * 0.7, cy - s * 0.7, cx - s * 0.7, cy + s * 0.7, stroke, ink);
            }
            2 => {
                canvas.stroke_arc(cx, cy, s, -60f32.to_radians(), 300f32.to_radians(), stroke, ink);
                let (ax, ay) = (cx + s * 0.5, cy - s * 0.87);
                canvas.line(ax, ay, ax - s * 0.75, ay - s * 0.1, stroke, ink);
                canvas.line(ax, ay, ax - s * 0.1, ay + s * 0.75, stroke, ink);
            }
            // Menu: three dots.
            4 => {
                for i in -1..=1 {
                    canvas.fill_circle(cx, cy + i as f32 * layout.dp(8.5), layout.dp(3.0), ink);
                }
            }
            // Close.
            _ => {
                canvas.line(cx - s * 0.7, cy - s * 0.7, cx + s * 0.7, cy + s * 0.7, stroke, ink);
                canvas.line(cx + s * 0.7, cy - s * 0.7, cx - s * 0.7, cy + s * 0.7, stroke, ink);
            }
        }
    }

    fn draw_sheet(&self, canvas: &mut Canvas, theme: &Theme, fonts: &Fonts) {
        let layout = self.layout;
        let (sx, sy, sw, sh) = self.sheet_rect();
        canvas.fill_rect(sx, sy, sw, sh, theme.pal.card);
        canvas.fill_rect(sx, sy, sw, layout.dp(0.5), theme.pal.hairline);
        let row_h = layout.dp(64.0);
        let label = |canvas: &mut Canvas, row: usize, text: &str| {
            canvas.text_vc(&fonts.body, text, layout.dp(20.0), sy + layout.dp(8.0) + row_h * row as f32 + row_h / 2.0, layout.dp(18.0), theme.pal.text, None);
        };
        let toggle = |canvas: &mut Canvas, row: usize, on: bool| {
            let (tw, th) = (layout.dp(60.0), layout.dp(36.0));
            let x = sw - layout.dp(20.0) - tw;
            let y = sy + layout.dp(8.0) + row_h * row as f32 + (row_h - th) / 2.0;
            canvas.fill_round_rect(x, y, tw, th, th / 2.0, if on { theme.pal.accent } else { theme.pal.search });
            let knob_x = if on { x + tw - th / 2.0 } else { x + th / 2.0 };
            canvas.fill_circle(knob_x, y + th / 2.0, th / 2.0 - layout.dp(3.0), Rgba::rgb(255, 255, 255));
        };
        label(canvas, 0, self.lang.pick(tri("默认缩放", "預設縮放", "Default zoom")));
        let cy = sy + layout.dp(8.0) + row_h / 2.0;
        canvas.text_center(&fonts.heading, "−", sw * 0.625, cy, layout.dp(26.0), theme.pal.text);
        canvas.text_center(&fonts.body, &format!("{}%", self.prefs.zoom_percent), sw * 0.775, cy, layout.dp(18.0), theme.pal.text);
        canvas.text_center(&fonts.heading, "+", sw * 0.925, cy, layout.dp(26.0), theme.pal.text);
        label(canvas, 1, self.lang.pick(tri("双指缩放", "雙指縮放", "Pinch to zoom")));
        toggle(canvas, 1, self.prefs.pinch);
        label(canvas, 2, self.lang.pick(tri("桌面版网页", "桌面版網頁", "Desktop site")));
        toggle(canvas, 2, self.prefs.desktop);
        label(canvas, 3, self.lang.pick(tri("关闭", "關閉", "Close")));
    }

    fn draw_keyboard(&mut self, canvas: &mut Canvas, theme: &Theme, fonts: &Fonts) {
        let layout = self.layout;
        let kb_h = self.keyboard_h();
        let cand_h = layout.dp(CANDIDATE_DP);
        let cand_y = layout.h as f32 - kb_h;
        let kb_top = cand_y + cand_h;
        // The candidate bar, in the keyboard's own ground.
        let ground = if theme.dark { Rgba::rgb(18, 18, 18) } else { Rgba::rgb(224, 226, 231) };
        canvas.fill_rect(0.0, cand_y, layout.w as f32, cand_h, ground);
        self.candidate_rects.clear();
        if self.pinyin.enabled {
            let ink = theme.pal.text;
            let mut x = layout.dp(14.0);
            // The buffer as it segmented, so the typing shows.
            if !self.pinyin.buffer.is_empty() {
                let shown = self.pinyin.display_buffer();
                let end = canvas.text_vc(&fonts.body, &shown, x, cand_y + cand_h / 2.0, layout.dp(15.0), theme.pal.accent, Some(layout.dp(110.0)));
                x = end + layout.dp(14.0);
            }
            let scroll = self.pinyin.scroll as f32;
            let chip = |canvas: &mut Canvas, rects: &mut Vec<(Rect, Candidate)>, text: &str, candidate: Candidate, x: &mut f32| {
                let text_w = canvas.text_width(&fonts.heading, text, layout.dp(19.0));
                let chip_w = (text_w + layout.dp(28.0)).max(layout.dp(52.0));
                let rect = Rect::new(*x - scroll, cand_y + layout.dp(5.0), chip_w, cand_h - layout.dp(10.0));
                if rect.x + rect.w > 0.0 && rect.x < layout.w as f32 {
                    canvas.fill_round_rect(rect.x, rect.y, rect.w, rect.h, layout.dp(10.0), theme.pal.card);
                    canvas.text_center(&fonts.heading, text, rect.x + rect.w / 2.0, rect.y + rect.h / 2.0, layout.dp(19.0), ink);
                }
                // Every chip keeps its rect, on panel or past
                // its edge: the swipe's reach is measured from
                // them, and only a finger on the panel can
                // land in one.
                rects.push((rect, candidate));
                *x += chip_w + layout.dp(8.0);
            };
            // Ranked as the pages' bar ranks them: whole words
            // first for two or more syllables, then the first
            // syllable's common characters, twenty in the one row.
            for (at, candidate) in self.pinyin.candidate_list().into_iter().enumerate() {
                let kind = if candidate.word {
                    if at == 0 && self.pinyin.phrase().as_deref() == Some(candidate.text.as_str()) {
                        Candidate::Phrase
                    } else {
                        Candidate::Word(at)
                    }
                } else {
                    Candidate::Char(candidate.text.chars().next().unwrap_or(' '))
                };
                chip(canvas, &mut self.candidate_rects, &candidate.text, kind, &mut x);
            }
            if self.pinyin.buffer.is_empty() {
                canvas.text_vc(&fonts.body, self.lang.pick(tri("拼音输入", "拼音輸入", "Pinyin")), x, cand_y + cand_h / 2.0, layout.dp(14.0), theme.pal.subtitle, None);
            }
        } else {
            canvas.text_vc(
                &fonts.body,
                self.lang.pick(tri("英文输入，点“EN”切换拼音", "英文輸入，點「EN」切換拼音", "Letters — tap EN for pinyin")),
                layout.dp(16.0),
                cand_y + cand_h / 2.0,
                layout.dp(14.0),
                theme.pal.subtitle,
                None,
            );
        }
        let enter = match self.keyboard {
            Some(Target::Url) => self.lang.pick(tri("前往", "前往", "Go")),
            _ => self.lang.pick(tri("回车", "Enter", "Enter")),
        };
        let pressed: Vec<Cap> = self.pressed.into_iter().collect();
        self.key_rects = widgets::keyboard(canvas, theme, fonts, self.lang, kb_top, self.layer, &pressed, enter, Some(self.pinyin.enabled));
    }
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Keep a zoomed frame covering the viewport: offsets only
/// ever negative, and never past the frame's far edge.
fn clamp_offset(scale: f32, ox: f32, oy: f32, view_w: f32, view_h: f32) -> (f32, f32) {
    (
        ox.clamp(view_w - view_w * scale, 0.0),
        oy.clamp(view_h - view_h * scale, 0.0),
    )
}

/// The visual zoom a pinch stands at: scale from the
/// fingers' spread since the gesture began (1..=4), the
/// frame point that began under the fingers' centre kept
/// under their centre now, so the page zooms where the
/// fingers are and pans as they travel together.
fn pinch_transform(pinch: &PinchState, view_w: f32, view_h: f32, viewport_y: f32) -> (f32, f32, f32) {
    let scale = (pinch.start_scale * dist(pinch.a, pinch.b) / pinch.start_dist).clamp(1.0, 4.0);
    let center = ((pinch.a.0 + pinch.b.0) / 2.0, (pinch.a.1 + pinch.b.1) / 2.0 - viewport_y);
    let focus = (
        (pinch.start_center.0 - pinch.start_o.0) / pinch.start_scale,
        (pinch.start_center.1 - pinch.start_o.1) / pinch.start_scale,
    );
    let (ox, oy) = clamp_offset(scale, center.0 - focus.0 * scale, center.1 - focus.1 * scale, view_w, view_h);
    (scale, ox, oy)
}

/// The tail of `text` that fits `room`, for an address being
/// edited: the caret's end is the end that matters.
fn tail_fitting(canvas: &Canvas, fonts: &Fonts, text: &str, px: f32, room: f32) -> String {
    if canvas.text_width(&fonts.body, text, px) <= room {
        return text.to_string();
    }
    let mut tail = String::new();
    for ch in text.chars().rev() {
        let mut candidate = String::with_capacity(tail.len() + ch.len_utf8());
        candidate.push(ch);
        candidate.push_str(&tail);
        if canvas.text_width(&fonts.body, &candidate, px) > room {
            break;
        }
        tail = candidate;
    }
    tail
}

/// The next present slot after a present at `now_us` on a
/// grid whose next slot stood at `next_us`. A present that
/// kept its slot (or fell a little behind it) moves the grid
/// one period on; a stall of many periods resyncs to one
/// period from now, never a burst of catch-up presents for
/// slots already past. A present taken early for its slot —
/// the session's early read, where a frame that had already
/// waited past the early-read age is read and shown ahead of
/// the grid — leaves the slot itself standing as the next
/// one: pushing it a further period on, as this once did,
/// made the present after an early one wait up to nearly two
/// periods (the early present up to ~12 ms ahead of its slot,
/// the next gate at slot + 16.7 ms), which only another
/// early read could rescue, and during a page load, where
/// frames land sparsely, nothing rescued it. The long-run
/// rate is unchanged: early presents borrow against the
/// slot they precede, they do not mint new ones. A present
/// late for its slot but within the period likewise keeps
/// the grid's phase — the next slot is the grid's, not one
/// period from the late present: pushing it to now + period,
/// as this once did, added the loop's whole lateness (wake
/// granularity, the frame read, the blit) to every period,
/// capping the rate under 60 however fast frames landed,
/// and only early reads clawed it back.
fn present_slot(next_us: u64, now_us: u64) -> u64 {
    if now_us < next_us {
        next_us
    } else if now_us < next_us + PRESENT_EVERY_US {
        next_us + PRESENT_EVERY_US
    } else {
        now_us + PRESENT_EVERY_US
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinch_zooms_around_the_fingers_and_clamps() {
        // Fingers 200px apart at the viewport centre spread
        // to 400: scale 2, the centre frame point stays put.
        let pinch = PinchState {
            a_id: 0,
            b_id: 1,
            a: (340.0, 1440.0),
            b: (740.0, 1440.0),
            start_dist: 200.0,
            start_scale: 1.0,
            start_center: (540.0, 960.0),
            start_o: (0.0, 0.0),
        };
        let (scale, ox, oy) = pinch_transform(&pinch, 1080.0, 1920.0, 480.0);
        assert_eq!(scale, 2.0);
        assert_eq!((ox, oy), (-540.0, -960.0));
        // Pinching in past 1 stops at 1, offset home.
        let pinch = PinchState { a: (490.0, 1440.0), b: (590.0, 1440.0), ..pinch };
        assert_eq!(pinch_transform(&pinch, 1080.0, 1920.0, 480.0), (1.0, 0.0, 0.0));
        // A pan past the far edge clamps to covering.
        assert_eq!(clamp_offset(2.0, -5000.0, 50.0, 1080.0, 1920.0), (-1080.0, 0.0));
    }

    #[test]
    fn presents_hold_a_fixed_grid_and_resync_after_a_stall() {
        // First present at t=0: next slot one period on.
        let slot = present_slot(0, 0);
        assert_eq!(slot, PRESENT_EVERY_US);
        // Presented early for its slot (an early read carried
        // it): the slot itself stands as the next one, so the
        // present after it is gated one short gap on, not
        // nearly two periods — and the grid does not drift
        // earlier either, the early present having borrowed
        // against this slot.
        assert_eq!(present_slot(slot, slot - 2_000), slot);
        assert_eq!(present_slot(slot, slot - 12_000), slot);
        // Presented late but within the period: still the grid.
        assert_eq!(present_slot(slot, slot + 5_000), slot + PRESENT_EVERY_US);
        // A stall of many periods: resync from now, one slot
        // ahead, not a burst through the missed ones.
        let stalled = slot + 10 * PRESENT_EVERY_US;
        assert_eq!(present_slot(slot, stalled), stalled + PRESENT_EVERY_US);
    }
}
