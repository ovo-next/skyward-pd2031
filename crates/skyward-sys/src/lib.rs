use anyhow::{Context, Result, anyhow, bail};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(target_os = "android")]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

// These talk to the kernel through Unix descriptors — pipes, netlink
// sockets, epoll, pread. A desk build has none of that and reaches none of
// them: every caller sits behind target_os = "android". Keep them out of
// the Windows build rather than fake a kernel that is not there.
// bcb is the exception: the recovery's command-line binary names its types
// even on a computer, so the module stays and only its positioned I/O
// degrades to seeks there (see bcb.rs).
pub mod backlight;
pub mod bcb;
pub mod clock;
#[cfg(unix)]
pub mod control;
pub mod cpu;
pub mod leave;
#[cfg(target_os = "android")]
pub mod sleep;
#[cfg(target_os = "android")]
pub mod uevent;
pub mod ueventd;
pub mod usb;
pub mod wait;
#[cfg(unix)]
pub mod worker;

/// A system property, or `None` when it is unset.
#[cfg(target_os = "android")]
pub fn prop(name: &str) -> Option<String> {
    use std::ffi::{CStr, CString};
    let key = CString::new(name).expect("property names contain no NUL");
    let mut buf = [0 as libc::c_char; libc::PROP_VALUE_MAX as usize];
    let n = unsafe { libc::__system_property_get(key.as_ptr(), buf.as_mut_ptr()) };
    if n <= 0 {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// Hosts have no property area.
#[cfg(not(target_os = "android"))]
pub fn prop(_name: &str) -> Option<String> {
    None
}

/// A system property read as a yes or a no, the way Android reads one;
/// `default` where it is unset or says neither.
pub fn bool_prop(name: &str, default: bool) -> bool {
    yes_or_no(prop(name).as_deref()).unwrap_or(default)
}

/// What a property's value says, as Android reads a yes or a no.
fn yes_or_no(value: Option<&str>) -> Option<bool> {
    match value? {
        "1" | "y" | "yes" | "on" | "true" => Some(true),
        "0" | "n" | "no" | "off" | "false" => Some(false),
        _ => None,
    }
}

/// Every system property whose name starts with `prefix`, with its value.
#[cfg(target_os = "android")]
pub fn props(prefix: &str) -> Vec<(String, String)> {
    use std::ffi::{CStr, c_char, c_void};
    unsafe extern "C" {
        fn __system_property_read_callback(
            pi: *const libc::prop_info,
            callback: unsafe extern "C" fn(
                cookie: *mut c_void,
                name: *const c_char,
                value: *const c_char,
                serial: u32,
            ),
            cookie: *mut c_void,
        );
    }
    unsafe extern "C" fn take(
        cookie: *mut c_void,
        name: *const c_char,
        value: *const c_char,
        _serial: u32,
    ) {
        let all = unsafe { &mut *cookie.cast::<Vec<(String, String)>>() };
        let (name, value) = unsafe { (CStr::from_ptr(name), CStr::from_ptr(value)) };
        all.push((
            name.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        ));
    }
    unsafe extern "C" fn each(pi: *const libc::prop_info, cookie: *mut c_void) {
        unsafe { __system_property_read_callback(pi, take, cookie) };
    }
    let mut all: Vec<(String, String)> = Vec::new();
    unsafe {
        libc::__system_property_foreach(each, (&mut all as *mut Vec<(String, String)>).cast())
    };
    all.retain(|(name, _)| name.starts_with(prefix));
    all
}

/// Hosts have no property area.
#[cfg(not(target_os = "android"))]
pub fn props(_prefix: &str) -> Vec<(String, String)> {
    Vec::new()
}

/// Ask init to set a property; init refuses names the caller's SELinux
/// domain may not set.
#[cfg(target_os = "android")]
pub fn set_prop(name: &str, value: &str) -> Result<()> {
    use std::ffi::CString;
    let (k, v) = (CString::new(name)?, CString::new(value)?);
    if unsafe { libc::__system_property_set(k.as_ptr(), v.as_ptr()) } != 0 {
        bail!("init refused {name}={value}");
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
pub fn set_prop(name: &str, _value: &str) -> Result<()> {
    bail!("this host has no property service to set {name}")
}

/// Wait until property `name` reads `value`, for at most `timeout`: init
/// sets some properties only once it has done what another one asked of
/// it.
pub fn wait_prop(name: &str, value: &str, timeout: Duration) -> Result<()> {
    let until = Instant::now() + timeout;
    loop {
        let now = prop(name);
        if now.as_deref() == Some(value) {
            return Ok(());
        }
        if Instant::now() >= until {
            bail!(
                "{name} is {now:?} after {} ms, not {value:?}",
                timeout.as_millis()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Wait until there is a file at `path`, for at most `timeout`: the kernel
/// and ueventd make some files only a while after what has them made
/// returns, as a driver makes its own once it has taken its device up.
pub fn wait_file(path: &Path, timeout: Duration) -> Result<()> {
    let until = Instant::now() + timeout;
    while !path.exists() {
        if Instant::now() >= until {
            bail!(
                "{} is not there after {} ms",
                path.display(),
                timeout.as_millis()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// Where a power request sends the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    System,
    Recovery,
    /// The recovery's own userspace fastboot. On a phone with dynamic
    /// partitions init leaves `--fastboot` for the recovery in misc and
    /// boots it.
    Fastboot,
    Bootloader,
    /// Qualcomm emergency download mode.
    Edl,
    Off,
}

impl Power {
    pub fn parse(name: &str) -> Option<Power> {
        Some(match name {
            "system" => Power::System,
            "recovery" => Power::Recovery,
            "fastboot" => Power::Fastboot,
            "bootloader" => Power::Bootloader,
            "edl" => Power::Edl,
            "off" => Power::Off,
            _ => return None,
        })
    }

    /// The `sys.powerctl` value; init syncs and unmounts before it acts.
    pub fn command(self) -> &'static str {
        match self {
            Power::System => "reboot,",
            Power::Recovery => "reboot,recovery",
            Power::Fastboot => "reboot,fastboot",
            Power::Bootloader => "reboot,bootloader",
            Power::Edl => "reboot,edl",
            Power::Off => "shutdown,",
        }
    }
}

/// The folder the recovery service keeps what it makes for itself in, for
/// as long as the phone stays in recovery: its logs, the screenshots that
/// wait for internal storage, the supplicant's settings. Install scripts
/// written for other recoveries often empty /tmp before they start; this
/// folder is out of their way.
pub const RUN: &str = "/skyward/run";

/// Where the recovery service keeps the lines it writes to the kernel log
/// for as long as the phone stays in recovery.
pub const LOG: &str = "/skyward/run/recovery.log";

/// Where the watcher keeps its own words: its stderr points here from the
/// start of main(), so the display-open retries and the failure screen
/// survive the session for adb pull and for the recovery's save-logs.
pub const ASMODAY_LOG: &str = "/skyward/run/asmoday.log";

/// The file [`kmsg`] writes its lines to as well, once [`keep_log`] opened
/// it.
static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();

/// The most the kept log may hold before its head is dropped. A log is
/// for reading after the fact, and one that grows without bound fills
/// the ramdisk and comes back from the computer at a size nobody can
/// send (1.38 GB on PD2031, 2026-12-23, from a line repeating in a
/// loop). Eight mebibytes is days of ordinary lines; the tail kept
/// across a rotation is the part that says how it ended.
const LOG_MOST: u64 = 8 << 20;
const LOG_TAIL: u64 = 2 << 20;
/// The same line this many times in a row is kept; past that it is
/// counted, not written, and the count is told when a different line
/// comes. A loop repeating one line is one fact, however often it says
/// it.
const REPEAT_MOST: u64 = 20;

/// The kept log: its file, how much it holds, and the line last told
/// with how often it has repeated since.
struct Kept {
    file: File,
    bytes: u64,
    most: u64,
    tail: u64,
    last: String,
    repeats: u64,
    suppressed: u64,
}

impl Kept {
    fn new(file: File, bytes: u64) -> Kept {
        Kept {
            file,
            bytes,
            most: LOG_MOST,
            tail: LOG_TAIL,
            last: String::new(),
            repeats: 0,
            suppressed: 0,
        }
    }

    /// Tell `text`, stamped `at` seconds since the phone started: the
    /// lines that go to the kernel log as well — the text, a count of
    /// repeats held back before it, or nothing where the text is one
    /// repeat too many.
    fn tell(&mut self, text: &str, at: f64) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        if text == self.last && self.repeats > 0 {
            self.repeats += 1;
            if self.repeats > REPEAT_MOST {
                self.suppressed += 1;
                return Ok(lines);
            }
        } else {
            if self.suppressed > 0 {
                lines.push(format!(
                    "the line before repeated {} more times and was not kept",
                    self.suppressed
                ));
                self.suppressed = 0;
            }
            self.last = text.to_string();
            self.repeats = 1;
        }
        lines.push(text.to_string());
        for line in &lines {
            writeln!(self.file, "[{at:>12.6}] {line}")
                .with_context(|| format!("write {LOG}"))?;
            self.bytes += (line.len() + 16) as u64;
        }
        if self.bytes > self.most {
            self.rotate(at)?;
        }
        Ok(lines)
    }

    /// Drop the head of the log, keeping its tail behind a line that
    /// says so. The file is appended to, so after it is cut short the
    /// next line lands at the new end.
    fn rotate(&mut self, at: f64) -> Result<()> {
        let keep = self.tail.min(self.bytes);
        let mut tail = vec![0u8; keep as usize];
        self.file
            .seek(SeekFrom::Start(self.bytes - keep))
            .with_context(|| format!("read {LOG}"))?;
        self.file
            .read_exact(&mut tail)
            .with_context(|| format!("read {LOG}"))?;
        // Begin at a line, not inside one.
        let from = tail.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        let tail = &tail[from..];
        self.file
            .set_len(0)
            .with_context(|| format!("cut {LOG} short"))?;
        self.file
            .seek(SeekFrom::Start(0))
            .with_context(|| format!("cut {LOG} short"))?;
        let marker = format!(
            "[{at:>12.6}] the log passed {} bytes and its head was dropped;              what follows is its tail\n",
            self.most
        );
        self.file
            .write_all(marker.as_bytes())
            .with_context(|| format!("write {LOG}"))?;
        self.file
            .write_all(tail)
            .with_context(|| format!("write {LOG}"))?;
        self.bytes = (marker.len() + tail.len()) as u64;
        Ok(())
    }
}

/// Whether the file [`keep_log`] opened was there already, an earlier run
/// of the recovery service having kept its log in it.
static RUNS_AGAIN: OnceLock<bool> = OnceLock::new();

/// Keep every line [`kmsg`] writes from now on in the file at `path` as
/// well, after what an earlier run left there.
pub fn keep_log(path: &Path) -> Result<()> {
    let again = path.exists();
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    let bytes = file
        .metadata()
        .with_context(|| format!("open {}", path.display()))?
        .len();
    // The recovery runs as root while adbd runs as the shell user on a
    // phone whose adbd takes no root from the recovery's properties — as
    // this phone's vivo adbd does not, its libraries holding no ro.secure
    // check at all — and the log is readable by that user too, so the
    // computer can pull it. The lines it holds are the ones the kernel
    // log holds already, which any user reads through dmesg, so this
    // gives away nothing new.
    #[cfg(target_os = "android")]
    file.set_permissions(std::fs::Permissions::from_mode(0o644))
        .with_context(|| format!("open {}", path.display()))?;
    let mut kept = Kept::new(file, bytes);
    if kept.bytes > kept.most {
        // An earlier run in this boot left a log past the cap; cut it
        // to its tail now rather than carrying it all session.
        let at = since_boot().map(|d| d.as_secs_f64()).unwrap_or(0.0);
        kept.rotate(at)?;
    }
    KEPT.set(Mutex::new(kept))
        .map_err(|_| anyhow!("the log is kept in a file already"))?;
    RUNS_AGAIN
        .set(again)
        .map_err(|_| anyhow!("the log is kept in a file already"))
}

/// Whether the recovery service runs again since the phone started, as the
/// log an earlier run of it kept tells. What that run set up in the phone's
/// drivers is as it left it, a touch controller at rest among it.
pub fn runs_again() -> bool {
    RUNS_AGAIN.get().copied().unwrap_or(false)
}

/// What every record written to the kernel log opens with: the level it
/// is written at, and whose it is.
const RECORD_OPENS: &str = "<6>skyward: ";

/// The most bytes the kernel takes in one write to its log, with what the
/// record opens with and the end of its line counted in, on the kernels
/// that take the fewest: 1024 less the 48 a kernel that names the caller
/// of each record keeps for what it puts before one. A longer write is
/// turned away whole.
const RECORD_MOST: usize = 1024 - 48;

/// Append `text` to the kernel log, where it survives until the next boot
/// and shows in `dmesg`, and to the file [`keep_log`] opened, stamped with
/// the seconds since the phone started as the kernel log stamps it. The
/// file takes the text first and whole; the kernel takes each of its lines
/// as a record of its own, and a line longer than a record as several.
pub fn kmsg(text: &str) -> Result<()> {
    let (lines, kept) = match KEPT.get() {
        Some(kept) => match since_boot() {
            Ok(at) => {
                let mut kept = kept.lock().expect("nothing panics while writing the log");
                match kept.tell(text, at.as_secs_f64()) {
                    Ok(lines) => (lines, Ok(())),
                    Err(e) => (vec![text.to_string()], Err(e)),
                }
            }
            Err(e) => (vec![text.to_string()], Err(e)),
        },
        None => (vec![text.to_string()], Ok(())),
    };
    let mut f = OpenOptions::new().write(true).open("/dev/kmsg")?;
    for line in &lines {
        for record in written(line) {
            f.write_all(record.as_bytes())?;
        }
    }
    kept
}

/// A panic, written to the kernel log and to the kept log file, where a
/// panic would otherwise kill the recovery without a word: the release
/// profile aborts on a panic, so without this the log just stops. The
/// write goes straight to the files, never through the kept log's lock,
/// so it works even where the panic happened while that lock was held.
/// Every step is best-effort and never panics itself: a hook that dies
/// while reporting a panic hides the panic it was meant to name.
pub fn panic_hook(info: &std::panic::PanicHookInfo) {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("<unnamed>");
    let location = info
        .location()
        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_else(|| "<unknown>".to_string());
    let message = if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "a panic with no message".to_string()
    };
    let text = panic_text(name, &location, &message);
    // Straight to the kernel log, bypassing the kept log's lock.
    if let Ok(mut f) = OpenOptions::new().write(true).open("/dev/kmsg") {
        for record in written(&text) {
            let _ = f.write_all(record.as_bytes());
        }
    }
    // And to the kept log file itself, so `adb pull` shows it too. The
    // file is only appended to where it already exists (keep_log opened
    // it); nothing is created here, so a panic before the log is kept
    // still leaves its line in the kernel log.
    if let Ok(mut f) = OpenOptions::new().append(true).open(LOG) {
        let at = since_boot().map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let _ = writeln!(f, "[{:>12.6}] {text}", at);
    }
}

/// What a panic says, as one line: the thread it happened on, where, and
/// the message. Pure, so the host tests can say what it looks like.
fn panic_text(thread: &str, location: &str, message: &str) -> String {
    format!("the recovery panicked on thread {thread} at {location}: {message}")
}

/// Why something done over and over last failed, as the log was last told:
/// a reading taken each second that keeps failing for one reason is told
/// of once, and again when the reason changes or after it went well.
#[derive(Debug, Default)]
pub struct ToldOnce(Option<String>);

impl ToldOnce {
    /// Nothing told yet.
    pub const fn new() -> ToldOnce {
        ToldOnce(None)
    }

    /// Take in how it went this time, `why` it failed or none where it
    /// went well: whether that is a failure the log has yet to be told of.
    pub fn untold(&mut self, why: Option<&str>) -> bool {
        let untold = why.is_some() && self.0.as_deref() != why;
        self.0 = why.map(str::to_string);
        untold
    }
}

/// What is written to the kernel log for `text`, a write for each record.
fn written(text: &str) -> Vec<String> {
    records(text, RECORD_MOST - RECORD_OPENS.len() - 1)
        .into_iter()
        .map(|record| format!("{RECORD_OPENS}{record}\n"))
        .collect()
}

/// `text` as the records the kernel log takes it in: each of its lines,
/// and a line of more than `most` bytes as several, cut where a character
/// ends. Text without a line in it is one empty record.
fn records(text: &str, most: usize) -> Vec<&str> {
    let mut records = Vec::new();
    for mut line in text.lines() {
        while line.len() > most {
            let mut end = most;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            let (record, rest) = line.split_at(end);
            records.push(record);
            line = rest;
        }
        records.push(line);
    }
    if records.is_empty() {
        records.push("");
    }
    records
}

/// How long the phone has been running, on the clock the kernel stamps its
/// log with.
#[cfg(unix)]
fn since_boot() -> Result<Duration> {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) } != 0 {
        return Err(std::io::Error::last_os_error())
            .context("read the time since the phone started");
    }
    Ok(Duration::new(t.tv_sec as u64, t.tv_nsec as u32))
}

/// Windows has no CLOCK_MONOTONIC from boot; GetTickCount64 is its answer,
/// in milliseconds. Only the log line's timestamp reads it off a desk.
#[cfg(windows)]
fn since_boot() -> Result<Duration> {
    Ok(Duration::from_millis(unsafe {
        windows_sys::Win32::System::SystemInformation::GetTickCount64()
    }))
}

/// The kernel log as `dmesg` prints it: as much of it as the kernel still
/// holds, each line without the level it was written at.
#[cfg(target_os = "android")]
pub fn kernel_log() -> Result<String> {
    const READ_ALL: libc::c_int = 3;
    const SIZE_BUFFER: libc::c_int = 10;
    let size = unsafe { libc::klogctl(SIZE_BUFFER, std::ptr::null_mut(), 0) };
    if size < 0 {
        return Err(std::io::Error::last_os_error())
            .context("ask the kernel how much log it holds");
    }
    let mut held = vec![0u8; size as usize];
    let n = unsafe { libc::klogctl(READ_ALL, held.as_mut_ptr().cast(), size) };
    if n < 0 {
        return Err(std::io::Error::last_os_error()).context("read the kernel log");
    }
    held.truncate(n as usize);
    Ok(without_levels(&String::from_utf8_lossy(&held)))
}

/// The kernel log's lines that name a firmware request, each as the kernel
/// wrote it: which files the drivers asked for, and whether they were
/// found. A chip's program that waits on a file names it there.
#[cfg(target_os = "android")]
pub fn kernel_firmware_lines() -> Result<Vec<String>> {
    Ok(firmware_requests(&kernel_log()?))
}

/// The firmware files the kernel's loader asked for, each as just the
/// name: the two lines this kernel writes when a driver asks for a file
/// by the filesystem — `Direct firmware load for <name> failed with error
/// <n>` and `firmware: requesting <name>` — are the only ones that name
/// a request. Any other line that merely mentions firmware — a driver's
/// own internals, a path, the command line — names no request. Lines
/// Skyward itself wrote are skipped, so a dump never re-dumps its own
/// output.
#[cfg(any(target_os = "android", test))]
fn firmware_requests(log: &str) -> Vec<String> {
    log.lines()
        .filter(|line| !line.contains("skyward:"))
        .filter_map(|line| {
            if let Some(rest) = line.split_once("Direct firmware load for ") {
                Some(
                    rest.1
                        .split_once(" failed")
                        .map_or(rest.1, |(name, _)| name)
                        .trim()
                        .to_string(),
                )
            } else {
                line.split_once("firmware: requesting ")
                    .map(|rest| rest.1.trim().to_string())
            }
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// The kernel log's lines from the WLAN driver and its bus, each as the
/// kernel wrote it: the driver's own progress and errors say whether it
/// is retrying, waiting, or blocked silently — the firmware lines alone
/// cannot. Lines Skyward itself wrote are skipped, so a dump never
/// re-dumps its own output.
#[cfg(target_os = "android")]
pub fn kernel_wmt_lines() -> Result<Vec<String>> {
    Ok(wmt_lines(&kernel_log()?))
}

/// The lines of `log` from the WLAN driver and its bus.
#[cfg(any(target_os = "android", test))]
fn wmt_lines(log: &str) -> Vec<String> {
    log.lines()
        .filter(|line| !line.contains("skyward:"))
        .filter(|line| {
            let lower = line.to_lowercase();
            lower.contains("wmt")
                || lower.contains("connsys")
                || lower.contains("sdio")
                || lower.contains("mt6632")
        })
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

/// Kernel log lines without the `<6>` and the like that say the level each
/// was written at.
#[cfg(any(target_os = "android", test))]
fn without_levels(log: &str) -> String {
    log.lines()
        .map(|line| {
            line.strip_prefix('<')
                .and_then(|l| l.split_once('>'))
                .map_or(line, |(_, rest)| rest)
        })
        .fold(String::with_capacity(log.len()), |mut out, line| {
            out.push_str(line);
            out.push('\n');
            out
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_log_lines_lose_their_levels() {
        let held = "<6>[    5.499346] skyward: ro.build.version.release is 16\n<3>[    6.1] dwc3 a600000.dwc3: a > b\nno level\n";
        assert_eq!(
            without_levels(held),
            "[    5.499346] skyward: ro.build.version.release is 16\n[    6.1] dwc3 a600000.dwc3: a > b\nno level\n"
        );
    }

    #[test]
    fn firmware_requests_are_the_names_the_kernel_s_loader_asked_for() {
        let held = "[    5.123456] (NULL device *): Direct firmware load for ROMv4_patch.bin failed with error -2\n[    5.124] wmt_drv: chip ready\n[   25.456] firmware: requesting WMT_SOC.cfg\n[   25.457] goodix_parse_firmware: read firmware_version SUCCESS\n[   25.458] Kernel command line: firmware_class.path=/vendor/firmware\n[   25.459] skyward: the kernel asked for firmware: ROMv4_patch.bin\n";
        assert_eq!(firmware_requests(held), ["ROMv4_patch.bin", "WMT_SOC.cfg"]);
        assert!(firmware_requests("wmt_drv: chip ready\nnothing asked for\n").is_empty());
        assert!(firmware_requests("").is_empty());
    }

    #[test]
    fn wmt_lines_are_the_driver_s_and_its_bus_s_own() {
        let held = "[    5.123456] wmt_drv: chip ready\n[    5.124] [WMT-INFO] patch download done\n[    5.125] mmc1: new high speed SDIO card at address 0001\n[    5.126] goodix_parse_firmware: read firmware_version SUCCESS\n[    5.127] skyward: the WLAN driver says: [    5.123456] wmt_drv: chip ready\n";
        assert_eq!(
            wmt_lines(held),
            [
                "[    5.123456] wmt_drv: chip ready",
                "[    5.124] [WMT-INFO] patch download done",
                "[    5.125] mmc1: new high speed SDIO card at address 0001",
            ]
        );
        assert!(wmt_lines("nothing from the driver\n").is_empty());
    }

    #[test]
    fn text_goes_to_the_kernel_log_a_record_for_each_line() {
        assert_eq!(records("erasing ended: done", 963), ["erasing ended: done"]);
        assert_eq!(
            records(
                "mkfs ended with 1:\nInfo: sector size = 4096\n\nError: device is busy\n",
                963
            ),
            [
                "mkfs ended with 1:",
                "Info: sector size = 4096",
                "",
                "Error: device is busy"
            ]
        );
        assert_eq!(
            records("", 963),
            [""],
            "a record still says that something was logged"
        );
        assert_eq!(
            written("the phone slept and woke"),
            ["<6>skyward: the phone slept and woke\n"]
        );
    }

    #[test]
    fn a_panic_is_named_with_its_thread_its_place_and_its_message() {
        assert_eq!(
            panic_text(
                "bring-up",
                "crates/skyward/src/keys.rs:217:9",
                "index out of bounds"
            ),
            "the recovery panicked on thread bring-up at crates/skyward/src/keys.rs:217:9: index out of bounds"
        );
    }

    #[test]
    fn a_line_longer_than_a_record_is_several_cut_where_a_character_ends() {
        let line = "x".repeat(2000);
        let cut = records(&line, 963);
        assert_eq!(
            cut.iter().map(|record| record.len()).collect::<Vec<_>>(),
            [963, 963, 74]
        );
        assert_eq!(cut.concat(), line);
        let exact = "y".repeat(963);
        assert_eq!(
            records(&exact, 963),
            [exact.as_str()],
            "a line a record just holds is one"
        );
        // Each of these characters takes three bytes.
        let wide = "擦除结束".repeat(3);
        let cut = records(&wide, 10);
        assert_eq!(cut, ["擦除结", "束擦除", "结束擦", "除结束"]);
        assert_eq!(cut.concat(), wide);
    }

    /// The output of a tool that makes a filesystem, as the erase page
    /// logs it when the tool fails, is longer than the kernel takes in one
    /// write, and goes in whole in writes the kernel takes.
    #[test]
    fn no_write_to_the_kernel_log_is_longer_than_the_kernel_takes() {
        let said = format!(
            "erasing ended: Format failed: /system/bin/make_f2fs ended with 1: {}\n{}",
            "Info: ".repeat(400),
            "错误：设备正忙。".repeat(200)
        );
        let writes = written(&said);
        assert!(writes.len() > 2);
        for write in &writes {
            assert!(write.len() <= RECORD_MOST, "{} bytes", write.len());
            assert!(write.starts_with(RECORD_OPENS) && write.ends_with('\n'));
        }
        let logged: String = writes
            .iter()
            .map(|write| &write[RECORD_OPENS.len()..write.len() - 1])
            .collect();
        assert_eq!(logged, said.replace('\n', ""));
    }

    #[test]
    fn a_failure_that_keeps_coming_is_told_of_once() {
        let mut told = ToldOnce::new();
        assert!(!told.untold(None), "nothing failed");
        assert!(told.untold(Some("read status: I/O error")));
        assert!(
            !told.untold(Some("read status: I/O error")),
            "the same a second later"
        );
        assert!(
            told.untold(Some("read capacity: no data")),
            "another reason"
        );
        assert!(!told.untold(None), "it went well");
        assert!(
            told.untold(Some("read capacity: no data")),
            "the same reason, after it went well in between"
        );
    }

    #[test]
    fn the_kept_log_counts_repeats_instead_of_writing_them_all() {
        let dir = std::env::temp_dir().join(format!("skyward-kept-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("recovery.log");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .unwrap();
        let mut kept = Kept::new(file, 0);
        for _ in 0..100 {
            kept.tell("the same line", 1.0).unwrap();
        }
        let told = kept.tell("a different line", 2.0).unwrap();
        assert_eq!(
            told,
            [
                "the line before repeated 80 more times and was not kept",
                "a different line"
            ]
        );
        let log = std::fs::read_to_string(&path).unwrap();
        assert_eq!(log.matches("the same line").count(), 20);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_kept_log_drops_its_head_and_keeps_its_tail() {
        let dir = std::env::temp_dir().join(format!("skyward-kept-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("recovery.log");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .unwrap();
        let mut kept = Kept::new(file, 0);
        kept.most = 4096;
        kept.tail = 1024;
        for i in 0..500 {
            kept.tell(&format!("line {i}"), i as f64).unwrap();
        }
        drop(kept);
        let log = std::fs::read_to_string(&path).unwrap();
        assert!(log.len() <= 4096 + 64, "{} bytes", log.len());
        assert!(log.contains("its head was dropped"), "{log:.200}");
        assert!(log.contains("line 499"), "the tail is kept");
        assert!(!log.contains("line 0\n"), "the head is gone");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_made_a_while_later_is_waited_for_and_one_never_made_is_said_to_be_missing() {
        let dir = std::env::temp_dir().join(format!("skyward-wait-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let late = dir.join("late");
        let (go, told) = std::sync::mpsc::channel();
        let maker = {
            let late = late.clone();
            std::thread::spawn(move || {
                told.recv().unwrap();
                std::thread::sleep(Duration::from_millis(50));
                std::fs::write(late, b"").unwrap();
            })
        };
        assert!(!late.exists());
        go.send(()).unwrap();
        wait_file(&late, Duration::from_secs(60)).unwrap();
        assert!(late.exists(), "it came back once the file was made");
        maker.join().unwrap();
        wait_file(&late, Duration::ZERO).unwrap();
        let missing = dir.join("missing");
        let began = Instant::now();
        let said = wait_file(&missing, Duration::from_millis(50))
            .unwrap_err()
            .to_string();
        assert!(
            began.elapsed() >= Duration::from_millis(50),
            "it waited as long as it was given"
        );
        assert_eq!(
            said,
            format!("{} is not there after 50 ms", missing.display())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn power_names_round_trip() {
        for (name, cmd) in [
            ("system", "reboot,"),
            ("recovery", "reboot,recovery"),
            ("fastboot", "reboot,fastboot"),
            ("bootloader", "reboot,bootloader"),
            ("edl", "reboot,edl"),
            ("off", "shutdown,"),
        ] {
            assert_eq!(Power::parse(name).unwrap().command(), cmd);
        }
        assert_eq!(Power::parse("download"), None);
    }

    #[test]
    fn a_property_says_yes_or_no_in_the_words_android_takes() {
        for yes in ["1", "y", "yes", "on", "true"] {
            assert_eq!(yes_or_no(Some(yes)), Some(true), "{yes}");
        }
        for no in ["0", "n", "no", "off", "false"] {
            assert_eq!(yes_or_no(Some(no)), Some(false), "{no}");
        }
        assert_eq!(
            yes_or_no(Some("True")),
            None,
            "the words are read as written"
        );
        assert_eq!(yes_or_no(Some("")), None);
        assert_eq!(yes_or_no(None), None);
    }
}
