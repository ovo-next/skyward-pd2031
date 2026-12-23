//! The WPE browser session: the launcher protocol, the chrome
//! layout, and the process/FIFO plumbing behind the snapshot
//! present path.
//!
//! Round four proved the compositor never hands this platform a
//! frame under the SHM formats, and that the snapshot API
//! rasterises real pixels at a median of 182 ms for 1080x2246 —
//! about 5.5 fps. The gralloc round then proved real
//! compositor frames flow (47.72 fps in the frame test) where
//! the upstream Android formats and the rest of the lever set
//! stand together, so the browser session spawns with that
//! set: the launcher (`WPE_BROWSER=1` mode) writes each real
//! frame atomically as a raw `SKFR` file — and, where frames
//! never come, each snapshot as a binary PPM to the same
//! stream path, the fallback the launcher's snapshot loop
//! yields from once frames flow. Skyward polls the stream
//! (tmpfs where writable, else `browser-frame.ppm` under the
//! bundle root) with [`crate::wpe_test::SnapshotPoller`], blits
//! it under its own status bar and chrome, and presents through
//! the same surface
//! the pages use. Commands and events ride two FIFOs, one
//! tab-separated line each, text fields percent-encoded UTF-8:
//!
//! ```text
//! LOAD\t<enc-url>            BACK  FORWARD  RELOAD  STOP
//! TOUCH\t<down|move|up|cancel>\t<id>\t<x>\t<y>\t<time_ms>
//! SCROLL\t<dx>\t<dy>\t<x>\t<y>
//! INSERT\t<enc-text>         KEY\t<Backspace|Enter|Tab|…>
//! SNAPSHOT                   RESIZE\t<w>\t<h>          QUIT
//! ```
//!
//! ```text
//! READY
//! STATE\t<enc-title>\t<enc-uri>\t<loading>\t<progress_permille>\t<can_back>\t<can_forward>
//! FOCUS\t<editable>\t<enc-type>
//! ERROR\t<enc-msg>
//! SNAPSHOT\t<seq>\t<ms>\t<w>\t<h>
//! ```
//!
//! Touch coordinates are viewport-local device pixels: the
//! snapshot's own pixels, origin at the viewport's top-left,
//! under the status bar and chrome Skyward draws.
//!
//! FIFO open order, chosen so nothing can deadlock: Skyward
//! creates both FIFOs, then opens the event FIFO
//! `O_RDONLY|O_NONBLOCK` (a read open never waits for a writer
//! when non-blocking) and the command FIFO
//! `O_RDWR|O_NONBLOCK` (a write-only open would fail `ENXIO`
//! before the launcher opens its read end; holding our own read
//! end makes the open succeed and lets early commands buffer in
//! the pipe until the launcher reads them — we never read the
//! command FIFO ourselves, and quitting is said with `QUIT`
//! plus the process group, never by EOF). Only then is the
//! launcher spawned. One consequence: reads on the event FIFO
//! return 0 both before the launcher first opens its write end
//! and after it closes it, so EOF is only believed once some
//! event bytes have been seen; a launcher that dies before
//! saying anything is caught by the child-exit check instead.

use crate::wpe_test::{FrameKind, FrameRead, SnapshotFrame, parse_snapshot_into};
use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The command FIFO's name under the bundle root.
pub const CMD_FIFO: &str = "browser.cmd";
/// The event FIFO's name under the bundle root.
pub const EVENT_FIFO: &str = "browser.event";
/// The snapshot stream's name under the bundle root: each frame
/// replaced atomically by the launcher — a raw `SKFR` frame
/// where real compositor frames flow, a binary PPM where the
/// snapshot fallback stands. This name is the fallback stream
/// path; [`stream_path`] prefers tmpfs where it can.
pub const SNAPSHOT_FILE: &str = "browser-frame.ppm";
/// The frame stream's tmpfs path, preferred over
/// [`SNAPSHOT_FILE`] under the bundle root (which sits on
/// `/data`): real frames at display rate are ~9.7 MB a frame
/// at 1080x2246, and writing those through flash-backed
/// storage every frame is wear and latency the present path
/// does not need.
pub const TMPFS_STREAM_FILE: &str = "/tmp/skyward-browser-frame.raw";

/// Where the launcher writes frames for this session:
/// [`TMPFS_STREAM_FILE`] where `/tmp` proves writable (a probe
/// file created and removed — in recovery `/tmp` is the
/// ramdisk), else [`SNAPSHOT_FILE`] under the bundle root.
fn stream_path(root: &Path) -> PathBuf {
    let probe = Path::new("/tmp").join(format!(".skyward-browser-probe-{}", std::process::id()));
    let writable = fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok() && fs::remove_file(&probe).is_ok();
    if writable {
        PathBuf::from(TMPFS_STREAM_FILE)
    } else {
        let _ = fs::remove_file(&probe);
        root.join(SNAPSHOT_FILE)
    }
}
/// The generated start page's name under the bundle root. It is
/// written afresh at every launch — replacing the bundle takes
/// the old one with it — so the first page works with no
/// network, no DNS and no TLS, and real sites are one tap or
/// one URL-bar entry away.
pub const START_PAGE: &str = "start.html";

// ---------------------------------------------------------------------
// Percent encoding, for the protocol's text fields.

/// Percent-encode `text` as UTF-8: unreserved characters and
/// the URI reserved set pass through (a URL stays readable in
/// the log), everything else — tab, newline, `%` itself, and
/// every non-ASCII byte — becomes `%XX`.
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for &b in text.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b':' | b'/' | b'?' | b'#' | b'[' | b']' | b'@' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Percent-encode `text` whole, for a query value: only the
/// unreserved set passes, so a search term's `&`, `+` or `#`
/// cannot break out of its parameter.
pub fn percent_encode_query(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for &b in text.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Decode a percent-encoded field. `+` is a plus, not a space:
/// this is not form encoding. A stray or truncated `%`, or
/// bytes that are not UTF-8 once decoded, decode to nothing —
/// the line carrying them is dropped whole rather than guessed.
pub fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let value = std::str::from_utf8(hex).ok().and_then(|h| u8::from_str_radix(h, 16).ok())?;
            out.push(value);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

// ---------------------------------------------------------------------
// Commands Skyward sends, and events the launcher answers with.

/// A touch phase, as the protocol names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    Cancel,
}

impl TouchPhase {
    fn name(self) -> &'static str {
        match self {
            TouchPhase::Down => "down",
            TouchPhase::Move => "move",
            TouchPhase::Up => "up",
            TouchPhase::Cancel => "cancel",
        }
    }
}

/// A named key, as the protocol names it. The chrome sends
/// Backspace and Enter today; the rest stand for the keys a
/// fuller keyboard would send.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedKey {
    Backspace,
    Enter,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

impl NamedKey {
    fn name(self) -> &'static str {
        match self {
            NamedKey::Backspace => "Backspace",
            NamedKey::Enter => "Enter",
            NamedKey::Tab => "Tab",
            NamedKey::Escape => "Escape",
            NamedKey::Left => "Left",
            NamedKey::Right => "Right",
            NamedKey::Up => "Up",
            NamedKey::Down => "Down",
            NamedKey::Home => "Home",
            NamedKey::End => "End",
        }
    }
}

/// One command to the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Load(String),
    Back,
    Forward,
    Reload,
    Stop,
    Touch { phase: TouchPhase, id: u32, x: i32, y: i32, time_ms: u64 },
    /// Wheel-style scrolling; the chrome scrolls by touch
    /// drag instead, as a finger on the page does.
    #[allow(dead_code)]
    Scroll { dx: i32, dy: i32, x: i32, y: i32 },
    Insert(String),
    Key(NamedKey),
    Snapshot,
    Resize { w: u32, h: u32 },
    /// The standing frame cannot take the launcher's SKD1
    /// delta (its base full frame was never read here): the
    /// next written frame must be a full SKF2.
    NeedFull,
    Quit,
}

impl Cmd {
    /// The command as its protocol line, without the newline.
    pub fn line(&self) -> String {
        match self {
            Cmd::Load(url) => format!("LOAD\t{}", percent_encode(url)),
            Cmd::Back => "BACK".to_string(),
            Cmd::Forward => "FORWARD".to_string(),
            Cmd::Reload => "RELOAD".to_string(),
            Cmd::Stop => "STOP".to_string(),
            Cmd::Touch { phase, id, x, y, time_ms } => format!("TOUCH\t{}\t{id}\t{x}\t{y}\t{time_ms}", phase.name()),
            Cmd::Scroll { dx, dy, x, y } => format!("SCROLL\t{dx}\t{dy}\t{x}\t{y}"),
            Cmd::Insert(text) => format!("INSERT\t{}", percent_encode(text)),
            Cmd::Key(key) => format!("KEY\t{}", key.name()),
            Cmd::Snapshot => "SNAPSHOT".to_string(),
            Cmd::Resize { w, h } => format!("RESIZE\t{w}\t{h}"),
            Cmd::NeedFull => "NEED_FULL".to_string(),
            Cmd::Quit => "QUIT".to_string(),
        }
    }

    /// Whether the page may look different once this lands, so a
    /// snapshot is worth asking for after it.
    fn changes_page(&self) -> bool {
        !matches!(self, Cmd::Snapshot | Cmd::NeedFull | Cmd::Quit)
    }
}

/// One event from the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserEvent {
    Ready,
    State { title: String, uri: String, loading: bool, progress_permille: u32, can_back: bool, can_forward: bool },
    Focus { editable: bool, kind: String },
    Error(String),
    Snapshot { seq: u64, ms: u64, w: u32, h: u32 },
    /// Launcher liveness, every 5s: render frames, presented
    /// (written) frames, snapshots. Its absence while the
    /// child lives is a main-loop stall.
    Heartbeat { frames: u64, presented: u64, snapshots: u64, age_p50_ms: Option<u64>, age_p90_ms: Option<u64> },
}

/// Parse one event line. Anything unrecognised — a future
/// event, a torn line, a field that does not decode — is
/// nothing, never a guess: the session carries on without it.
pub fn parse_event(line: &str) -> Option<BrowserEvent> {
    let line = line.trim_end_matches(['\r', '\n']);
    let mut fields = line.split('\t');
    let flag = |field: Option<&str>| -> Option<bool> {
        match field {
            Some("0") => Some(false),
            Some("1") => Some(true),
            _ => None,
        }
    };
    match fields.next()? {
        "READY" => Some(BrowserEvent::Ready),
        "STATE" => Some(BrowserEvent::State {
            title: percent_decode(fields.next()?)?,
            uri: percent_decode(fields.next()?)?,
            loading: flag(fields.next())?,
            progress_permille: fields.next()?.parse().ok()?,
            can_back: flag(fields.next())?,
            can_forward: flag(fields.next())?,
        }),
        "FOCUS" => Some(BrowserEvent::Focus {
            editable: flag(fields.next())?,
            kind: percent_decode(fields.next().unwrap_or(""))?,
        }),
        "ERROR" => Some(BrowserEvent::Error(percent_decode(fields.next()?)?)),
        "SNAPSHOT" => Some(BrowserEvent::Snapshot {
            seq: fields.next()?.parse().ok()?,
            ms: fields.next()?.parse().ok()?,
            w: fields.next()?.parse().ok()?,
            h: fields.next()?.parse().ok()?,
        }),
        "HEARTBEAT" => Some(BrowserEvent::Heartbeat {
            frames: fields.next()?.parse().ok()?,
            presented: fields.next()?.parse().ok()?,
            snapshots: fields.next()?.parse().ok()?,
            // Trailing age percentiles; absent (older launcher)
            // or -1 (no sample yet) is none, never a guess.
            age_p50_ms: fields.next().and_then(|f| f.parse::<i64>().ok()).filter(|v| *v >= 0).map(|v| v as u64),
            age_p90_ms: fields.next().and_then(|f| f.parse::<i64>().ok()).filter(|v| *v >= 0).map(|v| v as u64),
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------------
// What the chrome shows of the page, as events leave it.

/// The page's state as the chrome draws it: title, address,
/// loading and its progress, and where back and forward can go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageState {
    pub ready: bool,
    pub title: String,
    pub uri: String,
    pub loading: bool,
    /// Load progress in permille, 0..=1000.
    pub progress_permille: u32,
    pub can_back: bool,
    pub can_forward: bool,
    /// The page's focused element takes text: the keyboard
    /// belongs up for it.
    pub editable: bool,
    /// The focused element's kind (`text`, `search`, …), as the
    /// launcher named it; kept for the log and future keyboards.
    pub focus_kind: String,
    /// The last error the launcher reported, where one stands.
    pub error: Option<String>,
    /// Snapshots the launcher has said it wrote, and the last
    /// one's sequence and cost.
    pub snapshots: u64,
    pub snapshot_seq: u64,
    pub snapshot_ms: u64,
}

impl PageState {
    /// Take an event in. Gives whether anything the chrome
    /// draws changed, so a chatty launcher does not redraw the
    /// panel for nothing.
    pub fn apply(&mut self, event: &BrowserEvent) -> bool {
        let before = self.clone();
        match event {
            BrowserEvent::Ready => self.ready = true,
            BrowserEvent::State { title, uri, loading, progress_permille, can_back, can_forward } => {
                self.title = title.clone();
                self.uri = uri.clone();
                self.loading = *loading;
                self.progress_permille = (*progress_permille).min(1000);
                self.can_back = *can_back;
                self.can_forward = *can_forward;
                if *loading {
                    self.error = None;
                }
            }
            BrowserEvent::Focus { editable, kind } => {
                self.editable = *editable;
                self.focus_kind = kind.clone();
            }
            BrowserEvent::Error(msg) => {
                self.error = Some(msg.clone());
                self.loading = false;
            }
            BrowserEvent::Snapshot { seq, ms, .. } => {
                self.snapshots += 1;
                self.snapshot_seq = *seq;
                self.snapshot_ms = *ms;
            }
            BrowserEvent::Heartbeat { .. } => {}
        }
        *self != before
    }
}

// ---------------------------------------------------------------------
// The address bar's words, made into an address.

/// The search a bare phrase goes to: a domestic engine, as the
/// bundle download's DNS and CDN are domestic — the phone is
/// used where Google is not reachable.
pub const SEARCH_URL: &str = "https://www.baidu.com/s?wd=";

/// Make what was typed in the address bar into an address: a
/// scheme already there stands; a bare domain gains `https://`
/// (`http://` for localhost, which has no certificate to give);
/// anything else — words, a phrase, a name with no dot — is a
/// search. Nothing typed is nothing to load.
pub fn normalize_url(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    // A scheme stands as typed: `https://…`, `file:///…`,
    // `about:blank`. What makes it a scheme and not a host with
    // a port is the `//`, or a name no host takes (`about`,
    // `data`, `mailto` carry no port number after the colon).
    if let Some((scheme, rest)) = text.split_once(':')
        && !scheme.is_empty()
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && (rest.starts_with("//") || !rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
    {
        return Some(text.to_string());
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or("");
    let host_name = host.split(':').next().unwrap_or("");
    let looks_like_host = !text.chars().any(char::is_whitespace)
        && !host_name.is_empty()
        && host_name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        && (host_name.contains('.') || host_name == "localhost")
        && !host_name.starts_with('.')
        && !host_name.ends_with('.');
    if looks_like_host {
        let scheme = if host_name == "localhost" { "http" } else { "https" };
        return Some(format!("{scheme}://{text}"));
    }
    Some(format!("{SEARCH_URL}{}", percent_encode_query(text)))
}

/// A site whose desktop host stays desktop however mobile the user
/// agent claims to be — the engine still reports a 1080 CSS px screen
/// at DPR 1, and many CN sites judge by more than the agent, or
/// simply never redirect — is sent to its mobile host outright in
/// mobile mode, instead of waiting for a redirect that never comes.
/// Desktop mode keeps the address as is.
///
/// Two kinds of rule: hosts whose mobile twin takes the same path
/// (Bilibili video pages, Baidu search, iQIYI) keep the whole
/// address; hosts whose mobile paths differ (Taobao/JD/Weibo deep
/// links are not the desktop path on the mobile host) are rewritten
/// at the root only, so a typed domain or a start-page tile lands
/// mobile without breaking a deep link someone pasted.
pub fn mobile_url(url: &str, desktop: bool) -> String {
    if desktop {
        return url.to_string();
    }
    // (desktop host, mobile host, keep the path)
    const RULES: &[(&str, &str, bool)] = &[
        ("www.bilibili.com", "m.bilibili.com", true),
        ("bilibili.com", "m.bilibili.com", true),
        ("www.baidu.com", "m.baidu.com", true),
        ("baidu.com", "m.baidu.com", true),
        ("www.iqiyi.com", "m.iqiyi.com", true),
        ("iqiyi.com", "m.iqiyi.com", true),
        ("www.weibo.com", "m.weibo.cn", false),
        ("weibo.com", "m.weibo.cn", false),
        ("m.weibo.com", "m.weibo.cn", false),
        ("www.jd.com", "m.jd.com", false),
        ("jd.com", "m.jd.com", false),
        ("www.taobao.com", "m.taobao.com", false),
        ("taobao.com", "m.taobao.com", false),
        ("www.tmall.com", "m.tmall.com", false),
        ("tmall.com", "m.tmall.com", false),
        ("www.163.com", "3g.163.com", false),
        ("163.com", "3g.163.com", false),
        ("news.163.com", "3g.163.com", false),
        ("www.youku.com", "m.youku.com", false),
        ("youku.com", "m.youku.com", false),
        ("www.sohu.com", "m.sohu.com", false),
        ("www.sina.com.cn", "m.sina.cn", false),
        ("www.qq.com", "m.qq.com", false),
        ("www.toutiao.com", "m.toutiao.com", false),
    ];
    for scheme in ["https://", "http://"] {
        let Some(after) = url.strip_prefix(scheme) else { continue };
        for (host, mobile, keep_path) in RULES {
            if let Some(rest) = after.strip_prefix(host)
                && (rest.is_empty() || rest.starts_with(['/', '?', '#']))
            {
                if *keep_path {
                    return format!("https://{mobile}{rest}");
                }
                if rest.is_empty() || rest == "/" {
                    return format!("https://{mobile}/");
                }
                return url.to_string();
            }
        }
        // NetEase Music: the mobile host takes /m/song for /song.
        if let Some(rest) = after.strip_prefix("music.163.com") {
            if rest.is_empty() || rest == "/" {
                return "https://y.music.163.com/m/".to_string();
            }
            if let Some(q) = rest.strip_prefix("/song?") {
                return format!("https://y.music.163.com/m/song?{q}");
            }
        }
    }
    url.to_string()
}

// ---------------------------------------------------------------------
// The chrome's layout: status bar, two chrome rows, viewport.

/// Status bar height, in dp. The bar's centre stands at
/// 25.7 dp in the theme's metrics, so 52 dp holds it whole.
pub const STATUS_DP: f32 = 52.0;
/// The button row's height, in dp: back, forward, reload/stop,
/// the title, close. 66 dp row, 60 dp targets: ovo found
/// the 56 dp chrome small on the 480-density panel (media30).
pub const BUTTON_ROW_DP: f32 = 66.0;
/// The address row's height, in dp.
pub const URL_ROW_DP: f32 = 60.0;
/// A chrome button's width, in dp, and its touch target.
pub const BUTTON_DP: f32 = 60.0;
/// How far in from the bottom edge a swipe-up exit begins, in
/// dp: under the keyboard's own bottom padding, so the gesture
/// is the edge's, not a key's.
pub const BOTTOM_EDGE_DP: f32 = 24.0;
/// How far in from a side edge a swipe-back begins, in dp, as
/// the pages' own edge swipe takes it.
pub const SIDE_EDGE_DP: f32 = 20.0;
/// How far a swipe travels before it means it, in dp.
pub const SWIPE_DP: f32 = 64.0;

/// Where everything stands on a panel of `w`×`h` at
/// `px_per_dp`. On the PD2031 (1080×2400, density 480, so
/// 3 px/dp): status 156 px, chrome 378 px (198 + 180), and the
/// viewport 1080×1866 under them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub w: u32,
    pub h: u32,
    pub px_per_dp: f32,
    pub status_h: f32,
    pub chrome_y: f32,
    pub chrome_h: f32,
    pub viewport_y: f32,
    pub viewport_h: u32,
}

impl Layout {
    pub fn new(w: u32, h: u32, px_per_dp: f32) -> Layout {
        let dp = |v: f32| v * px_per_dp;
        let status_h = dp(STATUS_DP);
        let chrome_h = dp(BUTTON_ROW_DP + URL_ROW_DP);
        let viewport_y = status_h + chrome_h;
        Layout {
            w,
            h,
            px_per_dp,
            status_h,
            chrome_y: status_h,
            chrome_h,
            viewport_y,
            viewport_h: (h as f32 - viewport_y).max(0.0).round() as u32,
        }
    }

    pub fn dp(&self, v: f32) -> f32 {
        v * self.px_per_dp
    }

    /// The viewport height left visible with `keyboard_h` of
    /// keyboard and candidate bar over its foot: what a RESIZE
    /// tells the launcher, so the focused field reflows above
    /// the keys instead of hiding under them.
    pub fn visible_viewport_h(&self, keyboard_h: f32) -> u32 {
        (self.viewport_h as f32 - keyboard_h).max(self.dp(120.0)).round() as u32
    }

    /// A chrome button's rectangle, by its place: 0 back,
    /// 1 forward, 2 reload/stop from the left, 4 the browser
    /// settings menu and 3 close at the right edge.
    pub fn button_rect(&self, which: usize) -> (f32, f32, f32, f32) {
        let bw = self.dp(BUTTON_DP);
        let x = match which {
            3 => self.w as f32 - bw,
            4 => self.w as f32 - 2.0 * bw,
            n => n as f32 * bw,
        };
        (x, self.chrome_y, bw, self.dp(BUTTON_ROW_DP))
    }

    /// The title's room in the button row, between reload/stop
    /// and close.
    pub fn title_rect(&self) -> (f32, f32, f32, f32) {
        let bw = self.dp(BUTTON_DP);
        (3.0 * bw, self.chrome_y, (self.w as f32 - 5.0 * bw).max(0.0), self.dp(BUTTON_ROW_DP))
    }

    /// The address pill's rectangle in the second chrome row.
    pub fn url_rect(&self) -> (f32, f32, f32, f32) {
        let inset = self.dp(12.0);
        let y = self.chrome_y + self.dp(BUTTON_ROW_DP) + self.dp(4.0);
        (inset, y, (self.w as f32 - 2.0 * inset).max(0.0), self.dp(URL_ROW_DP - 8.0))
    }

    /// What a touch at (`x`, `y`) stands on, where the keyboard
    /// is not in the way: the caller asks the keyboard first
    /// while it shows.
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        if y < self.status_h {
            return Hit::Status;
        }
        if y < self.viewport_y {
            for which in 0..5 {
                let (bx, by, bw, bh) = self.button_rect(which);
                if x >= bx && x < bx + bw && y >= by && y < by + bh {
                    return Hit::Button(which);
                }
            }
            let (ux, uy, uw, uh) = self.url_rect();
            // The whole address row answers, not only the pill:
            // the row is the target, the pill is the drawing.
            if y >= self.chrome_y + self.dp(BUTTON_ROW_DP) {
                let _ = (ux, uy, uw, uh);
                return Hit::UrlBar;
            }
            return Hit::Title;
        }
        Hit::Viewport
    }

    /// A panel touch as viewport-local pixels, clamped into the
    /// viewport the launcher was told about (`visible_h` tall
    /// while the keyboard stands).
    pub fn viewport_xy(&self, x: f32, y: f32, visible_h: u32) -> (i32, i32) {
        let vx = x.round().clamp(0.0, (self.w.saturating_sub(1)) as f32) as i32;
        let vy = (y - self.viewport_y).round().clamp(0.0, (visible_h.saturating_sub(1)) as f32) as i32;
        (vx, vy)
    }
}

/// What a touch stands on in the chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Status,
    /// 0 back, 1 forward, 2 reload/stop, 3 close, 4 menu.
    Button(usize),
    Title,
    UrlBar,
    Viewport,
}

// ---------------------------------------------------------------------
// The start page.

/// The start page written at every launch: a search box and
/// the sites a first open is likeliest to want, in the page
/// itself so it works before any network does. The search box
/// is a plain form to the same domestic engine the address bar
/// searches with.
pub fn start_page_html(desktop: bool) -> String {
    // Tiles point at the mobile host outright in mobile mode:
    // a tile tap navigates inside the page, where no address-bar
    // rewrite stands between the tap and the desktop host.
    let pick = |mobile: &'static str, desk: &'static str| if desktop { desk } else { mobile };
    let links: [(&str, &str); 12] = [
        ("百度", pick("https://m.baidu.com/", "https://www.baidu.com/")),
        ("哔哩哔哩", pick("https://m.bilibili.com/", "https://www.bilibili.com/")),
        ("知乎", "https://www.zhihu.com/"),
        ("微博", pick("https://m.weibo.cn/", "https://weibo.com/")),
        ("京东", pick("https://m.jd.com/", "https://www.jd.com/")),
        ("淘宝", pick("https://m.taobao.com/", "https://www.taobao.com/")),
        ("网易新闻", pick("https://3g.163.com/", "https://www.163.com/")),
        ("GitHub", "https://github.com/"),
        ("抖音", "https://www.douyin.com/"),
        ("小红书", "https://www.xiaohongshu.com/"),
        ("搜狐", pick("https://m.sohu.com/", "https://www.sohu.com/")),
        ("新浪", pick("https://sina.cn/", "https://www.sina.com.cn/")),
    ];
    let search_action = pick("https://m.baidu.com/s", "https://www.baidu.com/s");
    let mut tiles = String::new();
    for (name, url) in links {
        tiles.push_str(&format!("<a class=tile href=\"{url}\">{name}</a>"));
    }
    format!(
        "<!DOCTYPE html><html lang=zh-CN><head><meta charset=utf-8>\
<meta name=viewport content=\"width=device-width,initial-scale=1\">\
<title>Skyward 浏览器</title><style>\
*{{box-sizing:border-box}}\
body{{font-family:sans-serif;margin:0;padding:6vw 4vw;background:#f3f3f3;color:#111;overflow-x:hidden}}\
h1{{font-size:7vw;margin:2vw 0 5vw;white-space:nowrap}}\
form{{display:flex;gap:3vw}}\
input{{flex:1;min-width:0;font-size:4.2vw;padding:3.5vw 5vw;border:0;border-radius:999px;background:#fff;outline:none}}\
button{{flex:none;font-size:4.2vw;padding:3.5vw 6vw;border:0;border-radius:999px;background:#4a80f7;color:#fff;white-space:nowrap}}\
.grid{{display:grid;grid-template-columns:1fr 1fr;gap:3vw;margin-top:6vw}}\
.tile{{display:block;padding:6vw 2vw;background:#fff;border-radius:4vw;color:#111;text-decoration:none;font-size:4.6vw;text-align:center;white-space:nowrap;overflow:hidden}}\
p{{color:#888;font-size:3.4vw;margin-top:6vw;line-height:1.6}}\
</style></head><body><h1>Skyward 浏览器</h1>\
<form action=\"{search_action}\" method=get>\
<input name=wd type=search placeholder=\"搜索或输入网址\" autocomplete=off>\
<button type=submit>搜索</button></form>\
<div class=grid>{tiles}</div>\
<p>点上方地址栏可输入任意网址；底部边缘上滑退出浏览器。</p>\
</body></html>"
    )
}

// ---------------------------------------------------------------------
// The session: launcher process, FIFOs, snapshot poller.

/// How long a snapshot request waits after the last one while
/// a finger drags or a page loads: the snapshot itself costs
/// ~182 ms on device, so asking faster only queues work the
/// launcher cannot keep up with.
const SNAPSHOT_EVERY: Duration = Duration::from_millis(120);
/// How stale the last frame may grow while a page loads before
/// another snapshot is asked for unprompted.
const LOADING_FRAME_STALE: Duration = Duration::from_millis(400);
/// How long a finished frame may wait unread for its present
/// slot before the session reads it early (see `poll_gated`):
/// past this, waiting for the grid costs more age than the
/// steadiness is worth. 10 ms of grid wait + read + blit
/// keeps age at present near the 33 ms target where a full
/// period's wait would pass it.
const EARLY_READ_AGE_MS: f64 = 5.0;

/// Where presented frames come from. Today the one source is
/// the snapshot stream: the launcher writes each snapshot as
/// a binary PPM, replaced atomically at one path, and the
/// poller hands each new one over once — ~5.5 fps, the
/// fallback floor, not the 60 fps requirement. The real-frame
/// path the AHardwareBuffer gate is testing for drops in as
/// another source under the same contract (an atomically
/// replaced PPM frame file, fed by `render_buffer` instead
/// of the snapshot API), and nothing in the chrome or input
/// code knows or cares which source stands behind the
/// session: they take `Session::frame` and `Session::state`
/// only. A source that streams unprompted says so, and the
/// session stops asking for snapshots after commands.
pub trait FrameSource: Send {
    /// Take the next frame into `current` where one landed
    /// whole since the last, recycling its buffer and leaving
    /// it standing where none did. Gives whether a new frame
    /// landed. Only the newest frame at the stream path is
    /// ever read: frames the launcher replaced before this
    /// poll are coalesced away unread, never presented stale.
    fn poll_frame(&mut self, current: &mut Option<SnapshotFrame>) -> bool;
    /// The last frame read's cost and age, for the timing log.
    fn last_read(&self) -> FrameRead;
    /// Whether frames only come when asked (`SNAPSHOT`), as
    /// snapshots do, or stream on their own, as real
    /// compositor frames would.
    fn wants_snapshot_requests(&self) -> bool;
    /// A delta frame was refused for want of its base: the
    /// session should tell the launcher `NEED_FULL` (once per
    /// refusal; the flag clears as it is taken).
    fn take_needs_full(&mut self) -> bool {
        false
    }
    /// Age of the newest unread frame at the stream path, ms,
    /// where one stands unread: the session's early-read
    /// latency lever asks this between present slots.
    fn unread_age_ms(&mut self) -> Option<f64> {
        None
    }
}

/// The stream source over the path the launcher was told.
/// It reads every form the launcher writes there, newest
/// whole frame only (a stamp of mtime+size+inode stands
/// against re-reading the same file, as the poller this
/// replaces did):
///
/// - `SKF2` full frame: magic, `u32le` w/h/seq/reserved,
///   then `w*h*4` RGBA. The seq names the frame deltas are
///   cumulative from.
/// - `SKD1` cumulative delta: magic, `u32le`
///   w/h/seq/base_seq/x/y/rw/rh, then `rw*rh*4` tight RGBA
///   rows for the union of all damage since `base_seq`.
///   Applied over the standing frame only where that frame
///   derives from the same base (however many deltas the
///   present grid coalesced unread, the cumulative rect
///   still covers them); refused whole, with `NEED_FULL`
///   asked of the launcher, where the base full frame was
///   never read here — a missed full, a PPM snapshot in
///   between, a resize. Refusing is the garble guard: a
///   delta over the wrong base is stale regions, exactly
///   the dropped-frame damage bug one level up.
/// - `SKFR` legacy full frame (older launcher, or damage
///   write disabled): magic, w/h, RGBA. No seq, so no delta
///   can ever apply over it.
/// - Binary PPM, the snapshot fallback.
///
/// Device b5a0856c: 52% of presents were partial damage yet
/// wrote and re-read a full 8.3 MB frame; a scrollbar delta
/// is 161 KB. Full frames still read straight into the
/// recycled buffer, one copy from the file.
pub struct SnapshotSource {
    path: PathBuf,
    seen: Option<(std::time::SystemTime, u64, u64)>,
    scratch: Vec<u8>,
    spare: Vec<u8>,
    last_read: FrameRead,
    pending_retries: u64,
    /// Seq of the full frame the standing frame derives
    /// from; none where it stands on a PPM/SKFR (no seq) or
    /// nothing stands.
    base_seq: Option<u32>,
    needs_full: bool,
    /// Delta frames applied / refused, for the timing log.
    pub deltas_applied: u64,
    pub deltas_refused: u64,
}

impl SnapshotSource {
    pub fn new(path: PathBuf) -> SnapshotSource {
        SnapshotSource { path, seen: None, scratch: Vec::new(), spare: Vec::new(), last_read: FrameRead::default(), pending_retries: 0, base_seq: None, needs_full: false, deltas_applied: 0, deltas_refused: 0 }
    }

    fn stamp(&self) -> Option<((std::time::SystemTime, u64, u64), fs::Metadata)> {
        let meta = fs::metadata(&self.path).ok()?;
        use std::os::unix::fs::MetadataExt;
        Some(((meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len(), meta.ino()), meta))
    }

    /// Read the file whole into `current` (or apply its delta
    /// over it). `Ok(Some(kind))` a frame landed in that
    /// form, `Ok(None)` a delta was refused for its base
    /// (standing frame untouched, `needs_full` set), `Err`
    /// torn/short/foreign — retried once by the caller, then
    /// left for next poll.
    fn read_frame(&mut self, file_len: u64, current: &mut Option<SnapshotFrame>) -> Result<Option<FrameKind>> {
        use anyhow::bail;
        let mut file = fs::File::open(&self.path)?;
        let mut head = [0u8; 36];
        let mut head_len = 0;
        while head_len < head.len() {
            match file.read(&mut head[head_len..]) {
                Ok(0) => break,
                Ok(n) => head_len += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        let u32le = |at: usize| -> Option<u32> { head.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())) };
        let dims = |w: u32, h: u32| -> Result<()> {
            if w == 0 || h == 0 || w > 8192 || h > 8192 {
                bail!("the stream frame is {w}x{h}, which no panel here is");
            }
            Ok(())
        };
        if head_len >= 4 && &head[..4] == b"SKD1" {
            let (w, h, _seq, base, x, y, rw, rh) = match (u32le(4), u32le(8), u32le(12), u32le(16), u32le(20), u32le(24), u32le(28), u32le(32)) {
                (Some(w), Some(h), Some(seq), Some(base), Some(x), Some(y), Some(rw), Some(rh)) => (w, h, seq, base, x, y, rw, rh),
                _ => bail!("the SKD1 frame ends inside its header"),
            };
            dims(w, h)?;
            if rw == 0 || rh == 0 || x + rw > w || y + rh > h {
                bail!("the SKD1 rect {x},{y} {rw}x{rh} escapes its {w}x{h} frame");
            }
            let want = rw as usize * rh as usize * 4;
            if file_len != 36 + want as u64 {
                bail!("the SKD1 file holds {file_len} bytes, not the {} its rect takes", 36 + want);
            }
            // The base check comes before the payload read: a
            // refused delta costs a header, not its pixels.
            let standing_ok = self.base_seq == Some(base)
                && current.as_ref().is_some_and(|f| f.w == w && f.h == h && f.rgba.len() == w as usize * h as usize * 4);
            if !standing_ok {
                self.needs_full = true;
                self.deltas_refused += 1;
                return Ok(None);
            }
            self.spare.clear();
            self.spare.reserve(want);
            (&mut file).take(want as u64 + 1).read_to_end(&mut self.spare)?;
            if self.spare.len() != want {
                bail!("the SKD1 payload holds {} bytes, not the {want} its rect takes", self.spare.len());
            }
            let frame = current.as_mut().expect("standing checked above");
            let row_bytes = rw as usize * 4;
            for row in 0..rh as usize {
                let src = row * row_bytes;
                let dst = ((y as usize + row) * w as usize + x as usize) * 4;
                frame.rgba[dst..dst + row_bytes].copy_from_slice(&self.spare[src..src + row_bytes]);
            }
            self.deltas_applied += 1;
            return Ok(Some(FrameKind::Delta));
        }
        if head_len >= 4 && (&head[..4] == b"SKF2" || &head[..4] == b"SKFR") {
            let v2 = &head[..4] == b"SKF2";
            let hdr = if v2 { 20 } else { 12 };
            let (w, h) = match (u32le(4), u32le(8)) {
                (Some(w), Some(h)) => (w, h),
                _ => bail!("the stream frame ends inside its header"),
            };
            dims(w, h)?;
            let want = w as usize * h as usize * 4;
            if file_len != hdr as u64 + want as u64 {
                bail!("the stream file holds {file_len} bytes, not the {} a {w}x{h} frame takes", hdr + want);
            }
            // The payload follows the header in the file as it
            // stands; seek back over the header bytes read
            // past it, then read straight into the spare.
            use std::io::{Seek, SeekFrom};
            file.seek(SeekFrom::Start(hdr as u64))?;
            self.spare.clear();
            self.spare.reserve(want);
            (&mut file).take(want as u64 + 1).read_to_end(&mut self.spare)?;
            if self.spare.len() != want {
                bail!("the stream payload holds {} bytes, not the {want} a {w}x{h} frame takes", self.spare.len());
            }
            let mut frame = current.take().unwrap_or(SnapshotFrame { w, h, rgba: Vec::new() });
            frame.w = w;
            frame.h = h;
            std::mem::swap(&mut frame.rgba, &mut self.spare);
            *current = Some(frame);
            self.base_seq = if v2 { u32le(12) } else { None };
            return Ok(Some(FrameKind::Full));
        }
        // Not a raw frame: the PPM fallback, read whole. The
        // head already read stands at the scratch's front.
        self.scratch.clear();
        self.scratch.extend_from_slice(&head[..head_len]);
        file.read_to_end(&mut self.scratch)?;
        if self.scratch.len() as u64 != file_len {
            bail!("the frame file changed size while it was read");
        }
        let (w, h) = parse_snapshot_into(&self.scratch, &mut self.spare)?;
        let mut frame = current.take().unwrap_or(SnapshotFrame { w, h, rgba: Vec::new() });
        frame.w = w;
        frame.h = h;
        std::mem::swap(&mut frame.rgba, &mut self.spare);
        *current = Some(frame);
        self.base_seq = None;
        Ok(Some(FrameKind::Ppm))
    }
}

impl FrameSource for SnapshotSource {
    fn poll_frame(&mut self, current: &mut Option<SnapshotFrame>) -> bool {
        let began = Instant::now();
        for attempt in 0..2 {
            let Some((stamp, meta)) = self.stamp() else { return false };
            if self.seen == Some(stamp) {
                return false;
            }
            match self.read_frame(meta.len(), current) {
                Ok(kind) => {
                    let landed = kind.is_some();
                    // A refused delta is marked seen too: its
                    // replacement (the asked-for full) is a new
                    // file, and re-reading this one each poll
                    // would only refuse it again.
                    self.seen = Some(stamp);
                    if landed {
                        let age_ms = meta.modified().ok().and_then(|at| std::time::SystemTime::now().duration_since(at).ok()).map(|age| age.as_secs_f64() * 1000.0);
                        self.last_read = FrameRead {
                            read_ms: began.elapsed().as_secs_f64() * 1000.0,
                            age_ms,
                            retries: self.pending_retries,
                            kind: kind.unwrap_or_default(),
                            bytes: meta.len(),
                        };
                        self.pending_retries = 0;
                    }
                    return landed;
                }
                Err(_) => {
                    self.pending_retries += 1;
                    if attempt == 1 {
                        return false;
                    }
                }
            }
        }
        false
    }

    fn last_read(&self) -> FrameRead {
        self.last_read
    }

    fn wants_snapshot_requests(&self) -> bool {
        true
    }

    fn take_needs_full(&mut self) -> bool {
        std::mem::take(&mut self.needs_full)
    }

    fn unread_age_ms(&mut self) -> Option<f64> {
        let (stamp, meta) = self.stamp()?;
        if self.seen == Some(stamp) {
            return None;
        }
        meta.modified().ok().and_then(|at| std::time::SystemTime::now().duration_since(at).ok()).map(|age| age.as_secs_f64() * 1000.0)
    }
}

/// What one poll of the session found.
#[derive(Debug, Default)]
pub struct Polled {
    /// Events that arrived, in order, with all but the newest
    /// `SNAPSHOT` coalesced away: a burst of frame notices
    /// queued between polls names frames already replaced at
    /// the stream path, and only the newest can be presented.
    pub events: Vec<BrowserEvent>,
    /// `SNAPSHOT` notices that arrived this poll, before
    /// coalescing.
    pub snapshot_events: u64,
    /// Of those, the stale ones coalesced away unread.
    pub coalesced: u64,
    /// A new snapshot frame stands in the session.
    pub new_frame: bool,
    /// The frame was read ahead of its present slot because
    /// it had already waited past the early-read age: the
    /// grid's phase is the UI's to keep, this only says the
    /// read did not wait for it.
    pub early_read: bool,
    /// That frame's read cost and age, where one landed.
    pub frame_read: Option<FrameRead>,
    /// The launcher has ended: its exit code, or none where a
    /// signal ended it. Said once; the session is over.
    pub exited: Option<Option<i32>>,
    /// The signal that ended the launcher, where one did
    /// (9 = SIGKILL, OOM or killed; 11 = SIGSEGV; 6 = abort).
    /// Kept apart from `exited` so the death is never again
    /// indistinguishable in the log.
    pub exited_signal: Option<i32>,
    /// The event FIFO reached EOF after events had flowed: the
    /// launcher closed its end, ended or not.
    pub eof: bool,
}

/// A running browser: the launcher in its own process group,
/// the two FIFOs, and the latest snapshot frame.
pub struct Session {
    child: Child,
    cmd: fs::File,
    queued: VecDeque<String>,
    event: fs::File,
    partial: Vec<u8>,
    saw_event_bytes: bool,
    eof: bool,
    exited: Option<Option<i32>>,
    source: Box<dyn FrameSource>,
    pub frame: Option<SnapshotFrame>,
    pub state: PageState,
    /// Where the launcher's words are kept.
    pub log_path: PathBuf,
    last_snapshot_asked: Option<Instant>,
    last_frame_at: Option<Instant>,
    /// Last HEARTBEAT event, and session start for its grace.
    last_heartbeat_at: Option<Instant>,
    spawned_at: Instant,
    /// A real (SKFR) frame has been read: snapshot asks stop
    /// while frames are fresh (media9 flicker/CPU fix).
    real_frame_seen: bool,
    snapshot_wanted: bool,
    /// Frames read whole, and stale `SNAPSHOT` notices
    /// coalesced away, since the session began: the timing
    /// log's running totals.
    pub frames_read: u64,
    pub coalesced: u64,
    /// `SNAPSHOT` notices seen since the last frame read:
    /// where the gate held the read back, their staleness is
    /// only settled when a frame is read — all but the newest
    /// of them named frames replaced unread.
    unread_notices: u64,
    /// Early reads taken ahead of the present grid, and when
    /// the last `NEED_FULL` went out (throttled: a refused
    /// delta a frame must not flood the command FIFO).
    pub early_reads: u64,
    last_need_full_at: Option<Instant>,
}

fn make_fifo(path: &Path) -> Result<()> {
    let _ = fs::remove_file(path);
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).with_context(|| format!("name {}", path.display()))?;
    if unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) } != 0 {
        return Err(std::io::Error::last_os_error()).with_context(|| format!("make the FIFO {}", path.display()));
    }
    Ok(())
}

fn open_fifo(path: &Path, flags: libc::c_int) -> Result<fs::File> {
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).with_context(|| format!("name {}", path.display()))?;
    let fd = unsafe { libc::open(c_path.as_ptr(), flags | libc::O_NONBLOCK | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error()).with_context(|| format!("open the FIFO {}", path.display()));
    }
    Ok(unsafe { fs::File::from_raw_fd(fd) })
}

/// The user's browser choices, as the settings sheet holds
/// them. The pinned launcher takes the user-agent and the
/// page zoom from its environment at spawn (`WPE_UA`,
/// `WPE_ZOOM` — media10's binary already reads both, so no
/// bundle change), which is why changing zoom or desktop
/// mode relaunches the session on the same page. Pinch is
/// Skyward's own visual zoom and needs no launcher help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserPrefs {
    /// Default page zoom in percent, 50..=200.
    pub zoom_percent: u32,
    pub pinch: bool,
    /// Desktop layout instead of mobile.
    pub desktop: bool,
}

impl Default for BrowserPrefs {
    fn default() -> Self {
        BrowserPrefs { zoom_percent: 100, pinch: true, desktop: false }
    }
}

/// The mobile layout's page zoom: 1080 device px at zoom
/// 2.75 is a ~393 CSS px viewport, a phone's width. Desktop
/// mode zooms 1.0, so pages lay out at the full 1080.
pub const MOBILE_ZOOM: f32 = 2.75;
pub const MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 10; V2031A) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";
pub const DESKTOP_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

impl BrowserPrefs {
    /// The launcher's `WPE_ZOOM` for these choices.
    pub fn launcher_zoom(&self) -> f32 {
        let base = if self.desktop { 1.0 } else { MOBILE_ZOOM };
        base * self.zoom_percent.clamp(50, 200) as f32 / 100.0
    }

    pub fn user_agent(&self) -> &'static str {
        if self.desktop { DESKTOP_UA } else { MOBILE_UA }
    }
}

impl Session {
    /// Start the browser on the verified bundle at `root`, its
    /// viewport `w`×`h` device pixels, on the generated start
    /// page. The environment is the vendor route's (see
    /// [`crate::wpe_test::browser_env`]) plus the browser-mode
    /// names the launcher protocol is spoken under. The
    /// launcher's stdout and stderr append to `run.log` beside
    /// the bundle, as the frame test's did.
    pub fn spawn(root: &Path, w: u32, h: u32, prefs: BrowserPrefs, start_url: Option<&str>, audio_on: bool) -> Result<Session> {
        let env = crate::wpe_test::browser_env(root, audio_on)?;
        Session::spawn_with_env(root, w, h, env, prefs, start_url)
    }

    /// [`Session::spawn`] with the bundle environment given:
    /// the vendor route's on the phone, a stub launcher's in
    /// the host tests, where no Mali library stands.
    fn spawn_with_env(root: &Path, w: u32, h: u32, mut env: Vec<(String, String)>, prefs: BrowserPrefs, start_url: Option<&str>) -> Result<Session> {
        for dir in ["home", "cache", "config", "data", "tmp"] {
            fs::create_dir_all(root.join(dir)).with_context(|| format!("make {}", root.join(dir).display()))?;
        }
        let at = |name: &str| root.join(name).display().to_string();
        let stream = stream_path(root);
        // The gralloc real-frame lever set, mirroring the frame
        // test's `run_ahb_inner` — the combination proven
        // on-device (568 frames at 47.72 fps) where the old
        // `WPE_FORMATS=mapping` browser env offered only the
        // SHM format and the engine never allocated, leaving
        // the browser snapshot-only. The base env's copies of
        // these names (mapping formats, CPU rendering) go first
        // so no duplicate stands. Fallback is preserved by the
        // launcher, not by withholding levers here: it
        // probe-gates the backing (real gralloc only where its
        // probe chain passes, memfd otherwise) and its
        // snapshot loop yields where real frames flow, so a
        // device where frames never come still presents by
        // snapshot exactly as before.
        env.retain(|(key, _)| {
            !matches!(
                key.as_str(),
                "WPE_BROWSER"
                    | "WPE_CMD_FIFO"
                    | "WPE_EVENT_FIFO"
                    | "WPE_SNAPSHOT_STREAM"
                    | "WPE_WIDTH"
                    | "WPE_HEIGHT"
                    | "WPE_EGL_MODE"
                    | "WPE_FORMATS"
                    | "WEBKIT_SKIA_ENABLE_CPU_RENDERING"
                    | "WPE_FEATURES_OFF"
                    | "WPE_FEATURES_ON"
                    | "WPE_AHW"
                    | "WPE_GRALLOC"
                    | "WPE_GRALLOC_SERVICE"
                    | "WPE_EGL_DISPLAY"
                    | "WPE_SCREEN_ADDED"
                    | "WPE_SCALE"
                    | "WPE_REASSERT_STATE"
                    | "WPE_TOPLEVEL_STATE"
                    | "WPE_EXPLICIT_SYNC"
                    | "WPE_USE_EXPLICIT_SYNC"
                    | "ANDROID_ROOT"
                    | "WPE_FORCE_FONT"
                    | "WPE_EGL_SHIM"
                    | "WPE_LOG_SHIM"
                    | "WEBKIT_FORCE_VBLANK_TIMER"
                    | "WPE_PRESENT_DAMAGE_WRITE"
                    | "WPE_UA"
                    | "WPE_ZOOM"
            )
        });
        env.extend([
            ("WPE_BROWSER".to_string(), "1".to_string()),
            ("WPE_CMD_FIFO".to_string(), at(CMD_FIFO)),
            ("WPE_EVENT_FIFO".to_string(), at(EVENT_FIFO)),
            ("WPE_SNAPSHOT_STREAM".to_string(), stream.display().to_string()),
            ("WPE_WIDTH".to_string(), w.to_string()),
            ("WPE_HEIGHT".to_string(), h.to_string()),
            ("WPE_EGL_MODE".to_string(), "vendor".to_string()),
            ("WPE_FORMATS".to_string(), "both+ra24+rx24+rg24+rg16+ab24+ar24".to_string()),
            ("WPE_AHW".to_string(), "gralloc".to_string()),
            ("WPE_GRALLOC".to_string(), "1".to_string()),
            ("WPE_GRALLOC_SERVICE".to_string(), "1".to_string()),
            ("WPE_EGL_DISPLAY".to_string(), "real".to_string()),
            ("WPE_SCREEN_ADDED".to_string(), "1".to_string()),
            ("WPE_SCALE".to_string(), "1".to_string()),
            ("WPE_REASSERT_STATE".to_string(), "1".to_string()),
            ("WPE_TOPLEVEL_STATE".to_string(), "all".to_string()),
            ("WPE_FEATURES_ON".to_string(), "ForceCompositingMode".to_string()),
            ("WEBKIT_SKIA_ENABLE_CPU_RENDERING".to_string(), "1".to_string()),
            ("WPE_EXPLICIT_SYNC".to_string(), "1".to_string()),
            // media6: engine's own fence gate + Skia font root.
            // The forced @font-face family is OFF now: system
            // fonts are proven (CJK/emoji open, text renders),
            // the file:// face never loads from https pages
            // (NetworkError in every log), and forcing
            // `body,body *` family overrode icon fonts —
            // private-use glyphs came out tofu/abnormal.
            ("WPE_USE_EXPLICIT_SYNC".to_string(), "1".to_string()),
            ("ANDROID_ROOT".to_string(), "/system".to_string()),
            ("WPE_FORCE_FONT".to_string(), "0".to_string()),
            ("WPE_EGL_SHIM".to_string(), "1".to_string()),
            ("WPE_LOG_SHIM".to_string(), "1".to_string()),
            ("WEBKIT_FORCE_VBLANK_TIMER".to_string(), "1".to_string()),
            // SKD1 cumulative-damage writes (partial frames
            // write only their union rect, not 8.3 MB).
            ("WPE_PRESENT_DAMAGE_WRITE".to_string(), "1".to_string()),
            // Mobile by default, desktop on request: the
            // pinned launcher reads both at spawn. The zoom
            // is what makes the layout a phone's (~393 CSS
            // px) rather than a desktop's 1080.
            ("WPE_UA".to_string(), prefs.user_agent().to_string()),
            ("WPE_ZOOM".to_string(), format!("{:.3}", prefs.launcher_zoom())),
        ]);
        // A stale backing-mode record must not steer this
        // session's recvHandle wire format, as in the test.
        let _ = fs::remove_file(root.join("ahb-mode"));
        // The start page, afresh: a replaced bundle took the old
        // one, and a hand-edited one is not kept.
        let start = root.join(START_PAGE);
        fs::write(&start, start_page_html(prefs.desktop)).with_context(|| format!("write {}", start.display()))?;
        let start_url = match start_url {
            // A relaunch for new zoom/desktop choices lands
            // back on the page that was open.
            Some(url) if !url.ends_with("/start.html") && !url.is_empty() => mobile_url(url, prefs.desktop),
            _ => format!("file://{}", start.display()),
        };
        // A stale frame from an earlier session must not be
        // presented as this one's first frame.
        let _ = fs::remove_file(&stream);

        // The FIFOs, opened in the order the module head
        // documents: event reader first, then the command end
        // held read-write, then the launcher itself.
        let cmd_path = root.join(CMD_FIFO);
        let event_path = root.join(EVENT_FIFO);
        make_fifo(&cmd_path)?;
        make_fifo(&event_path)?;
        let event = open_fifo(&event_path, libc::O_RDONLY)?;
        let cmd = open_fifo(&cmd_path, libc::O_RDWR)?;

        let log_path = root.join("run.log");
        let mut log = fs::OpenOptions::new().create(true).append(true).open(&log_path).with_context(|| format!("open {}", log_path.display()))?;
        let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(log, "=== wpe browser session start (unix {started}) viewport {w}x{h} stream {} url {start_url} zoom_percent={} pinch={} desktop={} launcher_zoom={:.3} ua={} ===", stream.display(), prefs.zoom_percent, prefs.pinch, prefs.desktop, prefs.launcher_zoom(), prefs.user_agent());
        let _ = log.sync_all();

        use std::os::unix::process::CommandExt;
        let launcher = root.join("out/wpe-launcher");
        let child = Command::new(&launcher)
            .arg(&start_url)
            .current_dir(root)
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(log.try_clone().context("keep the launcher's words")?)
            .stderr(log.try_clone().context("keep the launcher's words")?)
            // Its own process group, so ending the browser ends
            // the Web and Network processes with it.
            .process_group(0)
            .spawn()
            .with_context(|| format!("start {}", launcher.display()))?;
        Ok(Session {
            child,
            cmd,
            queued: VecDeque::new(),
            event,
            partial: Vec::new(),
            saw_event_bytes: false,
            eof: false,
            exited: None,
            source: Box::new(SnapshotSource::new(stream)),
            frame: None,
            state: PageState { uri: start_url, ..PageState::default() },
            log_path,
            last_snapshot_asked: None,
            last_frame_at: None,
            last_heartbeat_at: None,
            spawned_at: Instant::now(),
            real_frame_seen: false,
            snapshot_wanted: true,
            frames_read: 0,
            coalesced: 0,
            unread_notices: 0,
            early_reads: 0,
            last_need_full_at: None,
        })
    }

    /// The event FIFO's descriptor, for the UI loop's wait: an
    /// event wakes the loop at once instead of at its timeout.
    pub fn event_fd(&self) -> RawFd {
        self.event.as_raw_fd()
    }

    /// Queue a command and try to write what the pipe takes.
    /// A command that changes the page also asks for a snapshot
    /// after it, throttled in [`Session::poll`]: where the
    /// launcher streams frames unprompted the extra ask is one
    /// more of the work it is already doing, and where it only
    /// snapshots when asked, the ask is what makes the page
    /// move at all.
    pub fn send(&mut self, command: Cmd) {
        if command.changes_page() {
            self.snapshot_wanted = true;
        }
        self.queued.push_back(command.line());
        self.flush();
    }

    fn flush(&mut self) {
        while let Some(line) = self.queued.front() {
            let bytes = format!("{line}\n");
            match self.cmd.write(bytes.as_bytes()) {
                Ok(n) if n == bytes.len() => {
                    self.queued.pop_front();
                }
                Ok(_) => {
                    // A short write on a pipe this small means
                    // the pipe is full; the rest of the line is
                    // not kept apart from its head, so the whole
                    // command goes again next flush and the
                    // launcher may see a torn line once. Lines
                    // here are far under PIPE_BUF, where writes
                    // are whole or not at all; this is only the
                    // guard for a pathological INSERT.
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    // The launcher is gone; its exit is reported
                    // by poll. Log what was swallowed (a QUIT
                    // here once could not be told from OOM).
                    self.append_log(&format!("[skyward] browser cmd flush FAILED {e} queued={} first={:?}", self.queued.len(), self.queued.front()));
                    self.queued.clear();
                    break;
                }
            }
        }
    }

    /// Take what arrived since the last poll: events, a new
    /// snapshot frame where one landed whole (a torn frame is
    /// refused by the poller and retried next turn), the
    /// launcher's end where it ended. Also asks for a snapshot
    /// where one is wanted and the throttle allows, and while
    /// a loading page's frame has gone stale.
    pub fn poll(&mut self) -> Polled {
        self.poll_gated(true)
    }

    /// [`Session::poll`] with the frame read gated: where
    /// `read_frame` is false the events still drain — state,
    /// focus and errors stay live, and `SNAPSHOT` notices
    /// coalesce to the newest — but the frame file is not
    /// read. The UI paces presents to a fixed cadence and
    /// only opens the gate at a present slot, so a frame the
    /// launcher replaces before the slot is never read at
    /// all: the read at the slot takes the newest frame
    /// standing, and the ones between cost nothing here.
    pub fn poll_gated(&mut self, read_frame: bool) -> Polled {
        let mut polled = Polled::default();
        self.flush();
        // Events, until the pipe says no more for now.
        let mut buf = [0u8; 8192];
        loop {
            match self.event.read(&mut buf) {
                Ok(0) => {
                    if self.saw_event_bytes && !self.eof {
                        self.eof = true;
                        polled.eof = true;
                    }
                    break;
                }
                Ok(n) => {
                    self.saw_event_bytes = true;
                    self.partial.extend_from_slice(&buf[..n]);
                    while let Some(at) = self.partial.iter().position(|&b| b == b'\n') {
                        let line: Vec<u8> = self.partial.drain(..=at).collect();
                        if let Ok(text) = std::str::from_utf8(&line)
                            && let Some(event) = parse_event(text)
                        {
                            if matches!(event, BrowserEvent::Heartbeat { presented, .. } if presented > 0) {
                                self.real_frame_seen = true;
                            }
                            if matches!(event, BrowserEvent::Heartbeat { .. }) {
                                self.last_heartbeat_at = Some(Instant::now());
                            }
                            self.state.apply(&event);
                            if matches!(event, BrowserEvent::Snapshot { .. }) {
                                polled.snapshot_events += 1;
                                // Only the newest frame notice
                                // stands: the ones before it name
                                // frames already replaced at the
                                // stream path, coalesced away
                                // unread rather than presented
                                // stale in turn.
                                polled.events.retain(|e| !matches!(e, BrowserEvent::Snapshot { .. }));
                            }
                            polled.events.push(event);
                        }
                    }
                    if n < buf.len() {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    if self.saw_event_bytes && !self.eof {
                        self.eof = true;
                        polled.eof = true;
                    }
                    break;
                }
            }
        }
        self.unread_notices += polled.snapshot_events;
        // Latency lever: the UI gates reads to a 16.667 ms
        // grid whose phase owes nothing to when the launcher
        // finished a frame, so a frame landing just after a
        // slot waits nearly a whole period before it is even
        // read (device age_p50 23 ms at the write alone). A
        // frame that has already waited EARLY_READ_AGE_MS
        // unread, with the last read a present period behind
        // it (no burst of catch-up presents), is read now;
        // the UI's presented() keeps the grid phase from the
        // slot, so this pulls one present early without
        // drifting the cadence. Frames younger than the
        // threshold still wait for their slot, which is what
        // keeps the rate steady instead of chasing arrivals.
        let mut read_frame = read_frame;
        if !read_frame
            && self.frame.is_some()
            && self.last_frame_at.is_some_and(|at| at.elapsed() >= Duration::from_millis(8))
            && self.source.unread_age_ms().is_some_and(|age| age >= EARLY_READ_AGE_MS)
        {
            read_frame = true;
            polled.early_read = true;
            self.early_reads += 1;
            if self.early_reads % 240 == 1 {
                self.append_log(&format!("[skyward] browser early_reads={} frames_read={}", self.early_reads, self.frames_read));
            }
        }
        if read_frame && self.source.poll_frame(&mut self.frame) {
            // Every notice but the newest named a frame the
            // launcher replaced before it was read.
            polled.coalesced = self.unread_notices.saturating_sub(1);
            self.coalesced += polled.coalesced;
            self.unread_notices = 0;
            self.frames_read += 1;
            self.last_frame_at = Some(Instant::now());
            self.snapshot_wanted = false;
            polled.new_frame = true;
            polled.frame_read = Some(self.source.last_read());
        }
        // A refused SKD1 delta asks for a full frame, at most
        // twice a second: the launcher's next write is then a
        // full SKF2 the standing frame can re-base on.
        if self.source.take_needs_full()
            && self.exited.is_none()
            && self.last_need_full_at.is_none_or(|at| at.elapsed() >= Duration::from_millis(500))
        {
            self.last_need_full_at = Some(Instant::now());
            self.queued.push_back(Cmd::NeedFull.line());
            self.flush();
        }
        if self.exited.is_none() {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    use std::os::unix::process::ExitStatusExt;
                    self.exited = Some(status.code());
                    polled.exited = Some(status.code());
                    polled.exited_signal = status.signal();
                    self.log_exit(status.code(), status.signal());
                }
                Ok(None) => {}
                Err(e) => {
                    self.exited = Some(None);
                    polled.exited = Some(None);
                    self.log_exit(None, None);
                    let _ = e;
                }
            }
        }
        // Snapshot asks: after a page-changing command, and
        // while loading leaves the frame stale. Never while
        // the launcher is gone.
        // media9: while real frames are fresh (<1s) never ask
        // for a snapshot — the launcher suppresses it anyway,
        // and the ask/expedite churn only stole CPU and let
        // PPM snapshots overwrite SKFR frames (flicker).
        let frames_fresh = self.real_frame_seen && self.last_frame_at.is_some_and(|at| at.elapsed() < Duration::from_millis(1000));
        if self.exited.is_none() && !frames_fresh && self.source.wants_snapshot_requests() {
            let stale = self.state.loading && self.last_frame_at.is_none_or(|at| at.elapsed() >= LOADING_FRAME_STALE);
            let throttled = self.last_snapshot_asked.is_some_and(|at| at.elapsed() < SNAPSHOT_EVERY);
            if (self.snapshot_wanted || stale) && !throttled {
                self.last_snapshot_asked = Some(Instant::now());
                self.snapshot_wanted = false;
                self.queued.push_back(Cmd::Snapshot.line());
                self.flush();
            }
        }
        polled
    }

    /// End the whole process group now, and reap the launcher.
    /// The polite path is `QUIT` and a grace wait in the UI;
    /// this is what stands behind it, and what dropping the
    /// session does so no WebProcess outlives the browser.
    pub fn kill_group(&mut self) {
        self.kill_group_why("unspecified");
    }

    /// [`Session::kill_group`] with the reason written to
    /// run.log first, so a Skyward-initiated SIGKILL can never
    /// again masquerade as OOM in the log ovo sends.
    pub fn kill_group_why(&mut self, why: &str) {
        if self.exited.is_none() {
            self.append_log(&format!("[skyward] browser kill_group why={why} pid={} frames_read={} coalesced={}", self.child.id(), self.frames_read, self.coalesced));
            unsafe { libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = self.child.wait();
            self.exited = Some(None);
        }
    }

    /// Append one Skyward-side line to run.log (the file ovo
    /// sends), beside the launcher's own words.
    pub fn append_log(&self, line: &str) {
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&self.log_path) {
            let _ = writeln!(f, "{line}");
            let _ = f.sync_all();
        }
        eprintln!("{line}");
        let _ = skyward_sys::kmsg(line);
    }

    fn log_exit(&self, code: Option<i32>, signal: Option<i32>) {
        let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let avail = mem.lines().find(|l| l.starts_with("MemAvailable:")).unwrap_or("MemAvailable: ?");
        self.append_log(&format!(
            "[skyward] browser exit code={code:?} signal={signal:?} frames_read={} coalesced={} heartbeat_age_ms={} {avail}",
            self.frames_read,
            self.coalesced,
            self.last_heartbeat_at.map_or(-1, |at| at.elapsed().as_millis() as i64),
        ));
    }

    /// Heartbeat stale beyond `limit` after a startup grace:
    /// launcher main loop stalled while the child still lives.
    pub fn heartbeat_stale(&self, limit: Duration) -> bool {
        if self.exited.is_some() || self.spawned_at.elapsed() < Duration::from_secs(30) {
            return false;
        }
        self.last_heartbeat_at.is_none_or(|at| at.elapsed() >= limit)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.kill_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encoding_round_trips_and_keeps_urls_readable() {
        for text in ["https://www.baidu.com/s?wd=你好 world", "a\tb\nc%d+e", "", "plain", "搜索/路径?x=1&y=2"] {
            assert_eq!(percent_decode(&percent_encode(text)).as_deref(), Some(text), "{text:?}");
        }
        assert_eq!(percent_encode("https://example.com/a b"), "https://example.com/a%20b");
        assert_eq!(percent_encode("你"), "%E4%BD%A0");
        assert_eq!(percent_encode_query("a&b+c#d"), "a%26b%2Bc%23d");
        // A plus is a plus, and a broken escape is nothing.
        assert_eq!(percent_decode("a+b").as_deref(), Some("a+b"));
        assert_eq!(percent_decode("%zz"), None);
        assert_eq!(percent_decode("%4"), None);
        assert_eq!(percent_decode("%FF%FF"), None);
    }

    #[test]
    fn commands_write_the_protocol_lines() {
        assert_eq!(Cmd::Load("https://example.com/搜索".into()).line(), "LOAD\thttps://example.com/%E6%90%9C%E7%B4%A2");
        assert_eq!(Cmd::Back.line(), "BACK");
        assert_eq!(Cmd::Touch { phase: TouchPhase::Down, id: 0, x: 10, y: 20, time_ms: 123 }.line(), "TOUCH\tdown\t0\t10\t20\t123");
        assert_eq!(Cmd::Scroll { dx: 0, dy: -120, x: 540, y: 900 }.line(), "SCROLL\t0\t-120\t540\t900");
        assert_eq!(Cmd::Insert("你好".into()).line(), "INSERT\t%E4%BD%A0%E5%A5%BD");
        assert_eq!(Cmd::Key(NamedKey::Backspace).line(), "KEY\tBackspace");
        assert_eq!(Cmd::Resize { w: 1080, h: 1044 }.line(), "RESIZE\t1080\t1044");
        assert_eq!(Cmd::Quit.line(), "QUIT");
        assert_eq!(Cmd::NeedFull.line(), "NEED_FULL");
    }

    #[test]
    fn events_parse_and_the_unknown_is_dropped() {
        assert_eq!(parse_event("READY"), Some(BrowserEvent::Ready));
        assert_eq!(
            parse_event("STATE\t%E4%BD%A0%E5%A5%BD\thttps://example.com/\t1\t450\t1\t0"),
            Some(BrowserEvent::State { title: "你好".into(), uri: "https://example.com/".into(), loading: true, progress_permille: 450, can_back: true, can_forward: false })
        );
        assert_eq!(parse_event("FOCUS\t1\tsearch"), Some(BrowserEvent::Focus { editable: true, kind: "search".into() }));
        assert_eq!(parse_event("FOCUS\t0\t"), Some(BrowserEvent::Focus { editable: false, kind: String::new() }));
        assert_eq!(parse_event("ERROR\tDNS%20failed"), Some(BrowserEvent::Error("DNS failed".into())));
        assert_eq!(parse_event("SNAPSHOT\t7\t182\t1080\t1920"), Some(BrowserEvent::Snapshot { seq: 7, ms: 182, w: 1080, h: 1920 }));
        assert_eq!(
            parse_event("HEARTBEAT\t100\t90\t3\t23\t39"),
            Some(BrowserEvent::Heartbeat { frames: 100, presented: 90, snapshots: 3, age_p50_ms: Some(23), age_p90_ms: Some(39) })
        );
        assert_eq!(
            parse_event("HEARTBEAT\t100\t90\t3"),
            Some(BrowserEvent::Heartbeat { frames: 100, presented: 90, snapshots: 3, age_p50_ms: None, age_p90_ms: None })
        );
        assert_eq!(parse_event("WAT\t1"), None);
        assert_eq!(parse_event("STATE\tonly-title"), None);
        assert_eq!(parse_event("STATE\tt\tu\t2\t0\t0\t0"), None);
        assert_eq!(parse_event(""), None);
    }

    #[test]
    fn the_page_state_follows_events() {
        let mut state = PageState::default();
        assert!(state.apply(&BrowserEvent::Ready));
        assert!(!state.apply(&BrowserEvent::Ready), "the same word twice changes nothing");
        assert!(state.apply(&parse_event("STATE\tT\thttps://a.example/\t1\t100\t0\t0").unwrap()));
        assert!(state.loading && state.progress_permille == 100 && !state.can_back);
        assert!(state.apply(&parse_event("ERROR\tboom").unwrap()));
        assert_eq!(state.error.as_deref(), Some("boom"));
        assert!(!state.loading);
        // Loading again clears the error it left.
        assert!(state.apply(&parse_event("STATE\tT\thttps://a.example/\t1\t10\t1\t0").unwrap()));
        assert!(state.error.is_none() && state.can_back);
        assert!(state.apply(&parse_event("FOCUS\t1\ttext").unwrap()));
        assert!(state.editable);
        assert!(state.apply(&parse_event("SNAPSHOT\t1\t182\t1080\t1920").unwrap()));
        assert_eq!((state.snapshots, state.snapshot_ms), (1, 182));
    }

    #[test]
    fn browser_prefs_map_to_launcher_zoom_and_ua() {
        let mobile = BrowserPrefs::default();
        assert_eq!(mobile.launcher_zoom(), MOBILE_ZOOM);
        assert!(mobile.user_agent().contains("Mobile"));
        let desktop = BrowserPrefs { desktop: true, ..mobile };
        assert_eq!(desktop.launcher_zoom(), 1.0);
        assert!(!desktop.user_agent().contains("Mobile"));
        let zoomed = BrowserPrefs { zoom_percent: 150, ..mobile };
        assert!((zoomed.launcher_zoom() - MOBILE_ZOOM * 1.5).abs() < 0.001);
        // Out-of-range percents clamp, never reach the launcher raw.
        assert_eq!(BrowserPrefs { zoom_percent: 999, ..mobile }.launcher_zoom(), MOBILE_ZOOM * 2.0);
    }

    #[test]
    fn typed_words_become_addresses_or_searches() {
        assert_eq!(normalize_url("  ").as_deref(), None);
        assert_eq!(normalize_url("https://example.com/x").as_deref(), Some("https://example.com/x"));
        assert_eq!(normalize_url("file:///data/wpe/start.html").as_deref(), Some("file:///data/wpe/start.html"));
        assert_eq!(normalize_url("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(normalize_url("www.baidu.com").as_deref(), Some("https://www.baidu.com"));
        assert_eq!(normalize_url("example.com/path?q=1").as_deref(), Some("https://example.com/path?q=1"));
        assert_eq!(normalize_url("192.168.1.1:8080/admin").as_deref(), Some("https://192.168.1.1:8080/admin"));
        assert_eq!(normalize_url("localhost:8000").as_deref(), Some("http://localhost:8000"));
        assert_eq!(normalize_url("你好 世界").as_deref(), Some("https://www.baidu.com/s?wd=%E4%BD%A0%E5%A5%BD%20%E4%B8%96%E7%95%8C"));
        assert_eq!(normalize_url("weather").as_deref(), Some("https://www.baidu.com/s?wd=weather"));
        assert_eq!(normalize_url("a&b").as_deref(), Some("https://www.baidu.com/s?wd=a%26b"));
    }

    #[test]
    fn the_layout_on_the_pd2031() {
        // 1080x2400 at density 480: 3 px to the dp.
        let layout = Layout::new(1080, 2400, 3.0);
        assert_eq!(layout.status_h, 156.0);
        assert_eq!(layout.chrome_h, 378.0);
        assert_eq!(layout.viewport_y, 534.0);
        assert_eq!(layout.viewport_h, 1866);
        assert_eq!(layout.button_rect(0), (0.0, 156.0, 180.0, 198.0));
        assert_eq!(layout.button_rect(3), (900.0, 156.0, 180.0, 198.0));
        assert_eq!(layout.hit(10.0, 10.0), Hit::Status);
        assert_eq!(layout.hit(90.0, 255.0), Hit::Button(0));
        assert_eq!(layout.hit(270.0, 255.0), Hit::Button(1));
        assert_eq!(layout.hit(450.0, 255.0), Hit::Button(2));
        assert_eq!(layout.hit(990.0, 255.0), Hit::Button(3));
        assert_eq!(layout.hit(630.0, 255.0), Hit::Title);
        assert_eq!(layout.hit(540.0, 450.0), Hit::UrlBar);
        assert_eq!(layout.hit(540.0, 1000.0), Hit::Viewport);
        assert_eq!(layout.viewport_xy(540.0, 1000.0, 1866), (540, 466));
        assert_eq!(layout.viewport_xy(-5.0, 9999.0, 1866), (0, 1865));
        // Keyboard (732 px) and candidate bar (144 px) over the
        // viewport's foot leave 990 px visible.
        assert_eq!(layout.visible_viewport_h(876.0), 990);
    }

    #[test]
    fn the_start_page_searches_and_links_without_a_network() {
        let html = start_page_html(false);
        assert!(html.contains("Skyward 浏览器"));
        assert!(html.contains("action=\"https://m.baidu.com/s\""));
        assert!(html.contains("https://m.bilibili.com/"));
        assert!(html.contains("https://m.jd.com/") && html.contains("https://m.weibo.cn/"));
        assert!(start_page_html(true).contains("https://www.bilibili.com/"));
        assert!(start_page_html(true).contains("action=\"https://www.baidu.com/s\""));
        assert_eq!(mobile_url("https://www.bilibili.com/video/BV1", false), "https://m.bilibili.com/video/BV1");
        assert_eq!(mobile_url("https://www.bilibili.com/video/BV1", true), "https://www.bilibili.com/video/BV1");
        assert_eq!(mobile_url("https://www.bilibili.com.evil.example/", false), "https://www.bilibili.com.evil.example/");
        // Same-path hosts keep the address; root-only hosts
        // rewrite the root and leave deep links standing.
        assert_eq!(mobile_url("https://www.baidu.com/s?wd=x", false), "https://m.baidu.com/s?wd=x");
        assert_eq!(mobile_url("https://www.jd.com/", false), "https://m.jd.com/");
        assert_eq!(mobile_url("https://www.jd.com", false), "https://m.jd.com/");
        assert_eq!(mobile_url("https://item.jd.com/123.html", false), "https://item.jd.com/123.html");
        assert_eq!(mobile_url("https://weibo.com/", false), "https://m.weibo.cn/");
        assert_eq!(mobile_url("https://weibo.com/u/123", false), "https://weibo.com/u/123");
        assert_eq!(mobile_url("https://music.163.com/song?id=1", false), "https://y.music.163.com/m/song?id=1");
        assert_eq!(mobile_url("https://www.taobao.com/", true), "https://www.taobao.com/");
        assert!(html.contains("name=wd"));
    }

    /// A stub launcher speaking the protocol over the FIFOs:
    /// READY and a STATE at once, every command logged, a
    /// 2x1 snapshot answered to SNAPSHOT, QUIT ending it.
    fn stub_bundle(root: &Path) {
        fs::create_dir_all(root.join("out")).unwrap();
        let script = "#!/bin/sh\n\
            printf 'READY\\nSTATE\\tStub\\thttps://example.com/\\t0\\t1000\\t1\\t0\\n' > \"$WPE_EVENT_FIFO\" &\n\
            exec 3<\"$WPE_CMD_FIFO\"\n\
            while IFS= read -r line <&3; do\n\
              printf '%s\\n' \"$line\" >> cmds.log\n\
              case \"$line\" in\n\
                QUIT) exit 0 ;;\n\
                SNAPSHOT) printf 'P6\\n2 1\\n255\\n\\377\\0\\0\\0\\377\\0' > frame.tmp && mv frame.tmp \"$WPE_SNAPSHOT_STREAM\" && printf 'SNAPSHOT\\t1\\t5\\t2\\t1\\n' > \"$WPE_EVENT_FIFO\" ;;\n\
              esac\n\
            done\n";
        fs::write(root.join("out/wpe-launcher"), script).unwrap();
        fs::write(root.join("out/wpe-helper"), b"helper").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("out/wpe-launcher"), fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn poll_until(session: &mut Session, mut done: impl FnMut(&Session, &Polled) -> bool) -> Polled {
        let began = Instant::now();
        loop {
            let polled = session.poll();
            if done(session, &polled) {
                return polled;
            }
            assert!(began.elapsed() < Duration::from_secs(10), "the stub launcher did not answer");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_session_speaks_the_protocol_over_the_fifos() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        stub_bundle(&root);
        let mut session = Session::spawn_with_env(&root, 1080, 1920, Vec::new(), BrowserPrefs::default(), None).unwrap();
        // READY and STATE arrive; the start page stands written.
        poll_until(&mut session, |s, _| s.state.ready && s.state.title == "Stub");
        assert!(root.join(START_PAGE).is_file());
        assert!(session.state.can_back);
        // A command reaches the launcher, and the snapshot it
        // asks for after it comes back as a frame.
        session.send(Cmd::Load("https://example.com/".into()));
        poll_until(&mut session, |s, p| p.new_frame && s.frame.as_ref().is_some_and(|f| (f.w, f.h) == (2, 1)));
        let frame = session.frame.as_ref().unwrap();
        assert_eq!(&frame.rgba[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
        // The frame above may be the session's first snapshot
        // ask answering, ahead of the LOAD being read: wait
        // for the launcher to log the LOAD itself.
        poll_until(&mut session, |_, _| fs::read_to_string(root.join("cmds.log")).is_ok_and(|c| c.contains("LOAD\t")));
        let cmds = fs::read_to_string(root.join("cmds.log")).unwrap();
        assert!(cmds.contains("LOAD\thttps://example.com/"), "{cmds:?}");
        assert!(cmds.contains("SNAPSHOT"), "{cmds:?}");
        // QUIT ends it cleanly, code and all.
        session.send(Cmd::Quit);
        let polled = poll_until(&mut session, |_, p| p.exited.is_some());
        assert_eq!(polled.exited, Some(Some(0)));
    }

    #[test]
    fn a_burst_of_snapshot_notices_coalesces_to_the_newest() {
        // A stub answering SNAPSHOT with three notices at
        // once, as a launcher streaming faster than the UI
        // polls leaves them queued in the pipe.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fs::create_dir_all(root.join("out")).unwrap();
        let script = "#!/bin/sh\n\
            printf 'READY\\n' > \"$WPE_EVENT_FIFO\" &\n\
            exec 3<\"$WPE_CMD_FIFO\"\n\
            while IFS= read -r line <&3; do\n\
              case \"$line\" in\n\
                QUIT) exit 0 ;;\n\
                SNAPSHOT) printf 'P6\\n2 1\\n255\\n\\377\\0\\0\\0\\377\\0' > frame.tmp && mv frame.tmp \"$WPE_SNAPSHOT_STREAM\" && printf 'SNAPSHOT\\t1\\t5\\t2\\t1\\nSNAPSHOT\\t2\\t5\\t2\\t1\\nSNAPSHOT\\t3\\t5\\t2\\t1\\n' > \"$WPE_EVENT_FIFO\" ;;\n\
              esac\n\
            done\n";
        fs::write(root.join("out/wpe-launcher"), script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("out/wpe-launcher"), fs::Permissions::from_mode(0o755)).unwrap();
        let mut session = Session::spawn_with_env(&root, 1080, 1920, Vec::new(), BrowserPrefs::default(), None).unwrap();
        // The gated poll drains events without reading the
        // frame file: notices arrive, no frame stands yet.
        let polled = {
            let began = Instant::now();
            loop {
                let polled = session.poll_gated(false);
                if polled.snapshot_events >= 3 {
                    break polled;
                }
                assert!(began.elapsed() < Duration::from_secs(10), "the stub launcher did not answer");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        assert!(!polled.new_frame && session.frame.is_none(), "the gate held the read back");
        assert_eq!(
            polled.events.iter().filter(|e| matches!(e, BrowserEvent::Snapshot { .. })).count(),
            1,
            "only the newest notice stands: {:?}",
            polled.events
        );
        // Opening the gate reads the newest frame once, and
        // the notices it superseded are counted coalesced.
        let polled = poll_until(&mut session, |_, p| p.new_frame);
        assert!(session.frame.is_some());
        assert!(polled.coalesced + session.coalesced >= 2, "coalesced {} + {}", polled.coalesced, session.coalesced);
        session.send(Cmd::Quit);
        poll_until(&mut session, |_, p| p.exited.is_some());
    }

    fn write_stream(path: &Path, bytes: &[u8]) {
        // Atomic replace, as the launcher publishes: a new
        // inode each time, so the stamp always moves.
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, bytes).unwrap();
        fs::rename(&tmp, path).unwrap();
    }

    fn skf2(w: u32, h: u32, seq: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = b"SKF2".to_vec();
        for v in [w, h, seq, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(rgba);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn skd1(w: u32, h: u32, seq: u32, base: u32, x: u32, y: u32, rw: u32, rh: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = b"SKD1".to_vec();
        for v in [w, h, seq, base, x, y, rw, rh] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(rgba);
        out
    }

    #[test]
    fn cumulative_deltas_apply_over_their_base_and_refuse_a_wrong_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.raw");
        let mut source = SnapshotSource::new(path.clone());
        let mut current: Option<SnapshotFrame> = None;
        // 2x2 full frame, seq 10: red green / blue white.
        let full = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        write_stream(&path, &skf2(2, 2, 10, &full));
        assert!(source.poll_frame(&mut current));
        assert_eq!(current.as_ref().unwrap().rgba, full);
        assert_eq!(source.last_read().kind, FrameKind::Full);
        assert_eq!(source.last_read().bytes, 20 + 16);
        // Delta seq 12 (11 coalesced unread) cumulative from
        // base 10: right column becomes black/yellow.
        write_stream(&path, &skd1(2, 2, 12, 10, 1, 0, 1, 2, &[0, 0, 0, 255, 255, 255, 0, 255]));
        assert!(source.poll_frame(&mut current));
        assert_eq!(current.as_ref().unwrap().rgba, [255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255]);
        assert_eq!(source.deltas_applied, 1);
        assert_eq!(source.last_read().kind, FrameKind::Delta);
        assert_eq!(source.last_read().bytes, 36 + 8);
        // A delta from a base never read here (its full was
        // coalesced away) is refused whole: frame untouched,
        // NEED_FULL asked once.
        write_stream(&path, &skd1(2, 2, 21, 20, 0, 0, 2, 2, &[9; 16]));
        assert!(!source.poll_frame(&mut current));
        assert_eq!(current.as_ref().unwrap().rgba[0], 255, "the standing frame stands");
        assert!(source.take_needs_full());
        assert!(!source.take_needs_full(), "asked once");
        assert_eq!(source.deltas_refused, 1);
        // The asked-for full re-bases; deltas apply again.
        write_stream(&path, &skf2(2, 2, 22, &[9; 16]));
        assert!(source.poll_frame(&mut current));
        write_stream(&path, &skd1(2, 2, 23, 22, 0, 1, 2, 1, &[1, 2, 3, 255, 4, 5, 6, 255]));
        assert!(source.poll_frame(&mut current));
        assert_eq!(&current.as_ref().unwrap().rgba[8..], &[1, 2, 3, 255, 4, 5, 6, 255]);
        // A PPM snapshot in between drops the base: the next
        // delta is refused, never applied over the snapshot.
        write_stream(&path, b"P6\n2 2\n255\n\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c");
        assert!(source.poll_frame(&mut current));
        write_stream(&path, &skd1(2, 2, 24, 22, 0, 0, 1, 1, &[0, 0, 0, 255]));
        assert!(!source.poll_frame(&mut current));
        assert!(source.take_needs_full());
        // Legacy SKFR still reads (older launcher), base-less.
        let mut legacy = b"SKFR".to_vec();
        legacy.extend_from_slice(&2u32.to_le_bytes());
        legacy.extend_from_slice(&2u32.to_le_bytes());
        legacy.extend_from_slice(&full);
        write_stream(&path, &legacy);
        assert!(source.poll_frame(&mut current));
        assert_eq!(current.as_ref().unwrap().rgba, full);
    }

    #[test]
    fn a_launcher_that_dies_at_once_is_an_exit_not_a_hang() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("out/wpe-launcher"), "#!/bin/sh\nexit 7\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("out/wpe-launcher"), fs::Permissions::from_mode(0o755)).unwrap();
        let mut session = Session::spawn_with_env(&root, 1080, 1920, Vec::new(), BrowserPrefs::default(), None).unwrap();
        let polled = poll_until(&mut session, |_, p| p.exited.is_some());
        assert_eq!(polled.exited, Some(Some(7)));
        assert!(!session.state.ready);
    }
}
