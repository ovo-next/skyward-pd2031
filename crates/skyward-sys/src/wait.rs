//! Waiting for things that end, with a limit on how long to wait: a
//! process that never ends would hold up the recovery's start.

use anyhow::{Context, Result, bail};
use std::io;
use std::process::{Child, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

/// How often a child or a process is asked whether it has ended.
const POLL: Duration = Duration::from_millis(50);

/// Wait for `child` to end, ending it if it takes longer than `timeout`,
/// and give how it ended.
pub fn child(child: &mut Child, timeout: Duration) -> Result<ExitStatus> {
    let until = Instant::now() + timeout;
    loop {
        match child.try_wait().context("wait for the child")? {
            Some(status) => return Ok(status),
            None => {
                if Instant::now() >= until {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!(
                        "the child did not end in {} seconds; it was ended",
                        timeout.as_secs()
                    );
                }
                thread::sleep(POLL);
            }
        }
    }
}

/// The state letter of the process `pid`, from /proc: R running, S
/// sleeping, D uninterruptible sleep, Z zombie, T stopped, and the rest.
/// Nothing where the process is gone or its state cannot be read.
pub fn state(pid: u32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The comm is in parentheses and may hold spaces or parentheses
    // itself: the state is the field after the last close paren.
    let after = stat.rfind(')')?;
    stat[after + 1..].split_whitespace().next()?.chars().next()
}

/// What the process `pid` waits in, from /proc: the name of the kernel
/// function it sleeps in, or "0" where it waits in none. Nothing where
/// it cannot be read.
pub fn wchan(pid: u32) -> Option<String> {
    let wchan = std::fs::read_to_string(format!("/proc/{pid}/wchan")).ok()?;
    let wchan = wchan.trim().to_string();
    (!wchan.is_empty()).then_some(wchan)
}

/// Run `check` on a thread of its own and wait for its answer for at
/// most `timeout`: a check that never comes back — a binder look-up
/// against a service directory that does not answer — does not hold up
/// the caller past that. It answers false, and the thread is left where
/// it was, to end on its own when the check does come back. A thread
/// that cannot be started answers false too.
pub fn until<F>(check: F, timeout: Duration) -> bool
where
    F: Fn() -> bool + Send + 'static,
{
    let (done, finished) = std::sync::mpsc::channel();
    if thread::Builder::new()
        .name("wait-until".to_string())
        .spawn(move || {
            let _ = done.send(check());
        })
        .is_err()
    {
        return false;
    }
    finished.recv_timeout(timeout).unwrap_or(false)
}

/// Wait until the same process has been the one `current` finds for
/// `steady` without a break, within `within`: a program that keeps
/// ending and starting again is not one to build on, and the one after
/// it must not start until one has stayed up. Gives the steady process,
/// or nothing where none stayed up that long: a process that is gone, or
/// one that keeps changing, is not steady, however long the wait. Polls
/// as `child` does.
pub fn steady(
    mut current: impl FnMut() -> Option<u32>,
    steady: Duration,
    within: Duration,
) -> Option<u32> {
    let start = Instant::now();
    let mut seen: Option<(u32, Instant)> = None;
    loop {
        match current() {
            Some(pid) => match seen {
                Some((found, since)) if found == pid => {
                    if since.elapsed() >= steady {
                        return Some(pid);
                    }
                }
                _ => seen = Some((pid, Instant::now())),
            },
            None => seen = None,
        }
        if start.elapsed() >= within {
            return None;
        }
        thread::sleep(POLL);
    }
}

/// Wait for the process `pid`, which is not our child, to end, and give
/// whether it did: a signal of 0 asks whether it is still there without
/// sending anything. One that may not be signalled counts as still
/// there. Gives up after `timeout` rather than waiting forever: a
/// process in uninterruptible sleep cannot be ended, and waiting for it
/// forever would hold up the recovery's start.
pub fn pid(pid: u32, timeout: Duration) -> Result<bool> {
    let until = Instant::now() + timeout;
    loop {
        // A zombie is already dead: it keeps its pid until its parent
        // reaps it, and kill(pid, 0) still says it is there, so a wait
        // that only asks that would time out on a dead process.
        if state(pid) == Some('Z') {
            return Ok(true);
        }
        if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(libc::ESRCH) => Ok(true),
                Some(libc::EPERM) => {
                    if Instant::now() >= until {
                        return Ok(false);
                    }
                    thread::sleep(POLL);
                    continue;
                }
                _ => Err(e).context("look for the process to wait for"),
            };
        }
        if Instant::now() >= until {
            return Ok(false);
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn a_child_that_ends_at_once_is_waited_for() {
        let mut spawned = Command::new("true").spawn().unwrap();
        let status = child(&mut spawned, Duration::from_secs(5)).unwrap();
        assert!(status.success());
    }

    #[test]
    fn a_child_that_fails_reports_how_it_ended() {
        let mut spawned = Command::new("false").spawn().unwrap();
        let status = child(&mut spawned, Duration::from_secs(5)).unwrap();
        assert!(!status.success());
    }

    #[test]
    fn a_child_that_never_ends_is_ended_after_the_timeout() {
        let mut spawned = Command::new("sleep").arg("30").spawn().unwrap();
        let started = Instant::now();
        let error = child(&mut spawned, Duration::from_millis(200)).unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
        assert!(error.to_string().contains("did not end in"), "{error:#}");
    }

    #[test]
    fn a_process_that_has_ended_is_gone() {
        let mut spawned = Command::new("true").spawn().unwrap();
        let id = spawned.id();
        spawned.wait().unwrap();
        assert!(pid(id, Duration::from_secs(5)).unwrap());
    }

    #[test]
    fn a_process_that_is_still_there_is_given_up_on() {
        let mut spawned = Command::new("sleep").arg("30").spawn().unwrap();
        let id = spawned.id();
        let started = Instant::now();
        assert!(!pid(id, Duration::from_millis(200)).unwrap());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
        spawned.kill().unwrap();
        spawned.wait().unwrap();
    }

    #[test]
    fn a_zombie_is_already_gone() {
        // A child that ended and was never reaped is a zombie: it keeps
        // its pid, and kill(pid, 0) still says it is there — but it is
        // already dead, and the wait gives that at once.
        let mut spawned = Command::new("true").spawn().unwrap();
        let id = spawned.id();
        let started = Instant::now();
        while state(id) != Some('Z') {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "never became a zombie"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert!(pid(id, Duration::from_secs(5)).unwrap());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
        spawned.wait().unwrap();
    }

    #[test]
    fn a_live_process_has_a_state() {
        let mut spawned = Command::new("sleep").arg("30").spawn().unwrap();
        let id = spawned.id();
        // Sleeping, or briefly running just after the spawn.
        assert!(
            matches!(state(id), Some('S') | Some('R')),
            "state was {:?}",
            state(id)
        );
        spawned.kill().unwrap();
        spawned.wait().unwrap();
    }

    #[test]
    fn a_check_that_answers_true_at_once_is_waited_for() {
        let started = Instant::now();
        assert!(until(|| true, Duration::from_secs(5)));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_check_that_answers_true_after_a_while_is_waited_for() {
        // The answer comes after a short delay: the wait holds on for
        // it, and does not give up early.
        let started = Instant::now();
        assert!(until(
            || {
                thread::sleep(Duration::from_millis(100));
                true
            },
            Duration::from_secs(5)
        ));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_check_that_never_answers_is_given_up_on_after_the_timeout() {
        // The check sleeps far past the timeout and never answers: the
        // wait must end after the timeout it was given, not hang on a
        // look-up that never comes back. The thread is left sleeping
        // where it was, to end on its own.
        let started = Instant::now();
        assert!(!until(
            || {
                thread::sleep(Duration::from_secs(30));
                true
            },
            Duration::from_millis(200)
        ));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_process_that_stays_up_is_steady() {
        let started = Instant::now();
        let found = steady(
            || Some(42),
            Duration::from_millis(100),
            Duration::from_secs(5),
        );
        assert_eq!(found, Some(42));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_process_that_keeps_changing_is_never_steady() {
        // A new process each time it is looked for: none of them stays
        // up, so the wait gives up after the time it was given.
        let mut next = 0;
        let started = Instant::now();
        let found = steady(
            move || {
                next += 1;
                Some(next)
            },
            Duration::from_millis(100),
            Duration::from_millis(300),
        );
        assert_eq!(found, None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn no_process_at_all_is_never_steady() {
        let started = Instant::now();
        let found = steady(
            || None,
            Duration::from_millis(100),
            Duration::from_millis(200),
        );
        assert_eq!(found, None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_process_that_settles_after_changing_is_steady() {
        // The first two look-ups find a process that is gone by the
        // next; the third stays, and the wait gives it once it has
        // stayed up.
        let mut seen = 0;
        let started = Instant::now();
        let found = steady(
            move || {
                seen += 1;
                Some(if seen < 3 { seen } else { 3 })
            },
            Duration::from_millis(100),
            Duration::from_secs(5),
        );
        assert_eq!(found, Some(3));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }
}
