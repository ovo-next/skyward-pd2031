//! The functions the USB port offers, which init sets up as
//! `sys.usb.config` asks. While the recovery waits the port rests: it
//! offers adb while adb is on, and files over MTP while file transfer is
//! on, each whatever the other does, and nothing with both off.

use crate::{kmsg, prop, set_prop, wait_prop};
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

static ADB: AtomicBool = AtomicBool::new(true);
static MTP: AtomicBool = AtomicBool::new(false);

/// What the port offers while nothing else has it.
pub fn resting() -> &'static str {
    rest(ADB.load(Ordering::Relaxed), MTP.load(Ordering::Relaxed))
}

/// What a port at rest offers with `adb` and file transfer each on or off.
fn rest(adb: bool, mtp: bool) -> &'static str {
    match (adb, mtp) {
        (true, true) => "mtp,adb",
        (true, false) => "adb",
        (false, true) => "mtp",
        (false, false) => "none",
    }
}

/// Whether a port offering `config` offers MTP.
pub fn offers_mtp(config: &str) -> bool {
    config.split(',').any(|function| function == "mtp")
}

/// Whether the port offers adb while it rests.
pub fn set_adb(on: bool) {
    ADB.store(on, Ordering::Relaxed);
}

/// Whether the port offers MTP while it rests: from when its function has
/// its descriptors until it goes.
pub fn set_mtp(on: bool) {
    MTP.store(on, Ordering::Relaxed);
}

/// Ask init for `config` and wait until it is in place. Going to "none"
/// also waits for adbd to be gone, so its function is free.
pub fn set(config: &str, timeout: Duration) -> Result<()> {
    set_prop("sys.usb.config", config)?;
    wait_prop("sys.usb.state", config, timeout)?;
    if config == "none" {
        let start = Instant::now();
        while !matches!(prop("init.svc.adbd").as_deref(), None | Some("stopped")) {
            ensure!(
                start.elapsed() < timeout,
                "adbd still runs {} ms after the port went to none",
                timeout.as_millis()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    Ok(())
}

/// Hand the port to `config` through "none", which stops the programs
/// serving it and takes every function off; init then sets the port up
/// once the programs behind the new configuration are ready. A port that
/// holds nothing already is not asked for "none" again: init would run its
/// rule for "none" once more, after `config` is asked for, and the rule's
/// last line writes whatever is asked for then as the port's state, before
/// the port is set up.
pub fn switch(config: &str, timeout: Duration) -> Result<()> {
    let holds_nothing = [prop("sys.usb.config"), prop("sys.usb.state")].iter().all(|held| held.as_deref() == Some("none"));
    if !holds_nothing {
        set("none", timeout)?;
    }
    if config == "none" {
        return Ok(());
    }
    set(config, timeout)?;
    keep_controller_awake();
    Ok(())
}

/// Keep the USB controller out of runtime suspend while the port offers
/// something. On PD2031 fastbootd dropped off the bus after a while idle
/// (2026-12-13, no fastbootd line in the recovery log): the mtu3
/// controller runtime-suspending under a live gadget is the standing
/// suspect, and `power/control` = "on" is the switch that forbids it.
/// Best effort and told in the log either way: a controller with no such
/// knob, or a refusal, must not take the port down with it.
fn keep_controller_awake() {
    let Some(controller) = prop("sys.usb.controller") else {
        let _ = kmsg("usb: no controller named, cannot keep it awake");
        return;
    };
    for path in [
        format!("/sys/class/udc/{controller}/device/power/control"),
        format!("/sys/class/udc/{controller}/power/control"),
    ] {
        match std::fs::write(&path, "on") {
            Ok(()) => {
                let _ = kmsg(&format!("usb: {path} = on, controller kept awake"));
                // Belt beside braces: no autosuspend timer either, in
                // case a later power/control write re-arms it. Best
                // effort, told either way, never fails the switch.
                if let Some(dir) = path.strip_suffix("power/control") {
                    let delay = format!("{dir}power/autosuspend_delay_ms");
                    match std::fs::write(&delay, "-1") {
                        Ok(()) => {
                            let _ = kmsg(&format!("usb: {delay} = -1, no autosuspend"));
                        }
                        Err(e) => {
                            let _ = kmsg(&format!("usb: {delay} not written: {e}"));
                        }
                    }
                }
                return;
            }
            Err(e) => {
                let _ = kmsg(&format!("usb: {path} not written: {e}"));
            }
        }
    }
}

/// What the port falls back to when `config` does not come up: adb alone
/// where file transfer beside it was asked for, so a file-transfer fault
/// never takes adb — the way in to look at the fault — down with it. The
/// port is left at "none" by the failed switch, which is where the
/// fallback starts from.
fn fallback(config: &str) -> Option<&'static str> {
    (config == "mtp,adb").then_some("adb")
}

/// Put the port at rest, as [`resting`] says. Where file transfer beside
/// adb does not come up, adb alone is put in its place and the failure is
/// told in the log; the resting word still says mtp,adb, so the next time
/// the port comes to rest file transfer is tried again. Only where the
/// fallback fails too is the failure the caller's.
pub fn come_to_rest(timeout: Duration) -> Result<()> {
    let config = resting();
    match switch(config, timeout) {
        Ok(()) => Ok(()),
        Err(e) => match fallback(config) {
            Some(alone) => {
                let _ = kmsg(&format!(
                    "the port did not take {config}: {e:#}; offering {alone} alone"
                ));
                switch(alone, timeout)
            }
            None => Err(e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_at_rest_offers_what_each_switch_says_whatever_the_other_does() {
        assert_eq!(rest(true, false), "adb");
        assert_eq!(rest(true, true), "mtp,adb");
        assert_eq!(rest(false, true), "mtp", "file transfer goes on with adb off");
        assert_eq!(rest(false, false), "none", "and with both off the port offers nothing");
    }

    #[test]
    fn file_transfer_beside_adb_falls_back_to_adb_alone() {
        assert_eq!(fallback("mtp,adb"), Some("adb"));
        assert_eq!(fallback("adb"), None);
        assert_eq!(fallback("mtp"), None, "adb off stays off");
        assert_eq!(fallback("none"), None);
    }

    #[test]
    fn a_configuration_tells_whether_it_offers_mtp() {
        assert!(offers_mtp("mtp,adb") && offers_mtp("mtp"));
        assert!(!offers_mtp("adb") && !offers_mtp("none") && !offers_mtp("sideload") && !offers_mtp("fastboot"));
    }
}
