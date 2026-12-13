use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};
use skyward_config::ramdisk as paths;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

mod avb;
mod described;
mod has;

use skyward_bootimg::{BootImage, Ramdisk};

/// Builds Skyward recovery images from a device's own stock images.
#[derive(Parser)]
#[command(name = "skyward-pack")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

// A CLI enum: parsed once, never copied in a loop. Boxing its variants to
// shrink the largest would only make the argument definitions harder to read.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum Cmd {
    /// Print an image's header and the files in its ramdisk.
    List { image: PathBuf },
    /// Write one ramdisk file to stdout.
    Cat { image: PathBuf, path: String },
    /// Unpack and pack an image's ramdisk unchanged, to check that a rebuilt
    /// archive keeps every entry.
    Repack { image: PathBuf, out: PathBuf },
    /// Join a kernel and another image's ramdisk into one boot image.
    Boot {
        /// Image holding the kernel (the device's boot partition).
        #[arg(long)]
        kernel: PathBuf,
        /// Image holding the ramdisk.
        #[arg(long)]
        ramdisk: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build a Skyward recovery image on top of the device's stock recovery:
    /// its init, SELinux policy and libraries stay, the recovery
    /// service becomes Skyward. The image fills the whole partition and ends
    /// in an unsigned AVB footer of its own. An --overlay can replace a
    /// stock file (adbd, when the stock build ignores ro.secure) or add
    /// libraries beside it.
    Recovery {
        /// The device's stock recovery image: the whole partition, as the
        /// phone or a full update package holds it, ending in its AVB footer.
        #[arg(long)]
        stock: PathBuf,
        /// The watcher, asmoday built for the device (aarch64-linux-android).
        /// init starts this as `system/bin/recovery`.
        #[arg(long)]
        asmoday: PathBuf,
        /// The system, skyward built for the device (aarch64-linux-android).
        /// The watcher exec's this as `system/bin/skyward`.
        #[arg(long)]
        binary: PathBuf,
        /// The first program of a system installed beside the installed
        /// one, skyward-system-init built for the device and linked
        /// statically.
        #[arg(long)]
        system_init: PathBuf,
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// The UI typeface.
        #[arg(long)]
        font: PathBuf,
        /// The terminal's monospaced typeface.
        #[arg(long)]
        mono: PathBuf,
        /// The monospaced typeface's licence, which goes with it.
        #[arg(long)]
        mono_license: PathBuf,
        /// Extra files to lay over the stock ramdisk, each
        /// `host-path:ramdisk-path[:mode]`: a stock file at that ramdisk
        /// path is replaced, keeping its mode; anything else is added
        /// with the mode given, 0644 when none is given. A spec of the
        /// form `link:target:ramdisk-path` instead lays a symbolic
        /// link at that ramdisk path pointing at `target` — the
        /// target is stored as written, so a relative target is
        /// resolved against the link's own folder. Repeatable.
        #[arg(long)]
        overlay: Vec<String>,
        /// The brand typeface the About page sets its wordmark in.
        #[arg(long)]
        brand: PathBuf,
        /// The brand typeface's licence, which goes with it.
        #[arg(long)]
        brand_license: PathBuf,
        /// The pictures the desktop may be drawn on. Each goes in the
        /// ramdisk under its own file name, in the wallpapers' folder; the
        /// desktop draws the one named there, and black if none is given.
        #[arg(long = "wallpaper")]
        wallpapers: Vec<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print the stock build a device's recovery is made on, as lines of
    /// name=value: its version, where its full update package is, and the
    /// SHA-256 of the recovery partition in that package. Given somewhere
    /// to write it, also take that partition out of the package on its
    /// server, reading only what the partition takes, and write it there
    /// once its SHA-256 is that one.
    Stock {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// Where to write the stock recovery image.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Take what a device's own partitions say of the programs they carry
    /// out of its stock build's full update package on its server: the
    /// init scripts, the service descriptions, the accounts and the build
    /// properties of each partition that carries such programs, written
    /// under `out` as the partition and then the path in it. Only the
    /// parts of the package that hold these files are downloaded, each
    /// checked against the package's own sum of it.
    Described {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// A partition to take them out of; vendor, odm and system_ext
        /// when none is named.
        #[arg(long = "partition")]
        partitions: Vec<String>,
        /// The folder to write the files under, which is not there yet.
        #[arg(long)]
        out: PathBuf,
    },
    /// Say whether a device's own partitions carry the files named, read
    /// where they lie in its stock build's full update package: the modules
    /// a recovery loads, the programs it starts, and the files they open.
    Has {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// A partition to look in; vendor_dlkm, vendor and system_dlkm when
        /// none is named.
        #[arg(long = "partition")]
        partitions: Vec<String>,
        /// The paths to look for, each from the top of its partition.
        paths: Vec<String>,
        /// Where to copy the ones that are there, each under its
        /// partition's name.
        #[arg(long)]
        save: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::List { image } => list(&image),
        Cmd::Cat { image, path } => {
            let rd = Ramdisk::decode(&BootImage::read(&image)?.ramdisk)?;
            let e = rd
                .find(&path)
                .with_context(|| format!("{path} is not in the ramdisk"))?;
            std::io::stdout().write_all(&e.data)?;
            Ok(())
        }
        Cmd::Repack { image, out } => {
            let mut img = BootImage::read(&image)?;
            img.ramdisk = encode_like(&img.ramdisk, &Ramdisk::decode(&img.ramdisk)?)?;
            write(&out, &img, &img.to_bytes()?)
        }
        Cmd::Boot {
            kernel,
            ramdisk,
            out,
        } => {
            let mut img = BootImage::read(&ramdisk)?;
            img.kernel = BootImage::read(&kernel)?.kernel;
            write(&out, &img, &img.to_bytes()?)
        }
        Cmd::Recovery {
            stock,
            asmoday,
            binary,
            system_init,
            config,
            font,
            mono,
            mono_license,
            brand,
            brand_license,
            wallpapers,
            overlay,
            out,
        } => {
            let size = partition_size(&stock)?;
            let mut img = BootImage::read(&stock)?;
            let mut rd = Ramdisk::decode(&img.ramdisk)?;
            // A stock recovery ramdisk has no third-party tree; refuse to build
            // on top of another custom recovery.
            if let Some(e) = rd
                .entries
                .iter()
                .find(|e| e.name == "FFiles" || e.name.starts_with("twres"))
            {
                anyhow::bail!(
                    "{} holds {}, which is not a stock recovery",
                    stock.display(),
                    e.name
                );
            }
            let read =
                |p: &PathBuf| std::fs::read(p).with_context(|| format!("read {}", p.display()));
            skyward_config::DeviceConfig::load(&config)?;
            // init starts the watcher under the name it already knows. The
            // system is a second, independent binary that the watcher exec's;
            // a rebuild of the system leaves the watcher's ELF untouched.
            rd.replace(paths::RECOVERY, read(&asmoday)?)?;
            rd.add(paths::SKYWARD, 0o755, read(&binary)?)?;
            // Install scripts look for the commands a stock recovery lacks
            // among its programs, and its unzip there too, a link to ziptool
            // until it points here; the system binary answers each of them.
            let (_, system) = paths::SKYWARD
                .rsplit_once('/')
                .expect("the system binary is in a folder");
            for command in paths::COMMANDS {
                rd.take_over(command, system)?;
            }
            // The startup menu is the watcher under a name of its own: still
            // how the panel gets reached from a shell on the phone.
            let (_, recovery) = paths::RECOVERY
                .rsplit_once('/')
                .expect("the recovery binary is in a folder");
            rd.link(paths::STARTUP, recovery)?;
            rd.add(paths::SYSTEM_INIT, 0o755, read(&system_init)?)?;
            rd.add(paths::CONFIG, 0o644, read(&config)?)?;
            rd.add(paths::FONT, 0o644, read(&font)?)?;
            rd.add(paths::MONO, 0o644, read(&mono)?)?;
            rd.add(paths::MONO_LICENSE, 0o644, read(&mono_license)?)?;
            rd.add(paths::BRAND, 0o644, read(&brand)?)?;
            rd.add(paths::BRAND_LICENSE, 0o644, read(&brand_license)?)?;
            // The wallpapers, each under the file name it is given as: the
            // desktop draws one of them, and the rest wait for the page
            // that picks among them.
            for picture in &wallpapers {
                let name = picture
                    .file_name()
                    .and_then(|n| n.to_str())
                    .with_context(|| {
                        format!("{} is not named by a file name", picture.display())
                    })?;
                rd.add(
                    &format!("{}/{name}", paths::WALLPAPERS),
                    0o644,
                    read(picture)?,
                )?;
            }
            // A stock ramdisk may run logd without any scheduling profiles,
            // and logd stops as soon as it cannot find the one it asks for.
            if rd.find(paths::TASK_PROFILES).is_none() {
                rd.add(paths::TASK_PROFILES, 0o644, TASK_PROFILES.to_vec())?;
            }
            rd.add(paths::MTP_RC, 0o644, MTP_RC.to_vec())?;
            // On an unlocked device adbd keeps root when ro.secure is 0 and
            // lets any computer in without authorization when ro.adb.secure is
            // 0; update_engine refuses a package built before the recovery
            // itself unless both of the last two are set; the recovery checks
            // packages against the installed system instead. A property
            // starting with `ro.` is set only once, the first line in the
            // file winning, so the stock lines for these have to go, not
            // just be followed by the recovery's: an appended ro.secure=0
            // after the stock ro.secure=1 is ignored, and adbd drops to
            // the shell user.
            let stock_props = &rd
                .find(paths::PROP_DEFAULT)
                .with_context(|| format!("{} is not in the ramdisk", paths::PROP_DEFAULT))?
                .data;
            let mut props = without(&without(stock_props, &BUILD_VERSION), &RECOVERY_PROPS);
            props.extend_from_slice(
                b"\nro.secure=0\nro.adb.secure=0\nro.debuggable=1\nro.ota.allow_downgrade=true\n",
            );
            rd.replace(paths::PROP_DEFAULT, props)?;
            for spec in &overlay {
                // A link overlay lays a symbolic link instead of a
                // file: `link:target:ramdisk-path`. Reading the
                // target through the host filesystem would follow
                // it and store a copy of what it points at — a
                // 20 MB font ten times over — so links go through
                // the ramdisk's own link() and never touch the
                // host file at all.
                if let Some(link) = spec.strip_prefix("link:") {
                    let (target, ramdisk_path) = parse_link_overlay(link)?;
                    rd.link(ramdisk_path, target)?;
                    continue;
                }
                let (host, ramdisk_path, mode) = parse_overlay(spec)?;
                let data = read(&host)?;
                if rd.find(&ramdisk_path).is_some() {
                    rd.replace(&ramdisk_path, data)?;
                } else {
                    rd.add(&ramdisk_path, mode, data)?;
                }
            }
            img.ramdisk = encode_like(&img.ramdisk, &rd)?;
            let bytes = img.to_bytes()?;
            // The bootloader holds the rollback index of each partition
            // against the one stored on the phone: the stock recovery set
            // the bar the built recovery has to keep up with, as an index
            // below it is refused as a rollback even unlocked.
            let rollback_index = avb::stock_rollback_index(&std::fs::read(&stock).with_context(|| format!("read {}", stock.display()))?)
                .with_context(|| format!("{} has no vbmeta image the rollback index is read of", stock.display()))?;
            write(&out, &img, &avb::footed(&bytes, "recovery", size, &Sha256::digest(&bytes), rollback_index)?)
        }
        Cmd::Stock { config, out } => {
            let stock = skyward_config::DeviceConfig::load(&config)?
                .stock
                .with_context(|| format!("{} names no stock build", config.display()))?;
            println!(
                "version={}\npackage={}\nrecovery={}",
                stock.version, stock.package, stock.recovery
            );
            match out {
                Some(out) => take_stock_recovery(&stock, &out),
                None => Ok(()),
            }
        }
        Cmd::Described {
            config,
            partitions,
            out,
        } => {
            let stock = skyward_config::DeviceConfig::load(&config)?
                .stock
                .with_context(|| format!("{} names no stock build", config.display()))?;
            let partitions = if partitions.is_empty() {
                skyward_programs::phone::PARTITIONS
                    .map(str::to_string)
                    .to_vec()
            } else {
                partitions
            };
            described::take(&stock.package, &partitions, &out)
        }
        Cmd::Has {
            config,
            partitions,
            paths,
            save,
        } => {
            let stock = skyward_config::DeviceConfig::load(&config)?
                .stock
                .with_context(|| format!("{} names no stock build", config.display()))?;
            let partitions = if partitions.is_empty() {
                DEFAULT_SEARCHED.iter().map(|p| p.to_string()).collect()
            } else {
                partitions
            };
            has::look(&stock.package, &partitions, &paths, save.as_deref())
        }
    }
}

/// The partitions a file a recovery looks for is most likely to be in: the
/// two that carry vendor modules, and the kernel's own.
const DEFAULT_SEARCHED: [&str; 3] = ["vendor_dlkm", "vendor", "system_dlkm"];

/// The partition a recovery is made on, as a full update package names it.
const RECOVERY: &str = "recovery";

/// Take the recovery partition out of the stock build's full update package
/// on its server, reading only what that partition takes of it, and write it
/// to `out` once its SHA-256 is the one the configuration names.
fn take_stock_recovery(stock: &skyward_config::Stock, out: &Path) -> Result<()> {
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
    // Taken out beside where it goes, so it is moved there whole.
    let work = tempfile::Builder::new()
        .prefix(".stock")
        .tempdir_in(parent)
        .with_context(|| format!("make a folder in {}", parent.display()))?;
    let payload = unpayload::Payload::open_url(&stock.package)
        .with_context(|| format!("open {}", stock.package))?;
    let options = unpayload::ExtractOptions {
        output_dir: work.path().to_path_buf(),
        partitions: vec![RECOVERY.into()],
        ..Default::default()
    };
    let report = |event: unpayload::Event<'_>| match event {
        unpayload::Event::Started { partitions } => {
            for (name, bytes) in partitions {
                println!("taking {name} out of the package: {bytes} bytes");
            }
        }
        unpayload::Event::Extracted(image) => {
            println!("took {} out: {} bytes", image.partition, image.size)
        }
        unpayload::Event::Progress { .. } => {}
    };
    let taken = payload
        .extract(&options, &report)
        .with_context(|| format!("take {RECOVERY} out of {}", stock.package))?;
    let image = taken
        .iter()
        .find(|i| i.partition == RECOVERY)
        .with_context(|| format!("{} holds no {RECOVERY} partition", stock.package))?;
    let sum = hex::encode(
        image
            .sha256
            .as_deref()
            .context("the package's own sum of the image was not checked")?,
    );
    ensure!(
        sum == stock.recovery,
        "the {RECOVERY} partition in {} has the SHA-256 {sum}, where the configuration names {}",
        stock.package,
        stock.recovery
    );
    std::fs::rename(&image.path, out)
        .with_context(|| format!("move {} to {}", image.path.display(), out.display()))?;
    println!(
        "wrote {} ({} bytes), its SHA-256 the one the configuration names",
        out.display(),
        image.size
    );
    Ok(())
}

/// The size of the partition `stock` fills: all of it, as the phone and a
/// full update package hold it, which its AVB footer ends.
fn partition_size(stock: &Path) -> Result<usize> {
    let mut file = File::open(stock).with_context(|| format!("open {}", stock.display()))?;
    let size = file
        .metadata()
        .with_context(|| format!("stat {}", stock.display()))?
        .len();
    let mut magic = [0u8; 4];
    if size >= 64 {
        file.seek(SeekFrom::Start(size - 64))
            .with_context(|| format!("seek in {}", stock.display()))?;
        file.read_exact(&mut magic)
            .with_context(|| format!("read {}", stock.display()))?;
    }
    ensure!(
        &magic == b"AVBf",
        "{} does not end in an AVB footer; give the whole recovery partition, as the phone or a full update package holds it",
        stock.display()
    );
    Ok(usize::try_from(size)?)
}

/// What a recovery image says about the build it is: the version and patch
/// levels of its own ramdisk's system and vendor partition, which are older
/// than those installed beside it whenever the phone has taken an update.
/// The phone's secure services read these to tell the secure world which
/// build is running, and keys the installed system made are refused when
/// they say the wrong one, so they are left out here for the recovery to
/// fill in from the installed system once it has that mounted.
const BUILD_VERSION: [&str; 3] = [
    "ro.build.version.release",
    "ro.build.version.security_patch",
    "ro.vendor.build.security_patch",
];

/// The properties the recovery runs with instead of the stock values:
/// adbd keeps root, lets any computer in without authorization, and
/// `adb root` works; an update package may be older than the recovery.
/// A property starting with `ro.` is set only once, the first line in
/// the file winning, so these are stripped from the stock file before
/// the recovery's lines are appended.
const RECOVERY_PROPS: [&str; 4] = [
    "ro.secure",
    "ro.adb.secure",
    "ro.debuggable",
    "ro.ota.allow_downgrade",
];

/// The scheduling profiles a recovery's programs look up by name. A
/// recovery's cgroup setup mounts no controllers, so of all a system's
/// profiles do, only the timer slack applies here.
const TASK_PROFILES: &[u8] = include_bytes!("task_profiles.json");

/// The init rules that give the USB port file transfer, beside adb or
/// alone, which a stock recovery does not offer.
const MTP_RC: &[u8] = include_bytes!("mtp.rc");

/// A property file without the lines that set any of `names`.
fn without(props: &[u8], names: &[&str]) -> Vec<u8> {
    let mut out = Vec::with_capacity(props.len());
    for line in props.split_inclusive(|b| *b == b'\n') {
        let key = line.split(|b| *b == b'=').next().unwrap_or_default();
        if !names.iter().any(|n| n.as_bytes() == key) {
            out.extend_from_slice(line);
        }
    }
    out
}

/// A link overlay's target and ramdisk path, from the text after
/// `link:`: `target:ramdisk-path`. Neither half may be empty; a
/// ramdisk path never holds a colon, so the first colon splits.
fn parse_link_overlay(link: &str) -> Result<(&str, &str)> {
    let (target, ramdisk_path) = link
        .split_once(':')
        .with_context(|| format!("overlay link:{link:?} is not link:target:ramdisk-path"))?;
    ensure!(
        !target.is_empty() && !ramdisk_path.is_empty(),
        "overlay link:{link:?} is not link:target:ramdisk-path"
    );
    Ok((target, ramdisk_path))
}

/// An --overlay spec, `host-path:ramdisk-path[:mode]`, as the host file
/// to read, the ramdisk path to lay it over, and the mode a new file
/// gets, 0644 when the spec names none. A ramdisk path never holds a
/// colon, so the last colon, when what follows it parses as octal,
/// is the mode.
fn parse_overlay(spec: &str) -> Result<(PathBuf, String, u32)> {
    let (host, rest) = spec
        .split_once(':')
        .with_context(|| format!("overlay {spec:?} is not host-path:ramdisk-path[:mode]"))?;
    ensure!(
        !host.is_empty() && !rest.is_empty(),
        "overlay {spec:?} is not host-path:ramdisk-path[:mode]"
    );
    let (ramdisk_path, mode) = match rest.rsplit_once(':') {
        Some((path, mode)) if !path.is_empty() => match u32::from_str_radix(mode, 8) {
            Ok(mode) => (path, mode),
            Err(_) => (rest, 0o644),
        },
        _ => (rest, 0o644),
    };
    Ok((PathBuf::from(host), ramdisk_path.to_string(), mode))
}

/// A ramdisk packed the way `stock` holds its own: the stock kernel unpacks
/// its own format for certain, and a format it was not built with is a
/// guess, so a ramdisk taken from a gzip stock image goes back as gzip.
fn encode_like(stock: &[u8], rd: &Ramdisk) -> Result<Vec<u8>> {
    if stock.starts_with(&[0x1f, 0x8b]) {
        rd.encode_gzip()
    } else {
        rd.encode()
    }
}

/// Write `bytes`, the image `img` makes, to `out`.
fn write(out: &Path, img: &BootImage, bytes: &[u8]) -> Result<()> {
    std::fs::write(out, bytes).with_context(|| format!("write {}", out.display()))?;
    println!(
        "wrote {} ({} bytes kernel, {} bytes ramdisk, {} bytes in all)",
        out.display(),
        img.kernel.len(),
        img.ramdisk.len(),
        bytes.len()
    );
    Ok(())
}

fn list(image: &Path) -> Result<()> {
    let img = BootImage::read(image)?;
    let h = &img.header;
    println!(
        "header v{}  kernel {} bytes  ramdisk {} bytes  {:?}",
        h.header_version(),
        img.kernel.len(),
        img.ramdisk.len(),
        h.osversionpatch()
    );
    if img.ramdisk.is_empty() {
        return Ok(());
    }
    let rd = Ramdisk::decode(&img.ramdisk)?;
    for e in &rd.entries {
        println!(
            "{:06o} {:>5}:{:<5} {:>10}  {}",
            e.mode,
            e.uid,
            e.gid,
            e.data.len(),
            e.name
        );
    }
    println!("{} entries", rd.entries.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_that_set_a_name_are_the_only_ones_left_out() {
        let props = b"ro.build.id=TQ\nro.build.version.release=13\nro.build.version.release_or_codename=13\nro.product.name=ishtar\n\
ro.vendor.build.security_patch=2026-10-01\nro.vendor.build.security_patch_level=1\n";
        let out = without(props, &BUILD_VERSION);
        let text = String::from_utf8(out).expect("property files are text");
        assert!(!text.contains("ro.build.version.release=13"));
        assert!(
            !text.contains("ro.vendor.build.security_patch=2026-10-01"),
            "the vendor partition's patch level is left out too"
        );
        assert!(
            text.contains("ro.build.version.release_or_codename=13"),
            "a longer name is left alone"
        );
        assert!(
            text.contains("ro.vendor.build.security_patch_level=1"),
            "a longer name is left alone"
        );
        assert!(text.contains("ro.build.id=TQ") && text.contains("ro.product.name=ishtar"));
    }

    #[test]
    fn the_recovery_s_own_properties_replace_the_stock_ones() {
        // Android's init sets a property starting with `ro.` only once,
        // the first line winning, so a stock ro.secure=1 left above the
        // appended ro.secure=0 would keep adbd as the shell user.
        let props = b"ro.secure=1\nro.adb.secure=1\nro.debuggable=0\nro.ota.allow_downgrade=false\nro.secureboot=1\n";
        let out = without(props, &RECOVERY_PROPS);
        let text = String::from_utf8(out).expect("property files are text");
        assert!(!text.contains("ro.secure=1"), "the stock secure line goes");
        assert!(!text.contains("ro.adb.secure=1"));
        assert!(!text.contains("ro.debuggable=0"));
        assert!(!text.contains("ro.ota.allow_downgrade=false"));
        assert!(
            text.contains("ro.secureboot=1"),
            "a longer name is left alone"
        );
    }

    #[test]
    fn an_overlay_spec_splits_host_ramdisk_and_mode() {
        let (host, path, mode) =
            parse_overlay("/tmp/adbd:system/bin/adbd:0755").expect("a full spec parses");
        assert_eq!(
            (host, path.as_str(), mode),
            (PathBuf::from("/tmp/adbd"), "system/bin/adbd", 0o755)
        );
        let (host, path, mode) = parse_overlay("/tmp/lib.so:system/lib64/adbd/lib.so")
            .expect("a spec without a mode parses");
        assert_eq!(
            (host, path.as_str(), mode),
            (
                PathBuf::from("/tmp/lib.so"),
                "system/lib64/adbd/lib.so",
                0o644
            )
        );
        assert!(
            parse_overlay("no-colon").is_err(),
            "a spec without a ramdisk path fails"
        );
        assert!(
            parse_overlay(":system/bin/adbd").is_err(),
            "a spec without a host file fails"
        );
    }

    #[test]
    fn a_link_overlay_spec_splits_target_and_ramdisk_path() {
        let (target, path) =
            parse_link_overlay("MiSansVF.ttf:skyward/sans_serif.ttf").expect("a link spec parses");
        assert_eq!((target, path), ("MiSansVF.ttf", "skyward/sans_serif.ttf"));
        let (target, path) = parse_link_overlay("KirkMono-Regular.ttf:skyward/monospace.ttf")
            .expect("a mono link parses");
        assert_eq!(
            (target, path),
            ("KirkMono-Regular.ttf", "skyward/monospace.ttf")
        );
        assert!(
            parse_link_overlay("no-colon").is_err(),
            "a link spec without a ramdisk path fails"
        );
        assert!(
            parse_link_overlay(":skyward/sans_serif.ttf").is_err(),
            "a link spec without a target fails"
        );
        assert!(
            parse_link_overlay("MiSansVF.ttf:").is_err(),
            "a link spec without a ramdisk path fails"
        );
    }

    #[test]
    fn the_profiles_name_all_the_recovery_asks_for() {
        let profiles: serde_json::Value =
            serde_json::from_slice(TASK_PROFILES).expect("the profiles are JSON");
        let names = |key: &str| -> Vec<String> {
            profiles[key]
                .as_array()
                .expect("a list")
                .iter()
                .map(|p| p["Name"].as_str().expect("a name").to_string())
                .collect()
        };
        let (plain, aggregate) = (names("Profiles"), names("AggregateProfiles"));
        // What libprocessgroup asks for when a program sets its scheduling
        // policy, and what the recovery's own init scripts give logd.
        let asked = [
            "SCHED_SP_DEFAULT",
            "SCHED_SP_BACKGROUND",
            "SCHED_SP_FOREGROUND",
            "SCHED_SP_TOP_APP",
            "SCHED_SP_SYSTEM",
            "SCHED_SP_RT_APP",
            "CPUSET_SP_DEFAULT",
            "CPUSET_SP_BACKGROUND",
            "CPUSET_SP_FOREGROUND",
            "CPUSET_SP_TOP_APP",
            "CPUSET_SP_SYSTEM",
            "CPUSET_SP_RESTRICTED",
            "BlkIOBackground",
            "BlkIOForeground",
            "ServiceCapacityLow",
        ];
        for name in asked {
            assert!(
                plain.iter().chain(&aggregate).any(|n| n == name),
                "{name} is missing"
            );
        }
        for a in profiles["AggregateProfiles"].as_array().expect("a list") {
            for part in a["Profiles"].as_array().expect("a list") {
                let part = part.as_str().expect("a name");
                assert!(
                    plain.iter().any(|n| n == part),
                    "{} is made of {part}, which is not a profile",
                    a["Name"]
                );
            }
        }
    }

    #[test]
    fn the_partition_is_as_large_as_a_stock_image_ending_in_its_footer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recovery.img");
        let mut whole = vec![0u8; 8192];
        whole[8192 - 64..8192 - 60].copy_from_slice(b"AVBf");
        std::fs::write(&path, &whole).unwrap();
        assert_eq!(partition_size(&path).unwrap(), 8192);
        std::fs::write(&path, &whole[..8000]).unwrap();
        assert!(
            partition_size(&path).is_err(),
            "an image cut short of its partition's end"
        );
        std::fs::write(&path, b"AVBf").unwrap();
        assert!(
            partition_size(&path).is_err(),
            "too short to end in a footer"
        );
    }

    #[test]
    fn a_file_without_a_last_newline_keeps_its_last_line() {
        let out = without(b"a=1\nro.build.version.release=13", &BUILD_VERSION);
        assert_eq!(out, b"a=1\n");
        let kept = without(b"a=1\nb=2", &BUILD_VERSION);
        assert_eq!(kept, b"a=1\nb=2");
    }
}
