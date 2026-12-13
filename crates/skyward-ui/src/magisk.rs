//! Magisk modules, as the recovery lists and changes them.
//!
//! A Magisk module lives in `/data/adb/modules/<id>/`, with a `module.prop`
//! naming it and a file called `disable` where it is turned off. Listing
//! them needs the data partition open; turning one off or on is making or
//! taking away that file; taking one away is deleting its folder. Installing
//! one from a zip is not here: a module's install script has to run, and
//! that is a job of its own.

use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Where Magisk keeps its modules, on the data partition.
pub const MODULES_DIR: &str = "/data/adb/modules";

/// One installed module: what its `module.prop` says, and whether it is
/// turned on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MagiskModule {
    /// The folder's name, which is also the module's id.
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// False where a file called `disable` sits in its folder.
    pub enabled: bool,
}

/// Why the modules cannot be listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MagiskError {
    /// The data partition is not open, so `/data/adb` cannot be read.
    NotOpen,
    /// The data partition is open but Magisk is not installed: there is no
    /// `/data/adb/modules` folder.
    NoMagisk,
    /// Something else went wrong reading them.
    Io(String),
}

impl std::fmt::Display for MagiskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MagiskError::NotOpen => write!(f, "the data partition is not open"),
            MagiskError::NoMagisk => write!(f, "Magisk is not installed"),
            MagiskError::Io(why) => write!(f, "{why}"),
        }
    }
}

/// The modules installed, in the order their folders sort: the id first,
/// then what `module.prop` says. `base` is `/data/adb/modules` on the
/// phone; a test passes its own folder.
pub fn list_at(base: &Path) -> Result<Vec<MagiskModule>, MagiskError> {
    // The parent is /data/adb: where it is missing, the data partition is
    // not open (or nothing has ever made it). A missing `modules` folder
    // under an existing /data/adb means Magisk is not installed. Note
    // `base.join("..")` does not do here: the kernel cannot walk through
    // a `..` past a folder that does not exist.
    if !base.parent().map(|p| p.exists()).unwrap_or(false) {
        return Err(MagiskError::NotOpen);
    }
    if !base.exists() {
        return Err(MagiskError::NoMagisk);
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(base)
        .map_err(|e| MagiskError::Io(e.to_string()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    entries.sort();
    let mut modules = Vec::new();
    for dir in entries {
        let id = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let enabled = !dir.join("disable").exists();
        let prop = fs::read_to_string(dir.join("module.prop")).unwrap_or_default();
        modules.push(parse_module_prop(&prop, &id, enabled));
    }
    Ok(modules)
}

/// The modules installed on this phone.
pub fn list_modules() -> Result<Vec<MagiskModule>, MagiskError> {
    list_at(Path::new(MODULES_DIR))
}

/// A module from its `module.prop` text: `key=value` lines, the ones a
/// module names itself by. A missing name falls back to the id, and a
/// missing version or author to nothing.
pub fn parse_module_prop(text: &str, id: &str, enabled: bool) -> MagiskModule {
    let mut name = String::new();
    let mut version = String::new();
    let mut author = String::new();
    let mut description = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "name" => name = value.trim().to_string(),
            "version" => version = value.trim().to_string(),
            "author" => author = value.trim().to_string(),
            "description" => description = value.trim().to_string(),
            _ => {}
        }
    }
    if name.is_empty() {
        name = id.to_string();
    }
    MagiskModule {
        id: id.to_string(),
        name,
        version,
        author,
        description,
        enabled,
    }
}

/// Turn a module on or off: taking away its `disable` file turns it on,
/// making an empty one turns it off. `base` is `/data/adb/modules` on the
/// phone; a test passes its own folder.
pub fn set_enabled_at(base: &Path, id: &str, enabled: bool) -> Result<()> {
    let dir = base.join(id);
    if !dir.is_dir() {
        anyhow::bail!("no module {id}");
    }
    let disable = dir.join("disable");
    if enabled {
        if disable.exists() {
            fs::remove_file(&disable).with_context(|| format!("remove {}", disable.display()))?;
        }
    } else if !disable.exists() {
        fs::write(&disable, b"").with_context(|| format!("write {}", disable.display()))?;
    }
    Ok(())
}

/// Turn a module on or off on this phone.
pub fn set_enabled(id: &str, enabled: bool) -> Result<()> {
    set_enabled_at(Path::new(MODULES_DIR), id, enabled)
}

/// Take a module away, folder and all. `base` is `/data/adb/modules` on
/// the phone; a test passes its own folder.
pub fn remove_at(base: &Path, id: &str) -> Result<()> {
    let dir = base.join(id);
    if !dir.is_dir() {
        anyhow::bail!("no module {id}");
    }
    fs::remove_dir_all(&dir).with_context(|| format!("remove {}", dir.display()))
}

/// Take a module away from this phone.
pub fn remove(id: &str) -> Result<()> {
    remove_at(Path::new(MODULES_DIR), id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample_prop() -> &'static str {
        "id=example\nname=Example Module\nversion=v1.2\nversionCode=12\nauthor=Someone\ndescription=An example module.\n"
    }

    #[test]
    fn parses_module_prop() {
        let m = parse_module_prop(sample_prop(), "example", true);
        assert_eq!(m.id, "example");
        assert_eq!(m.name, "Example Module");
        assert_eq!(m.version, "v1.2");
        assert_eq!(m.author, "Someone");
        assert_eq!(m.description, "An example module.");
        assert!(m.enabled);
    }

    #[test]
    fn name_falls_back_to_id() {
        let m = parse_module_prop("version=1\n", "fallback", false);
        assert_eq!(m.name, "fallback");
        assert_eq!(m.version, "1");
        assert_eq!(m.author, "");
        assert!(!m.enabled);
    }

    #[test]
    fn lists_enables_disables_and_removes() {
        let tmp = std::env::temp_dir().join("skyward-magisk-test");
        let _ = fs::remove_dir_all(&tmp);
        let modules = tmp.join("modules");
        let a = modules.join("alpha");
        let b = modules.join("beta");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("module.prop"), "name=Alpha\nversion=1.0\nauthor=A\n").unwrap();
        fs::write(b.join("module.prop"), "name=Beta\nversion=2.0\nauthor=B\n").unwrap();
        fs::write(b.join("disable"), b"").unwrap();

        let listed = list_at(&modules).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, "alpha");
        assert!(listed[0].enabled);
        assert_eq!(listed[1].id, "beta");
        assert!(!listed[1].enabled);

        set_enabled_at(&modules, "beta", true).unwrap();
        assert!(!b.join("disable").exists());
        set_enabled_at(&modules, "alpha", false).unwrap();
        assert!(a.join("disable").exists());

        remove_at(&modules, "alpha").unwrap();
        assert!(!a.exists());
        let listed = list_at(&modules).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "beta");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn missing_folders_report_why() {
        let tmp = std::env::temp_dir().join("skyward-magisk-missing");
        let _ = fs::remove_dir_all(&tmp);
        // No /data/adb at all: the data partition is not open.
        assert_eq!(list_at(&tmp.join("modules")), Err(MagiskError::NotOpen));
        // /data/adb exists but no modules folder: Magisk is not installed.
        fs::create_dir_all(&tmp).unwrap();
        assert_eq!(list_at(&tmp.join("modules")), Err(MagiskError::NoMagisk));
        let _ = fs::remove_dir_all(&tmp);
    }
}
