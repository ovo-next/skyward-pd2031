// The reading and the scan serve the phone and the host tests.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

//! Reading the installed system's security patch level, and setting it
//! where the key service reads it. The key service binds the keys it
//! unwraps to the patch level the system was built at, so a stale or
//! missing level makes it refuse keys that are otherwise sound. The level
//! is read from the system itself, never trusted from a cache: a cache is
//! only a hint of where to look, and what it says is always re-read.
//!
//! The order is the one the recovery the phone already has uses: a cache
//! kept on persist, shared with it; the installed system's own build
//! properties where the system is mounted; and a scan of the super
//! partition where it is not. The scan reads the super device in chunks,
//! so the whole of it is never held at once, and its offsets are kept in
//! 64 bits throughout — the script this follows once lost a patch level to
//! a 32-bit offset going negative past 2 GB.

#[cfg(target_os = "android")]
use anyhow::{Context, Result};
#[cfg(target_os = "android")]
use std::io::{Read, Seek, SeekFrom};
#[cfg(target_os = "android")]
use std::path::{Path, PathBuf};

/// Where the installed system keeps its build properties, in the order
/// they are tried.
const BUILD_PROPS: &[&str] = &[
    "/mnt/system/system/build.prop",
    "/mnt/system/build.prop",
    "/system/system/build.prop",
    "/system/build.prop",
    "/system_root/system/build.prop",
];

/// The super partition, as the recovery sees it.
const SUPER: &str = "/dev/block/by-name/super";

/// Where persist is mounted, in the order they are tried.
const PERSIST_DIRS: &[&str] = &["/mnt/vendor/persist", "/mnt/persist"];

/// The cache the recovery the phone already has keeps on persist, in the
/// same format so the two share it.
const CACHE_NAME: &str = "fox_patchlevel.cache";

/// How much of the super partition the first scan covers, and how much a
/// re-read around a cached offset covers.
const FIRST_SCAN_BYTES: u64 = 512 * 1024 * 1024;
const CACHE_WINDOW_BYTES: u64 = 4 * 1024 * 1024;
/// How much is read at a time while scanning.
const CHUNK_BYTES: usize = 4 * 1024 * 1024;
/// How much of the super partition the cache fingerprint covers.
const FINGERPRINT_BYTES: u64 = 1024 * 1024;

/// The line the patch level is read from.
const PATCH_KEY: &str = "ro.build.version.security_patch=";

/// The installed system's security patch level as this recovery knows it
/// from the phone itself: the level the installed system reports, read
/// from the phone's own properties on 2026-12-06. It is the level the
/// key service must be told where nothing can be read at all — the
/// phone's own level, not a guess — because a missing level kills the
/// keys before they are tried, and a level read wrong is corrected by
/// the next read that succeeds.
const FALLBACK_PATCH_LEVEL: &str = "2022-11-01";

/// Whether `s` is a patch level: four digits, a dash, two, a dash, two.
pub fn is_valid_patch_level(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit()
        && b[4] == b'-'
        && b[5].is_ascii_digit()
        && b[6].is_ascii_digit()
        && b[7] == b'-'
        && b[8].is_ascii_digit()
        && b[9].is_ascii_digit()
}

/// The patch level a build properties file states, where it states one.
pub fn parse_patch_level(content: &str) -> Option<String> {
    for line in content.lines() {
        let Some(value) = line.strip_prefix(PATCH_KEY) else {
            continue;
        };
        let value = value.trim();
        if is_valid_patch_level(value) {
            return Some(value.to_string());
        }
    }
    None
}

/// A cache as it is written: the patch level, the offset it was read at,
/// and the fingerprint of the super partition it was read from.
pub fn cache_parse(content: &str) -> Option<(String, u64, String)> {
    let mut patch = None;
    let mut offset = None;
    let mut fingerprint = None;
    for line in content.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "patch" => patch = Some(value.trim().to_string()),
            "offset" => offset = value.trim().parse().ok(),
            "fingerprint" => fingerprint = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let (patch, offset, fingerprint) = (patch?, offset?, fingerprint?);
    if !is_valid_patch_level(&patch) {
        return None;
    }
    Some((patch, offset, fingerprint))
}

/// A cache as it is written.
pub fn cache_format(patch: &str, offset: u64, fingerprint: &str) -> String {
    format!("patch={patch}\noffset={offset}\nfingerprint={fingerprint}\n")
}

/// The patch level a chunk of the super partition holds, where it holds
/// one. The pattern is searched whole, so a chunk that ends mid-pattern
/// is not enough on its own; the caller keeps the tail of one chunk at
/// the head of the next.
fn scan_bytes(bytes: &[u8]) -> Option<(String, u64)> {
    let key = PATCH_KEY.as_bytes();
    let mut at = 0;
    while let Some(found) = bytes[at..].windows(key.len()).position(|w| w == key) {
        let start = at + found + key.len();
        if start + 10 <= bytes.len() {
            let value = std::str::from_utf8(&bytes[start..start + 10]).unwrap_or("");
            if is_valid_patch_level(value) {
                return Some((value.to_string(), (at + found) as u64));
            }
        }
        at = at + found + 1;
    }
    None
}

/// Read the installed system's security patch level, set it where the key
/// service reads it, and say what it is. The level is read from the
/// system itself wherever it can be; where nothing can be read at all,
/// the level this recovery is built for is used instead, and the key
/// service is told of that. A property write that cannot be made is only
/// noted in the log: the keys are started either way, and the level is
/// told as far as it can be. This step never fails — a patch level step
/// that dies here takes the key service down with it, and a missing level
/// is worth less than the one the phone is known to carry. The writes go
/// through init, not straight into the shared area: writing there
/// directly killed the recovery at this step on the PD2031, so the step
/// asks init instead and carries on where init refuses.
#[cfg(target_os = "android")]
pub fn run() -> String {
    let (patch, offset, fell_back) = resolve_patch_level(read_patch_level().ok());
    if fell_back {
        let _ = skyward_sys::kmsg(&format!(
            "the installed system's patch level could not be read; falling back to the known level {FALLBACK_PATCH_LEVEL}"
        ));
    }
    set_best_effort(
        || skyward_sys::set_prop("ro.build.version.security_patch", &patch),
        "ro.build.version.security_patch",
        &patch,
    );
    set_best_effort(
        || skyward_sys::set_prop("ro.system.build.version.security_patch", &patch),
        "ro.system.build.version.security_patch",
        &patch,
    );
    set_best_effort(
        || skyward_sys::set_prop("recovery.security_patch.ready", "1"),
        "recovery.security_patch.ready",
        "1",
    );
    if !fell_back {
        write_cache(&patch, offset);
    }
    patch
}

/// The patch level to use: the one that was read, or the known level of
/// the phone this recovery is built for where nothing could be read. The
/// third value says whether the known level was used, so the caller can
/// say so in the log and can skip writing a cache that points nowhere.
fn resolve_patch_level(found: Option<(String, u64)>) -> (String, u64, bool) {
    match found {
        Some((patch, offset)) => (patch, offset, false),
        None => (FALLBACK_PATCH_LEVEL.to_string(), 0, true),
    }
}

/// Try one property write; a failure is only noted in the log, never
/// returned. Returns whether the write was made, so the caller — and the
/// tests — can tell a tolerated failure from a write that went through.
/// The three writes share one writer, so in practice they stand or fall
/// together; one failing alone still leaves the others to be tried.
fn set_best_effort<E: std::fmt::Display>(
    set: impl FnOnce() -> std::result::Result<(), E>,
    name: &str,
    value: &str,
) -> bool {
    match set() {
        Ok(()) => true,
        Err(e) => {
            let message = format!("could not set {name} to {value} ({e}); carrying on without it");
            // The log is the phone's kernel log, so this is only said
            // where there is one; on the host the message is dropped.
            #[cfg(target_os = "android")]
            let _ = skyward_sys::kmsg(&message);
            #[cfg(not(target_os = "android"))]
            let _ = message;
            false
        }
    }
}

/// The patch level, and the offset it was read at, from the cache, the
/// installed system's properties, or a scan of the super partition.
#[cfg(target_os = "android")]
fn read_patch_level() -> Result<(String, u64)> {
    if let Some(found) = from_cache()? {
        return Ok(found);
    }
    for path in BUILD_PROPS {
        let Ok(content) = std::fs::read_to_string(path) else {
            continue;
        };
        if let Some(patch) = parse_patch_level(&content) {
            return Ok((patch, 0));
        }
    }
    scan_super(FIRST_SCAN_BYTES)
        .context("scan the first half of the super partition for the patch level")?
        .or_else(|| scan_super(u64::MAX).ok().flatten())
        .context("the patch level was not found in the installed system")
}

/// The patch level the cache points at, where the cache is sound and what
/// it points at still says the same. A cache is never trusted on its own.
#[cfg(target_os = "android")]
fn from_cache() -> Result<Option<(String, u64)>> {
    let Some(dir) = persist_dir() else {
        return Ok(None);
    };
    let Ok(content) = std::fs::read_to_string(dir.join(CACHE_NAME)) else {
        return Ok(None);
    };
    // The cached value itself is never trusted: only the offset and the
    // fingerprint are taken from the cache, and the value is re-read from
    // the device at that offset.
    let Some((_cached, offset, fingerprint)) = cache_parse(&content) else {
        return Ok(None);
    };
    if fingerprint_of_super()? != fingerprint {
        return Ok(None);
    }
    let mut super_dev = std::fs::File::open(SUPER).with_context(|| format!("open {SUPER}"))?;
    let start = offset.saturating_sub(CACHE_WINDOW_BYTES / 2);
    super_dev
        .seek(SeekFrom::Start(start))
        .with_context(|| format!("read {SUPER} at {start}"))?;
    let mut window = vec![0u8; CACHE_WINDOW_BYTES as usize];
    let read = super_dev
        .read(&mut window)
        .with_context(|| format!("read {SUPER} at {start}"))?;
    window.truncate(read);
    match scan_bytes(&window) {
        Some((patch, at)) => Ok(Some((patch, start + at))),
        None => Ok(None),
    }
}

/// The super partition's fingerprint: the hash of its first megabyte.
#[cfg(target_os = "android")]
fn fingerprint_of_super() -> Result<String> {
    use sha2::Digest;
    let mut super_dev = std::fs::File::open(SUPER).with_context(|| format!("open {SUPER}"))?;
    let mut first = vec![0u8; FINGERPRINT_BYTES as usize];
    let read = super_dev
        .read(&mut first)
        .with_context(|| format!("read {SUPER}"))?;
    first.truncate(read);
    Ok(hex::encode(sha2::Sha256::digest(&first)))
}

/// Scan the super partition for the patch level, up to `limit` bytes.
#[cfg(target_os = "android")]
fn scan_super(limit: u64) -> Result<Option<(String, u64)>> {
    let mut super_dev = std::fs::File::open(SUPER).with_context(|| format!("open {SUPER}"))?;
    let mut chunk = vec![0u8; CHUNK_BYTES];
    let mut tail: Vec<u8> = Vec::new();
    let mut read_total: u64 = 0;
    loop {
        if read_total >= limit {
            return Ok(None);
        }
        let want = ((limit - read_total).min(CHUNK_BYTES as u64)) as usize;
        let read = super_dev
            .read(&mut chunk[..want])
            .with_context(|| format!("read {SUPER}"))?;
        if read == 0 {
            return Ok(None);
        }
        let mut joined = std::mem::take(&mut tail);
        joined.extend_from_slice(&chunk[..read]);
        if let Some((patch, at)) = scan_bytes(&joined) {
            let base = read_total.saturating_sub(joined.len() as u64 - read as u64);
            return Ok(Some((patch, base + at)));
        }
        // Keep enough of the tail for a pattern that straddles the chunk.
        let keep = (PATCH_KEY.len() + 10).min(joined.len());
        tail = joined[joined.len() - keep..].to_vec();
        read_total += read as u64;
    }
}

/// Where persist is mounted, where it is.
#[cfg(target_os = "android")]
fn persist_dir() -> Option<PathBuf> {
    PERSIST_DIRS
        .iter()
        .map(Path::new)
        .find(|dir| dir.is_dir())
        .map(Path::to_path_buf)
}

/// Write the cache on persist, where persist is writable. A cache that
/// cannot be written is not an error: it is only a hint for next time.
#[cfg(target_os = "android")]
fn write_cache(patch: &str, offset: u64) {
    let Some(dir) = persist_dir() else {
        return;
    };
    let Ok(fingerprint) = fingerprint_of_super() else {
        return;
    };
    let _ = std::fs::write(
        dir.join(CACHE_NAME),
        cache_format(patch, offset, &fingerprint),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_level_is_four_digits_dash_two_dash_two() {
        assert!(is_valid_patch_level("2022-11-01"));
        assert!(!is_valid_patch_level("2022-11-1"));
        assert!(!is_valid_patch_level("2022/11/01"));
        assert!(!is_valid_patch_level("20221101"));
        assert!(!is_valid_patch_level("2022-11-011"));
    }

    #[test]
    fn a_build_properties_file_gives_its_patch_level() {
        let content = "ro.build.version.sdk=29\nro.build.version.security_patch=2022-11-01\nro.vendor.build.security_patch=2020-07-05\n";
        assert_eq!(parse_patch_level(content).as_deref(), Some("2022-11-01"));
        assert_eq!(
            parse_patch_level("ro.build.version.security_patch=not-a-date\n"),
            None
        );
        assert_eq!(parse_patch_level(""), None);
    }

    #[test]
    fn a_cache_round_trips_and_a_bad_one_is_refused() {
        let written = cache_format("2022-11-01", 4063233151, "ab12cd34");
        let (patch, offset, fingerprint) = cache_parse(&written).unwrap();
        assert_eq!(patch, "2022-11-01");
        // The offset that once went negative in a 32-bit shell is kept
        // whole here.
        assert_eq!(offset, 4063233151);
        assert_eq!(fingerprint, "ab12cd34");
        assert!(cache_parse("patch=2022-11-01\noffset=12\n").is_none());
        assert!(cache_parse("patch=not-a-date\noffset=12\nfingerprint=x\n").is_none());
    }

    #[test]
    fn a_chunk_of_super_gives_its_patch_level_and_its_offset() {
        let mut chunk = b"some bytes ro.build.version.security_patch=2022-11-01 and more".to_vec();
        let (patch, at) = scan_bytes(&chunk).unwrap();
        assert_eq!(patch, "2022-11-01");
        assert_eq!(at, 11);
        chunk = b"ro.build.version.security_patch=2020-07-05".to_vec();
        assert_eq!(scan_bytes(&chunk).unwrap().0, "2020-07-05");
        assert!(scan_bytes(b"nothing here").is_none());
        // A date that is not a date is not taken.
        assert!(scan_bytes(b"ro.build.version.security_patch=xxxxxxxxxx").is_none());
    }

    #[test]
    fn an_unreadable_system_falls_back_to_the_known_level() {
        assert_eq!(
            resolve_patch_level(None),
            ("2022-11-01".to_string(), 0, true)
        );
        assert_eq!(
            resolve_patch_level(Some(("2022-11-01".to_string(), 4063233151))),
            ("2022-11-01".to_string(), 4063233151, false)
        );
    }

    #[test]
    fn a_failed_property_write_is_tolerated() {
        assert!(!set_best_effort(
            || Err::<(), &'static str>("the writer is broken"),
            "ro.build.version.security_patch",
            "2022-11-01"
        ));
        assert!(set_best_effort(
            || Ok::<(), &'static str>(()),
            "ro.build.version.security_patch",
            "2022-11-01"
        ));
    }
}
