//! Reading a store the phone keeps as a database. The phone writes some
//! of them with a log beside the database itself, and what it wrote last
//! may be in the log alone, not yet folded into the database. Reading the
//! database as it lies, without the log, then answers with what the phone
//! recorded before last — for the lock settings, the protector of a
//! screen lock the user has since changed, which the credential they now
//! type does not open. So a store is read from a copy: the database and
//! its log copied aside, and the copy opened, which folds the log in.
//! The phone's own files are not written to, and the copy goes again
//! once it has been read.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A copy of a phone's store, open to be read. The folder holding it is
/// removed once this goes, after the database in it is closed.
pub(crate) struct Copy {
    database: Option<rusqlite::Connection>,
    folder: PathBuf,
}

impl Copy {
    pub(crate) fn connection(&self) -> &rusqlite::Connection {
        self.database.as_ref().expect("open until it goes")
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        // Closed first, so nothing of the copy is still being written
        // as its folder is removed.
        drop(self.database.take());
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// What a store's log is called, after the database's own name: the log
/// the phone writes ahead into, and the one it writes a change into
/// before making it, either of which may hold the last of what it
/// recorded. The index beside a log is not copied: it is made again
/// from the log, and a stale one would mislead.
const LOGS: [&str; 2] = ["-wal", "-journal"];

/// Copy the store at `database`, with its log where it has one, and open
/// the copy. A store that is not there is an error, and none is made.
pub(crate) fn open_copy(database: &Path) -> Result<Copy> {
    static COPIES: AtomicU64 = AtomicU64::new(0);
    let folder = loop {
        let at = std::env::temp_dir().join(format!(
            "skyward-store-{}-{}",
            std::process::id(),
            COPIES.fetch_add(1, Ordering::Relaxed)
        ));
        match make_folder(&at) {
            Ok(()) => break at,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("make {} to copy a store into", at.display()));
            }
        }
    };
    // Whatever goes wrong below, the copy does not stay behind.
    let copied = copy_into(database, &folder).and_then(|at| {
        rusqlite::Connection::open_with_flags(&at, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .with_context(|| format!("open {}", database.display()))
    });
    match copied {
        Ok(database) => Ok(Copy {
            database: Some(database),
            folder,
        }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&folder);
            Err(e)
        }
    }
}

/// The folder a copy is made in, the reader's alone: what is copied into
/// it is the phone's own, and not for anyone else on it.
fn make_folder(at: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(at)
}

/// Copy the store at `database` and its log into `folder`, and give
/// where the copy of the database lies.
fn copy_into(database: &Path, folder: &Path) -> Result<PathBuf> {
    let name = database
        .file_name()
        .with_context(|| format!("{} names no store", database.display()))?;
    let at = folder.join(name);
    std::fs::copy(database, &at).with_context(|| format!("copy {}", database.display()))?;
    for log in LOGS {
        let mut beside = database.as_os_str().to_os_string();
        beside.push(log);
        let beside = PathBuf::from(beside);
        if beside.is_file() {
            let mut copied = at.as_os_str().to_os_string();
            copied.push(log);
            std::fs::copy(&beside, PathBuf::from(copied))
                .with_context(|| format!("copy {}", beside.display()))?;
        }
    }
    Ok(at)
}
