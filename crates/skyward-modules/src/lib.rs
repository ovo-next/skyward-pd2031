use anyhow::{Context, Result, anyhow, bail};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub mod modprobe;

/// Where a module source's files are in the recovery: the vendor_boot
/// ramdisk's modules under /lib/modules, the vendor_dlkm and vendor
/// partitions where they are mounted, and the kernel's own modules in
/// system_dlkm, which it also keeps in one folder.
pub fn source_dir(source: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(match source {
        "vendor_boot" => "/lib/modules",
        "vendor_dlkm" => "/vendor_dlkm/lib/modules",
        "vendor" => "/vendor/lib/modules",
        "system_dlkm" => "/system_dlkm/flatten/lib/modules",
        _ => bail!("unknown module source {source:?}"),
    }))
}

/// How long the kernel waits for a firmware file a module asks for and
/// cannot find before it gives up, in seconds: where the file is, the
/// kernel finds it at once; where it is not, and no ueventd daemon
/// answers, the driver asking for it waits that long inside its module's
/// load, holding the recovery's start up for a minute a file.
pub const FIRMWARE_TIMEOUT_SECONDS: u64 = 5;

/// Where the kernel says how long it waits for a firmware file it cannot
/// find before it gives up.
pub const FIRMWARE_TIMEOUT: &str = "/sys/class/firmware/timeout";

/// Shorten how long the kernel waits for a firmware file a module asks
/// for and cannot find before it gives up, best-effort: the switch may
/// not be there, and the write failing is not worth dying over. Gives
/// whether it was shortened.
pub fn shorten_firmware_timeout() -> bool {
    shorten_firmware_timeout_at(Path::new(FIRMWARE_TIMEOUT), FIRMWARE_TIMEOUT_SECONDS)
}

fn shorten_firmware_timeout_at(path: &Path, seconds: u64) -> bool {
    fs::write(path, seconds.to_string()).is_ok()
}

/// How long the kernel waits for a firmware file on a retry: the first
/// try runs with the shortened timeout, and a slow answer to the request
/// — or a file the first try was too quick for — gets a second chance
/// with a longer one. Still far short of the kernel's own minute.
pub const FIRMWARE_TIMEOUT_RETRY_SECONDS: u64 = 30;

/// Set how long the kernel waits for a firmware file a module asks for
/// and cannot find before it gives up, best-effort: the switch may not
/// be there, and the write failing is not worth dying over. Gives
/// whether it was set. Only called from android-gated code, so it is
/// android-gated too: on the host it would be dead code.
#[cfg(target_os = "android")]
fn set_firmware_timeout(seconds: u64) -> bool {
    shorten_firmware_timeout_at(Path::new(FIRMWARE_TIMEOUT), seconds)
}

/// Say `text` to the kernel log, best-effort: on the phone it lands in
/// recovery.log; where there is no log to say it to, it is only not said.
#[cfg(target_os = "android")]
fn kmsg(text: &str) {
    let _ = std::fs::write("/dev/kmsg", text);
}

/// Load `names` (module names without `.ko`) with their dependencies. Each
/// comes from the first of `dirs` that holds it, and its dependencies from
/// that directory's modules.dep; a module the kernel already has counts as
/// loaded. Returns the files loaded, dependencies first.
pub fn load(dirs: &[PathBuf], names: &[String]) -> Result<Vec<PathBuf>> {
    // Shorten how long the kernel waits for a firmware file a module
    // asks for and cannot find: the recovery runs no ueventd daemon to
    // answer it, so the load would hold the recovery's start up for a
    // minute a file. Best-effort — the switch may not be there.
    #[cfg(target_os = "android")]
    shorten_firmware_timeout();
    let mut loaded = Vec::new();
    for name in names {
        let file = format!("{name}.ko");
        let dir = dirs
            .iter()
            .find(|d| d.join(&file).is_file())
            .ok_or_else(|| anyhow!("{file} is in none of {dirs:?}"))?;
        let graph = parse_dep(dir)?;
        for m in graph.load_order(std::slice::from_ref(&file)) {
            let path = graph.resolve_path(&m).ok_or_else(|| {
                anyhow!("{m} is listed in {}/modules.dep but missing", dir.display())
            })?;
            insmod_with_retry(&path, "")?;
            loaded.push(path);
        }
    }
    Ok(loaded)
}

/// A `modules.dep` graph: each module file mapped to the module files it
/// depends on. Keys and values are reduced to bare file names so the graph is
/// independent of where the modules were sourced from (GKI devices keep them
/// in several places: vendor_boot ramdisk, vendor_dlkm, vendor).
#[derive(Debug, Default)]
pub struct ModuleGraph {
    pub base: PathBuf,
    pub deps: BTreeMap<String, Vec<String>>,
}

pub fn parse_dep(base: impl AsRef<Path>) -> Result<ModuleGraph> {
    let base = base.as_ref().to_path_buf();
    let dep_path = base.join("modules.dep");
    // A folder with no modules.dep names no dependencies: the vendor
    // partition of a phone whose modules were never run through depmod
    // carries none, and its modules still load in the order they are
    // named. Any other failure to read it is still an error.
    let text = match fs::read_to_string(&dep_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ModuleGraph {
                base,
                deps: BTreeMap::new(),
            });
        }
        Err(e) => return Err(e).with_context(|| format!("read {}", dep_path.display())),
    };
    let mut deps = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((lhs, rhs)) = line.split_once(':') else {
            continue;
        };
        let name = basename(lhs.trim());
        let ds = rhs.split_whitespace().map(basename).collect();
        deps.insert(name, ds);
    }
    Ok(ModuleGraph { base, deps })
}

fn basename(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}

impl ModuleGraph {
    /// Topologically ordered load list. With an empty `requested`, every module
    /// in the graph is scheduled; otherwise only the requested modules and
    /// their transitive dependencies, dependencies first.
    pub fn load_order(&self, requested: &[String]) -> Vec<String> {
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        let list: Vec<String> = if requested.is_empty() {
            self.deps.keys().cloned().collect()
        } else {
            requested.to_vec()
        };
        for m in list {
            self.visit(&m, &mut seen, &mut order);
        }
        order
    }

    fn visit(&self, m: &str, seen: &mut BTreeSet<String>, order: &mut Vec<String>) {
        if !seen.insert(m.to_string()) {
            return;
        }
        if let Some(ds) = self.deps.get(m) {
            for d in ds {
                self.visit(d, seen, order);
            }
        }
        order.push(m.to_string());
    }

    pub fn resolve_path(&self, module: &str) -> Option<PathBuf> {
        let direct = self.base.join(module);
        if direct.exists() {
            return Some(direct);
        }
        find_file(&self.base, module)
    }
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let rd = fs::read_dir(dir).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find_file(&p, name) {
                return Some(f);
            }
        } else if p.file_name().map(|s| s == name).unwrap_or(false) {
            return Some(p);
        }
    }
    None
}

/// Hand the open module `file` to the kernel with the settings `params`.
#[cfg(target_os = "android")]
fn finit_module(file: &fs::File, params: &str) -> std::io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let params = std::ffi::CString::new(params)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let rc = unsafe {
        libc::syscall(
            libc::SYS_finit_module,
            file.as_raw_fd(),
            params.as_ptr(),
            0 as libc::c_int,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn finit_module(_file: &fs::File, _params: &str) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "modules are loaded only on the phone",
    ))
}

pub fn insmod(path: impl AsRef<Path>, params: &str) -> Result<()> {
    let path = path.as_ref();
    let f = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    match finit_module(&f, params) {
        Ok(()) => Ok(()),
        // Already loaded is success for our purposes.
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(()),
        Err(e) => Err(e).with_context(|| format!("finit_module {}", path.display())),
    }
}

/// Hand the open module `file` to the kernel, and once more with a longer
/// firmware timeout where it failed: the first try runs with the shortened
/// timeout, and a slow answer to the firmware request gets a second
/// chance. Both tries are said to the log, and the timeout is put back to
/// the short one after the retry; a module that fails twice fails the
/// load, naming both tries.
fn insmod_with_retry(path: &Path, params: &str) -> Result<()> {
    match insmod(path, params) {
        Ok(()) => Ok(()),
        Err(first) => {
            #[cfg(target_os = "android")]
            {
                kmsg(&format!(
                    "{} did not load: {first:#}; trying it once more with a {}-second firmware timeout",
                    path.display(),
                    FIRMWARE_TIMEOUT_RETRY_SECONDS
                ));
                set_firmware_timeout(FIRMWARE_TIMEOUT_RETRY_SECONDS);
            }
            let retried = insmod(path, params);
            #[cfg(target_os = "android")]
            set_firmware_timeout(FIRMWARE_TIMEOUT_SECONDS);
            match retried {
                Ok(()) => {
                    #[cfg(target_os = "android")]
                    kmsg(&format!("{} loaded on the retry", path.display()));
                    Ok(())
                }
                Err(e) => Err(e).with_context(|| {
                    format!(
                        "finit_module {} after a retry with a {}-second firmware timeout; the first try said {first:#}",
                        path.display(),
                        FIRMWARE_TIMEOUT_RETRY_SECONDS
                    )
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_dependencies_first() {
        let mut deps = BTreeMap::new();
        deps.insert("a.ko".to_string(), vec!["b.ko".to_string()]);
        deps.insert("b.ko".to_string(), vec!["c.ko".to_string()]);
        deps.insert("c.ko".to_string(), vec![]);
        let g = ModuleGraph {
            base: PathBuf::new(),
            deps,
        };
        let order = g.load_order(&["a.ko".to_string()]);
        assert_eq!(order, vec!["c.ko", "b.ko", "a.ko"]);
    }

    #[test]
    fn strips_paths_to_basenames() {
        assert_eq!(basename("kernel/drivers/foo/bar.ko"), "bar.ko");
    }

    /// A folder with no modules.dep names no dependencies, and a module
    /// in it still loads on its own: the vendor partition of the vivo
    /// Y73s carries its modules with no modules.dep, and the recovery
    /// mounts it over the ramdisk's own folder, so the file the ramdisk
    /// ships is hidden underneath it.
    #[test]
    fn a_folder_with_no_modules_dep_names_no_dependencies() {
        let dir = std::env::temp_dir().join(format!("skyward-no-dep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("wmt_drv.ko"), []).unwrap();
        let graph = parse_dep(&dir).unwrap();
        assert!(graph.deps.is_empty());
        assert_eq!(
            graph.load_order(&["wmt_drv.ko".to_string()]),
            vec!["wmt_drv.ko".to_string()]
        );
        assert_eq!(
            graph.resolve_path("wmt_drv.ko"),
            Some(dir.join("wmt_drv.ko"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Shortening the firmware timeout writes the seconds to the node,
    /// and a node that is not there is only not shortened: the kernel
    /// waits as long as it waits, and the load goes on.
    #[test]
    fn shortening_the_firmware_timeout_is_best_effort() {
        let dir =
            std::env::temp_dir().join(format!("skyward-firmware-timeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let node = dir.join("timeout");
        assert!(shorten_firmware_timeout_at(&node, 5));
        assert_eq!(std::fs::read_to_string(&node).unwrap(), "5");
        assert!(!shorten_firmware_timeout_at(
            &dir.join("missing").join("timeout"),
            5
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Setting the firmware timeout writes any seconds to the node, and
    /// a node that is not there is only not set.
    #[test]
    fn setting_the_firmware_timeout_is_best_effort() {
        let dir = std::env::temp_dir().join(format!(
            "skyward-firmware-timeout-set-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let node = dir.join("timeout");
        assert!(shorten_firmware_timeout_at(&node, 30));
        assert_eq!(std::fs::read_to_string(&node).unwrap(), "30");
        assert!(!shorten_firmware_timeout_at(
            &dir.join("missing").join("timeout"),
            30
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A module that does not load is tried twice: on the host the
    /// kernel call itself fails, so the load fails, and the refusal
    /// names the retry — the second try ran.
    #[test]
    fn a_module_that_does_not_load_is_tried_twice() {
        let dir = std::env::temp_dir().join(format!("skyward-load-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("dummy.ko"), []).unwrap();
        let err = load(std::slice::from_ref(&dir), &["dummy".to_string()]).unwrap_err();
        assert!(format!("{err:#}").contains("after a retry"), "{err:#}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
