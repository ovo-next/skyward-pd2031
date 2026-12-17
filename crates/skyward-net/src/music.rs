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
    Netease,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Netease => "网易云",
        }
    }
    fn tag(self) -> &'static str {
        match self {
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
        bail!("{what} answered {status}: {}", body.trim());
    }
    Ok(body)
}

/// Search NetEase for completely free songs. An empty query
/// browses a popular shelf so the page is never blank. Hits
/// that are VIP, paid or unplayable are filtered out in
/// [`parse_netease`], so an empty answer can also mean
/// "everything found was paid" — the UI says so.
pub fn search(agent: &ureq::Agent, query: &str) -> Result<Vec<OnlineSong>> {
    let q = if query.trim().is_empty() {
        "流行歌曲"
    } else {
        query.trim()
    };
    // Ask for more than the list shows: the free filter below
    // throws the paid hits away, and a page of twenty can
    // leave only a handful of free songs standing.
    let url = format!(
        "https://music.163.com/api/cloudsearch/pc?s={}&type=1&offset=0&limit=50",
        encode(q)
    );
    let body = get_text(agent, &url, "网易云搜索")?;
    parse_netease(&body)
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
        .take(20)
        .collect())
}

/// The outer stream address for a NetEase song id: it
/// redirects to the mp3 itself. The id came out of the
/// search answer (or a pseudo-path), so it must be digits
/// before it is put in an address.
fn netease_stream_url(id: &str) -> Result<String> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        bail!("网易云 song id is not a number: {id}");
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
        Source::Netease => netease_stream_url(&song.id)?,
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
    fn netease_lists_only_completely_free_songs() {
        // The cloudsearch shape: fee 0/8 with privilege.pl > 0
        // is listed; VIP (fee 1), unplayable (pl 0) and a hit
        // with no privilege block at all are not, however
        // famous the song.
        let body = r#"{"code":200,"result":{"songCount":6,"songs":[
            {"id":387516,"name":"100种生活","fee":0,"dt":287499,
             "ar":[{"name":"卢广仲"}],"al":{"name":"100种生活"},
             "privilege":{"pl":320000,"fee":0}},
            {"id":2,"name":"低音质免费","fee":8,"dt":187000,
             "ar":[{"name":"甲"},{"name":"乙"}],"al":{"name":"专辑"},
             "privilege":{"pl":128000}},
            {"id":3,"name":"VIP歌","fee":1,"dt":269000,
             "ar":[{"name":"周杰伦"}],"al":{"name":"叶惠美"},
             "privilege":{"pl":320000}},
            {"id":4,"name":"没版权","fee":0,"dt":200000,
             "ar":[{"name":"丙"}],"al":{"name":""},
             "privilege":{"pl":0}},
            {"id":5,"name":"无privilege","fee":0,"dt":200000,
             "ar":[{"name":"丁"}],"al":{"name":""}},
            {"id":6,"fee":0,"dt":200000,"ar":[],"al":{},
             "privilege":{"pl":128000}}]}}"#;
        let songs = parse_netease(body).unwrap();
        assert_eq!(songs.len(), 2);
        assert_eq!(songs[0].title, "100种生活");
        assert_eq!(songs[0].artist, "卢广仲");
        assert_eq!(songs[0].album, "100种生活");
        // 287499 ms rounds to 287 s, not 288 and not 287.499.
        assert_eq!(songs[0].dur_sec, 287);
        assert_eq!(songs[0].path(), "netease:387516");
        assert_eq!(songs[0].source.label(), "网易云");
        // fee 8 (free, lower quality) is listed, artists joined.
        assert_eq!(songs[1].title, "低音质免费");
        assert_eq!(songs[1].artist, "甲 / 乙");
        assert_eq!(songs[1].dur_sec, 187);
    }

    #[test]
    fn netease_all_paid_is_empty_not_an_error() {
        let body = r#"{"code":200,"result":{"songs":[
            {"id":3,"name":"VIP歌","fee":1,"dt":269000,
             "ar":[{"name":"周杰伦"}],"al":{"name":"叶惠美"},
             "privilege":{"pl":320000}}]}}"#;
        assert!(parse_netease(body).unwrap().is_empty());
        // A refused search, though, says its code out loud.
        assert!(parse_netease(r#"{"code":-460,"result":{}}"#).is_err());
        assert!(parse_netease(r#"{"code":200}"#).is_err());
    }

    #[test]
    fn netease_stream_url_needs_a_numeric_id() {
        assert_eq!(
            netease_stream_url("387516").unwrap(),
            "https://music.163.com/song/media/outer/url?id=387516.mp3"
        );
        assert!(netease_stream_url("").is_err());
        assert!(netease_stream_url("387516&x=1").is_err());
        assert!(netease_stream_url("MUSIC_118990").is_err());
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
