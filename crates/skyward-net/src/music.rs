//! Free online music: search and stream Creative Commons tracks.
//!
//! Source choice (media35): Openverse (api.openverse.org) is a
//! keyless public API over openly licensed audio; with
//! `category=music` its results are Jamendo tracks (full songs,
//! CC-licensed, mp3 stream on prod-1.storage.jamendo.com).
//! Jamendo's own API needs a registered client_id, Apple's
//! iTunes Search API only offers 30 s AAC previews under
//! promotional terms (and this player has no AAC decoder), and
//! the domestic QQ/NetEase/Kuwo endpoints are unofficial
//! scrapes of copyrighted catalogues, so none of those is used.
//! Openverse/Jamendo are not known to be blocked in mainland
//! China, but that can only be proven on the phone's network;
//! failures surface as a status line, never a hang.
//!
//! Streaming is progressive: [`stream_to`] writes the mp3 to a
//! file the player is already decoding, marking
//! `<dir>/.streaming` while bytes arrive and `<file>.done`
//! when they stop, so the decoder knows EOF from "wait".

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// One online song the search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineSong {
    pub title: String,
    pub artist: String,
    /// Direct mp3 stream address.
    pub url: String,
    pub dur_sec: u32,
    /// CC license shortcode, shown for attribution.
    pub license: String,
}

#[derive(Deserialize)]
struct Answer {
    results: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    title: Option<String>,
    creator: Option<String>,
    url: Option<String>,
    duration: Option<u64>,
    filetype: Option<String>,
    license: Option<String>,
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

/// Search Openverse for CC music matching `query` (full Jamendo
/// tracks, mp3 only). An empty query browses popular piano/jazz
/// catalogue terms so the online shelf is never blank.
pub fn search(agent: &ureq::Agent, query: &str) -> Result<Vec<OnlineSong>> {
    let q = if query.trim().is_empty() {
        "piano jazz"
    } else {
        query.trim()
    };
    let url = format!(
        "https://api.openverse.org/v1/audio/?q={}&category=music&page_size=20",
        encode(q)
    );
    let mut response = agent
        .get(&url)
        .header("User-Agent", "Skyward-PD2031/0.6 (recovery music player)")
        .call()
        .with_context(|| format!("ask {url}"))?;
    let status = response.status();
    let body = response
        .body_mut()
        .read_to_string()
        .context("read Openverse answer")?;
    if !status.is_success() {
        bail!("Openverse answered {status}");
    }
    let answer: Answer = serde_json::from_str(&body).context("parse Openverse answer")?;
    let songs = answer
        .results
        .into_iter()
        .filter_map(|hit| {
            let filetype = hit.filetype.as_deref().unwrap_or("");
            // Jamendo streams report filetype "mp32"; freesound
            // previews "mp3". Anything else this player cannot
            // decode is left out rather than listed broken.
            if filetype != "mp3" && filetype != "mp32" {
                return None;
            }
            Some(OnlineSong {
                title: hit.title.filter(|t| !t.is_empty())?,
                artist: hit.creator.unwrap_or_default(),
                url: hit.url.filter(|u| u.starts_with("https://"))?,
                dur_sec: (hit.duration.unwrap_or(0) / 1000) as u32,
                license: hit.license.unwrap_or_default(),
            })
        })
        .collect();
    Ok(songs)
}

/// Stream `url` into `path` progressively for the player.
/// `progress(done, total)` is called as bytes land (total 0
/// when the server does not say). Stops early when `stop` is
/// set. The `.done` marker is written however it ends, so a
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
    let mut response = agent
        .get(url)
        .header("User-Agent", "Skyward-PD2031/0.6 (recovery music player)")
        .call()
        .with_context(|| format!("ask {url}"))?;
    let status = response.status();
    if !status.is_success() {
        bail!("stream answered {status}");
    }
    let total = response
        .headers()
        .get(ureq::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let mut file = fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    let mut reader = response.body_mut().as_reader();
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let n = reader.read(&mut buf).context("read stream")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).context("write stream file")?;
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
    }
}
