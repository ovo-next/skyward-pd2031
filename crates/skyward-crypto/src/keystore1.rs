//! Reading what the phone's older key store kept, as files rather than
//! through its daemon. The daemon is not needed for this: where the newer
//! kind keeps its keys in a database, the older kind keeps each key as a
//! file under `/data/misc/keystore/user_<uid>/`, and the file itself holds
//! the handle the secure world knows the key by, wrapped in a small
//! header. A phone whose key store daemon does not stay up — as this one
//! does not in recovery — can still have its keys read this way.
//!
//! The file layout is the one Android's own keystore 1.0 client writes:
//! one byte each of version, type, flags and info, then the handle. A
//! handle the secure world knows is kept as its own blob, with its length
//! written in four bytes just before it.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// Where the older key store keeps its files, for one user.
fn user_dir(user: u32) -> PathBuf {
    Path::new("/data/misc/keystore").join(format!("user_{user}"))
}

/// A key as a keystore 1.0 file holds it.
#[derive(Debug)]
pub struct KeystoreBlob {
    /// The layout version the file was written in.
    pub version: u8,
    /// Which kind of key the file holds.
    pub kind: u8,
    /// Whether the handle is itself encrypted.
    pub encrypted: bool,
    /// The handle the secure world knows the key by.
    pub blob: Vec<u8>,
}

/// Read a keystore 1.0 file as it lies. A file whose handle is itself
/// encrypted is refused outright: it needs a master key no recovery holds,
/// and guessing at it would only waste a start.
pub fn parse_blob(bytes: &[u8]) -> Result<KeystoreBlob> {
    if bytes.len() < 40 {
        bail!(
            "a keystore 1.0 file is at least 40 bytes, and {} were read",
            bytes.len()
        );
    }
    let (version, kind, flags, info) = (bytes[0], bytes[1], bytes[2], bytes[3]);
    if version != 3 || kind != 4 {
        bail!("a keystore 1.0 file of version {version} and kind {kind} is not known here");
    }
    let _ = info;
    let encrypted = flags & 0x03 != 0;
    if encrypted {
        bail!(
            "this keystore 1.0 file holds an encrypted handle, and no master key is held to read it"
        );
    }
    let len = u32::from_be_bytes([bytes[36], bytes[37], bytes[38], bytes[39]]) as usize;
    if 40 + len > bytes.len() {
        bail!(
            "a keystore 1.0 file says its handle is {len} bytes, and the file holds {}",
            bytes.len() - 40
        );
    }
    Ok(KeystoreBlob {
        version,
        kind,
        encrypted,
        blob: bytes[40..40 + len].to_vec(),
    })
}

/// The handle the secure world knows the key named `alias` by, read from
/// the older key store's files. The file is named for the alias, with the
/// store's own prefix and the user's id in front of it, and a key kept for
/// a synthetic password is named for the handle without its leading zeros.
/// The user's own directory is searched first, then the owner's.
pub fn find_blob(user: u32, alias: &str) -> Result<Vec<u8>> {
    let mut last: Option<anyhow::Error> = None;
    for dir in [user_dir(user), user_dir(0)] {
        match find_in(&dir, alias) {
            Ok(blob) => return Ok(blob),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap()).with_context(|| {
        format!(
            "no keystore 1.0 file names {alias} under {}",
            user_dir(user).display()
        )
    })
}

/// The handle in one directory, where a file names `alias`.
///
/// The store keeps two files per key: the key itself
/// (`<uid>_USR[PS]KEY_<alias>`, blob kind 4) and a hidden characteristics
/// cache beside it (`.<uid>_chr_USR[PS]KEY_<alias>`, blob kind 6 —
/// TYPE_KEY_CHARACTERISTICS_CACHE in AOSP keystore). The cache names the
/// alias too and sorts first, so matching on the alias alone and taking
/// the first hit reads the cache and fails; on PD2031 that is exactly
/// what stopped password decryption after gatekeeper had accepted.
/// Cache files are skipped, every other candidate is tried, and only a
/// kind-4 key blob counts.
fn find_in(dir: &Path, alias: &str) -> Result<Vec<u8>> {
    let entries = std::fs::read_dir(dir).with_context(|| format!("list {}", dir.display()))?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("list {}", dir.display()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.contains(alias) || name.starts_with('.') || name.contains("_chr_") {
            continue;
        }
        candidates.push(entry.path());
    }
    candidates.sort();
    let mut last: Option<anyhow::Error> = None;
    for path in &candidates {
        let read = std::fs::read(path)
            .with_context(|| format!("read {}", path.display()))
            .and_then(|bytes| {
                parse_blob(&bytes)
                    .map(|blob| blob.blob)
                    .with_context(|| format!("read {}", path.display()))
            });
        match read {
            Ok(blob) => return Ok(blob),
            Err(e) => last = Some(e),
        }
    }
    match last {
        Some(e) => Err(e),
        None => bail!("{} holds no file naming {alias}", dir.display()),
    }
}

/// The handle the secure world knows the key named `alias` by, from
/// whichever key store the phone keeps: the newer kind's database where
/// the phone has one, else the older kind's files. This is only ever
/// needed where a user is guarded by a synthetic password; the keys that
/// guard the phone itself are read from their own directories, and the
/// keystore daemon is not called for any of them.
#[cfg(target_os = "android")]
pub fn key_blob(alias: &str, user: u32) -> Result<Vec<u8>> {
    if Path::new(crate::keystore2::DATABASE).exists() {
        return crate::keystore2::key_blob(Path::new(crate::keystore2::DATABASE), alias);
    }
    find_blob(user, alias)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keystore 1.0 file holding `blob`, written the way the store does.
    fn file(blob: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 40];
        out[0] = 3;
        out[1] = 4;
        out[36..40].copy_from_slice(&(blob.len() as u32).to_be_bytes());
        out.extend_from_slice(blob);
        out
    }

    #[test]
    fn a_keystore_file_gives_back_its_handle() {
        let blob = [0x5Au8; 284];
        let parsed = parse_blob(&file(&blob)).unwrap();
        assert_eq!(parsed.version, 3);
        assert_eq!(parsed.kind, 4);
        assert!(!parsed.encrypted);
        assert_eq!(parsed.blob, blob.to_vec());
    }

    #[test]
    fn a_file_whose_handle_is_encrypted_is_refused() {
        let mut bytes = file(&[0x5Au8; 64]);
        bytes[2] = 1;
        let said = format!("{:#}", parse_blob(&bytes).unwrap_err());
        assert!(said.contains("encrypted handle"), "{said}");
    }

    #[test]
    fn a_file_of_an_unknown_layout_is_refused() {
        let mut bytes = file(&[0x5Au8; 64]);
        bytes[0] = 9;
        let said = format!("{:#}", parse_blob(&bytes).unwrap_err());
        assert!(said.contains("not known here"), "{said}");
    }

    #[test]
    fn a_file_that_promises_more_than_it_holds_is_refused() {
        let mut bytes = file(&[0x5Au8; 64]);
        bytes[36..40].copy_from_slice(&4096u32.to_be_bytes());
        let said = format!("{:#}", parse_blob(&bytes).unwrap_err());
        assert!(said.contains("says its handle is 4096 bytes"), "{said}");
    }

    #[test]
    fn the_characteristics_cache_is_not_mistaken_for_the_key() {
        // PD2031 password decrypt, 2026-12-13: gatekeeper accepted, then
        // the alias search hit .1000_chr_USRPKEY_synthetic_password_<id>
        // (version 3, kind 6 = characteristics cache) first and gave up.
        let dir =
            std::env::temp_dir().join(format!("skyward-keystore1-{}-chr", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cache = file(&[0x33u8; 128]);
        cache[1] = 6;
        std::fs::write(
            dir.join(".1000_chr_USRPKEY_synthetic_password_bb2c"),
            cache,
        )
        .unwrap();
        std::fs::write(
            dir.join("1000_USRPKEY_synthetic_password_bb2c"),
            file(&[0x44u8; 284]),
        )
        .unwrap();
        assert_eq!(
            find_in(&dir, "synthetic_password_bb2c").unwrap(),
            vec![0x44u8; 284]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_is_found_by_the_alias_it_names() {
        let dir =
            std::env::temp_dir().join(format!("skyward-keystore1-{}-alias", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("1000_USRPKEY_sqlcipher"), file(&[0x11u8; 32])).unwrap();
        std::fs::write(
            dir.join("1000_USRSKEY_synthetic_password_42"),
            file(&[0x22u8; 284]),
        )
        .unwrap();
        assert_eq!(
            find_in(&dir, "synthetic_password_42").unwrap(),
            vec![0x22u8; 284]
        );
        assert_eq!(find_in(&dir, "sqlcipher").unwrap(), vec![0x11u8; 32]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
