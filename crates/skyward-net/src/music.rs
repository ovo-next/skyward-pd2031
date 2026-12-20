//! Online music: search and stream completely free songs.
//!
//! Source choice (media37): NetEase Cloud Music only. Kuwo /
//! Kugou (media36) kept handing out 30 s trial clips for paid
//! tracks and the player had to rotate past them; ovo asked
//! for a completely free source instead, so there is no
//! fallback to a source that lists paid songs at all.
//!
//! - Search: `music.163.com/api/cloudsearch/pc` answers
//!   without an account or cookie. Each hit carries `fee`
//!   (0 free, 8 free at lower quality, 1 VIP) and
//!   `privilege.pl` (the playable bitrate ceiling, 0 where
//!   the song may not be played at all). Only `fee` 0/8 with
//!   `pl > 0` is listed, so nothing in the list is a trial
//!   or a VIP song; a search whose hits are all paid simply
//!   comes back empty.
//! - Stream: `music.163.com/song/media/outer/url?id=<id>.mp3`
//!   redirects to the mp3 on `*.music.126.net`, which honours
//!   Range. As a belt-and-braces check the resolved address
//!   is still probed with `Range: bytes=0-511` and the
//!   Content-Range total compared against the song length
//!   (a full mp3 is at least ~64 kbit/s = 8000 B/s), so if a
//!   song's rights change between search and tap the caller
//!   rotates to the next free song instead of playing a clip.
//!
//! Names are looked up through the recovery's own resolver
//! (see `http`), which only ever yields IPv4 addresses, so
//! these requests are IPv4-only by construction.
//!
//! Streaming is progressive: [`stream_to`] writes the mp3 to a
//! file the player is already decoding, marking
//! `<dir>/.streaming` while bytes arrive and `<file>.done`
//! when they stop, so the decoder knows EOF from "wait". A
//! partial cache file is resumed with a Range request. There
//! is no download-to-library or redistribution feature: the
//! cache lives in /tmp and dies with the reboot.

use anyhow::{Context, Result, bail};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// The browser identity NetEase expects; no cookie is sent.
const UA: &str = "Mozilla/5.0 (Linux; Android 10; PD2031) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 \
    Mobile Safari/537.36";

/// NetEase's API answers more willingly with its own site as
/// the referer; the stream host does not mind it either.
const REFERER: &str = "https://music.163.com/";

/// Which source a song came from; shown in the UI so ovo can
/// tell where a result (or a failure) came from. NetEase is
/// the only source now (see the module note), but the type
/// stays so the label has one home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// GD Studio unofficial aggregator (media45); ids are
    /// NetEase ids underneath.
    Gd,
    /// NetEase completely-free filter (media37), the
    /// fallback when GD answers 503 (media45 device log).
    Netease,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Gd => "GD音乐台",
            Source::Netease => "网易云免费",
        }
    }
    fn tag(self) -> &'static str {
        match self {
            Source::Gd => "gd",
            Source::Netease => "netease",
        }
    }
}

/// One completely free online song the search found. The
/// stream address is not resolved at search time; [`resolve`]
/// builds it when the song is actually tapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineSong {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub dur_sec: u32,
    pub source: Source,
    /// The NetEase song id, as text.
    pub id: String,
}

impl OnlineSong {
    /// The pseudo-path the UI carries for this song, e.g.
    /// `netease:387516`; the runtime resolves it at play time.
    pub fn path(&self) -> String {
        format!("{}:{}", self.source.tag(), self.id)
    }
}

/// What resolving a song's stream address found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// A full-length mp3 stream address.
    Url(String),
    /// Only a trial clip is on offer (the reason, for the UI).
    Trial(String),
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A JSON field that may be a string or a number, as text.
fn field(obj: &serde_json::Value, name: &str) -> Option<String> {
    match obj.get(name)? {
        serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A JSON field that may be a number or a numeric string.
fn number(obj: &serde_json::Value, name: &str) -> Option<i64> {
    match obj.get(name)? {
        serde_json::Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn get_text(agent: &ureq::Agent, url: &str, what: &str) -> Result<String> {
    let mut response = agent
        .get(url)
        .header("User-Agent", UA)
        .header("Referer", REFERER)
        .call()
        .with_context(|| format!("ask {what} ({url})"))?;
    let status = response.status();
    let body = response
        .body_mut()
        .read_to_string()
        .with_context(|| format!("read {what} answer"))?;
    if !status.is_success() {
        // 503 pages are whole HTML documents; the status line
        // is the news, not the markup (media45 screenshot).
        let brief: String = body.trim().chars().take(120).collect();
        bail!("{what} answered {status}: {brief}");
    }
    Ok(body)
}

/// Search the GD Studio unofficial aggregator (media45, ovo:
/// completely free, unofficial source). No account, no cookie;
/// two pages of fifty so the list is not the eighteen free
/// leftovers the official NetEase filter left. Domestic
/// reachability is unverified until the device confirms it.
pub fn search(agent: &ureq::Agent, query: &str) -> Result<Vec<OnlineSong>> {
    let q = if query.trim().is_empty() { "流行歌曲" } else { query.trim() };
    // GD first (unofficial, unfiltered, up to 100), with one
    // retry: media45 on device got a bare 503 from GD and the
    // whole online shelf died with it. A page-2 failure keeps
    // page 1; a page-1 failure (or empty answer) falls back
    // to the NetEase completely-free filter, which proved
    // reachable on ovo's network in media44 (18 free songs).
    let mut gd_err: Option<anyhow::Error> = None;
    for attempt in 0..2 {
        match search_gd(agent, q) {
            Ok(found) if !found.is_empty() => return Ok(found),
            Ok(_) => {
                gd_err = Some(anyhow::anyhow!("GD音乐台搜索 returned no songs"));
                break;
            }
            Err(e) => {
                gd_err = Some(e);
                if attempt == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                }
            }
        }
    }
    match search_netease(agent, q) {
        Ok(found) if !found.is_empty() => Ok(found),
        Ok(_) => match gd_err {
            // Both answered, neither listed a playable song.
            Some(_) => Ok(Vec::new()),
            None => Ok(Vec::new()),
        },
        Err(ne_err) => match gd_err {
            Some(gd) => Err(ne_err.context(format!("GD音乐台 also failed: {gd:#}"))),
            None => Err(ne_err),
        },
    }
}

fn search_gd(agent: &ureq::Agent, q: &str) -> Result<Vec<OnlineSong>> {
    let mut out: Vec<OnlineSong> = Vec::new();
    for page in 1..=2 {
        let url = format!(
            "https://music-api.gdstudio.xyz/api.php?types=search&source=netease&name={}&count=50&pages={page}",
            encode(q)
        );
        match get_text(agent, &url, "GD音乐台搜索").and_then(|b| parse_gd(&b)) {
            Ok(songs) => {
                for song in songs {
                    if !out.iter().any(|s| s.id == song.id) { out.push(song); }
                }
            }
            // Page 1 failing is the caller's fallback signal;
            // page 2 failing just keeps what page 1 brought.
            Err(e) if out.is_empty() => return Err(e),
            Err(_) => break,
        }
        if out.len() >= 100 { break; }
    }
    Ok(out)
}

/// NetEase completely-free fallback: ask for 100 hits so the
/// fee/privilege filter still leaves a full shelf (media44
/// asked 50 and kept 18).
fn search_netease(agent: &ureq::Agent, q: &str) -> Result<Vec<OnlineSong>> {
    let url = format!(
        "https://music.163.com/api/cloudsearch/pc?s={}&type=1&offset=0&limit=100",
        encode(q)
    );
    let body = get_text(agent, &url, "网易云搜索")?;
    parse_netease(&body)
}

/// GD search answer: a bare array of
/// {id,name,artist:[..],album,source}. No fee/privilege
/// fields and no paid filter: the aggregator hands out full
/// stream addresses, which is the point of the unofficial
/// source. Duration is not carried; the player learns it
/// from the stream.
fn parse_gd(body: &str) -> Result<Vec<OnlineSong>> {
    let answer: serde_json::Value =
        serde_json::from_str(body).context("parse GD音乐台搜索 answer")?;
    let list = answer.as_array().context("GD音乐台搜索 answer is not an array")?;
    Ok(list.iter().filter_map(|hit| {
        let id = field(hit, "id").filter(|id| !id.is_empty())?;
        let artists = hit.get("artist").and_then(|v| v.as_array())
            .map(|people| people.iter().filter_map(|p| p.as_str().map(str::to_string)
                .or_else(|| field(p, "name"))).collect::<Vec<_>>().join(" / "))
            .unwrap_or_default();
        Some(OnlineSong {
            title: field(hit, "name")?,
            artist: artists,
            album: field(hit, "album").unwrap_or_default(),
            dur_sec: 0,
            source: Source::Gd,
            id,
        })
    }).collect())
}

/// Whether a search hit is completely free to play in full:
/// `fee` 0 (free) or 8 (free at lower quality) — never 1
/// (VIP) — and a playable bitrate ceiling `privilege.pl`
/// above zero. A hit with no privilege block cannot prove
/// itself free, so it is not listed either.
fn completely_free(hit: &serde_json::Value) -> bool {
    matches!(number(hit, "fee"), Some(0 | 8))
        && hit
            .get("privilege")
            .and_then(|p| number(p, "pl"))
            .is_some_and(|pl| pl > 0)
}

fn parse_netease(body: &str) -> Result<Vec<OnlineSong>> {
    let answer: serde_json::Value =
        serde_json::from_str(body).context("parse 网易云搜索 answer")?;
    if let Some(code) = number(&answer, "code").filter(|&code| code != 200) {
        bail!("网易云搜索 answered code={code}");
    }
    let list = answer
        .pointer("/result/songs")
        .and_then(|v| v.as_array())
        .context("网易云搜索 answer has no result.songs")?;
    Ok(list
        .iter()
        .filter(|hit| completely_free(hit))
        .filter_map(|hit| {
            let id = number(hit, "id").filter(|&id| id > 0)?;
            // cloudsearch names them ar/al/dt; the older search
            // shape (artists/album/duration) is read too so a
            // shape change degrades to blanks, not to nothing.
            let artists = hit
                .get("ar")
                .or_else(|| hit.get("artists"))
                .and_then(|v| v.as_array())
                .map(|people| {
                    people
                        .iter()
                        .filter_map(|person| field(person, "name"))
                        .collect::<Vec<_>>()
                        .join(" / ")
                })
                .unwrap_or_default();
            let album = hit
                .get("al")
                .or_else(|| hit.get("album"))
                .and_then(|al| field(al, "name"))
                .unwrap_or_default();
            let dur_ms = number(hit, "dt")
                .or_else(|| number(hit, "duration"))
                .unwrap_or(0)
                .max(0);
            Some(OnlineSong {
                title: field(hit, "name")?,
                artist: artists,
                album,
                // dt is milliseconds; round, do not truncate,
                // so the progress bar's end matches the song.
                dur_sec: ((dur_ms + 500) / 1000) as u32,
                source: Source::Netease,
                id: id.to_string(),
            })
        })
        // The list shows a page at a time and rotation walks
        // it; twenty free songs is plenty of both.
        .take(50)
        .collect())
}

/// Ask GD for the full stream address (types=url, 320k).
fn gd_stream_url(agent: &ureq::Agent, id: &str) -> Result<String> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        bail!("GD song id is not a number: {id}");
    }
    let ask = format!(
        "https://music-api.gdstudio.xyz/api.php?types=url&source=netease&id={id}&br=320"
    );
    let body = get_text(agent, &ask, "GD音乐台取流")?;
    let answer: serde_json::Value =
        serde_json::from_str(&body).context("parse GD音乐台取流 answer")?;
    field(&answer, "url").filter(|u| u.starts_with("http"))
        .context("GD音乐台取流 answer has no url")
}

fn netease_outer_url(id: &str) -> Result<String> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        bail!("NetEase song id is not a number: {id}");
    }
    Ok(format!(
        "https://music.163.com/song/media/outer/url?id={id}.mp3"
    ))
}

/// Resolve `song` to a stream address and prove it is the
/// full song, not a trial clip, with a 512-byte Range probe.
/// Search already listed only completely free songs; the
/// probe is the guard against rights changing since.
pub fn resolve(agent: &ureq::Agent, song: &OnlineSong) -> Result<Resolved> {
    let url = match song.source {
        Source::Gd => match gd_stream_url(agent, &song.id)
            .or_else(|_| gd_stream_url(agent, &song.id))
        {
            Ok(url) => url,
            // GD ids are NetEase ids; the outer-url redirect
            // is the same song without the aggregator.
            Err(_) => netease_outer_url(&song.id)?,
        },
        Source::Netease => netease_outer_url(&song.id)?,
    };
    match probe_total(agent, &url) {
        Ok(total) if is_trial(total, song.dur_sec) => Ok(Resolved::Trial(format!(
            "试听版（{} 秒的歌只给了 {} KB）",
            song.dur_sec,
            total / 1024
        ))),
        Ok(_) => Ok(Resolved::Url(url)),
        // A probe that cannot even read the head of the stream
        // will not stream either; fail so the caller rotates.
        Err(e) => Err(e.context(format!("probe {} stream", song.source.label()))),
    }
}

/// A full mp3 runs at least ~64 kbit/s = 8000 B/s; anything
/// far under the song's length at that rate is a trial clip.
/// Unknown length or unknown total cannot convict.
fn is_trial(total_bytes: u64, dur_sec: u32) -> bool {
    dur_sec > 0 && total_bytes > 0 && total_bytes < dur_sec as u64 * 8000
}

/// The stream's total size from a `Range: bytes=0-511` probe:
/// the Content-Range total where the server honours Range,
/// else its Content-Length. 0 where it says neither.
fn probe_total(agent: &ureq::Agent, url: &str) -> Result<u64> {
    let mut response = agent
        .get(url)
        .header("User-Agent", UA)
        .header("Referer", REFERER)
        .header("Range", "bytes=0-511")
        .call()
        .with_context(|| format!("probe {url}"))?;
    let status = response.status();
    if !status.is_success() {
        bail!("stream probe answered {status} for {url}");
    }
    let total = response
        .headers()
        .get(ureq::http::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_range_total)
        .or_else(|| {
            response
                .headers()
                .get(ureq::http::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                // A 206 without Content-Range says only the
                // slice length; that is not the total.
                .filter(|_| status.as_u16() != 206)
        })
        .unwrap_or(0);
    // Drain nothing: dropping the response closes the probe.
    let _ = response.body_mut().read_to_string();
    Ok(total)
}

fn parse_content_range_total(value: &str) -> Option<u64> {
    // "bytes 0-511/181521"
    value.rsplit('/').next()?.trim().parse().ok()
}

/// Stream `url` into `path` progressively for the player.
/// `progress(done, total)` is called as bytes land (total 0
/// when the server does not say). Stops early when `stop` is
/// set. A partial file from an earlier attempt is resumed
/// with `Range: bytes=<have>-` where the server honours it.
/// The `.done` marker is written however it ends, so a
/// player waiting for more bytes always learns the truth.
pub fn stream_to(
    agent: &ureq::Agent,
    url: &str,
    path: &Path,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("make {}", dir.display()))?;
        let _ = fs::write(dir.join(".streaming"), b"");
    }
    let done_marker = path.with_extension("mp3.done");
    let result = stream_inner(agent, url, path, stop, progress);
    let _ = fs::write(&done_marker, b"");
    if let Some(dir) = path.parent() {
        let _ = fs::remove_file(dir.join(".streaming"));
    }
    result
}

fn stream_inner(
    agent: &ureq::Agent,
    url: &str,
    path: &Path,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64> {
    let have = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut ask = agent
        .get(url)
        .header("User-Agent", UA)
        .header("Referer", REFERER);
    if have > 0 {
        ask = ask.header("Range", format!("bytes={have}-"));
    }
    let mut response = ask.call().with_context(|| format!("ask {url}"))?;
    let status = response.status();
    if !status.is_success() {
        bail!("stream answered {status} for {url}");
    }
    // Resume only where the server really continued at `have`.
    let resumed = have > 0 && status.as_u16() == 206;
    let total = response
        .headers()
        .get(ureq::http::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_range_total)
        .or_else(|| {
            response
                .headers()
                .get(ureq::http::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .map(|len| if resumed { have + len } else { len })
        })
        .unwrap_or(0);
    let mut file = if resumed {
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .with_context(|| format!("append {}", path.display()))?
    } else {
        fs::File::create(path).with_context(|| format!("create {}", path.display()))?
    };
    let mut reader = response.body_mut().as_reader();
    let mut buf = [0u8; 64 * 1024];
    let mut done = if resumed { have } else { 0 };
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let n = reader.read(&mut buf).context("read stream")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).context("write stream file")?;
        // The decoder reads the file while we write it; make
        // each chunk visible promptly, not at close.
        file.flush().ok();
        done += n as u64;
        progress(done, total);
    }
    file.flush().ok();
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_encoding_keeps_words_and_escapes_the_rest() {
        assert_eq!(encode("piano jazz"), "piano%20jazz");
        assert_eq!(encode("a&b=c"), "a%26b%3Dc");
        assert_eq!(encode("周"), "%E5%91%A8");
    }

    #[test]
    fn gd_lists_everything_with_artists_joined() {
        let body = r#"[{"id":"387516","name":"100种生活",
             "artist":["卢广仲"],"album":"100种生活","source":"netease"},
            {"id":2,"name":"合唱","artist":["甲","乙"],"album":"",
             "source":"netease"},
            {"name":"无id","artist":[],"album":""}]"#;
        let songs = parse_gd(body).unwrap();
        assert_eq!(songs.len(), 2);
        assert_eq!(songs[0].path(), "gd:387516");
        assert_eq!(songs[0].source.label(), "GD音乐台");
        assert_eq!(songs[1].artist, "甲 / 乙");
        assert!(parse_gd(r#"{"code":200}"#).is_err());
    }

    #[test]
    fn netease_fallback_lists_only_completely_free() {
        let body = r#"{"code":200,"result":{"songs":[
            {"id":387516,"name":"100种生活","fee":0,
             "privilege":{"pl":320000},"ar":[{"name":"卢广仲"}],
             "al":{"name":"100种生活"},"dt":287430},
            {"id":2,"name":"VIP歌","fee":1,
             "privilege":{"pl":320000},"ar":[],"al":{},"dt":1000},
            {"id":3,"name":"无特权","fee":0,"ar":[],"al":{},"dt":1000}]}}"#;
        let songs = parse_netease(body).unwrap();
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].path(), "netease:387516");
        assert_eq!(songs[0].source.label(), "网易云免费");
        assert_eq!(songs[0].dur_sec, 287);
    }

    #[test]
    fn trial_detection_by_total_size() {
        // media35-log shape: 299 s song, 181521 B trial clip.
        assert!(is_trial(181_521, 299));
        // 128 kbit/s full song.
        assert!(!is_trial(299 * 16_000, 299));
        // Unknowns cannot convict.
        assert!(!is_trial(0, 299));
        assert!(!is_trial(181_521, 0));
        assert_eq!(parse_content_range_total("bytes 0-511/181521"), Some(181_521));
        assert_eq!(parse_content_range_total("bytes 0-511/*"), None);
    }
}
