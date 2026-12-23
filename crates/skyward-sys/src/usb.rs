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
    let holds_nothing = [prop("sys.usb.config"), prop("sys.usb.state")]
        .iter()
        .all(|held| held.as_deref() == Some("none"));
    let switched = (|| {
        if !holds_nothing {
            set("none", timeout)?;
        }
        if config == "none" {
            return Ok(());
        }
        set(config, timeout)
    })();
    match switched {
        Ok(()) => {
            keep_controller_awake();
            // A switch that worked is told with every layer as it stands,
            // so a computer that still finds nothing can be told apart
            // from a port that never offered it: the log of 2026-12-13
            // had no line at all for file transfer coming up, and none
            // to say which layer kept it from the computer.
            let _ = kmsg(&format!("usb: the port offers {config}: {}", snapshot()));
            Ok(())
        }
        Err(e) => {
            let _ = kmsg(&format!(
                "usb: the port did not take {config}: {e:#}: {}",
                snapshot()
            ));
            Err(e)
        }
    }
}

/// Hand the port to fastbootd, with second chances for a daemon that
/// does not come up first time. The transplanted OrangeFox fastbootd
/// on PD2031 left sys.usb.state at "none" (2026-12-13, media18-20):
/// the daemon was crash-looping at load (init.svc.fastbootd=restarting
/// in ovo's log) because its A12 libbase/protobuf symbols are absent
/// from the A10 ramdisk libs — shipping those two libs in fox-fbd
/// (media21) was not enough: ovo's media22 log shows the next linker
/// fatal, cannot locate _Unwind_Resume@LIBC_R, and a version-aware
/// closure found exactly 3 missing versioned symbols (that plus
/// getfilecon/setfscreatecon@LIBSELINUX_R in fox libfs_mgr). Media23
/// therefore ships the whole OrangeFox A12 runtime for this daemon
/// only (libc/libc++/libm/libdl/ld-android/libselinux + linker64 in
/// fox-fbd, service execs via that linker64 because the A10 linker
/// ignores DT_RELR); closure is then 40 libs, 0 missing. Binding
/// also waits on sys.usb.ffs.ready in init's rule,
/// and OrangeFox's own v24-v28 notes prove that gate can deadlock on
/// this phone: after config=none unbinds the gadget, fastbootd's ep0
/// open may wait for the gadget to be re-bound before it can write
/// descriptors and set ffs.ready, so waiting for ffs.ready before
/// binding waits forever. On failure therefore: snapshot plus the
/// daemon's own log lines, bind the gadget directly WITHOUT waiting
/// for ffs.ready, and only then restart the daemon once and bind
/// again.
pub fn switch_fastboot(timeout: Duration) -> Result<()> {
    match switch("fastboot", timeout) {
        Ok(()) => Ok(()),
        Err(first) => {
            let _ = kmsg(&format!(
                "usb: fastboot first attempt failed: {first:#}: {}",
                snapshot()
            ));
            log_fastbootd_lines();
            if bind_and_wait(timeout, "direct bind") {
                return Ok(());
            }
            let _ = set_prop("ctl.restart", "fastbootd");
            if bind_and_wait(timeout, "direct bind after daemon restart") {
                return Ok(());
            }
            let _ = kmsg(&format!(
                "usb: fastboot still not up after restart: {}",
                snapshot()
            ));
            log_fastbootd_lines();
            Err(first)
        }
    }
}

/// Bind the gadget directly, then wait for the port to read as
/// fastboot. The UDC write runs on its own thread: on this phone it
/// can hang in the kernel (OrangeFox v28), and a hung write must not
/// take the pages' thread with it.
fn bind_and_wait(timeout: Duration, how: &str) -> bool {
    let (done, wait) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(bind_fastboot_gadget().map_err(|e| format!("{e:#}")));
    });
    match wait.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = kmsg(&format!("usb: {how} failed: {e}: {}", snapshot()));
        }
        Err(_) => {
            let _ = kmsg(&format!(
                "usb: {how} still writing the UDC after 3 s: {}",
                snapshot()
            ));
        }
    }
    let start = Instant::now();
    while start.elapsed() < timeout {
        if prop("sys.usb.state").as_deref() == Some("fastboot")
            && std::fs::read_to_string("/config/usb_gadget/g1/UDC")
                .is_ok_and(|udc| !udc.trim().is_empty())
        {
            keep_controller_awake();
            let _ = kmsg(&format!("usb: fastboot up by {how}: {}", snapshot()));
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

/// The daemon's own words from logd, for a fastbootd that dies before
/// it can say anything on the port: linker fatals and HAL failures
/// land there, not in the recovery log (media20's log had neither).
fn log_fastbootd_lines() {
    let out = std::process::Command::new("/system/bin/logcat")
        .args(["-d", "-b", "main,system,crash", "-t", "300"])
        .output();
    match out {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut told = 0;
            for line in text.lines().rev() {
                let lower = line.to_ascii_lowercase();
                if lower.contains("fastboot")
                    || lower.contains("linker")
                    || lower.contains("cannot locate")
                {
                    let _ = kmsg(&format!("usb: logd: {}", line.trim()));
                    told += 1;
                    if told >= 8 {
                        break;
                    }
                }
            }
            if told == 0 {
                let _ = kmsg("usb: logd holds no fastbootd or linker line");
            }
        }
        Err(e) => {
            let _ = kmsg(&format!("usb: logcat not run: {e}"));
        }
    }
}

/// Bind the fastboot function to the gadget and the controller, as
/// init's `sys.usb.config=fastboot && ffs.ready=1` rule does, but
/// without the ffs.ready gate (see switch_fastboot). Both function
/// places are cleared first: a leftover f2 (mtp/adb) makes the UDC
/// write fail validation (OrangeFox v27).
fn bind_fastboot_gadget() -> Result<()> {
    let gadget = "/config/usb_gadget/g1";
    let _ = std::fs::write(format!("{gadget}/idProduct"), "0x4EE0");
    let _ = std::fs::write(
        format!("{gadget}/configs/b.1/strings/0x409/configuration"),
        "fastboot",
    );
    for place in ["f1", "f2"] {
        let _ = std::fs::remove_file(format!("{gadget}/configs/b.1/{place}"));
    }
    std::os::unix::fs::symlink(
        format!("{gadget}/functions/ffs.fastboot"),
        format!("{gadget}/configs/b.1/f1"),
    )?;
    let controller =
        prop("sys.usb.controller").ok_or_else(|| anyhow::anyhow!("no sys.usb.controller"))?;
    std::fs::write(format!("{gadget}/UDC"), &controller)?;
    set_prop("sys.usb.state", "fastboot")?;
    Ok(())
}

/// One line naming every layer between the computer and what the port
/// offers, as init, the gadget and the controller each tell it: which
/// function sits in each place of the configuration, whether adbd and
/// the MTP function have their descriptors ready, and whether the
/// controller is bound, configured and awake.
pub fn snapshot() -> String {
    let told = |name: &str| prop(name).unwrap_or_else(|| "-".into());
    let controller = told("sys.usb.controller");
    let read = |path: String| {
        std::fs::read_to_string(&path)
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "-".into())
    };
    let function = |place: &str| {
        std::fs::read_link(format!("/config/usb_gadget/g1/configs/b.1/{place}"))
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string())
            })
            .unwrap_or_else(|_| "-".into())
    };
    let udc = format!("/sys/class/udc/{controller}");
    format!(
        "config={} state={} ffs.ready={} ffs.mtp.ready={} adbd={} fastbootd={} \
         f1={} f2={} gadget-udc={} udc-state={} power/control={} runtime={}",
        told("sys.usb.config"),
        told("sys.usb.state"),
        told("sys.usb.ffs.ready"),
        told("sys.usb.ffs.mtp.ready"),
        told("init.svc.adbd"),
        told("init.svc.fastbootd"),
        function("f1"),
        function("f2"),
        read("/config/usb_gadget/g1/UDC".into()),
        read(format!("{udc}/state")),
        read(format!("{udc}/device/power/control")),
        read(format!("{udc}/device/power/runtime_status")),
    )
}

/// Keep the USB controller out of runtime suspend while the port offers
/// something. On PD2031 fastbootd dropped off the bus after a while idle
/// (2026-12-13, no fastbootd line in the recovery log): the mtu3
/// controller runtime-suspending under a live gadget is the standing
/// suspect, and `power/control` = "on" is the switch that forbids it.
/// Best effort and told in the log either way: a controller with no such
/// knob, or a refusal, must not take the port down with it.
fn keep_controller_awake() {
    // The outcome is the same on every switch (on PD2031 the
    // autosuspend_delay_ms write always answers EIO): tell it
    // once, not on every USB switch.
    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let first = !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed);
    let tell = |msg: String| {
        if first {
            let _ = kmsg(&msg);
        }
    };
    let Some(controller) = prop("sys.usb.controller") else {
        tell("usb: no controller named, cannot keep it awake".to_string());
        return;
    };
    for path in [
        format!("/sys/class/udc/{controller}/device/power/control"),
        format!("/sys/class/udc/{controller}/power/control"),
    ] {
        match std::fs::write(&path, "on") {
            Ok(()) => {
                tell(format!("usb: {path} = on, controller kept awake"));
                // Belt beside braces: no autosuspend timer either, in
                // case a later power/control write re-arms it. Best
                // effort, told either way, never fails the switch.
                if let Some(dir) = path.strip_suffix("power/control") {
                    let delay = format!("{dir}power/autosuspend_delay_ms");
                    match std::fs::write(&delay, "-1") {
                        Ok(()) => {
                            tell(format!("usb: {delay} = -1, no autosuspend"));
                        }
                        Err(e) => {
                            tell(format!("usb: {delay} not written: {e}"));
                        }
                    }
                }
                return;
            }
            Err(e) => {
                tell(format!("usb: {path} not written: {e}"));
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

/// How many times a resting configuration is asked for before the
/// fallback takes its place. File transfer beside adb is asked for
/// twice: it needs adbd stopped and started again through "none", and
/// adbd saying its descriptors are ready is the one step another
/// program's timing decides, so a single timeout while the phone is
/// busy bringing its services up must not leave the computer with adb
/// alone and no file transfer for the rest of the start — nothing asks
/// again until a switch is turned.
fn attempts(config: &str) -> u32 {
    if config == "mtp,adb" { 2 } else { 1 }
}

/// Put the port at rest, as [`resting`] says. Where file transfer beside
/// adb does not come up, it is asked for once more, and only then is adb
/// alone put in its place and the failure told in the log; the resting
/// word still says mtp,adb, so the next time the port comes to rest file
/// transfer is tried again. Only where the fallback fails too is the
/// failure the caller's.
pub fn come_to_rest(timeout: Duration) -> Result<()> {
    let config = resting();
    let mut failure = None;
    for attempt in 1..=attempts(config) {
        match switch(config, timeout) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = kmsg(&format!(
                    "the port did not take {config} (attempt {attempt} of {}): {e:#}",
                    attempts(config)
                ));
                failure = Some(e);
            }
        }
    }
    let e = failure.expect("a resting configuration is asked for at least once");
    match fallback(config) {
        Some(alone) => {
            let _ = kmsg(&format!(
                "the port did not take {config}: {e:#}; offering {alone} alone"
            ));
            switch(alone, timeout)
        }
        None => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_at_rest_offers_what_each_switch_says_whatever_the_other_does() {
        assert_eq!(rest(true, false), "adb");
        assert_eq!(rest(true, true), "mtp,adb");
        assert_eq!(
            rest(false, true),
            "mtp",
            "file transfer goes on with adb off"
        );
        assert_eq!(
            rest(false, false),
            "none",
            "and with both off the port offers nothing"
        );
    }

    #[test]
    fn file_transfer_beside_adb_falls_back_to_adb_alone() {
        assert_eq!(fallback("mtp,adb"), Some("adb"));
        assert_eq!(fallback("adb"), None);
        assert_eq!(fallback("mtp"), None, "adb off stays off");
        assert_eq!(fallback("none"), None);
    }

    #[test]
    fn file_transfer_beside_adb_is_asked_for_twice_before_the_fallback() {
        assert_eq!(attempts("mtp,adb"), 2);
        assert_eq!(attempts("adb"), 1);
        assert_eq!(attempts("mtp"), 1);
        assert_eq!(attempts("none"), 1);
    }

    #[test]
    fn a_configuration_tells_whether_it_offers_mtp() {
        assert!(offers_mtp("mtp,adb") && offers_mtp("mtp"));
        assert!(
            !offers_mtp("adb")
                && !offers_mtp("none")
                && !offers_mtp("sideload")
                && !offers_mtp("fastboot")
        );
    }
}
