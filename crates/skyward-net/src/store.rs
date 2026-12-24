//! Aether store: the online catalogue and what installing from
//! it means (media49).
//!
//! Recovery has no app/APK runtime — the desktop apps are
//! built-in Rust pages — so a store "app" is a downloadable
//! package of a kind Skyward can really install:
//! - `wallpaper`: a PNG, kept under /data/aether/wallpapers
//!   and applied as the desktop wallpaper;
//! - `zip`: a flashable zip, downloaded and hash-verified,
//!   handed to the installer only after the owner confirms
//!   on the detail page — never auto-flashed;
//! - `music` / `book`: a content file into /sdcard/Music or
//!   /sdcard/Books;
//! - `update`: a Skyward recovery image, saved to
//!   /sdcard/Download, handed to the installer only after
//!   the same explicit confirmation;
//! - `file`: a generic file (media52), downloaded and
//!   hash-verified into /sdcard/Download, or into
//!   /tmp/skyward-downloads while /data is still encrypted
//!   (the page says that folder vanishes at reboot).
//!
//! The catalogue is one JSON document fetched over WiFi from
//! ovo's own ovo1179 hosting ([`CATALOG_URL`]); every package
//! carries its size and SHA256, and a download whose hash
//! does not match is refused and deleted. What is installed
//! is recorded in /data/aether/registry.json so the Mine
//! face survives a reboot. Where /data cannot be decrypted
//! every kind but `file` refuses with an explanation
//! instead of quietly installing into RAM; a generic file
//! may land in the temp folder, recorded in a temp
//! registry, because the owner asked for exactly that.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Where the catalogue lives: ovo's ovo1179 infrastructure,
/// served without a login so recovery can fetch it.
pub const CATALOG_URL: &str = "https://store.ovo1179.loc.cc/catalog.json";

/// The store's home on the phone, once /data is decrypted.
pub const STORE_DIR: &str = "/data/aether";

/// Generic files while /data is still encrypted: RAM, gone
/// at reboot, and the page says so.
pub const TEMP_DOWNLOAD_DIR: &str = "/tmp/skyward-downloads";

/// The temp registry beside it, same shape as the real one.
pub const TEMP_STORE_DIR: &str = "/tmp/aether";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Wallpaper,
    Zip,
    Music,
    Book,
    Update,
    File,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Wallpaper => "壁纸",
            Kind::Zip => "卡刷包",
            Kind::Music => "音乐",
            Kind::Book => "书籍",
            Kind::Update => "Skyward 更新",
            Kind::File => "通用文件",
        }
    }
    /// Kinds that must never run/flash by themselves: the
    /// owner confirms on the detail page first.
    pub fn needs_confirm(self) -> bool {
        matches!(self, Kind::Zip | Kind::Update)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub version: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    /// Shown on the Home face.
    #[serde(default)]
    pub featured: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    #[serde(default)]
    pub apps: Vec<App>,
}

/// Parse and sanity-check a catalogue document. An entry
/// with a malformed hash, a non-HTTPS URL or a path-like id
/// is dropped rather than trusted.
pub fn parse_catalog(text: &str) -> Result<Catalog> {
    // Per-entry tolerance (media52): an entry of a kind this
    // build does not know — or otherwise malformed — drops
    // alone instead of sinking the whole catalogue, so a
    // newer store can list kinds an older build skips.
    let value: serde_json::Value =
        serde_json::from_str(text).context("catalogue is not the JSON the store speaks")?;
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1) as u32;
    let entries = value
        .get("apps")
        .and_then(serde_json::Value::as_array)
        .context("catalogue carries no apps list")?;
    let apps = entries
        .iter()
        .filter_map(|entry| serde_json::from_value::<App>(entry.clone()).ok())
        .filter(|app| {
            !app.id.is_empty()
                && !app.id.contains(['/', '\\', '.'])
                && app.sha256.len() == 64
                && app.sha256.chars().all(|c| c.is_ascii_hexdigit())
                && app.url.starts_with("https://")
                && app.size > 0
        })
        .collect();
    Ok(Catalog { version, apps })
}

/// The file a package lands as, from its URL's last
/// segment, percent-decoded and stripped of anything that
/// could walk out of the folder it lands in.
pub fn file_name(app: &App) -> String {
    let raw = app.url.rsplit('/').next().unwrap_or("package");
    let raw = raw.split(['?', '#']).next().unwrap_or(raw);
    let decoded = percent_decode(raw);
    let cleaned: String = decoded
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | '\0') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();
    if cleaned.is_empty() {
        format!("{}.bin", app.id)
    } else {
        cleaned.to_string()
    }
}

/// `%XX` escapes back to text; a stray `%` stays itself.
fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where an installed package of this kind lives, /data
/// decrypted. A generic file goes to Download.
pub fn install_path(app: &App) -> PathBuf {
    dest_path(app, true)
}

/// Where a package lands: as [`install_path`], except a
/// generic file while /data is still encrypted lands in
/// the temp folder instead of Download.
pub fn dest_path(app: &App, data_ready: bool) -> PathBuf {
    let name = file_name(app);
    match app.kind {
        Kind::Wallpaper => Path::new(STORE_DIR).join("wallpapers").join(name),
        Kind::Music => Path::new("/sdcard/Music").join(name),
        Kind::Book => Path::new("/sdcard/Books").join(name),
        Kind::Zip | Kind::Update => Path::new("/sdcard/Download").join(name),
        Kind::File if data_ready => Path::new("/sdcard/Download").join(name),
        Kind::File => Path::new(TEMP_DOWNLOAD_DIR).join(name),
    }
}

/// The destination with collisions settled: a name already
/// held by different bytes steps aside as `name (1).ext`,
/// `(2)`, …; the app's own previous file, or a file whose
/// hash already matches the package, is overwritten.
pub fn unique_dest(dest: &Path, sha256: &str, own: Option<&Path>) -> PathBuf {
    let taken = |path: &Path| -> bool {
        if own == Some(path) || !path.exists() {
            return false;
        }
        !sha256_file(path).is_ok_and(|hash| hash.eq_ignore_ascii_case(sha256))
    };
    if !taken(dest) {
        return dest.to_path_buf();
    }
    let parent = dest.parent().unwrap_or_else(|| Path::new(""));
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = dest
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for n in 1.. {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!("the suffixes run out only with the disk")
}

/// Search + category filter, case-insensitive, over name,
/// description and category. Empty query/category match all.
pub fn filter<'a>(apps: &'a [App], query: &str, category: &str) -> Vec<&'a App> {
    let q = query.trim().to_lowercase();
    apps.iter()
        .filter(|app| category.is_empty() || app.category == category)
        .filter(|app| {
            q.is_empty()
                || app.name.to_lowercase().contains(&q)
                || app.description.to_lowercase().contains(&q)
                || app.category.to_lowercase().contains(&q)
        })
        .collect()
}

/// The distinct categories a catalogue carries, in order.
pub fn categories(apps: &[App]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for app in apps {
        if !app.category.is_empty() && !out.contains(&app.category) {
            out.push(app.category.clone());
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub installed: Vec<Installed>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub path: String,
}

impl Registry {
    pub fn load(dir: &Path) -> Registry {
        std::fs::read_to_string(dir.join("registry.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join("registry.json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, dir.join("registry.json"))?;
        Ok(())
    }
    pub fn has(&self, id: &str) -> bool {
        self.installed.iter().any(|i| i.id == id)
    }
    pub fn record(&mut self, app: &App, path: &Path) {
        self.installed.retain(|i| i.id != app.id);
        self.installed.push(Installed {
            id: app.id.clone(),
            name: app.name.clone(),
            version: app.version.clone(),
            kind: app.kind,
            path: path.to_string_lossy().into_owned(),
        });
    }
    pub fn forget(&mut self, id: &str) -> Option<Installed> {
        let at = self.installed.iter().position(|i| i.id == id)?;
        Some(self.installed.remove(at))
    }
}

/// SHA256 of a file, lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Fetch the catalogue text. Errors carry the HTTP status or
/// the transport failure so the page can say what happened.
pub fn fetch_catalog(agent: &ureq::Agent) -> Result<Catalog> {
    // The header tells ovo1179 this build knows generic
    // files; older builds, whose kind list is shorter, are
    // served a catalogue without them rather than one they
    // cannot parse at all.
    let mut resp = agent
        .get(CATALOG_URL)
        .header("X-Skyward-Store", "2")
        .call()
        .map_err(|e| anyhow::anyhow!("catalogue fetch failed: {e}"))?;
    let text = resp
        .body_mut()
        .read_to_string()
        .context("catalogue body could not be read")?;
    parse_catalog(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, category: &str) -> App {
        App {
            id: id.into(),
            name: name.into(),
            description: "desc".into(),
            category: category.into(),
            version: "1.0".into(),
            size: 10,
            sha256: "a".repeat(64),
            url: format!("https://store.ovo1179.loc.cc/packages/{id}.png"),
            kind: Kind::Wallpaper,
            featured: false,
        }
    }

    #[test]
    fn catalogue_parses_and_drops_untrusted_entries() {
        let good = app("starsky", "星空壁纸", "壁纸");
        let mut bad_hash = app("bad", "Bad", "壁纸");
        bad_hash.sha256 = "xyz".into();
        let mut http = app("http", "Http", "工具");
        http.url = "http://example.com/x.zip".into();
        let text = serde_json::to_string(&Catalog {
            version: 1,
            apps: vec![good, bad_hash, http],
        })
        .unwrap();
        let parsed = parse_catalog(&text).unwrap();
        assert_eq!(parsed.apps.len(), 1);
        assert_eq!(parsed.apps[0].id, "starsky");
        assert!(parse_catalog("not json").is_err());
    }

    #[test]
    fn unknown_kinds_drop_alone_not_the_catalogue() {
        let good = serde_json::to_value(app("starsky", "星空壁纸", "壁纸")).unwrap();
        let mut future = good.clone();
        future["id"] = "future".into();
        future["type"] = "hologram".into();
        let mut file = good.clone();
        file["id"] = "notes".into();
        file["type"] = "file".into();
        let text = serde_json::json!({"version": 1, "apps": [future, good, file]}).to_string();
        let parsed = parse_catalog(&text).unwrap();
        let ids: Vec<&str> = parsed.apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["starsky", "notes"]);
        assert_eq!(parsed.apps[1].kind, Kind::File);
        assert_eq!(Kind::File.label(), "通用文件");
        assert!(!Kind::File.needs_confirm());
    }

    #[test]
    fn generic_file_names_decode_and_stay_in_the_folder() {
        let mut f = app("notes", "Notes", "文件");
        f.kind = Kind::File;
        f.url = "https://store.ovo1179.loc.cc/packages/%E7%AC%94%E8%AE%B0%20v2.txt?x=1".into();
        assert_eq!(file_name(&f), "笔记 v2.txt");
        assert_eq!(
            dest_path(&f, true),
            Path::new("/sdcard/Download/笔记 v2.txt")
        );
        assert_eq!(
            dest_path(&f, false),
            Path::new("/tmp/skyward-downloads/笔记 v2.txt")
        );
        f.url = "https://store.ovo1179.loc.cc/packages/..%2F..%2Fevil.sh".into();
        assert_eq!(file_name(&f), "_.._evil.sh");
        f.url = "https://store.ovo1179.loc.cc/packages/%2E%2E".into();
        assert_eq!(file_name(&f), "notes.bin");
    }

    #[test]
    fn collisions_step_aside_own_and_same_hash_overwrite() {
        let dir = std::env::temp_dir().join("aether-store-collide");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("notes.txt");
        let hello = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert_eq!(unique_dest(&dest, hello, None), dest, "free name");
        std::fs::write(&dest, b"other bytes").unwrap();
        assert_eq!(
            unique_dest(&dest, hello, None),
            dir.join("notes (1).txt"),
            "different bytes step aside"
        );
        assert_eq!(
            unique_dest(&dest, hello, Some(&dest)),
            dest,
            "the app's own file is overwritten"
        );
        std::fs::write(&dest, b"hello").unwrap();
        assert_eq!(
            unique_dest(&dest, hello, None),
            dest,
            "same hash is overwritten"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_and_category_filter() {
        let apps = vec![
            app("a", "星空壁纸", "壁纸"),
            app("b", "脚本测试包", "工具"),
            app("c", "晚霞壁纸", "壁纸"),
        ];
        assert_eq!(filter(&apps, "壁纸", "").len(), 2);
        assert_eq!(filter(&apps, "", "工具").len(), 1);
        assert_eq!(filter(&apps, "星空", "壁纸").len(), 1);
        assert_eq!(filter(&apps, "不存在", "").len(), 0);
        assert_eq!(categories(&apps), vec!["壁纸", "工具"]);
    }

    #[test]
    fn registry_round_trips_and_forgets() {
        let dir = std::env::temp_dir().join("aether-store-test");
        let _ = std::fs::remove_dir_all(&dir);
        let mut reg = Registry::default();
        let a = app("starsky", "星空壁纸", "壁纸");
        reg.record(&a, Path::new("/data/aether/wallpapers/starsky.png"));
        reg.save(&dir).unwrap();
        let loaded = Registry::load(&dir);
        assert!(loaded.has("starsky"));
        let mut loaded = loaded;
        assert!(loaded.forget("starsky").is_some());
        assert!(!loaded.has("starsky"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_verify_and_install_paths() {
        let dir = std::env::temp_dir().join("aether-store-hash");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x.bin");
        std::fs::write(&file, b"hello").unwrap();
        assert_eq!(
            sha256_file(&file).unwrap(),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let mut zip = app("tool", "Tool", "工具");
        zip.kind = Kind::Zip;
        zip.url = "https://store.ovo1179.loc.cc/packages/tool.zip".into();
        assert_eq!(install_path(&zip), Path::new("/sdcard/Download/tool.zip"));
        assert!(Kind::Zip.needs_confirm() && !Kind::Wallpaper.needs_confirm());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
