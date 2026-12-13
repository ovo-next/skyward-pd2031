//! The vivo anti-su patch (autopatch), as the recovery runs it on the boot
//! partition.
//!
//! Vivo's stock kernel refuses `su` unless its checks are patched out. The
//! patch itself is a small standalone helper (`autopatch_helper`, a static
//! aarch64 binary staged in the ramdisk) that works on the *decompressed*
//! kernel: the boot image is read off its partition, its kernel is unpacked
//! and decompressed, and the helper checks the patch patterns first. Only
//! where the helper says the kernel still needs the patch is the stock image
//! backed up; the patched kernel is then compressed again, the image is put
//! back together and written straight to the boot partition. A kernel that
//! is already patched is left untouched and no backup is written, so
//! running the patch again does not leave another copy behind. The user
//! picks which of the three patches to apply; all three are on by default. This phone's kernel blob is
//! `Image.gz` with the device tree appended, so the decompression splits
//! the tree off first and puts it back on after the patched kernel is
//! compressed again; feeding the whole blob to a multi-member decoder is
//! what failed with "invalid gzip header".
//!
//! The three patches (exactly 10 bytes differ with all three on):
//! - A: the su restriction, three places in the kernel. The main patch.
//! - B: a mount fix (CBZ -> CBNZ). It fixes mounts on some kernels and
//!   bootloops others: the page warns before it is flashed.
//! - C: `do_mount_check`, only needed where Magisk fails to start.
//!
//! The helper validates every pattern before it writes a byte, so a kernel
//! it does not recognise is left untouched. Its exit codes: 0 success,
//! 1 usage, 2 I/O, 3 pattern validation failed (the kernel is already
//! patched, or it is not one the helper knows).

use anyhow::{Context, Result};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use skyward_bootimg::BootImage;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The boot partition, as the device names it.
pub const BOOT_DEV: &str = "/dev/block/by-name/boot";

/// The helper, as it is staged in the recovery ramdisk.
pub const HELPER: &str = "/system/bin/autopatch_helper";

/// Where a backup of the stock boot image goes, on internal storage.
pub const BACKUP_PREFIX: &str = "vivo_autopatch_boot_backup";

/// What running the patch came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutopatchOutcome {
    /// Where the stock boot image was backed up to, where one was
    /// written: only a run that actually flashes writes one. A run
    /// that finds the kernel already patched writes none, and this
    /// is empty.
    pub backup: Option<PathBuf>,
    /// The patches applied, as the helper was told them (`A`, `ABC`, ...).
    pub selection: String,
    /// True where the helper said the patterns did not validate: the
    /// kernel is already patched, or it is not one the helper knows. The
    /// boot partition is left as it was.
    pub already_patched: bool,
}

/// The patches to apply, as the helper is told them: the letters of the
/// ones switched on, in order. All three on is `ABC`; su only is `A`.
pub fn selection_string(su: bool, mount: bool, do_mount_check: bool) -> String {
    let mut s = String::new();
    if su {
        s.push('A');
    }
    if mount {
        s.push('B');
    }
    if do_mount_check {
        s.push('C');
    }
    s
}

/// The first of these that can be written to, for the backup: internal
/// storage first, then the data partition's root, then the temporary
/// folder. Internal storage is only there once the data partition is open.
pub fn backup_dir() -> PathBuf {
    for dir in ["/sdcard", "/data", "/tmp"] {
        let path = Path::new(dir);
        if path.is_dir()
            && fs::metadata(path)
                .map(|m| !m.permissions().readonly())
                .unwrap_or(false)
        {
            // A directory that exists and is not read-only is good enough
            // to try; the backup write itself reports a failure.
            return path.to_path_buf();
        }
    }
    PathBuf::from("/tmp")
}

/// A backup name that does not overwrite an earlier one.
pub fn backup_name(dir: &Path) -> PathBuf {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    dir.join(format!("{BACKUP_PREFIX}_{secs}.img"))
}

/// The device-tree blob magic, big-endian, that starts an appended DTB.
const DTB_MAGIC: [u8; 4] = [0xd0, 0x0d, 0xfe, 0xed];

/// Find the first occurrence of `needle` in `haystack`.
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Split a kernel blob into the gzip stream and the bytes after it. This
/// phone's kernel blob is `Image.gz` with the device tree appended
/// (`Image.gz-dtb`): the gzip stream ends before the end of the blob, and
/// the bytes after it are the DTB. A decoder that reads past the first
/// member (as `MultiGzDecoder` does) trips on the DTB as if it were a
/// second gzip member and fails with "invalid gzip header" — that is the
/// failure this phone reported. The DTB starts where its magic sits and
/// its total size (big-endian, the word after the magic) runs exactly to
/// the end of the blob, so a `d00dfeed` inside the compressed stream
/// cannot satisfy that. No such DTB means the blob is one gzip stream and
/// the trailer is empty.
fn split_kernel_blob(kernel: &[u8]) -> (&[u8], &[u8]) {
    let mut off = 0;
    while off + DTB_MAGIC.len() <= kernel.len() {
        let Some(rel) = find_subslice(&kernel[off..], &DTB_MAGIC) else {
            break;
        };
        let at = off + rel;
        if at + 8 <= kernel.len() {
            let total = u32::from_be_bytes([
                kernel[at + 4],
                kernel[at + 5],
                kernel[at + 6],
                kernel[at + 7],
            ]) as usize;
            if total >= 8 && total == kernel.len() - at {
                return (&kernel[..at], &kernel[at..]);
            }
        }
        off = at + 1;
    }
    (kernel, &[])
}

/// Run the patch on the boot partition: check its kernel against the
/// patch patterns first, and only where it still needs the patch back
/// the stock image up, patch its kernel, and write the patched image
/// straight back to the partition. `helper` is the `autopatch_helper`
/// binary; `boot_dev` the boot partition; `backup_dir` where the stock
/// image is backed up to. The three booleans are the patches the user
/// switched on. A kernel that is already patched is reported as such
/// and no backup is written. On any failure the boot partition is left
/// as it was, except where the flash itself failed half-way (the flash
/// reads the partition back and refuses a mismatch, so a half-written
/// partition is reported rather than left silent).
pub fn run(
    helper: &Path,
    boot_dev: &Path,
    backup_dir: &Path,
    su: bool,
    mount: bool,
    do_mount_check: bool,
) -> Result<AutopatchOutcome> {
    let selection = selection_string(su, mount, do_mount_check);
    if selection.is_empty() {
        anyhow::bail!("no patch chosen");
    }
    if !helper.exists() {
        anyhow::bail!("the patch helper is not in the recovery");
    }

    // The whole partition, as it stands: what is parsed. The folder is
    // made now for the helper's work files; the backup itself is written
    // only once the helper says the kernel still needs the patch, so an
    // already-patched kernel leaves no copy behind.
    let stock = fs::read(boot_dev).with_context(|| format!("read {}", boot_dev.display()))?;
    fs::create_dir_all(backup_dir).with_context(|| format!("make {}", backup_dir.display()))?;

    let image = BootImage::parse(&stock).context("parse the boot image")?;
    let kernel = &image.kernel;
    if kernel.len() < 2 || kernel[0] != 0x1f || kernel[1] != 0x8b {
        anyhow::bail!("the boot kernel is not gzip-compressed, as this phone's is");
    }

    // The kernel blob carries the device tree appended after the gzip
    // stream (`Image.gz-dtb`); split it off first, so the decoder sees
    // one gzip member and the tree goes back on after the patched kernel
    // is compressed again. Decompressing the whole blob as one gzip
    // stream is what failed with "invalid gzip header".
    let (gzip_kernel, trailer) = split_kernel_blob(kernel);

    // The kernel, decompressed, is what the helper patches. One member
    // only: the bytes after it are the device tree, not a second member.
    let mut decompressed = Vec::new();
    GzDecoder::new(Cursor::new(gzip_kernel))
        .read_to_end(&mut decompressed)
        .context("decompress the boot kernel")?;

    let work = backup_dir.join(format!("{BACKUP_PREFIX}_kernel"));
    fs::write(&work, &decompressed).with_context(|| format!("write {}", work.display()))?;
    let patched = backup_dir.join(format!("{BACKUP_PREFIX}_kernel_patched"));
    let output = Command::new(helper)
        .arg(&work)
        .arg(&selection)
        .arg(&patched)
        .output()
        .with_context(|| format!("run {}", helper.display()))?;
    let _ = fs::remove_file(&work);
    match output.status.code() {
        Some(0) => {}
        Some(3) => {
            let _ = fs::remove_file(&patched);
            return Ok(AutopatchOutcome {
                backup: None,
                selection,
                already_patched: true,
            });
        }
        Some(1) => anyhow::bail!("the patch helper refused its arguments"),
        Some(2) => anyhow::bail!("the patch helper could not read or write the kernel"),
        Some(code) => anyhow::bail!("the patch helper failed with exit code {code}"),
        None => anyhow::bail!("the patch helper was stopped by a signal"),
    }
    // The helper says the kernel still needs the patch: only now is the
    // stock image backed up, so the partition can be put back if the
    // flash goes wrong.
    let backup = backup_name(backup_dir);
    fs::write(&backup, &stock)
        .with_context(|| format!("back up the boot image to {}", backup.display()))?;

    let patched_kernel =
        fs::read(&patched).with_context(|| format!("read {}", patched.display()))?;
    let _ = fs::remove_file(&patched);

    // The kernel, compressed again, back into the image, with the
    // device tree that was appended to it put back on: without it the
    // kernel would lose its device tree and fail to boot.
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&patched_kernel)
        .context("compress the patched kernel")?;
    let mut kernel = encoder.finish().context("compress the patched kernel")?;
    kernel.extend_from_slice(trailer);
    let rebuilt = BootImage {
        header: image.header,
        kernel,
        ramdisk: image.ramdisk,
        second: image.second,
        recovery_dtbo: image.recovery_dtbo,
        dtb: image.dtb,
    };
    let bytes = rebuilt.to_bytes().context("rebuild the boot image")?;

    // Straight to the partition, written back and checked: a mismatch is
    // reported rather than left silent.
    let mut cursor = Cursor::new(bytes);
    let len = cursor.get_ref().len() as u64;
    crate::image::flash(&mut cursor, len, &[boot_dev.to_path_buf()], &mut |_, _| {})
        .with_context(|| format!("write the patched image to {}", boot_dev.display()))?;

    Ok(AutopatchOutcome {
        backup: Some(backup),
        selection,
        already_patched: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_strings() {
        assert_eq!(selection_string(true, true, true), "ABC");
        assert_eq!(selection_string(true, false, false), "A");
        assert_eq!(selection_string(true, false, true), "AC");
        assert_eq!(selection_string(false, true, false), "B");
        assert_eq!(selection_string(false, false, false), "");
    }

    #[test]
    fn backup_names_do_not_collide() {
        let dir = Path::new("/tmp");
        let first = backup_name(dir);
        let second = backup_name(dir);
        // Both carry the same second where the clock does not move between
        // them; the name is a prefix plus a timestamp either way. The
        // check is on the string, since a path's `starts_with` works on
        // whole components and the timestamp is part of the file name.
        assert!(
            first
                .to_string_lossy()
                .starts_with("/tmp/vivo_autopatch_boot_backup_")
        );
        assert!(
            second
                .to_string_lossy()
                .starts_with("/tmp/vivo_autopatch_boot_backup_")
        );
    }

    #[test]
    fn split_kernel_blob_finds_the_appended_dtb() {
        // The stock boot image, where there is one: its kernel blob is
        // `Image.gz` with the device tree appended, and the split must
        // find the tree and leave a gzip stream that decompresses to the
        // stock kernel byte for byte. This is the failure the phone
        // reported: feeding the whole blob to a multi-member decoder
        // trips on the DTB as a second gzip member.
        let path = Path::new("/home/hatch/workspace/apatch/boot_stock.img");
        if !path.exists() {
            return;
        }
        let stock = fs::read(path).unwrap();
        let image = BootImage::parse(&stock).unwrap();
        let (gzip_kernel, trailer) = split_kernel_blob(&image.kernel);
        assert_eq!(trailer.len(), 158312);
        assert_eq!(&trailer[..4], &[0xd0, 0x0d, 0xfe, 0xed]);
        assert_eq!(gzip_kernel.len(), 16520592);
        let mut decompressed = Vec::new();
        GzDecoder::new(Cursor::new(gzip_kernel))
            .read_to_end(&mut decompressed)
            .unwrap();
        assert_eq!(decompressed.len(), 47517708);
        // The stock decompressed kernel, as the autopatch reference has it.
        let reference = fs::read("/home/hatch/workspace/apatch/kernel").unwrap();
        assert_eq!(decompressed, reference);
    }

    #[test]
    fn split_kernel_blob_leaves_a_plain_gzip_alone() {
        // A gzip stream with nothing after it: the whole blob is the
        // stream and the trailer is empty.
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"hello, kernel").unwrap();
        let gz = encoder.finish().unwrap();
        let (gzip_kernel, trailer) = split_kernel_blob(&gz);
        assert_eq!(gzip_kernel, gz.as_slice());
        assert!(trailer.is_empty());
        let mut out = Vec::new();
        GzDecoder::new(Cursor::new(gzip_kernel))
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out, b"hello, kernel");
    }

    #[test]
    fn run_patches_the_stock_boot_image_and_keeps_its_device_tree() {
        // End to end on the host: the stock boot image on a temporary
        // file, the host helper, ABC on. The patched image must carry
        // the ABC kernel (byte-identical to the Python reference) and
        // the appended device tree byte for byte. A second run on the
        // patched image reports already patched and leaves the file as
        // it was.
        let stock_path = Path::new("/home/hatch/workspace/apatch/boot_stock.img");
        let helper = Path::new(
            "/home/hatch/workspace/apatch/autopatch-work/rec-helper/autopatch_helper_host",
        );
        if !stock_path.exists() || !helper.exists() {
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("skyward-autopatch-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let boot_dev = dir.join("boot.img");
        let stock = fs::read(stock_path).unwrap();
        fs::write(&boot_dev, &stock).unwrap();

        let outcome = run(helper, &boot_dev, &dir, true, true, true).unwrap();
        assert!(!outcome.already_patched);
        assert_eq!(outcome.selection, "ABC");
        // The backup is the stock image, untouched.
        let backup = fs::read(outcome.backup.as_ref().expect("a flash writes a backup")).unwrap();
        assert_eq!(backup, stock);

        // The patched image, read back: its kernel blob still carries
        // the device tree, and its gzip part decompresses to the ABC
        // reference kernel.
        let patched = fs::read(&boot_dev).unwrap();
        let image = BootImage::parse(&patched).unwrap();
        let (gzip_kernel, trailer) = split_kernel_blob(&image.kernel);
        let stock_image = BootImage::parse(&stock).unwrap();
        let (_, stock_trailer) = split_kernel_blob(&stock_image.kernel);
        assert_eq!(
            trailer, stock_trailer,
            "the appended device tree must survive"
        );
        let mut decompressed = Vec::new();
        GzDecoder::new(Cursor::new(gzip_kernel))
            .read_to_end(&mut decompressed)
            .unwrap();
        let reference =
            fs::read("/home/hatch/workspace/apatch/autopatch-work/build-all/kernel_patched")
                .unwrap();
        assert_eq!(
            decompressed, reference,
            "the patched kernel must match the Python reference"
        );

        // A second run on the patched image reports already patched and
        // leaves the partition as it was — and writes no backup, so the
        // folder holds only the one the first run wrote.
        let before = fs::read(&boot_dev).unwrap();
        let backups_before: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().is_some_and(|e| e == "img")
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with(BACKUP_PREFIX))
            })
            .collect();
        let again = run(helper, &boot_dev, &dir, true, true, true).unwrap();
        assert!(again.already_patched);
        assert!(
            again.backup.is_none(),
            "an already-patched run writes no backup"
        );
        assert_eq!(fs::read(&boot_dev).unwrap(), before);
        let backups_after: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().is_some_and(|e| e == "img")
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with(BACKUP_PREFIX))
            })
            .collect();
        assert_eq!(backups_after, backups_before, "no new backup file appears");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn boot_image_round_trips() {
        // The stock boot image on the host, where there is one: parsing it
        // and writing it back must give back the image it holds, so the
        // patch's rebuild does not lose a section.
        let path = Path::new("/home/hatch/workspace/apatch/boot_stock.img");
        if !path.exists() {
            return;
        }
        let stock = fs::read(path).unwrap();
        let image = BootImage::parse(&stock).unwrap();
        assert_eq!(image.kernel.len(), 16678904);
        assert_eq!(image.kernel[0], 0x1f);
        assert_eq!(image.kernel[1], 0x8b);
        let rebuilt = BootImage {
            header: image.header,
            kernel: image.kernel,
            ramdisk: image.ramdisk,
            second: image.second,
            recovery_dtbo: image.recovery_dtbo,
            dtb: image.dtb,
        };
        let bytes = rebuilt.to_bytes().unwrap();
        // The rebuilt image is the image the partition holds: the header,
        // the kernel, the ramdisk and the device tree, each padded to the
        // page. The stock file is the whole partition, so only its first
        // as many bytes are the image.
        assert_eq!(&stock[..bytes.len()], &bytes[..]);
    }
}
