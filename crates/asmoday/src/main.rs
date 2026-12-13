//! The recovery service and the startup menu, one program under two names.
//!
//! init starts this as `system/bin/recovery`: it starts the system in a child
//! and owns the panel while there is no system. The menu is also reachable on
//! its own — by a link called `startup`, which is how the panel gets checked
//! from a shell, or by `--menu` after whatever this binary is called, which is
//! how it gets checked without making a link first. The system itself is a
//! separate binary, `/system/bin/skyward`, so a rebuild of the system relinks
//! nothing here.

use anyhow::Result;
use std::path::Path;

/// Point stderr at a file under /skyward/run: init starts this service
/// with no console, so its fds 0, 1 and 2 are /dev/null, and every
/// eprintln! in this program — the display-open retries and the failure
/// screen included — would otherwise vanish. A write to /dev/kmsg from
/// here reaches the kernel ring buffer only: this program never calls
/// keep_log(), so nothing it writes to the kernel log lands in the kept
/// recovery log, and the ring buffer wraps in seconds on this phone.
/// The file survives the session for adb pull, and the recovery's
/// save-logs picks it up. Appended to, not truncated: this watcher
/// lives for the whole session and may start the system more than
/// once, and the earlier attempts are the ones that matter. Best
/// effort: a file that will not open leaves stderr where it was.
/// True when the redirect is in place.
#[cfg(target_os = "android")]
fn stderr_to_file() -> bool {
    use std::os::unix::io::AsRawFd;
    let _ = std::fs::create_dir_all(skyward_sys::RUN);
    match std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .append(true)
        .open(skyward_sys::ASMODAY_LOG)
    {
        Ok(f) => {
            // Readable by the shell user, so the computer can pull it,
            // like the recovery log itself.
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(std::fs::Permissions::from_mode(0o644));
            }
            // SAFETY: the file is open; dup2 replaces fd 2 with it, and
            // the File's own fd is closed when it drops, leaving fd 2
            // pointing at the same open file description.
            unsafe { libc::dup2(f.as_raw_fd(), libc::STDERR_FILENO) };
            true
        }
        Err(_) => false,
    }
}

fn main() -> Result<()> {
    // First, before anything that can report: without this, the lines
    // below and in the watch — the display-open retries included — go
    // to /dev/null and the recovery log stays silent about them.
    #[cfg(target_os = "android")]
    if stderr_to_file() {
        // Into the file itself, so the file says the redirect
        // happened, and to the kernel log, where it shows in dmesg.
        // It does NOT reach the kept recovery log from here — this
        // program never calls keep_log() — the recovery says the file
        // is there when it starts, and that line does reach the log.
        eprintln!("asmoday: stderr is kept in {}", skyward_sys::ASMODAY_LOG);
        let _ = skyward_sys::kmsg(&format!(
            "asmoday: stderr is kept in {}",
            skyward_sys::ASMODAY_LOG
        ));
    }

    let mut words = std::env::args_os();
    let started_as = words.next().unwrap_or_default();
    let name = Path::new(&started_as)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let args: Vec<String> = words
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let job = asmoday::job_of(&name, &args)?;

    #[cfg(target_os = "android")]
    match job {
        // What init starts: watch the system, and be the menu when it stops.
        asmoday::Job::Watch => asmoday::watch(),
        asmoday::Job::Menu => match asmoday::run()? {
            asmoday::Choice::System => asmoday::watch(),
            asmoday::Choice::PowerOff => asmoday::power::run(skyward_sys::Power::Off),
            asmoday::Choice::Fastboot => asmoday::power::run(skyward_sys::Power::Bootloader),
        },
        // A power operation asked at a shell, handed here by the system so
        // that this program, and no other, takes the phone down.
        asmoday::Job::Reboot(power) => asmoday::power::run(power),
    }

    #[cfg(not(target_os = "android"))]
    {
        eprintln!(
            "asmoday: the recovery service runs only on Android (started as {name}, {job:?})"
        );
        Ok(())
    }
}
