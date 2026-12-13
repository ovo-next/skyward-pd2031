//! Files the recovery keeps between starts, on /metadata: written whole
//! into a file beside theirs and moved over them, with /metadata writable
//! only while they are written, and read with /metadata mounted for the
//! moment where it is not — as in fastboot.

use anyhow::{Context, Result};
use skyward_block::mount;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;

const METADATA: &str = "/metadata";

/// What `path` holds, or none where there is no file there.
pub fn read(path: &str) -> Result<Option<String>> {
    read_bytes(path).map(|bytes| bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

/// What `path` holds as bytes, or none where there is no file there.
pub fn read_bytes(path: &str) -> Result<Option<Vec<u8>>> {
    with_metadata(|| match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {path}")),
    })
}

/// Write `text` into `path` whole: into a file beside it, flushed, then
/// moved over it, with /metadata writable only meanwhile.
pub fn write(path: &str, text: &str) -> Result<()> {
    write_bytes(path, text.as_bytes())
}

/// Write `bytes` into `path` whole: into a file beside it, flushed, then
/// moved over it, with /metadata writable only meanwhile.
pub fn write_bytes(path: &str, bytes: &[u8]) -> Result<()> {
    with_metadata(|| {
        skyward_vab::metadata_writable(true)?;
        let wrote = write_file(path, bytes);
        let back = skyward_vab::metadata_writable(false);
        wrote?;
        back
    })
}

fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    let folder = folder_of(path);
    fs::create_dir_all(folder).with_context(|| format!("make {folder}"))?;
    let writing = format!("{path}.new");
    let mut file = File::create(&writing).with_context(|| format!("make {writing}"))?;
    file.write_all(bytes)
        .with_context(|| format!("write {writing}"))?;
    file.sync_all()
        .with_context(|| format!("write {writing}"))?;
    fs::rename(&writing, path).with_context(|| format!("move {writing} over {path}"))?;
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .with_context(|| format!("write {folder}"))
}

/// Take `path` away, if it is there.
pub fn remove(path: &str) -> Result<()> {
    with_metadata(|| {
        skyward_vab::metadata_writable(true)?;
        let gone = match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("remove {path}")),
        };
        let back = skyward_vab::metadata_writable(false);
        gone?;
        back
    })
}

/// The folder `path` is in.
fn folder_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(at) if at > 0 => &path[..at],
        _ => METADATA,
    }
}

/// Do `work` on /metadata, mounted read-only for the moment where it is not
/// mounted, as in fastboot, and taken away again after.
fn with_metadata<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    let at = Path::new(METADATA);
    if mount::is_mount_point(at)? {
        return work();
    }
    mount::mount_ro(&Path::new(skyward_block::BY_NAME).join("metadata"), at)?;
    let done = work();
    mount::umount(at)?;
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_kept_beside_its_own_folder() {
        assert_eq!(
            folder_of("/metadata/skyward/settings.json"),
            "/metadata/skyward"
        );
        assert_eq!(folder_of("settings.json"), METADATA);
    }
}
