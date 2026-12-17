//! Online music: search and stream from domestic sources.
//!
//! Source choice (media36): Openverse/Jamendo (media35) does not
//! load on ovo's network in mainland China, so the primary source
//! is Kuwo and the fallback Kugou, both reachable domestically
//! and both answering without an account or cookie:
//!
//! - Kuwo search: `search.kuwo.cn/r.s` (abslist NAME / ARTIST /
//!   ALBUM / DURATION / MUSICRID); stream address from
//!   `antiserver.kuwo.cn/anti.s?type=convert_url&format=mp3`,
//!   which answers plain text. `br=320kmp3` is deliberately NOT
//!   asked for: it returns a 30 s trial clip. Even without it,
//!   paid tracks resolve to a trial clip, so every resolved
//!   address is probed with `Range: bytes=0-511` and the
//!   Content-Range total is compared against the song length:
//!   a full mp3 is at least ~64 kbit/s (8000 B/s), a trial is
//!   far smaller. Trials are reported as such so the caller can
//!   rotate to the next candidate instead of playing 30 s.
//! - Kugou fallback: `mobiles.kugou.com/api/v3/search/song`,
//!   then `m.kugou.com/app/i/getSongInfo.php?cmd=playInfo`;
//!   only `pay_type=0` songs are listed, and the resolved
//!   address gets the same trial probe.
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

/// The browser identity both sources expect; no cookie is sent.
const UA: &str = "Mozilla/5.0 (Linux; Android 10; PD2031) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 \
    Mobile Safari/537.36";

/// Which domestic source a song came from; shown in the UI so
/// ovo can tell where a result (or a failure) came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Kuwo,
    Kugou,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Kuwo => "酷我",
            Source::Kugou => "酷狗",
        }
    }
    fn tag(self) -> &'static str {
        match self {
            Source::Kuwo => "kuwo",
            Source::Kugou => "kugou",
        }
    }
}

/// One online song the search found. The stream address is not
/// resolved at search time (both sources hand out short-lived
/// signed addresses); [`resolve`] fetches it when the song is
/// actually tapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineSong {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub dur_sec: u32,
    pub source: Source,
    /// Kuwo MUSICRID (`MUSIC_118990`) or Kugou hash.
    pub id: String,
}

impl OnlineSong {
    /// The pseudo-path the UI carries for this song, e.g.
    /// `kuwo:MUSIC_118990`; the runtime resolves it at play time.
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

/// Kuwo answers with HTML entities in names (`&amp;` and kin).
fn unescape(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

/// A JSON field that may be a string or a number, as text.
fn field<'a>(obj: &'a serde_json::Value, name: &str) -> Option<String> {
    match obj.get(name)? {
        serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn get_text(agent: &ureq::Agent, url: &str, what: &str) -> Result<String> {
    let mut response = agent
        .get(url)
        .header("User-Agent", UA)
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

/// Search Kuwo first, Kugou where Kuwo fails or finds nothing.
/// Both failures are reported together, in full, so the log
/// (and the wrapped UI status) names the real cause. An empty
/// query browses a popular shelf so the page is never blank.
pub fn search(agent: &ureq::Agent, query: &str) -> Result<Vec<OnlineSong>> {
    let q = if query.trim().is_empty() {
        "流行歌曲"
    } else {
        query.trim()
    };
    match search_kuwo(agent, q) {
        Ok(songs) if !songs.is_empty() => Ok(songs),
        Ok(_) => search_kugou(agent, q)
            .map_err(|e| anyhow::anyhow!("酷我没搜到；酷狗也失败：{e:#}")),
        Err(kuwo_err) => search_kugou(agent, q).map_err(|kugou_err| {
            anyhow::anyhow!("酷我失败：{kuwo_err:#}；酷狗失败：{kugou_err:#}")
        }),
    }
}

fn search_kuwo(agent: &ureq::Agent, query: &str) -> Result<Vec<OnlineSong>> {
    let url = format!(
        "https://search.kuwo.cn/r.s?client=kt&all={}&pn=0&rn=20\
         &uid=794762570&ver=kwplayer_ar_9.2.2.1&vipver=1\
         &show_copyright_off=1&newver=1&ft=music&cluster=0\
         &strategy=2012&encoding=utf8&rformat=json&vermerge=1&mobi=1",
        encode(query)
    );
    let body = get_text(agent, &url, "酷我搜索")?;
    parse_kuwo(&body)
}

fn parse_kuwo(body: &str) -> Result<Vec<OnlineSong>> {
    let answer: serde_json::Value =
        serde_json::from_str(body).context("parse 酷我搜索 answer")?;
    let list = answer
        .get("abslist")
        .and_then(|v| v.as_array())
        .context("酷我搜索 answer has no abslist")?;
    Ok(list
        .iter()
        .filter_map(|hit| {
            Some(OnlineSong {
                title: unescape(&field(hit, "NAME")?),
                artist: unescape(&field(hit, "ARTIST").unwrap_or_default()),
                album: unescape(&field(hit, "ALBUM").unwrap_or_default()),
                dur_sec: field(hit, "DURATION")
                    .and_then(|d| d.parse().ok())
                    .unwrap_or(0),
                source: Source::Kuwo,
                id: field(hit, "MUSICRID")?,
            })
        })
        .collect())
}

fn search_kugou(agent: &ureq::Agent, query: &str) -> Result<Vec<OnlineSong>> {
    let url = format!(
        "https://mobiles.kugou.com/api/v3/search/song?format=json\
         &keyword={}&page=1&pagesize=20",
        encode(query)
    );
    let body = get_text(agent, &url, "酷狗搜索")?;
    parse_kugou(&body)
}

fn parse_kugou(body: &str) -> Result<Vec<OnlineSong>> {
    let answer: serde_json::Value =
        serde_json::from_str(body).context("parse 酷狗搜索 answer")?;
    let list = answer
        .pointer("/data/info")
        .and_then(|v| v.as_array())
        .context("酷狗搜索 answer has no data.info")?;
    Ok(list
        .iter()
        // Paid songs resolve to nothing (or a trial); only free
        // ones are listed at all.
        .filter(|hit| field(hit, "pay_type").as_deref() == Some("0"))
        .filter_map(|hit| {
            Some(OnlineSong {
                title: unescape(&field(hit, "songname")?),
                artist: unescape(&field(hit, "singername").unwrap_or_default()),
                album: unescape(&field(hit, "album_name").unwrap_or_default()),
                dur_sec: field(hit, "duration")
                    .and_then(|d| d.parse::<f64>().ok())
                    .map(|d| d as u32)
                    .unwrap_or(0),
                source: Source::Kugou,
                id: field(hit, "hash")?,
            })
        })
        .collect())
}

/// Resolve `song` to a stream address and prove it is the full
/// song, not a trial clip, with a 512-byte Range probe.
pub fn resolve(agent: &ureq::Agent, song: &OnlineSong) -> Result<Resolved> {
    let url = match song.source {
        Source::Kuwo => {
            // No br=320kmp3: that parameter is what turns the
            // answer into a 30 s trial.
            let ask = format!(
                "https://antiserver.kuwo.cn/anti.s?type=convert_url\
                 &rid={}&format=mp3&response=url",
                encode(&song.id)
            );
            let body = get_text(agent, &ask, "酷我取流")?;
            let url = body.trim().to_string();
            if !url.starts_with("http") {
                bail!("酷我取流 answered no address: {url}");
            }
            url
        }
        Source::Kugou => {
            let ask = format!(
                "https://m.kugou.com/app/i/getSongInfo.php\
                 ?cmd=playInfo&hash={}",
                encode(&song.id)
            );
            let body = get_text(agent, &ask, "酷狗取流")?;
            parse_kugou_play(&body)?
        }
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

fn parse_kugou_play(body: &str) -> Result<String> {
    let answer: serde_json::Value =
        serde_json::from_str(body).context("parse 酷狗取流 answer")?;
    if field(&answer, "status").as_deref() != Some("1") {
        bail!(
            "酷狗取流 status={} errcode={}（多半是付费歌）",
            field(&answer, "status").unwrap_or_default(),
            field(&answer, "errcode").unwrap_or_default()
        );
    }
    if let Some(url) = field(&answer, "url").filter(|u| u.starts_with("http")) {
        return Ok(url);
    }
    if let Some(url) = answer
        .get("backup_url")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .filter(|u| u.starts_with("http"))
    {
        return Ok(url.to_string());
    }
    bail!("酷狗取流 answered no url/backup_url")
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
    let mut ask = agent.get(url).header("User-Agent", UA);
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
    fn kuwo_abslist_parses() {
        let body = r#"{"TOTAL":"2","abslist":[
            {"NAME":"发如雪","ARTIST":"周杰伦","ALBUM":"十一月的萧邦",
             "DURATION":"299","MUSICRID":"MUSIC_118990"},
            {"NAME":"A &amp; B","ARTIST":"x","ALBUM":"",
             "DURATION":187,"MUSICRID":"MUSIC_1"},
            {"ARTIST":"no name","MUSICRID":"MUSIC_2"}]}"#;
        let songs = parse_kuwo(body).unwrap();
        assert_eq!(songs.len(), 2);
        assert_eq!(songs[0].title, "发如雪");
        assert_eq!(songs[0].dur_sec, 299);
        assert_eq!(songs[0].path(), "kuwo:MUSIC_118990");
        assert_eq!(songs[1].title, "A & B");
        assert_eq!(songs[1].dur_sec, 187);
    }

    #[test]
    fn kugou_lists_only_free_songs() {
        let body = r#"{"status":1,"data":{"info":[
            {"songname":"晴天","singername":"周杰伦","album_name":"叶惠美",
             "duration":269,"pay_type":3,"hash":"aaa"},
            {"songname":"小苹果","singername":"儿歌点点","album_name":"",
             "duration":186,"pay_type":0,"hash":"bbb"}]}}"#;
        let songs = parse_kugou(body).unwrap();
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].title, "小苹果");
        assert_eq!(songs[0].path(), "kugou:bbb");
        assert_eq!(songs[0].source.label(), "酷狗");
    }

    #[test]
    fn kugou_play_info_url_and_paid_refusal() {
        let ok = r#"{"status":1,"url":"https://x/y.mp3","backup_url":["https://x/z.mp3"]}"#;
        assert_eq!(parse_kugou_play(ok).unwrap(), "https://x/y.mp3");
        let backup = r#"{"status":1,"url":"","backup_url":["https://x/z.mp3"]}"#;
        assert_eq!(parse_kugou_play(backup).unwrap(), "https://x/z.mp3");
        let paid = r#"{"status":0,"errcode":0}"#;
        assert!(parse_kugou_play(paid).is_err());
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
