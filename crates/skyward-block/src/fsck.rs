//! Checking a filesystem: before it is mounted writable, the way a phone
//! checks its own as it starts, and the whole of it when a page asks for it
//! to be repaired.

use crate::tools::{self, Ran, Tool};
use anyhow::{Result, bail};
use std::path::Path;

/// The programs that check each filesystem: the recovery's own, or the
/// installed system's where the recovery carries none.
const FSCK_F2FS: &str = "fsck.f2fs";
/// The same f2fs check under the name a MediaTek phone keeps it: the
/// f2fs-tools check, named for the maker.
const FSCK_M_F2FS: &str = "fsckm.f2fs";
pub const E2FSCK: &str = "e2fsck";

/// The f2fs check and repair program, under either name the phone keeps it:
/// Android's where it has it, the maker's where it keeps the same tool
/// under theirs.
fn f2fs_tool() -> Result<Tool, tools::Missing> {
    tools::find(FSCK_F2FS).or_else(|_| tools::find(FSCK_M_F2FS))
}

/// What fs_mgr passes to check f2fs before it mounts it: fix what the
/// kernel marked as needing it, and keep as many hash entries in the cache
/// as fs_mgr asks for. The whole check that the phone's own starts make
/// once a month, timed by a clock the filesystem keeps, is left to them:
/// made here, it would move their mark.
const CHECK_F2FS: [&str; 5] = ["-a", "--no-kernel-check", "-c", "10000", "--debug-cache"];

/// What repairs f2fs: every part of the partition checked, and all that is
/// found fixed.
const REPAIR_F2FS: [&str; 6] = [
    "-f",
    "-y",
    "--no-kernel-check",
    "-c",
    "10000",
    "--debug-cache",
];

/// The same checks with only the options every fsck.f2fs takes. An older
/// one — vivo PD2031's fsckm.f2fs — knows neither `-c` nor the long
/// options, and ends on the usage error before checking anything, with
/// the status of a filesystem it had fixed. Where it says an argument is
/// unknown, the check is run again with these.
const CHECK_F2FS_PLAIN: [&str; 1] = ["-a"];
const REPAIR_F2FS_PLAIN: [&str; 2] = ["-f", "-y"];

/// What repairs ext4: the whole filesystem checked, and every fix made
/// without asking.
const REPAIR_EXT: [&str; 2] = ["-f", "-y"];

/// What gives each file in an ext4 filesystem blocks of its own again.
const UNSHARE_EXT: [&str; 3] = ["-p", "-E", "unshare_blocks"];

/// The exit statuses that mean the filesystem is sound now, which e2fsck and
/// fsck.f2fs both end with as fsck does: it was already, or what was wrong
/// has been fixed, with or without a restart to follow.
const CLEAN: i32 = 0;
const FIXED: [i32; 2] = [1, 2];

/// How a check ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The program's exit status: 0 when it found nothing to fix.
    pub status: i32,
    /// What it printed.
    pub said: String,
}

/// Run the f2fs check with `options`, and again with the plain ones
/// where the program knows some of them not: it refuses the arguments
/// before it checks, so the second run is the check itself, not a repeat.
fn f2fs_run(options: &[&str], plain: &[&str], device: &Path) -> Result<Ran> {
    let tool = f2fs_tool()?;
    let ran = tool.run(&arguments(options, device)?)?;
    match unknown_argument(&ran.said) {
        true => tool.run(&arguments(plain, device)?),
        false => Ok(ran),
    }
}

/// Whether what the program printed is it refusing an argument it does
/// not know, as an older fsck.f2fs refuses `-c`.
fn unknown_argument(said: &str) -> bool {
    said.contains("Unknown argument") || said.contains("Unknown option")
}

/// Check `device`, which holds `filesystem`, as the phone's fs_mgr does
/// before it mounts one, and fix what the kernel marked as needing it.
pub fn check(device: &Path, filesystem: &str) -> Result<Checked> {
    match filesystem {
        "f2fs" => {
            let ran = f2fs_run(&CHECK_F2FS, &CHECK_F2FS_PLAIN, device)?;
            Ok(Checked {
                status: ran.status,
                said: ran.said,
            })
        }
        other => bail!(
            "{} holds {other}, which the recovery does not check before writing to it",
            device.display()
        ),
    }
}

/// How a repair left the filesystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixed {
    /// Nothing was wrong with it.
    Clean,
    /// What was wrong has been fixed.
    Fixed,
    /// It is still not sound.
    Failed,
}

/// Check the whole of `device`, which holds `filesystem`, and fix what is
/// wrong, the way the programs of each filesystem repair one; nothing is to
/// be mounted from it. Gives how it was left and what the program said.
pub fn repair(device: &Path, filesystem: &str) -> Result<(Fixed, Ran)> {
    let ran = match filesystem {
        "f2fs" => f2fs_run(&REPAIR_F2FS, &REPAIR_F2FS_PLAIN, device)?,
        "ext4" | "ext3" | "ext2" => tools::find(E2FSCK)?.run(&arguments(&REPAIR_EXT, device)?)?,
        other => bail!(
            "{} holds {other}, which the recovery does not repair",
            device.display()
        ),
    };
    Ok((left_by(ran.status), ran))
}

/// Undo the sharing of blocks in the ext4 filesystem on `device` with
/// `e2fsck`, so every file holds blocks of its own again and the filesystem
/// can be written to.
pub fn unshare_blocks(e2fsck: &Tool, device: &Path) -> Result<(Fixed, Ran)> {
    let ran = e2fsck.run(&arguments(&UNSHARE_EXT, device)?)?;
    Ok((left_by(ran.status), ran))
}

/// What a check's exit status says of the filesystem it left.
fn left_by(status: i32) -> Fixed {
    match status {
        CLEAN => Fixed::Clean,
        s if FIXED.contains(&s) => Fixed::Fixed,
        _ => Fixed::Failed,
    }
}

/// The options with the device after them, as every one of the programs
/// takes it.
fn arguments(options: &[&str], device: &Path) -> Result<Vec<String>> {
    let mut args: Vec<String> = options.iter().map(|o| o.to_string()).collect();
    args.push(tools::path(device)?);
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f2fs_is_checked_as_the_phone_checks_it_less_the_monthly_whole_check() {
        let args = arguments(&CHECK_F2FS, Path::new("/dev/block/dm-8")).unwrap();
        assert_eq!(
            args,
            [
                "-a",
                "--no-kernel-check",
                "-c",
                "10000",
                "--debug-cache",
                "/dev/block/dm-8"
            ]
        );
    }

    #[test]
    fn a_repair_goes_through_the_whole_partition_and_fixes_without_asking() {
        let f2fs = arguments(&REPAIR_F2FS, Path::new("/dev/block/dm-8")).unwrap();
        assert_eq!(
            f2fs,
            [
                "-f",
                "-y",
                "--no-kernel-check",
                "-c",
                "10000",
                "--debug-cache",
                "/dev/block/dm-8"
            ]
        );
        let ext = arguments(&REPAIR_EXT, Path::new("/dev/block/dm-9")).unwrap();
        assert_eq!(ext, ["-f", "-y", "/dev/block/dm-9"]);
        let unshare = arguments(&UNSHARE_EXT, Path::new("/dev/block/dm-3")).unwrap();
        assert_eq!(unshare, ["-p", "-E", "unshare_blocks", "/dev/block/dm-3"]);
    }

    #[test]
    fn an_older_fsck_refusing_an_argument_is_told_from_a_check_that_ran() {
        // vivo PD2031's fsckm.f2fs, on the check before mounting.
        assert!(unknown_argument(
            "Info: Fix the reported corruption.\n\tError: Unknown argument -c\n\nUsage: fsck.f2fs [options] device\n"
        ));
        assert!(unknown_argument("Error: Unknown option c\n"));
        assert!(!unknown_argument("Info: Fix the reported corruption.\n"));
        assert_eq!(
            arguments(&CHECK_F2FS_PLAIN, Path::new("/dev/block/by-name/userdata")).unwrap(),
            ["-a", "/dev/block/by-name/userdata"]
        );
        assert_eq!(
            arguments(&REPAIR_F2FS_PLAIN, Path::new("/dev/block/by-name/userdata")).unwrap(),
            ["-f", "-y", "/dev/block/by-name/userdata"]
        );
    }

    #[test]
    fn a_filesystem_the_recovery_does_not_check_or_repair_is_refused() {
        assert!(
            check(Path::new("/dev/x"), "ext4").is_err(),
            "only f2fs is checked before mounting"
        );
        assert!(repair(Path::new("/dev/x"), "erofs").is_err());
    }

    #[test]
    fn what_a_check_leaves_is_read_from_its_status() {
        assert_eq!(left_by(0), Fixed::Clean);
        assert_eq!(left_by(1), Fixed::Fixed);
        assert_eq!(left_by(2), Fixed::Fixed, "fixed, with a restart to follow");
        assert_eq!(left_by(4), Fixed::Failed, "errors left uncorrected");
        assert_eq!(left_by(8), Fixed::Failed);
    }
}
