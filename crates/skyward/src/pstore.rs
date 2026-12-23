//! The records the kernel kept across the last restart (ramoops), shown
//! at `/sys/fs/pstore` once pstore is mounted there.
//!
//! The mount is made early, as the recovery comes up, not only when the
//! logs are exported: an unmounted `/sys/fs/pstore` is an empty folder,
//! so looking there from a terminal before any export said "no records"
//! even where the kernel kept some (ovo, 2026-12-24). Read-only, so
//! nothing done there — a stray `rm` in a terminal included — erases a
//! record; the price is that records cannot be deleted from Skyward at
//! all, which is the safe side for crash evidence.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// How pstore is mounted: read-only and inert. Every word here is a
/// kernel mount flag, none is a pstore option (pstore takes none), so
/// `split_options` leaves nothing for the filesystem.
const OPTIONS: [&str; 4] = ["ro", "nodev", "noexec", "nosuid"];

/// Mount pstore where the kernel shows its kept records if it is not
/// mounted yet, and give the records there, in name order. Where the
/// mountpoint is missing it is made first — on sysfs that only works
/// where the kernel registered pstore at all, so a failure there is
/// reported as what it is instead of looking like an empty folder.
/// A failure is an error the caller can show; it is never silently
/// turned into "no records".
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn ensure() -> Result<Vec<PathBuf>> {
    let at = Path::new(skyward_info::PSTORE);
    if !at.is_dir() {
        std::fs::create_dir_all(at)
            .with_context(|| format!("make the pstore mountpoint {}", at.display()))?;
    }
    if !skyward_block::mount::is_mount_point(at)? {
        skyward_block::mount::mount(
            Path::new("pstore"),
            at,
            "pstore",
            &OPTIONS.map(String::from),
        )
        .with_context(|| format!("mount pstore ro on {}", at.display()))?;
    }
    skyward_info::kept_records(at)
}

/// One log line saying what the early mount found: how many records and
/// their names, so an empty folder after a clean restart (nothing kept,
/// or the system harvested it) reads differently from a mount that
/// never happened.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
fn describe(records: &[PathBuf]) -> String {
    let names: Vec<String> = records
        .iter()
        .map(|r| {
            r.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| r.display().to_string())
        })
        .collect();
    if names.is_empty() {
        "pstore: mounted ro on /sys/fs/pstore, 0 records (the kernel kept none across the last restart, or they were already harvested)".to_string()
    } else {
        format!(
            "pstore: mounted ro on /sys/fs/pstore, {} records: {}",
            names.len(),
            names.join(", ")
        )
    }
}

/// Mount pstore as the recovery comes up. Never blocks the boot: a
/// failure (no pstore in the kernel, no mountpoint sysfs will take,
/// SELinux saying no) is logged with its reason and the recovery goes
/// on; the log export retries through [`ensure`] and surfaces the
/// error there instead of exporting a silent zero.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn mount_early() {
    match ensure() {
        Ok(records) => {
            let _ = skyward_sys::kmsg(&describe(&records));
        }
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!(
                "pstore: not mounted ({e:#}); /sys/fs/pstore stays empty until the log export retries"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_early_mount_line_names_the_records_it_found() {
        assert_eq!(
            describe(&[
                PathBuf::from("/sys/fs/pstore/console-ramoops-0"),
                PathBuf::from("/sys/fs/pstore/dmesg-ramoops-0"),
            ]),
            "pstore: mounted ro on /sys/fs/pstore, 2 records: console-ramoops-0, dmesg-ramoops-0"
        );
        let empty = describe(&[]);
        assert!(empty.contains("mounted ro"), "{empty}");
        assert!(empty.contains("0 records"), "{empty}");
    }

    #[test]
    fn pstore_options_are_all_kernel_flags_and_none_for_the_filesystem() {
        // pstore takes no mount options of its own; if a word ever
        // stopped being a flag it would be handed to the filesystem as
        // data and the mount would fail for a reason nobody reads.
        let (flags, own) = skyward_block::mount::split_options(&OPTIONS.map(String::from));
        assert_eq!(own, "");
        assert_eq!(
            flags,
            1 | (1 << 2) | (1 << 3) | (1 << 1),
            "ro, nodev, noexec, nosuid"
        );
    }
}
