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
//!   the same explicit confirmation.
//!
//! The catalogue is one JSON document fetched over WiFi from
//! ovo's own ovo1179 hosting ([`CATALOG_URL`]); every package
//! carries its size and SHA256, and a download whose hash
//! does not match is refused and deleted. What is installed
//! is recorded in /data/aether/registry.json so the Mine
//! face survives a reboot. Where /data cannot be decrypted
//! the store refuses with an explanation instead of quietly
//! installing into RAM.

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Wallpaper,
    Zip,
    Music,
    Book,
    Update,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Wallpaper => "壁纸",
            Kind::Zip => "卡刷包",
            Kind::Music => "音乐",
            Kind::Book => "书籍",
            Kind::Update => "Skyward 更新",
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
    let mut catalog: Catalog =
        serde_json::from_str(text).context("catalogue is not the JSON the store speaks")?;
    catalog.apps.retain(|app| {
        !app.id.is_empty()
            && !app.id.contains(['/', '\\', '.'])
            && app.sha256.len() == 64
            && app.sha256.chars().all(|c| c.is_ascii_hexdigit())
            && app.url.starts_with("https://")
            && app.size > 0
    });
    Ok(catalog)
}

/// The file a package lands as, from its URL's last segment.
pub fn file_name(app: &App) -> String {
    let raw = app.url.rsplit('/').next().unwrap_or("package");
    let raw = raw.split(['?', '#']).next().unwrap_or(raw);
    if raw.is_empty() || raw.contains(['/', '\\']) {
        format!("{}.bin", app.id)
    } else {
        raw.to_string()
    }
}

/// Where an installed package of this kind lives.
pub fn install_path(app: &App) -> PathBuf {
    let name = file_name(app);
    match app.kind {
        Kind::Wallpaper => Path::new(STORE_DIR).join("wallpapers").join(name),
        Kind::Music => Path::new("/sdcard/Music").join(name),
        Kind::Book => Path::new("/sdcard/Books").join(name),
        Kind::Zip | Kind::Update => Path::new("/sdcard/Download").join(name),
    }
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
    let mut resp = agent
        .get(CATALOG_URL)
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
