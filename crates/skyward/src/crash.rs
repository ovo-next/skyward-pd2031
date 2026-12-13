//! Asking the running system to stop, so that its failure screen can be seen.
//!
//! The panel that reports a stopped system does not belong to the system: it
//! belongs to the process that started it. That process reads three things
//! after the child is gone — the exit status, whether a frame ever reached
//! the panel, and the note the child left — and draws the screen from them.
//! So a shell that wants the screen does not draw anything either. It makes
//! the system die the way a fault would, and lets the parent say what
//! happened.
//!
//! Two files are written before the signal, because once it arrives there is
//! no process left here to write them:
//!
//! - the stop note, whose word is the reason line the panel prints. This is
//!   the one stop that is not about a page, so the word is about the person
//!   who asked;
//! - a line in the panic file, where a real panic leaves the source line it
//!   died on. This stop has no such line, and says so: the kernel log keeps
//!   the difference between a crash that was asked for and one that was
//!   suffered, which is the whole reason the command exists.
//!
//! The signal supplies the part a note cannot: a number on the screen. There
//! is one, and no way to ask for another. SIGQUIT is the signal whose name
//! *is* the request — a person asking the system to stop — so the number and
//! the reason line agree. The other numbers a stop can wear belong to faults,
//! and a fault that could be ordered from a shell would be a panel saying
//! something that did not happen.
//!
//! Nothing in the watcher knows this command exists. It kills a process and
//! writes two files in the folder the watcher already reads, and everything
//! after that is the path a real crash takes.

// The reading of `/proc` and the sending of signals are the phone's; a desk
// build has the shape of a process and the words, and the tests that reach
// them, and nothing else.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[cfg(target_os = "android")]
use anyhow::{bail, Context, Result};
#[cfg(target_os = "android")]
use std::fs;

/// The name of the system's binary, as the watcher starts it.
const SYSTEM: &str = "skyward";

/// The name of the watcher's binary, as init starts it.
///
/// Not decoration: it is what tells the system apart from a `skyward` a
/// person started by hand, which has no parent to draw a failure screen and
/// would go black instead.
const WATCHER: &str = "recovery";

/// The word the stop note carries, and the reason line it becomes.
///
/// Written here and read in asmoday's menu; each side pins the string in a
/// test, so a change to one is a decision made in two places.
pub(crate) const MANUAL: &str = "manual";

/// The name the report line puts where a panic puts its source file. There is
/// no file: the stop came from a shell, not from a line of code.
const ASKED: &str = "skyward-crash";

/// The one signal this command asks for, written out rather than taken from
/// `libc`, which does not carry every name on every host. The watcher's
/// `verdict` writes the same number for the same reason, and both are pinned
/// by a test.
const SIGQUIT: libc::c_int = 3;

/// The number the panel prints: a signal death is reported the way a shell
/// reports it, 128 above the signal.
const CODE: i32 = 128 + SIGQUIT;

/// What the command calls the signal, in the line it prints and the line the
/// kernel log keeps.
const NAME: &str = "quit";

/// What one `/proc` entry says about a process, as far as this command cares.
#[derive(Clone, Debug, Default)]
struct Look {
    /// The name of the binary it runs, without the path.
    exe: Option<String>,
    /// Whether it was started with nothing after its own name — the shape
    /// the watcher starts the system in.
    bare: bool,
    /// The name of the binary its parent runs.
    parent: Option<String>,
}

/// Whether this is the system the watcher started and is therefore watching.
///
/// All three are needed. The name alone is not enough: `skyward` at a shell is
/// a second process with the same name and **no watcher above it**, and
/// killing that one leaves the panel black — there is no parent left to draw
/// anything. The bare name is not enough either, since this command is a
/// `skyward` too, with a word after its name.
fn is_the_system(look: &Look) -> bool {
    look.exe.as_deref() == Some(SYSTEM) && look.bare && look.parent.as_deref() == Some(WATCHER)
}

/// The name a `/proc/<pid>/exe` link points at, without its path.
///
/// A binary replaced while it ran is reported as `... (deleted)`, which is
/// still the same program under the same name.
fn binary_name(link: &str) -> Option<&str> {
    let name = link.rsplit('/').next()?.trim();
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    (!name.is_empty()).then_some(name)
}

/// Whether a `/proc/<pid>/cmdline` holds its program's name and nothing else.
///
/// The file is the arguments as the kernel received them: nul-separated, with
/// a nul after the last one. The watcher starts the system with its name and
/// nothing after it, which is exactly what "the system" means everywhere else
/// in this program.
fn bare_name(cmdline: &[u8]) -> bool {
    cmdline
        .split(|b| *b == 0)
        .filter(|word| !word.is_empty())
        .count()
        == 1
}

/// Find the system, and fail where there is not exactly one.
#[cfg(target_os = "android")]
fn find() -> Result<i32> {
    let mut found = Vec::new();
    let entries = fs::read_dir("/proc").context("read /proc")?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.parse::<i32>().ok()) else {
            continue;
        };
        let Some(look) = look_of(pid) else { continue };
        if is_the_system(&look) {
            found.push(pid);
        }
    }
    match found.as_slice() {
        [] => bail!("no system is running under the watcher; there is no failure screen to show"),
        [pid] => Ok(*pid),
        many => bail!("more than one system is running under the watcher: {many:?}"),
    }
}

/// Read what `/proc/<pid>` says, or nothing where it says nothing. A process
/// that ends between the listing and the reading is not an error worth
/// mentioning: it is simply not the system.
#[cfg(target_os = "android")]
fn look_of(pid: i32) -> Option<Look> {
    let exe = exe_of(pid)?;
    let parent = field_of(pid, "PPid")
        .and_then(|p| p.parse::<i32>().ok())
        .and_then(exe_of);
    Some(Look {
        exe: Some(exe),
        bare: bare_of(pid),
        parent,
    })
}

#[cfg(target_os = "android")]
fn exe_of(pid: i32) -> Option<String> {
    let link = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    binary_name(link.to_str()?).map(str::to_string)
}

#[cfg(target_os = "android")]
fn bare_of(pid: i32) -> bool {
    fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|bytes| bare_name(&bytes))
}

/// One field of `/proc/<pid>/status`, as text.
#[cfg(target_os = "android")]
fn field_of(pid: i32, key: &str) -> Option<String> {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name == key {
            return Some(rest.trim().to_string());
        }
    }
    None
}

/// What the system was doing when the signal arrived, in one line: how long
/// it had run, how many threads it had, how much memory it held, and how many
/// files it had open. Each part is left out where it cannot be read, since a
/// guess about a dying process is worse than a shorter line.
#[cfg(target_os = "android")]
fn doing(pid: i32) -> String {
    let mut parts = Vec::new();
    if let Some(seconds) = age_of(pid) {
        parts.push(format!("running {seconds} s"));
    }
    if let Some(threads) = field_of(pid, "Threads") {
        parts.push(format!("{threads} threads"));
    }
    if let Some(rss) = field_of(pid, "VmRSS") {
        parts.push(rss);
    }
    if let Some(fds) = fs::read_dir(format!("/proc/{pid}/fd"))
        .ok()
        .map(|d| d.count())
    {
        parts.push(format!("{fds} open files"));
    }
    if parts.is_empty() {
        "nothing readable about it".to_string()
    } else {
        parts.join(", ")
    }
}

/// How long the process has been alive: the boot clock now, less the boot
/// clock when it started.
///
/// The start is the twenty-second field of `/proc/<pid>/stat`, counted in
/// clock ticks since boot; the fields after the command name start at the
/// last `')'`, because the name itself may hold spaces or one.
#[cfg(target_os = "android")]
fn age_of(pid: i32) -> Option<u64> {
    let uptime: f64 = fs::read_to_string("/proc/uptime")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.get(stat.rfind(')')? + 1..)?;
    let started: u64 = rest.split_whitespace().nth(19)?.parse().ok()?;
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz <= 0 {
        return None;
    }
    Some((uptime as u64).saturating_sub(started / hz as u64))
}

/// Stop the system the watcher is running, and say what was done.
#[cfg(target_os = "android")]
pub(crate) fn run(dry: bool) -> Result<()> {
    let pid = find()?;
    let doing = doing(pid);
    if dry {
        println!("/system/bin/{SYSTEM} is pid {pid}: {doing}");
        println!("nothing was stopped: this was a dry run");
        return Ok(());
    }
    println!("stopping pid {pid} ({doing}) with {NAME} ({CODE})");

    // Written before the signal, because after it nothing here runs. The note
    // is the line the panel prints; the report is the line the kernel log
    // keeps. Both are best effort in the same way: a write that fails costs
    // its line, not the stop.
    let note = crate::supervise::note();
    fs::write(&note, MANUAL).with_context(|| format!("write {}", note.display()))?;
    let report = crate::paniclog::panic_file();
    let asked = format!("{ASKED}:0:0: the crash was asked for at a shell, not suffered");
    let _ = fs::write(&report, &asked);
    let _ = skyward_sys::kmsg(&format!(
        "skyward crash: pid {pid}, {doing}; {NAME} ({CODE}) asked for"
    ));
    println!("the failure screen is what comes next");

    // SAFETY: `kill` takes a number and a signal and touches no memory of
    // this process.
    let rc = unsafe { libc::kill(pid, SIGQUIT) };
    if rc != 0 {
        // The note was written before the signal. A signal that could not be
        // sent must not leave it behind: the panel would report this request
        // as the reason for a stop the system chose itself.
        let _ = fs::remove_file(&note);
        let _ = fs::remove_file(&report);
        bail!("nothing was stopped: {}", std::io::Error::last_os_error());
    }
    let _ = skyward_sys::kmsg(&format!("skyward crash: the signal to pid {pid} was sent"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_signal_is_named_and_numbered_the_way_the_panel_prints_it() {
        // 131 is what a person reads on the failure screen after `skyward
        // crash`: a signal death is 128 above SIGQUIT, and the panel prints
        // that number as it is. A change here would be a screen that lies
        // about how the system died.
        assert_eq!(SIGQUIT, 3);
        assert_eq!(CODE, 131);
        assert_eq!(NAME, "quit");
    }

    #[test]
    fn the_binary_a_link_points_at_keeps_its_name() {
        assert_eq!(binary_name("/system/bin/skyward"), Some("skyward"));
        // A binary replaced while it ran keeps its name in the link.
        assert_eq!(
            binary_name("/system/bin/skyward (deleted)"),
            Some("skyward")
        );
        assert_eq!(binary_name(""), None);
        assert_eq!(binary_name("/system/bin/"), None);
    }

    #[test]
    fn only_a_name_with_nothing_after_it_is_the_systems_shape() {
        // The watcher starts the system with its own name and no arguments.
        assert!(bare_name(b"/system/bin/skyward\0"));
        // This very command has a word after its name, and so does a person's
        // `skyward ui`. Neither is the system.
        assert!(!bare_name(b"/system/bin/skyward\0crash\0"));
        assert!(!bare_name(b"\0"));
        assert!(!bare_name(b""));
    }

    #[test]
    fn the_system_is_the_one_with_the_watcher_above_it() {
        let system = Look {
            exe: Some("skyward".into()),
            bare: true,
            parent: Some("recovery".into()),
        };
        assert!(is_the_system(&system));
        // A shell can start a second `skyward` with no watcher above it. That
        // one has no failure screen to show, and stopping it would be a black
        // panel rather than a report.
        let by_hand = Look {
            parent: Some("sh".into()),
            ..system.clone()
        };
        assert!(!is_the_system(&by_hand));
        // And this command is a `skyward` too, with a word after its name.
        let this = Look {
            bare: false,
            ..system.clone()
        };
        assert!(!is_the_system(&this));
        assert!(!is_the_system(&Look::default()));
    }

    #[test]
    fn the_note_says_the_word_the_panel_reads_back() {
        // asmoday's `Reason::Manual` pins the same string on its side. Two
        // tests instead of one shared constant, because the crates do not
        // depend on each other and should not start.
        assert_eq!(MANUAL, "manual");
    }
}
