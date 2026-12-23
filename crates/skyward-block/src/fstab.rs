//! The table a phone keeps of its own filesystems: where each one is, what
//! it holds, and how it is encrypted.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Where the phone's own partitions keep the table: any file named
/// `fstab.*` under the partitions' etc folders. Qualcomm phones keep
/// `fstab.qcom` there; MediaTek phones keep one named after their
/// platform, such as `fstab.mt6853`. Looking for the name, rather than
/// guessing the platform, is what finds the next phone's table too.
/// A folder that is not there yet, or not mounted, simply has no table.
fn files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in ["/vendor/etc", "/odm/etc"] {
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = read
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name().is_some_and(|name| {
                    name.to_str().is_some_and(|name| name.starts_with("fstab."))
                })
            })
            .collect();
        found.sort();
        out.append(&mut found);
    }
    out
}

/// One filesystem the phone knows about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub device: String,
    pub mount_point: String,
    pub filesystem: String,
    /// How the phone mounts it: the kernel's flags and the filesystem's
    /// own options, as one list.
    pub options: Vec<String>,
    /// What the phone says about the filesystem beyond how to mount it,
    /// such as how it is encrypted.
    pub extras: Vec<String>,
}

impl Entry {
    /// The value of an extra written as `name=value`.
    pub fn extra(&self, name: &str) -> Option<&str> {
        let prefix = format!("{name}=");
        self.extras.iter().find_map(|e| e.strip_prefix(&prefix))
    }
}

/// Every filesystem a table names. A phone may name the same mount point
/// more than once, once per filesystem it might hold.
pub fn entries(text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [device, mount_point, filesystem, options, extras] = fields[..] else {
            continue;
        };
        out.push(Entry {
            device: device.to_string(),
            mount_point: mount_point.to_string(),
            filesystem: filesystem.to_string(),
            options: options.split(',').map(str::to_string).collect(),
            extras: extras.split(',').map(str::to_string).collect(),
        });
    }
    out
}

/// Every entry of the phone's own table, read from wherever the table is.
pub fn table() -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for file in files() {
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("read {}", file.display())),
        };
        out.extend(entries(&text));
    }
    Ok(out)
}

/// What the phone's own table says about `mount_point`.
pub fn read(mount_point: &str) -> Result<Vec<Entry>> {
    Ok(table()?
        .into_iter()
        .filter(|e| e.mount_point == mount_point)
        .collect())
}

/// What the phone's own table says about the partition `name`: the first
/// entry naming it, by whichever path the table reaches it.
pub fn partition(name: &str) -> Result<Option<Entry>> {
    Ok(table()?.into_iter().find(|e| names(e, name)))
}

/// Whether an entry is of the partition `name`.
fn names(entry: &Entry, name: &str) -> bool {
    Path::new(&entry.device)
        .file_name()
        .is_some_and(|n| n == name)
}

/// The partition an entry names, as it is reachable now: of the booted
/// slot, where the phone keeps one of it per slot. A phone's table points
/// at its storage controller by a path a recovery need not have.
pub fn device(entry: &Entry) -> Result<String> {
    let path = match entry.extras.iter().any(|e| e == "slotselect") {
        true => format!(
            "{}{}",
            entry.device,
            crate::slot_suffix()?.with_context(|| format!(
                "{} is of a slot, and the phone has none",
                entry.device
            ))?
        ),
        false => entry.device.clone(),
    };
    if Path::new(&path).exists() {
        return Ok(path);
    }
    let name = Path::new(&path)
        .file_name()
        .with_context(|| format!("{path} names no partition"))?;
    let by_name = Path::new(crate::BY_NAME).join(name);
    if by_name.exists() {
        return Ok(by_name.to_string_lossy().into_owned());
    }
    anyhow::bail!("neither {path} nor {} is here", by_name.display())
}

/// Mount the partition `name` where and as the phone's own table mounts
/// it, and say where. Whatever shows there already, as what an earlier run
/// of the recovery service mounted does, is taken as it is.
pub fn mount(name: &str) -> Result<PathBuf> {
    let entry =
        partition(name)?.with_context(|| format!("the phone's own table does not mount {name}"))?;
    let at = PathBuf::from(&entry.mount_point);
    if crate::mount::is_mount_point(&at)? {
        return Ok(at);
    }
    std::fs::create_dir_all(&at).with_context(|| format!("make {}", at.display()))?;
    crate::mount::mount(
        Path::new(&device(&entry)?),
        &at,
        &entry.filesystem,
        &entry.options,
    )?;
    Ok(at)
}

/// A physical partition the mount page lists beside super's logical
/// ones: its display name, the partition behind it, and where it sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Physical {
    pub name: String,
    pub partition: String,
    pub point: String,
    pub filesystem: String,
    /// Whether the page may mount/unmount it. `data` and `metadata`
    /// are shown for their state only: data is opened by the decrypt
    /// flow (never raw-mounted past it) and metadata holds the FBE
    /// keys that flow needs, so neither is toggled here.
    pub toggleable: bool,
}

/// The physical partitions worth listing, in page order, with the
/// mount point each sits at where the phone's table does not say.
/// Raw partitions (boot, recovery, vbmeta, dtbo and their kind, which
/// the table marks `emmc`) are never listed: there is nothing to mount.
/// `odm` is listed only where a phone actually has the partition —
/// PD2031 has none (its table mounts cust at /oem instead).
const PHYSICAL: [(&str, &str, &str); 7] = [
    ("odm", "odm", "/odm"),
    ("cust", "cust", "/oem"),
    ("vgc", "vgc", "/vgc"),
    ("cache", "cache", "/cache"),
    ("metadata", "metadata", "/metadata"),
    ("data", "userdata", "/data"),
    ("persist", "persist", "/mnt/vendor/persist"),
];

/// The physical partitions to list: those the phone's table names with
/// a real filesystem (not `logical` — those are super's rows already —
/// and not raw `emmc`), plus any the table does not name but whose
/// by-name node `exists` says is on the phone, at its usual point.
/// Absent partitions are hidden, never shown as broken rows.
pub fn physical_specs(entries: &[Entry], exists: impl Fn(&str) -> bool) -> Vec<Physical> {
    let mut out = Vec::new();
    for (name, partition, usual_point) in PHYSICAL {
        let from_table = entries.iter().find(|e| {
            names(e, partition)
                && matches!(e.filesystem.as_str(), "ext4" | "f2fs" | "erofs")
                && !e.extras.iter().any(|x| x == "logical")
        });
        let spec = match from_table {
            Some(e) => Physical {
                name: name.to_string(),
                partition: partition.to_string(),
                point: e.mount_point.clone(),
                filesystem: e.filesystem.clone(),
                toggleable: !matches!(name, "data" | "metadata"),
            },
            None if exists(partition) => Physical {
                name: name.to_string(),
                partition: partition.to_string(),
                point: usual_point.to_string(),
                filesystem: "ext4".to_string(),
                toggleable: !matches!(name, "data" | "metadata"),
            },
            None => continue,
        };
        out.push(spec);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "\
# a comment
/dev/block/bootdevice/by-name/metadata /metadata f2fs noatime,nosuid wait,check,formattable
/dev/block/bootdevice/by-name/userdata /data f2fs noatime,discard latemount,wait,fileencryption=aes-256-xts:aes-256-cts:v2,keydirectory=/metadata/vold/metadata_encryption,metadata_encryption=aes-256-xts:wrappedkey_v0,quota
/dev/block/bootdevice/by-name/userdata /data mifs noatime,discard latemount,wait,keydirectory=/metadata/vold/metadata_encryption
";

    #[test]
    fn a_mount_point_can_be_named_once_per_filesystem_it_might_hold() {
        let data: Vec<Entry> = entries(TABLE)
            .into_iter()
            .filter(|e| e.mount_point == "/data")
            .collect();
        assert_eq!(data.len(), 2);
        assert_eq!(data[0].filesystem, "f2fs");
        assert_eq!(data[1].filesystem, "mifs");
        assert_eq!(data[0].device, "/dev/block/bootdevice/by-name/userdata");
    }

    #[test]
    fn how_the_phone_mounts_a_filesystem_is_kept_apart_from_the_rest() {
        let data = &entries(TABLE)[1];
        assert_eq!(data.options, ["noatime", "discard"]);
        assert!(
            data.extras.iter().any(|e| e == "latemount")
                && !data.extras.iter().any(|e| e == "noatime")
        );
    }

    #[test]
    fn what_the_phone_says_about_encryption_is_read_off_the_entry() {
        let data = &entries(TABLE)[1];
        assert_eq!(
            data.extra("metadata_encryption"),
            Some("aes-256-xts:wrappedkey_v0")
        );
        assert_eq!(
            data.extra("keydirectory"),
            Some("/metadata/vold/metadata_encryption")
        );
        assert_eq!(data.extra("quota"), None, "a word on its own has no value");
        assert_eq!(
            data.extra("keydir"),
            None,
            "a shorter name is another extra"
        );
    }

    #[test]
    fn an_entry_is_of_the_partition_its_path_ends_in() {
        let modem = &entries(
            "/dev/block/bootdevice/by-name/modem /vendor/firmware_mnt vfat ro,uid=1000,context=u:object_r:firmware_file:s0 wait,slotselect\n",
        )[0];
        assert!(names(modem, "modem"));
        assert!(
            !names(modem, "modemfirmware") && !names(modem, "mode"),
            "a name is matched whole"
        );
        assert_eq!(modem.options[0], "ro");
        assert!(
            modem.extras.iter().any(|e| e == "slotselect"),
            "one of each slot"
        );
    }

    #[test]
    fn comments_and_short_lines_are_passed_over() {
        assert!(entries("# nothing\n\n/dev/x /y f2fs rw\n").is_empty());
        assert_eq!(entries(TABLE).len(), 3);
    }

    #[test]
    fn the_phone_s_real_table_names_its_data_partition() {
        // Lines as they stand in the vivo PD2031's /vendor/etc/fstab.mt6853:
        // the data line carries its encryption in the extras, and the system
        // line carries an empty option between two commas.
        let table = "\
/dev/block/by-name/userdata /data f2fs noatime,nosuid,nodev,discard,noflush_merge,fsync_mode=nobarrier,reserve_root=134217,resgid=1065 wait,check,formattable,quota,resize,reservedsize=128m,checkpoint=fs,fileencryption=aes-256-xts:aes-256-cts
/dev/block/by-name/metadata /metadata ext4 noatime,nosuid,nodev,discard wait,formattable,first_stage_mount
system /system ext4 ro wait,,avb=vbmeta_system,logical,first_stage_mount,avb_keys=/avb/q-gsi.avbpubkey:/avb/r-gsi.avbpubkey:/avb/s-gsi.avbpubkey
";
        let data: Vec<Entry> = entries(table)
            .into_iter()
            .filter(|e| e.mount_point == "/data")
            .collect();
        assert_eq!(data.len(), 1);
        assert_eq!(data[0].device, "/dev/block/by-name/userdata");
        assert_eq!(data[0].filesystem, "f2fs");
        assert_eq!(
            data[0].extra("fileencryption"),
            Some("aes-256-xts:aes-256-cts")
        );
        assert_eq!(
            entries(table).len(),
            3,
            "the double comma in the system line is still one entry"
        );
    }

    #[test]
    fn physical_partitions_are_the_filesystem_ones_the_phone_has() {
        // PD2031's own table, trimmed: cust at /oem, no odm at all,
        // logical system/vendor/product, raw boot/vbmeta/dtbo.
        let table = entries(
            "/dev/block/by-name/cust /oem ext4 ro wait,avb,first_stage_mount\n\
             /dev/block/by-name/vgc /vgc ext4 ro wait,avb,first_stage_mount\n\
             system /system ext4 ro wait,logical,first_stage_mount\n\
             vendor /vendor ext4 ro wait,logical,first_stage_mount\n\
             /dev/block/by-name/metadata /metadata ext4 noatime wait,formattable\n\
             /dev/block/by-name/userdata /data f2fs noatime wait,fileencryption=aes-256-xts\n\
             /dev/block/by-name/cache /cache ext4 noatime wait,check\n\
             /dev/block/by-name/persist /mnt/vendor/persist ext4 noatime wait,check\n\
             /dev/block/by-name/boot /boot emmc defaults first_stage_mount\n\
             /dev/block/by-name/vbmeta /vbmeta emmc defaults defaults\n\
             /dev/block/by-name/dtbo /dtbo emmc defaults defaults\n",
        );
        let specs = physical_specs(&table, |_| false);
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["cust", "vgc", "cache", "metadata", "data", "persist"],
            "no odm on this phone, no logical, no raw"
        );
        assert_eq!(specs[0].point, "/oem", "cust sits where the table puts it");
        let data = specs.iter().find(|s| s.name == "data").unwrap();
        assert_eq!(data.partition, "userdata");
        assert!(!data.toggleable, "data is the decrypt flow's, not a toggle");
        assert!(
            !specs
                .iter()
                .find(|s| s.name == "metadata")
                .unwrap()
                .toggleable
        );
        assert!(specs.iter().find(|s| s.name == "cache").unwrap().toggleable);
        // No table read (vendor unmounted): by-name presence decides.
        let specs = physical_specs(&[], |p| matches!(p, "cache" | "userdata"));
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["cache", "data"]);
        assert_eq!(specs[1].point, "/data");
    }
}
