use crate::backup;
use crate::decrypt::{self, Decryptor};
use crate::filework;
use crate::haptics::Haptics;
use crate::input::{Event, Inputs, monotonic_ms};
use crate::merge;
use crate::partwork;
use crate::pty;
use crate::readings::{Reading, Readings};
use crate::relabel;
use crate::secure;
use crate::services;
use crate::settings;
use crate::stored;
use crate::systems;
use crate::updates;
use crate::wipe::{self, Eraser, Measurer, Step};
use crate::wlan;
use anyhow::{Context, Result, anyhow, ensure};
use skyward_block::fsck::Fixed;
use skyward_block::usb::{self, Drive};
use skyward_block::{fstab, mount, probe};
use skyward_config::{DeviceConfig, Service};
use skyward_crypto::data::{Closed, Opened};
use skyward_crypto::refused::Refused;
use skyward_files::Ownership;
use skyward_install::asked::{self, Needs};
use skyward_install::{Detach, Installer, Options};
use skyward_net::download::{self, Failure};
use skyward_net::http::Servers;
use skyward_net::release::{Installed, Release, Unanswered};
use skyward_net::saved::SavedNetworks;
use skyward_net::wlan::{Power as WlanPower, Stage as Joining, Wlan};
use skyward_sys::Power;
use skyward_sys::bcb::{self, Keeps, REFORMATS, Work};
use skyward_sys::control::{Control, Request};
use skyward_sys::sleep::{Sleeper, Slept};
use skyward_sys::uevent;
use skyward_systems::Who;
use skyward_ui::app::{
    App, Asked, BackupAt, BackupEnd, BackupEntry, BackupRefusal, ClashChoice, DATA_OPENING,
    DATA_PARTITION, DECRYPT_FIRST, DOWNLOADS, Data, DownloadEnd, Effect, EraseStop, FileKind,
    FileOp, FileRow, FileTask, FolderRefused, FsAction, FsRow, Have, Held, INSTALL_UNFINISHED,
    ItemEnd, ItemState, JobEnd, Keep, Keys, LeftOut, LeftOutWhy, Log, LogSources, Missing,
    MountFailure, MusicSong, NotUnlocked, Part, PartKind, PartStop, Place, RenameRefused, Screen,
    Shot, SkywardEnd, SkywardStage, Target, Touch, USB_DRIVE, UsbDrive, UsbLink, Wipe,
};
use skyward_ui::fmt::TimeZone;
use skyward_ui::settings::{Keeper, Kept};
use skyward_ui::surface::kms::KmsSurface;
use skyward_ui::{Canvas, Fonts, Lang, Surface};
use skyward_vab::{Merge, Standing};
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long init may take to hand the USB port to another function: the
/// program behind the new one has to start and get ready first.
const USB_TIMEOUT: Duration = Duration::from_secs(5);

/// How many times file transfer is started again after its service
/// ends, or does not start, before its switch is turned off and says
/// why. One ending must not turn the switch off by itself: the switch
/// is kept between starts, so a service that died once — on PD2031 a
/// transfer the gadget refused, 2026-12-13 — left file transfer off
/// at every start after, with the computer finding adb alone and
/// nothing in the log to say the switch, not the port, was why.
const TRANSFER_RESTARTS: u8 = 3;
/// How long after an ending file transfer is started again.
const TRANSFER_RETRY: Duration = Duration::from_secs(2);
/// A service that has run this long has settled; a later ending is a
/// new fault, with restarts of its own.
const TRANSFER_SETTLED: Duration = Duration::from_secs(60);

/// How long the page shows that the work the system asked for is done
/// before the phone starts the system or powers off.
const LEAVE_AFTER_MS: u64 = 1500;

/// How long after the screen starts a touch panel may still come up; with
/// none by then, the pages are worked with the keys, their light shown.
const TOUCH_WAIT: Duration = Duration::from_secs(5);

// A dark panel rests in its low-power mode and stops there: it is not
// turned off after a while, as it once was. Turning the display off leaves
// a full modeset between a key press and the frame that answers it, and a
// display come back from a suspend can refuse that commit — which the pages
// took as the end of the recovery, leaving a dark panel that no key lit
// again. Resting costs a little power and lights in 13 ms.

/// Where logs saved to the temporary folder go, in the recovery service's
/// own folder, and where in internal storage the others do.
const TMP_LOGS: &str = "/skyward/run/logs";
const STORAGE_LOGS: &str = "Skyward/logs";

/// The folder of internal storage the system saves its own screenshots in,
/// which the gallery shows as its screenshots, and where in the recovery
/// service's own folder a screenshot waits for internal storage to open.
const SCREENSHOTS: &str = "DCIM/Screenshots";
const HELD_SCREENSHOTS: &str = "/skyward/run/screenshots";

/// The panel backlight: its brightness file, the raw level at the top of
/// the slider, and the raw level last written; at first the one the
/// bootloader left. Where the phone exposes no backlight node at all, the
/// recovery runs without one and leaves the brightness as the bootloader
/// left it, rather than failing to start over brightness control.
struct Backlight {
    path: PathBuf,
    /// The raw level at the top of the slider: the panel's normal maximum.
    top: u32,
    /// The raw level last written; at first the one the bootloader left.
    level: u32,
}

impl Backlight {
    fn open() -> Result<Option<Self>> {
        let Some((dir, whole_range)) = skyward_sys::backlight::locate(Path::new("/sys")) else {
            return Ok(None);
        };
        let read = |name: &str| -> Result<u32> {
            fs::read_to_string(dir.join(name))
                .with_context(|| format!("read {}/{name}", dir.display()))?
                .trim()
                .parse()
                .with_context(|| format!("parse {name}"))
        };
        let max = read("max_brightness")?;
        // A leds-class backlight has no device-tree normal maximum to scale
        // by: its whole range is its normal maximum. A class device scales
        // by the device tree's; without one to read, the whole range stands
        // rather than failing the recovery over brightness.
        let top = if whole_range {
            max
        } else {
            normal_max(max).unwrap_or(max)
        };
        let level = read("brightness")?;
        Ok(Some(Backlight {
            path: dir.join("brightness"),
            top,
            level,
        }))
    }

    /// Light the panel at `level` of its normal maximum, or turn it off
    /// with `None`. The file is written only when the raw level changes.
    pub(crate) fn show(&mut self, level: Option<f32>) -> Result<()> {
        let raw = level.map_or(0, |v| {
            ((v.clamp(0.0, 1.0) * self.top as f32).round() as u32).max(1)
        });
        if raw != self.level {
            fs::write(&self.path, raw.to_string())
                .with_context(|| format!("write {}", self.path.display()))?;
            eprintln!("backlight {raw}");
            self.level = raw;
        }
        Ok(())
    }
}

/// How a panel's node in the device tree may give its normal maximum: the
/// property holding it, and the one holding the whole range on the same
/// scale. The 13 Ultra's panel gives both on a finer scale of its own that
/// spans the same light as the backlight's range; the 17 Ultra's gives them
/// on the backlight's own scale. The panels of the Xiaomi 13 and 15, of the
/// 14 and the K80 series and one of the K90's give it only as the level
/// their factory tests drive the panel to, on the backlight's own scale:
/// the 13 Ultra's panels give that level as well, and it comes to the same
/// half of their range as the normal maximum they give.
const NORMAL_MAX: [(&str, &str); 3] = [
    ("mi,normal-max-brightness-clone", "mi,max-brightness-clone"),
    ("mi,max-brightness-normal", "qcom,mdss-dsi-bl-max-level"),
    ("mi,mdss-dsi-fac-bl-max-level", "qcom,mdss-dsi-bl-max-level"),
];

/// The raw backlight level, out of `max`, at the panel's normal maximum.
/// Above it the panel runs in high brightness mode, which the stock system
/// keeps for strong sunlight and its slider does not reach. The panel the
/// display driver booted with gives that maximum in the device tree.
fn normal_max(max: u32) -> Result<u32> {
    let param = "/sys/module/msm_drm/parameters/dsi_display0";
    let boot = fs::read_to_string(param).with_context(|| format!("read {param}"))?;
    // The panel's node, then its configuration after a colon, as in
    // "qcom,mdss_dsi_m1_42_02_0a_dsc_cmd:"; the driver takes no name
    // without the colon either.
    let (name, _) = boot
        .trim()
        .split_once(':')
        .with_context(|| format!("{param} names no panel: {boot:?}"))?;
    let soc = Path::new("/proc/device-tree/soc");
    let node = fs::read_dir(soc)
        .with_context(|| format!("read {}", soc.display()))?
        .map(|e| e.map(|e| e.path().join(name)))
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .find(|p| p.is_dir())
        .ok_or_else(|| anyhow!("panel {name} is not in the device tree"))?;
    let cell = |prop: &str| -> Result<u32> {
        let path = node.join(prop);
        let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        let cell: [u8; 4] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("{} is not one cell", path.display()))?;
        Ok(u32::from_be_bytes(cell))
    };
    let (normal, full) = NORMAL_MAX
        .iter()
        .find(|(normal, _)| node.join(normal).exists())
        .with_context(|| {
            format!("panel {name} gives its normal maximum as none of {NORMAL_MAX:?}")
        })?;
    let (normal, full) = (cell(normal)?, cell(full)?);
    ensure!(
        normal > 0 && normal <= full,
        "panel {name}: normal maximum {normal} out of {full}"
    );
    Ok((f64::from(max) * f64::from(normal) / f64::from(full)).round() as u32)
}

/// Leave recovery for the chosen target.
///
/// The system does not carry out its own power operation. Writing
/// `sys.powerctl` tears the phone down around this process, so nothing would
/// be left to report a clean exit — and the log would end wherever the write
/// happened to stop. Instead: keep the log, say where to go — in the folder,
/// or down the pipe the parent left when the folder will not take it — and
/// exit cleanly. The parent, which is still running, reads the word and does
/// the power operation.
///
/// A folder and a pipe that both refuse the word are not the end either. The
/// process hands itself to the service, which takes the phone down from its
/// own code exactly as `skyward reboot` asks it to. That costs the pages —
/// there is no coming back from an exec — so it is the last thing tried,
/// after the two cheaper ways of saying the same word. Only when even that
/// will not start does the page say so and the phone stay.
fn power(target: Target) -> Result<()> {
    let power = match target {
        Target::System => Power::System,
        Target::Recovery => Power::Recovery,
        Target::Fastboot => Power::Fastboot,
        Target::Bootloader => Power::Bootloader,
        Target::Edl => Power::Edl,
        Target::PowerOff => Power::Off,
        // The power menu lists a suspend for the shape of the menu; nothing
        // asks to leave for it, and there is nowhere to leave to. Staying
        // put is the honest answer, and better than a wrong reboot.
        Target::Suspend => return Ok(()),
    };
    // Keeping the log is best effort: a log that cannot be kept is no reason
    // to stay in recovery, and no reason to fail the note either.
    skyward_sys::leave::keep_logs();
    // The note, the pipe, and then the kept log taken back so the note has
    // room to be written again: the log is what filled the folder in the first
    // place, and taking it back costs the log rather than the pages.
    match skyward_sys::leave::ask_with_room(power) {
        Ok(()) => {
            let _ = skyward_sys::kmsg(&format!(
                "the system leaves for {}; code 0",
                skyward_sys::leave::name(power)
            ));
            std::process::exit(0)
        }
        // Neither the folder nor the pipe took the word, with the log gone or
        // with nothing to take, which is what a memory filesystem that went
        // read-only looks like. The service is still the one program allowed to
        // take the phone down, so this process becomes it — the same hand-over
        // a shell asks for with `skyward reboot <target>`, and one that needs no
        // file at all. The pages go with the exec, which is why this is the last
        // resort: the alternative is a phone with no way to leave but the power
        // key.
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!(
                "the word to leave for {} could not be said: {e:#}; handing the power operation to the service",
                skyward_sys::leave::name(power)
            ));
            crate::hand_to_service(power)
        }
    }
}

/// File transfer: the service offering internal storage to a computer over
/// USB, whether it offers the storage now, and the zone it tells the times
/// of files in.
struct Transfer {
    service: skyward_mtp::Service,
    offered: bool,
    zone: TimeZone,
    started: Instant,
}

impl Transfer {
    /// Serve file transfer; the port offers it from when it next rests.
    fn start(
        cfg: &DeviceConfig,
        info: &skyward_info::DeviceInfo,
        zone: &TimeZone,
    ) -> Result<Transfer> {
        let device = skyward_mtp::Device {
            manufacturer: cfg.device.brand.clone(),
            model: info.model.clone(),
            version: format!("Skyward-Extra {}", skyward_info::SWEX_VERSION),
            serial: skyward_sys::prop("ro.serialno").unwrap_or_default(),
            name: info.model.clone(),
            battery: Box::new(|| skyward_info::battery_now().ok().flatten().map(|b| b.level)),
        };
        let service = skyward_mtp::Service::start(device, zone.clone())?;
        skyward_sys::usb::set_mtp(true);
        Ok(Transfer {
            service,
            offered: false,
            zone: zone.clone(),
            started: Instant::now(),
        })
    }

    /// Offer internal storage, named for the computer in `lang`, or take it
    /// back. Once this returns, nothing the computer had under way in it
    /// goes on.
    fn offer(&mut self, offer: bool, lang: Lang) -> Result<()> {
        if offer != self.offered {
            let description = skyward_ui::fmt::storage_name(lang).into();
            let storage = offer.then(|| skyward_mtp::Storage {
                top: PathBuf::from(skyward_crypto::data::SDCARD),
                description,
            });
            self.service.offer(storage)?;
            self.offered = offer;
        }
        Ok(())
    }

    /// Stop serving: a port at rest goes to what it offers without file
    /// transfer first.
    fn stop(self, rests: bool) -> Result<()> {
        skyward_sys::usb::set_mtp(false);
        let switched = if rests {
            skyward_sys::usb::come_to_rest(USB_TIMEOUT)
        } else {
            Ok(())
        };
        let stopped = self.service.stop();
        switched.and(stopped)
    }
}

/// What work on the USB port, done away from the pages, tells when it
/// ends. Turning file transfer or adb on or off waits on init handing
/// the port over and on the MTP thread stopping, either of which can
/// take seconds — or, for a thread the kernel holds, not end at all.
/// None of that may freeze the pages (PD2031, 2026-12-23: turning file
/// transfer off stuck), so the switch only asks, and the answer is
/// taken in when it comes.
enum PortDone {
    /// File transfer started, or why not; and why the port did not take
    /// it, where it started but the port would not go over.
    Started(Result<Transfer, String>, Option<String>),
    /// File transfer stopped; why not cleanly, where it did not, and
    /// whether the switch asked for the stop — only then is an unclean
    /// stop told as file transfer left on.
    Stopped(Option<String>, bool),
    /// The port went to rest; why not, where it did not.
    Rested(Option<String>),
}

/// Take internal storage back from file transfer, if it is on, before work
/// that erases or rewrites the data partition, or installs; whether that
/// work can start, which the page is told otherwise.
fn withhold(transfer: &mut Option<Transfer>, app: &mut App, now: u64) -> Result<bool> {
    let Some(t) = transfer else { return Ok(true) };
    match t.offer(false, app.state.lang) {
        Ok(()) => Ok(true),
        Err(e) => {
            skyward_sys::kmsg(&format!("file transfer kept internal storage: {e:#}"))?;
            app.report(
                &skyward_ui::fmt::transfer_kept(app.state.lang, &format!("{e:#}")),
                now,
            );
            Ok(false)
        }
    }
}

/// Whether the phone's fastbootd runs, as init tells it, and how far a
/// computer has the port, as the USB controller tells it.
fn fastboot_status() -> Result<(bool, UsbLink)> {
    let running = skyward_sys::prop("init.svc.fastbootd").as_deref() == Some("running");
    Ok((running, usb_link()?))
}

/// One line naming every layer between the computer and fastbootd, as
/// init, the gadget and the controller each tell it. fastbootd dropped
/// off the bus after a while on PD2031 (2026-12-13) with nothing in the
/// log to say which layer went first: the daemon dying, the gadget
/// unbinding, the controller suspending and the port being switched
/// away all look the same from the computer. Logged at entry and on
/// every change while fastboot holds the port, the first line that
/// differs from the one before names the layer that dropped.
fn fastboot_snapshot() -> String {
    let prop = |name: &str| skyward_sys::prop(name).unwrap_or_else(|| "-".into());
    let controller = prop("sys.usb.controller");
    let read = |path: String| {
        fs::read_to_string(&path)
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "-".into())
    };
    let udc = format!("/sys/class/udc/{controller}");
    let f1 = fs::read_link("/config/usb_gadget/g1/configs/b.1/f1")
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        })
        .unwrap_or_else(|_| "-".into());
    format!(
        "fastbootd={} boot-hal={} health-hal={} config={} state={} ffs.ready={} \
         gadget-udc={} f1={f1} udc-state={} power/control={} runtime={} autosuspend_ms={}",
        prop("init.svc.fastbootd"),
        prop("init.svc.vendor.boot-hal-1-0"),
        prop("init.svc.health-hal-2-0"),
        prop("sys.usb.config"),
        prop("sys.usb.state"),
        prop("sys.usb.ffs.ready"),
        read("/config/usb_gadget/g1/UDC".into()),
        read(format!("{udc}/state")),
        read(format!("{udc}/device/power/control")),
        read(format!("{udc}/device/power/runtime_status")),
        read(format!("{udc}/device/power/autosuspend_delay_ms")),
    )
}

/// Light the panel, as on a cable going in or out, when the battery as it
/// `was` and as it `is` disagree on whether a charger or a computer powers
/// the phone.
fn plug(
    app: &mut App,
    was: &Option<skyward_info::Battery>,
    is: &Option<skyward_info::Battery>,
    now: u64,
) -> Result<()> {
    let plugged = |b: &Option<skyward_info::Battery>| b.as_ref().is_some_and(|b| b.plugged);
    if plugged(was) != plugged(is) {
        skyward_sys::kmsg(if plugged(is) {
            "a charger or a computer powers the phone"
        } else {
            "the phone runs on its battery"
        })?;
        app.plugged(now, plugged(is));
    }
    Ok(())
}

/// The phone's readings that could not be taken, and why the log was last
/// told each could not: the battery's, read each second, and all the
/// phone's details, read less often and after what changes them.
#[derive(Default)]
struct Untaken {
    battery: skyward_sys::ToldOnce,
    details: skyward_sys::ToldOnce,
}

/// Take in how reading `what` went, `why` it failed where it did. A reading
/// that cannot be taken leaves the pages with the one they have, and what
/// is under way goes on; the log is told why, once for as long as the
/// reason stays the same.
fn untaken(
    told: &mut skyward_sys::ToldOnce,
    what: &str,
    why: Option<&anyhow::Error>,
) -> Result<()> {
    let why = why.map(|e| format!("{e:#}"));
    if told.untold(why.as_deref()) {
        skyward_sys::kmsg(&format!(
            "{what} could not be read, and the pages keep what they have: {}",
            why.unwrap_or_default()
        ))?;
    }
    Ok(())
}

/// Where a picture of the owner's own chosen for a wallpaper is kept, on
/// /metadata: it survives a restart and needs no decryption to be read,
/// like the settings file that names it.
const CUSTOM_WALLPAPERS: &str = "/metadata/skyward/wallpapers";

/// The file a custom wallpaper for `desk` (the desktop) or the lock screen
/// is kept in.
fn custom_wallpaper_path(desk: bool) -> String {
    format!(
        "{CUSTOM_WALLPAPERS}/custom-{}.png",
        if desk { "desk" } else { "lock" }
    )
}

/// The picture the desktop or the lock is drawn on, by the key the
/// personalization page chose: the ramdisk keeps each under its own name
/// in the wallpapers' folder, and the key `custom` reads a picture of the
/// owner's own from /metadata instead. A picture that is missing or will
/// not decode leaves the caller with none, rather than keeping the pages
/// from coming up; the caller decides what stands in for it. A custom
/// picture that is no longer there falls back to the built-in `default_key`
/// for that place, so the desk is never bare after /metadata is wiped.
fn wallpaper(desk: bool, key: &str, default_key: &str) -> Option<Canvas> {
    let custom = key == skyward_ui::app::CUSTOM_WALLPAPER_KEY;
    let path = if custom {
        custom_wallpaper_path(desk)
    } else {
        format!("/{}/{key}.png", skyward_config::ramdisk::WALLPAPERS)
    };
    let bytes = if custom {
        match stored::read_bytes(&path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                let _ = skyward_sys::kmsg(&format!(
                    "wallpaper {path} is not there, falling back to the built-in default"
                ));
                if default_key == key {
                    return None;
                }
                return wallpaper(desk, default_key, default_key);
            }
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!("wallpaper {path} is not drawn: {e:#}"));
                return None;
            }
        }
    } else {
        std::fs::read(&path).ok()?
    };
    match Canvas::from_png(&bytes) {
        Ok(picture) => Some(picture),
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!("wallpaper {path} is not drawn: {e:#}"));
            None
        }
    }
}

/// The wallpapers' names, as the「个性化选项」page shows them: a ramdisk
/// without the names file leaves every name empty, which the page falls
/// back from.
fn wallpaper_names() -> skyward_config::WallpaperNames {
    skyward_config::WallpaperNames::load(format!("/{}", skyward_config::ramdisk::WALLPAPERS_NAMES))
}

/// The names of the ring and of the notification, as the「个性化选项」page
/// shows them: a ramdisk without the names file leaves every name empty,
/// which the page falls back from to the file name.
fn sound_names() -> skyward_config::SoundNames {
    skyward_config::SoundNames::load(format!("/{}", skyward_config::ramdisk::SFX_NAMES))
}

/// Read all the phone's details anew into `info`, which keeps what it has
/// where they cannot be read. Read, the pages have them, where they came
/// up without.
fn read_details(
    cfg: &DeviceConfig,
    info: &mut skyward_info::DeviceInfo,
    told: &mut skyward_sys::ToldOnce,
    app: &mut App,
) -> Result<()> {
    let read = skyward_info::collect(cfg);
    untaken(told, "the phone's details", read.as_ref().err())?;
    if let Ok(read) = read {
        *info = read;
        app.came(Missing::Details);
    }
    Ok(())
}

/// How far a computer has the USB port, as the port's controller tells.
fn usb_link() -> Result<UsbLink> {
    let controller =
        skyward_sys::prop("sys.usb.controller").context("init names no USB controller")?;
    let path = Path::new("/sys/class/udc").join(controller).join("state");
    let state = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    Ok(match state.trim() {
        "configured" => UsbLink::Connected,
        "not attached" => UsbLink::Unplugged,
        _ => UsbLink::Connecting,
    })
}

/// What a request from misc shows on the pages that answer it.
fn asked(request: &bcb::Request) -> Asked {
    Asked {
        reason: request.reason.clone(),
        shutdown_after: request.shutdown_after,
        unhandled: match &request.work {
            Work::Unsupported(what) => Some(what.clone()),
            _ => None,
        },
    }
}

/// Read a folder for the file manager, as it is now.
fn list(app: &mut App, folder: String) -> Result<()> {
    let files = read_folder(Path::new(&folder)).map_err(|e| format!("{e:#}"));
    app.set_files(folder, files, unix_now()?);
    Ok(())
}

/// Read a folder of `place` to choose a file to install in, as it is now;
/// `folder` is its path from the place's top.
fn list_place(app: &mut App, place: Place, folder: String) -> Result<()> {
    let files = read_folder(&in_place(place, &folder)).map_err(|e| format!("{e:#}"));
    app.set_place(place, folder, files, unix_now()?);
    Ok(())
}

/// Where `path`, from the top of `place`, is: internal storage is the
/// owner's shared storage, where the data partition shows it.
fn in_place(place: Place, path: &str) -> PathBuf {
    let top = match place {
        Place::Storage => Path::new(skyward_crypto::data::SDCARD),
        Place::UsbDrive => Path::new(USB_DRIVE),
    };
    if path.is_empty() {
        top.to_path_buf()
    } else {
        top.join(path)
    }
}

/// The program that reads what logd keeps of what programs log.
const LOGCAT: &str = "/system/bin/logcat";

/// The folder of an export that the records the kernel kept across the
/// last restart go in, each under its own name.
const KEPT_RECORDS: &str = "pstore";

/// Which of the logs that are not always there the phone has now: the
/// programs' own while logd runs for logcat to read, and the records the
/// kernel kept across the last restart.
fn log_sources() -> Result<LogSources> {
    let system = skyward_sys::prop("init.svc.logd").as_deref() == Some("running")
        && Path::new(LOGCAT).exists();
    Ok(LogSources {
        system,
        kept: kept_records()?.len(),
    })
}

/// The records the kernel kept across the last restart, pstore mounted
/// where it shows them if it is not yet: read-only, so that nothing done
/// there erases one. None on a kernel that keeps none.
fn kept_records() -> Result<Vec<PathBuf>> {
    // Mounted read-only at startup (pstore::mount_early); this retries
    // where that failed, and a failure here is the export's error to
    // show, never a silent zero records.
    crate::pstore::ensure()
}

/// What the phone's own programs logged since this start, as logcat prints
/// it: each line with its date and the zone its time is in.
fn logcat() -> Result<Vec<u8>> {
    let out = std::process::Command::new(LOGCAT)
        .args([
            "-d",
            "-b",
            "main,system,crash",
            "-v",
            "threadtime",
            "-v",
            "year",
            "-v",
            "zone",
        ])
        .output()
        .with_context(|| format!("run {LOGCAT}"))?;
    ensure!(
        out.status.success(),
        "{LOGCAT} ended with {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(out.stdout)
}

/// Save `logs` into a folder of their own in `into`, named by when they
/// were saved in the zone the settings chose: the recovery's own, with
/// what update_engine wrote while it last installed an update and what the
/// last install script wrote; the kernel's; what the phone's own programs
/// logged; and the records the kernel kept across the last restart. With
/// them goes `device`, what is known of the phone. Each file is owned as a
/// copy into the folder would be. Gives the folder.
///
/// This is slow work — logcat waits on logd, and every file is synced to
/// storage before the next — so it runs on the export thread, never the
/// pages'; `progress` is told each step done of the steps there are, the
/// phone's details and then each log, as it goes.
fn export_logs(
    logs: &[Log],
    device: &str,
    into: &Path,
    zone: &TimeZone,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<PathBuf> {
    let total = logs.len() + 1;
    let mut done = 0;
    let mut step = |progress: &mut dyn FnMut(usize, usize)| {
        done += 1;
        progress(done, total);
    };
    let there = into
        .ancestors()
        .find(|p| p.exists())
        .context("the root is always there")?;
    let ownership = ownership(there)?;
    let folder = into.join(skyward_ui::fmt::stamp(unix_now()?, zone));
    skyward_files::make_folders(&folder, ownership)?;
    let save = |name: &Path, contents: &[u8]| -> Result<()> {
        let path = folder.join(name);
        let mut file = skyward_files::make_file(&path, ownership)?;
        file.write_all(contents)
            .with_context(|| format!("write {}", path.display()))?;
        file.sync_all()
            .with_context(|| format!("write {}", path.display()))
    };
    save(Path::new("device.txt"), device.as_bytes())?;
    step(progress);
    for log in logs {
        match log {
            Log::Recovery => {
                save(
                    Path::new("recovery.log"),
                    &fs::read(skyward_sys::LOG)
                        .with_context(|| format!("read {}", skyward_sys::LOG))?,
                )?;
                for (name, path) in [
                    ("asmoday.log", skyward_sys::ASMODAY_LOG),
                    ("update_engine.log", skyward_install::ENGINE_LOG),
                    ("install-script.log", skyward_install::SCRIPT_LOG),
                ] {
                    match fs::read(path) {
                        Ok(log) => save(Path::new(name), &log)?,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e).with_context(|| format!("read {path}")),
                    }
                }
            }
            Log::Kernel => save(
                Path::new("kernel.log"),
                skyward_sys::kernel_log()?.as_bytes(),
            )?,
            Log::System => save(Path::new("logcat.log"), &logcat()?)?,
            Log::LastStart => {
                let records = kept_records()?;
                if !records.is_empty() {
                    skyward_files::make_folders(&folder.join(KEPT_RECORDS), ownership)?;
                }
                for record in records {
                    let name = record.file_name().context("a record has a name")?;
                    let kept =
                        fs::read(&record).with_context(|| format!("read {}", record.display()))?;
                    save(&Path::new(KEPT_RECORDS).join(name), &kept)?;
                }
            }
        }
        step(progress);
    }
    Ok(folder)
}

/// What the thread exporting the logs tells the pages: how far it has
/// come, and how it ended — the folder made, or why none was.
enum LogExportEvent {
    Progress(usize, usize),
    Ended(Result<PathBuf, String>),
}

/// Start `work`, an export of the logs, on a thread of its own, so the
/// pages neither wait on logcat nor on each file's sync to storage.
/// What it tells comes back as events for the loop to take.
fn start_log_export(
    work: impl FnOnce(&mut dyn FnMut(usize, usize)) -> Result<PathBuf> + Send + 'static,
) -> Result<skyward_sys::worker::Worker<LogExportEvent>> {
    skyward_sys::worker::Worker::start("logs", move |tell| {
        let told = tell.clone();
        let mut progress = move |done, total| {
            told.tell(LogExportEvent::Progress(done, total));
        };
        let ended = work(&mut progress).map_err(|e| format!("{e:#}"));
        tell.tell(LogExportEvent::Ended(ended));
    })
}

/// Save `frame`, what the panel shows, as a picture named for when it was
/// taken: into the gallery's screenshots where internal storage is open, as
/// `storage` says, and otherwise into the recovery's own memory until it
/// opens. Each is made as the system makes what it saves there.
fn save_screenshot(frame: &Canvas, storage: bool, zone: &TimeZone) -> Result<Shot> {
    let (folder, shot) = match storage {
        true => (
            Path::new(skyward_crypto::data::SDCARD).join(SCREENSHOTS),
            Shot::Album,
        ),
        false => (PathBuf::from(HELD_SCREENSHOTS), Shot::Held),
    };
    let there = folder
        .ancestors()
        .find(|p| p.exists())
        .context("the root is always there")?;
    let ownership = ownership(there)?;
    skyward_files::make_folders(&folder, ownership)?;
    let path = folder.join(skyward_ui::fmt::screenshot_name(unix_ms_now()?, zone));
    let file = skyward_files::make_file(&path, ownership)?;
    let mut out = std::io::BufWriter::new(&file);
    frame
        .write_png(&mut out)
        .with_context(|| format!("write {}", path.display()))?;
    out.flush()
        .with_context(|| format!("write {}", path.display()))?;
    drop(out);
    file.sync_all()
        .with_context(|| format!("write {}", path.display()))?;
    skyward_sys::kmsg(&format!("screenshot saved as {}", path.display()))?;
    Ok(shot)
}

/// Move the screenshots held while internal storage was closed into the
/// gallery's, now that it is open: each keeps its name, and is made there
/// as the system makes what it saves.
fn keep_held_screenshots() -> Result<()> {
    let held = Path::new(HELD_SCREENSHOTS);
    let shots = match fs::read_dir(held) {
        Ok(entries) => entries
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()
            .with_context(|| format!("read {}", held.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("read {}", held.display())),
    };
    if shots.is_empty() {
        return Ok(());
    }
    let album = Path::new(skyward_crypto::data::SDCARD).join(SCREENSHOTS);
    let there = album
        .ancestors()
        .find(|p| p.exists())
        .context("the root is always there")?;
    let ownership = ownership(there)?;
    skyward_files::make_folders(&album, ownership)?;
    let stop = std::sync::atomic::AtomicBool::new(false);
    skyward_files::move_into(
        &shots,
        &album,
        skyward_files::Clash::KeepBoth,
        ownership,
        &stop,
        &mut |_| {},
    )?;
    skyward_sys::kmsg(&format!(
        "{} screenshots held in {} moved into {}",
        shots.len(),
        held.display(),
        album.display()
    ))
}

/// The folder backups go in and are found in, in `place`.
fn backups_in(place: Place) -> PathBuf {
    in_place(place, skyward_backup::FOLDER)
}

/// The backups in `place`: each folder in its backups folder, with what its
/// manifest records or why that cannot be read. A place with no backups
/// folder has none.
fn backups_at(place: Place) -> Result<Vec<BackupEntry>> {
    let folder = backups_in(place);
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("read {}", folder.display())),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("read {}", folder.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.')
            || !entry
                .file_type()
                .with_context(|| format!("look at {}", entry.path().display()))?
                .is_dir()
        {
            continue;
        }
        let held = skyward_backup::Manifest::read(&entry.path())
            .map(|m| held(&m))
            .map_err(|e| format!("{e:#}"));
        found.push(BackupEntry { place, name, held });
    }
    Ok(found)
}

/// What a backup's manifest records, as the pages show it.
fn held(m: &skyward_backup::Manifest) -> Held {
    Held {
        made: m.made,
        name: m.name.as_deref().and_then(skyward_backup::label),
        note: m.note.as_deref().and_then(skyward_backup::label),
        size: m.size(),
        parts: m.parts(),
        device: m.device.clone(),
        system: m.system.clone(),
        slot: skyward_vab::Slot::from_suffix(&m.slot),
        left_out: left_out(backup::unread(m)),
    }
}

/// Look for backups in the places asked, the restore page showing what is
/// found and saying why a place could not be looked in.
fn find_backups(app: &mut App, storage: bool, usb: bool, now: u64) {
    let mut found = Vec::new();
    for (place, look) in [(Place::Storage, storage), (Place::UsbDrive, usb)] {
        if look {
            match backups_at(place) {
                Ok(mut there) => found.append(&mut there),
                Err(e) => app.report(&format!("{e:#}"), now),
            }
        }
    }
    app.set_backups(found);
}

/// Change the backups kept in `place` as `change` does; a USB drive, shown
/// read-only, is made writable for it and read-only again after.
fn change_backups(place: Place, change: impl FnOnce() -> Result<()>) -> Result<()> {
    let drive = Path::new(USB_DRIVE);
    if place == Place::UsbDrive {
        skyward_block::mount::remount_writable(drive, true)?;
    }
    let changed = change();
    if place == Place::UsbDrive {
        let read_only = skyward_block::mount::remount_writable(drive, false);
        changed?;
        return read_only;
    }
    changed
}

/// Delete the backup in `folder` of `place`.
fn delete_backup(place: Place, folder: &Path) -> Result<()> {
    change_backups(place, || {
        fs::remove_dir_all(folder).with_context(|| format!("delete {}", folder.display()))
    })
}

/// Call the backup in `folder` of `place` `name` and note `note` of it,
/// either none for a backup with none. Its folder keeps its name.
fn name_backup(place: Place, folder: &Path, name: Option<&str>, note: Option<&str>) -> Result<()> {
    change_backups(place, || {
        let manifest = skyward_backup::Manifest::call(folder, name, note)?;
        skyward_sys::kmsg(&format!(
            "the backup in {} is called {:?}, with the note {:?}",
            folder.display(),
            manifest.name,
            manifest.note
        ))
    })
}

/// What a backup left out as it did not read, as the pages tell it.
fn left_out(unread: Vec<skyward_backup::archive::Unread>) -> Vec<LeftOut> {
    use skyward_backup::archive::Why;
    let why = |u: &skyward_backup::archive::Unread| match u.why {
        Why::NoKey => LeftOutWhy::NoKey,
        Why::Changed => LeftOutWhy::Changed,
        Why::Failed => LeftOutWhy::Failed(u.said.clone().unwrap_or_default()),
    };
    unread
        .iter()
        .map(|u| LeftOut {
            path: u.path.clone(),
            why: why(u),
        })
        .collect()
}

/// How backing up or restoring ended, as its page tells it.
fn backup_end(end: backup::End) -> BackupEnd {
    match end {
        backup::End::Saved { folder, unread } => BackupEnd::Saved {
            name: folder
                .file_name()
                .expect("a backup's folder has a name")
                .to_string_lossy()
                .into_owned(),
            left_out: left_out(unread),
        },
        backup::End::Restored { unmade } => BackupEnd::Restored {
            unmade: unmade.iter().map(|p| p.display().to_string()).collect(),
        },
        backup::End::Stopped => BackupEnd::Stopped,
        backup::End::Refused(refusal) => BackupEnd::Refused(match refusal {
            backup::Refusal::Room { needed, free } => BackupRefusal::Room { needed, free },
            backup::Refusal::Update(state) => BackupRefusal::Update(state),
            backup::Refusal::OtherPhone(device) => BackupRefusal::OtherPhone(device),
            backup::Refusal::Resized(name) => BackupRefusal::Resized(name),
            backup::Refusal::OlderAndroid { was, now } => BackupRefusal::OlderAndroid { was, now },
            backup::Refusal::LowCharge(low) => BackupRefusal::LowCharge {
                level: low.level,
                charging: low.charging,
            },
        }),
        backup::End::Failed(why) => BackupEnd::Failed(why),
    }
}

/// Now, in Unix seconds.
fn unix_now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("the clock is before 1970")?
        .as_secs() as i64)
}

/// Now, in Unix milliseconds.
fn unix_ms_now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("the clock is before 1970")?
        .as_millis() as i64)
}

/// The USB drive plugged in, and whether it is shown at [`USB_DRIVE`] or
/// why it could not be.
struct Plugged {
    drive: Drive,
    shown: Result<(), String>,
}

/// Look for the USB drive plugged in: one gone is taken away from where it
/// was shown, even with files on it still open, and one found in two looks
/// running is shown, the kernel having listed its partitions by then.
/// `seen` is a drive found by the look before that is not shown yet. What
/// the pages are told comes back when it changed.
fn look_for_drive(
    plugged: &mut Option<Plugged>,
    seen: &mut Option<String>,
) -> Result<Option<Option<UsbDrive>>> {
    let found = usb::drives()?.into_iter().find(Drive::ready);
    if let Some(p) = plugged {
        if found.is_some_and(|d| d.disk == p.drive.disk) {
            return Ok(None);
        }
        if p.shown.is_ok() {
            skyward_block::mount::umount_detach(Path::new(USB_DRIVE))?;
        }
        skyward_sys::kmsg(&format!("USB drive {} is gone", p.drive.disk))?;
        *plugged = None;
        *seen = None;
        return Ok(Some(None));
    }
    let Some(drive) = found else {
        *seen = None;
        return Ok(None);
    };
    if seen.as_deref() != Some(drive.disk.as_str()) {
        *seen = Some(drive.disk.clone());
        return Ok(None);
    }
    let shown = match usb::mount(&drive, Path::new(USB_DRIVE)) {
        Ok((part, filesystem)) => {
            skyward_sys::kmsg(&format!(
                "USB drive {part} shown at {USB_DRIVE} as {filesystem}"
            ))?;
            Ok(())
        }
        Err(e) => {
            skyward_sys::kmsg(&format!("USB drive {} not shown: {e:#}", drive.disk))?;
            Err(format!("{e:#}"))
        }
    };
    let told = match &shown {
        Ok(()) => UsbDrive::Shown,
        Err(why) => UsbDrive::Unreadable(why.clone()),
    };
    *plugged = Some(Plugged { drive, shown });
    *seen = None;
    Ok(Some(Some(told)))
}

/// What a choice on the clash page asks of the work on files.
fn clash_rule(choice: ClashChoice) -> skyward_files::Clash {
    match choice {
        ClashChoice::Replace => skyward_files::Clash::Replace,
        ClashChoice::Merge => skyward_files::Clash::Merge,
        ClashChoice::Skip => skyward_files::Clash::Skip,
        ClashChoice::KeepBoth => skyward_files::Clash::KeepBoth,
    }
}

/// Whether `path` is in the owner's own files: shared storage as the
/// phone shows it and where it is kept, and each user's own folders.
/// Those open only with the owner's screen lock; before that /sdcard is
/// the ramdisk's empty folder of that name — a copy into it would land
/// in memory and vanish — and the folders themselves hold names still
/// encrypted, which no copy can read or write under.
fn in_owner_files(path: &Path) -> bool {
    use skyward_crypto::data;
    [
        data::SDCARD,
        data::SHARED_STORAGE,
        "/data/user",
        "/data/data",
    ]
    .iter()
    .any(|at| path.starts_with(at))
}

/// What a copy or move into the folder `into` gives the entries it makes.
/// On the data partition each takes the owner, group and label the folder
/// gives its own, as the system makes them there; in shared storage, the
/// folder's permissions as well. Elsewhere each keeps what it had.
fn ownership(into: &Path) -> Result<Ownership> {
    use skyward_crypto::data;
    let at = Path::new(data::MOUNT);
    if !skyward_block::mount::is_mount_point(at)? {
        return Ok(Ownership::Kept);
    }
    let here = fs::metadata(into).with_context(|| format!("look at {}", into.display()))?;
    if here.dev()
        != fs::metadata(at)
            .with_context(|| format!("look at {}", at.display()))?
            .dev()
    {
        return Ok(Ownership::Kept);
    }
    let real = fs::canonicalize(into).with_context(|| format!("find {}", into.display()))?;
    let shared = [data::SHARED_STORAGE, data::SDCARD]
        .iter()
        .any(|s| real.starts_with(s));
    Ok(if shared {
        Ownership::Shared
    } else {
        Ownership::Folder
    })
}

/// Why a folder or a file was not made, as its page tells it: its name is
/// taken, the filesystem it goes on is shown read only, or what the system
/// says.
fn folder_refused(e: &anyhow::Error) -> FolderRefused {
    if e.is::<skyward_files::Taken>() {
        FolderRefused::Taken
    } else if skyward_files::read_only(e) {
        FolderRefused::ReadOnly
    } else {
        FolderRefused::Failed(format!("{e:#}"))
    }
}

/// The page's name for a part erasing goes through.
fn part(step: Step) -> Part {
    match step {
        Step::Data => Part::Data,
        Step::Cache => Part::Cache,
        Step::Metadata => Part::Metadata,
        Step::AppData => Part::AppData,
        Step::Media => Part::Media,
        Step::AppCaches => Part::AppCaches,
        Step::SystemCaches => Part::SystemCaches,
        Step::Art => Part::Art,
        Step::Logs => Part::Logs,
        Step::Updates => Part::Updates,
        Step::Modules => Part::Modules,
        Step::Systems => Part::Systems,
        Step::Apps => Part::Apps,
        Step::Settings => Part::Settings,
        Step::Storage => Part::Storage,
    }
}

/// The part of the phone a choice of the wipe page erases.
/// Stop the system with `code`, leaving `reason` in the supervisor's note
/// where there is one: the parent that started this process is the only
/// thing left that can say why, and an exit code cannot carry a name.
fn stop(code: i32, reason: Option<&str>) -> Result<()> {
    if let Some(tag) = reason {
        let path = crate::supervise::note();
        // A note that cannot be written costs the reason line, not the
        // stop: the code still reaches the panel, and the app's name is
        // the part that goes missing.
        if let Err(e) = fs::write(&path, tag) {
            let _ = skyward_sys::kmsg(&format!(
                "the stop note at {} was not written: {e:#}",
                path.display()
            ));
        }
    }
    // The log line is worth having and not worth the code: a stop whose
    // code came back as 1 because a log could not be written would be a
    // panel saying something the system never said.
    let _ = skyward_sys::kmsg(&format!("the system stops here, code {code}"));
    std::process::exit(code)
}

fn step(choice: Wipe) -> Step {
    match choice {
        Wipe::AppData => Step::AppData,
        Wipe::Media => Step::Media,
        Wipe::Modules => Step::Modules,
        Wipe::AppCaches => Step::AppCaches,
        Wipe::SystemCaches => Step::SystemCaches,
        Wipe::Art => Step::Art,
        Wipe::Cache => Step::Cache,
        Wipe::Logs => Step::Logs,
        Wipe::Updates => Step::Updates,
    }
}

/// What a factory reset that keeps files leaves of internal storage, as
/// misc and the eraser name what its page chose.
fn keeps(keep: Keep) -> Keeps {
    match keep {
        Keep::Storage => Keeps::Storage,
        Keep::Backups => Keeps::Backups,
        Keep::Nothing => unreachable!("a reset that keeps nothing erases the data partition whole"),
    }
}

/// Start a factory reset that keeps files, its page following it; why it
/// cannot start ends it at once, on the same page. `asked` when it answers
/// the system, which could not start.
fn keeping_reset(app: &mut App, keep: Keep, systems: bool, asked: bool) -> Result<Eraser> {
    match wipe::reset(keeps(keep), systems) {
        Ok(reset) => {
            app.reset_started(
                keep,
                systems,
                asked,
                reset.steps().into_iter().map(part).collect(),
            );
            Eraser::start(move |tell| reset.carry_out(tell))
        }
        Err(stop) => {
            app.reset_started(keep, systems, asked, Vec::new());
            Eraser::stopped(stop)
        }
    }
}

/// How erasing stopped, as its page tells it.
fn erase_stop(stop: wipe::Stop) -> EraseStop {
    match stop {
        wipe::Stop::Refused(wipe::Refusal::Update(hold)) => EraseStop::Update(hold),
        wipe::Stop::Refused(wipe::Refusal::NotRebuilt) => EraseStop::NotRebuilt,
        wipe::Stop::Refused(wipe::Refusal::NoCache) => EraseStop::NoCache,
        wipe::Stop::Closed(why) => EraseStop::Closed(why),
        wipe::Stop::Locked(users) => EraseStop::Locked(users),
        wipe::Stop::Failed(step, e) => EraseStop::Failed(part(step), format!("{e:#}")),
    }
}

/// Start erasing all user data, its page following it; why it cannot
/// start ends it at once, on the same page. `asked` when the system asked
/// for it; `reformat` the filesystem every part is made afresh as, where
/// one was asked for.
fn factory_reset(
    app: &mut App,
    keep_memtag_mode: bool,
    asked: bool,
    reformat: Option<String>,
) -> Result<Eraser> {
    match wipe::factory_reset(reformat) {
        Ok(plan) => {
            app.erase_started(true, asked, plan.steps().into_iter().map(part).collect());
            Eraser::start(move |tell| plan.carry_out(keep_memtag_mode, tell))
        }
        Err(stop) => {
            app.erase_started(true, asked, Vec::new());
            Eraser::stopped(stop)
        }
    }
}

/// Start erasing all user data for rescue, the installing page saying so
/// meanwhile: as a factory reset erases it, the memory tagging asked of the
/// bootloader forgotten too.
fn rescue_wipe(app: &mut App) -> Result<Eraser> {
    app.rescue_wiping();
    match wipe::factory_reset(None) {
        Ok(plan) => Eraser::start(move |tell| plan.carry_out(false, tell)),
        Err(stop) => Eraser::stopped(stop),
    }
}

/// Start erasing parts on their own, its page following it: parts of the
/// data partition, and the cache partition, made afresh as `reformat`
/// where the system asked for that filesystem; `logs` are the phone's own
/// log folders. `asked` when the system asked for it. With `keep_backups`,
/// internal storage keeps the backups in it.
fn parts_wipe(
    app: &mut App,
    steps: Vec<Step>,
    logs: &[String],
    asked: bool,
    reformat: Option<String>,
    keep_backups: bool,
) -> Result<Eraser> {
    match wipe::parts(steps, logs, reformat, keep_backups) {
        Ok(parts) => {
            app.erase_started(false, asked, parts.steps().into_iter().map(part).collect());
            Eraser::start(move |tell| parts.carry_out(tell))
        }
        Err(stop) => {
            app.erase_started(false, asked, Vec::new());
            Eraser::stopped(stop)
        }
    }
}

/// The reasons the bootloader gives for a start that followed the kernel
/// stopping, as Android's own recovery lists them; it does not start an
/// install the system asked for before such a start.
const PANICS: [&str; 2] = ["kernel_panic", "Panic"];

/// Whether the phone came to the recovery after its kernel stopped.
pub fn panicked() -> bool {
    skyward_sys::prop("ro.boot.bootreason")
        .is_some_and(|reason| PANICS.iter().any(|p| p.eq_ignore_ascii_case(&reason)))
}

/// An install the system asked for that waits for the data partition to
/// open, or for the user whose own files hold the package to unlock them.
struct Pending {
    package: asked::Asked,
    needs: Needs,
    retry: bool,
}

/// Start installing the package the system asked for.
fn install_asked(programs: &[Service], app: &App, pending: Pending) -> Result<Installer> {
    if pending.needs == Needs::Cache {
        let cache = wipe::cache()?.context("the phone has no cache partition")?;
        let at = Path::new(&cache.mount_point);
        if !mount::is_mount_point(at)? {
            fs::create_dir_all(at).with_context(|| format!("make {}", at.display()))?;
            mount::mount_ro(Path::new(&fstab::device(&cache)?), at)?;
        }
    }
    Installer::asked(
        pending.package,
        pending.retry,
        detach(programs.to_vec()),
        install_options(app),
    )
}

/// Where a reboot rescue asked for goes: the target, and whether it is
/// rescue again, which the recovery is told in misc.
fn rescue_target(target: &str) -> (Target, bool) {
    match target {
        "bootloader" => (Target::Bootloader, false),
        "fastboot" => (Target::Fastboot, false),
        "recovery" => (Target::Recovery, false),
        "rescue" => (Target::Recovery, true),
        // As minadbd has it, anything else starts the system.
        _ => (Target::System, false),
    }
}

/// How a partition's work ended, as its page tells it.
fn item_end(item: partwork::Item) -> ItemEnd {
    match item {
        partwork::Item::Erased => ItemEnd::Erased,
        partwork::Item::Unshared => ItemEnd::Unshared,
        partwork::Item::NotShared(filesystem) => ItemEnd::NotShared(filesystem),
        partwork::Item::Fixed(Fixed::Clean) => ItemEnd::Clean,
        partwork::Item::Fixed(Fixed::Fixed) => ItemEnd::Fixed,
        partwork::Item::Made => ItemEnd::Made,
        // What the program said shows below.
        partwork::Item::Fixed(Fixed::Failed) => ItemEnd::Failed(None),
        partwork::Item::Failed(why) => ItemEnd::Failed(Some(why)),
    }
}

/// Why work on whole partitions stopped, as its page tells it.
fn part_stop(stop: partwork::Stop) -> PartStop {
    match stop {
        partwork::Stop::Refused(refusal) => PartStop::Refused(refusal),
        partwork::Stop::Unmounted(base) => PartStop::Unmounted(base),
        partwork::Stop::Failed(why) => PartStop::Failed(why),
    }
}

/// The partitions the filesystem page lists, in this order, where the
/// phone's table has them: the data partition, /metadata and the cache
/// partition. Each comes with what it holds now, its size, and the other
/// filesystems the table lists for it that the recovery makes. The data
/// partition reads only through its decryption, so what it holds is known
/// only once it is open; until then, any of the table's filesystems may be
/// it, and where the table lists one, it is that. /metadata keeps the key
/// the data partition opens with, which making it afresh would lose, so it
/// is offered no other.
fn read_filesystems() -> Result<Vec<FsRow>> {
    let mut rows = Vec::new();
    for (name, point) in [
        (DATA_PARTITION, "/data"),
        ("metadata", "/metadata"),
        ("cache", "/cache"),
    ] {
        let entries = fstab::read(point)?;
        let Some(entry) = entries.first() else {
            continue;
        };
        let device = fstab::device(entry)?;
        let size = skyward_block::size_bytes(&device)?;
        let mut listed: Vec<String> = Vec::new();
        for e in &entries {
            if REFORMATS.contains(&e.filesystem.as_str()) && !listed.contains(&e.filesystem) {
                listed.push(e.filesystem.clone());
            }
        }
        let filesystem = match name {
            DATA_PARTITION => mount::visible(Path::new(point))?.map(|v| v.filesystem),
            _ => probe::filesystem(Path::new(&device))?,
        };
        let others = match (name, &filesystem) {
            ("metadata", _) => Vec::new(),
            (_, Some(held)) => listed.into_iter().filter(|fs| fs != held).collect(),
            (_, None) if listed.len() > 1 => listed,
            (_, None) => Vec::new(),
        };
        rows.push(FsRow {
            name: name.to_string(),
            mount_point: point.to_string(),
            filesystem,
            size,
            others,
        });
    }
    Ok(rows)
}

/// The filesystem page's partition `name` for its work: the data partition,
/// or the table's first entry for another.
fn fs_part(name: &str) -> Result<partwork::Part> {
    if name == DATA_PARTITION {
        return Ok(partwork::Part::Data);
    }
    let point = format!("/{name}");
    let entry = fstab::read(&point)?
        .into_iter()
        .next()
        .with_context(|| format!("the phone's table has no {point}"))?;
    Ok(partwork::Part::Entry(entry))
}

/// What the pages act on: a touch or a key, what a program asked on the
/// recovery socket, or a USB drive plugged in or pulled out.
enum Incoming {
    /// The page shown first, which may ask for work as it shows.
    Arrived,
    Input(Event),
    Asked(Request),
    Drive(Option<UsbDrive>),
}

/// What a request on the recovery socket comes to. adbd asks for fastboot
/// while the slot's partitions are up, which fastbootd cannot work with, so
/// the phone restarts into fastboot as from the reboot page; fastbootd asks
/// for the recovery it runs in. A request that finds the recovery already
/// where it asks to be, as when the keys left fastboot first, needs nothing.
fn answer(request: Request, fastboot: bool) -> Vec<Effect> {
    match (request, fastboot) {
        (Request::Fastboot, false) => vec![Effect::Reboot(Target::Fastboot)],
        (Request::Recovery, true) => vec![Effect::EnterRecovery],
        _ => Vec::new(),
    }
}

/// Tell the pages which time zone the installed system is set to, where
/// one is named: `kept`, the one init keeps in the data partition, and
/// else the one the system is built to start in. A name the recovery
/// carries no rules for goes to the kernel log, and the clock stays in the
/// zone it keeps.
fn follow_system_zone(
    app: &mut App,
    kept: Option<&str>,
    info: &skyward_info::DeviceInfo,
) -> Result<()> {
    let Some(name) = kept.or(info.time_zone.as_deref()) else {
        return Ok(());
    };
    match app.set_system_zone(name) {
        Ok(()) => skyward_sys::kmsg(&format!("the installed system keeps the time zone {name}")),
        Err(e) => skyward_sys::kmsg(&format!(
            "the installed system's time zone is not followed: {e:#}"
        )),
    }
}

/// The time zone init keeps in the data partition, once that is mounted.
/// One that cannot be read goes to the kernel log, and counts as none.
fn kept_time_zone() -> Result<Option<String>> {
    match skyward_info::kept_time_zone(Path::new(skyward_crypto::data::MOUNT)) {
        Ok(zone) => Ok(zone),
        Err(e) => {
            skyward_sys::kmsg(&format!(
                "the time zone the installed system keeps was not read: {e:#}"
            ))?;
            Ok(None)
        }
    }
}

/// Tell the kernel log how the data partition was mounted, where opening
/// it mounted it: the check made first, in full where it found something,
/// and the device it is read through.
fn log_mounted(mounted: &Opened) -> Result<()> {
    if let Some(checked) = &mounted.checked {
        skyward_sys::kmsg(&format!(
            "the check of {} ended with {}",
            mounted.mapped.display(),
            checked.status
        ))?;
        if checked.status != 0 {
            for line in checked.said.lines() {
                skyward_sys::kmsg(line)?;
            }
        }
    }
    skyward_sys::kmsg(&format!(
        "{} holds {} at {}",
        mounted.mapped.display(),
        mounted.filesystem,
        skyward_crypto::data::MOUNT
    ))
}

/// Show what the data partition still keeps closed: the first user whose
/// own files wait on a screen lock they set themselves, with the control
/// that lock is answered with, or nothing. Users whose credential the phone
/// made up open behind the owner and are never asked; one that did not
/// open goes to the kernel log with why. Where the phone's secure hardware
/// still holds off tries at the screen lock asked for, as an earlier try
/// was told, the page counts the rest of the wait down.
fn show_closed(app: &mut App, closed: &[Closed], now: u64) -> Result<()> {
    use skyward_crypto::user::Lock;
    skyward_sys::kmsg(&format!(
        "the users whose own files are still closed: {:?}",
        closed.iter().map(|c| c.user).collect::<Vec<_>>()
    ))?;
    for c in closed {
        if let Some(why) = &c.why {
            skyward_sys::kmsg(&format!("the files of user {} stay closed: {why}", c.user))?;
        }
    }
    let waiting = closed.iter().find(|c| !c.made_up).map(|c| {
        let keys = match c.lock {
            Lock::PATTERN => Keys::Pattern,
            Lock::PIN => Keys::Digits,
            _ => Keys::Letters,
        };
        (c.user, keys)
    });
    app.data_waiting(waiting);
    if let Some((user, _)) = waiting
        && let Some(left) = decrypt::held_off(user)?
    {
        app.held_off(left, now);
    }
    Ok(())
}

/// What the file manager lists for a folder: its entries, folders and
/// links to folders first, then by name ignoring case, each folder with how
/// many entries it holds. An entry gone by the time it is looked at, as
/// processes in /proc go, is left out.
fn read_folder(path: &Path) -> Result<Vec<FileRow>> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let mut rows = Vec::new();
    for entry in fs::read_dir(path).with_context(|| format!("read {}", path.display()))? {
        let full = entry
            .with_context(|| format!("read {}", path.display()))?
            .path();
        let meta = match fs::symlink_metadata(&full) {
            Ok(meta) => meta,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e).with_context(|| format!("stat {}", full.display())),
        };
        let kind = if meta.file_type().is_symlink() {
            let target = fs::read_link(&full)
                .with_context(|| format!("read the link {}", full.display()))?;
            // A link to nothing leads to no folder.
            let folder = match fs::metadata(&full) {
                Ok(to) => to.is_dir(),
                Err(e) if gone(&e) => false,
                Err(e) => return Err(e).with_context(|| format!("follow {}", full.display())),
            };
            FileKind::Link {
                target: target.to_string_lossy().into_owned(),
                folder,
            }
        } else if meta.is_dir() {
            // A folder that may not be read shows that in place of a count.
            let items = match fs::read_dir(&full) {
                Ok(inside) => Some(inside.count()),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => None,
                Err(e) if gone(&e) => continue,
                Err(e) => return Err(e).with_context(|| format!("read {}", full.display())),
            };
            FileKind::Folder { items }
        } else if meta.is_file() {
            FileKind::File
        } else {
            FileKind::Special
        };
        let name = full
            .file_name()
            .with_context(|| format!("{} has no name", full.display()))?
            .to_string_lossy()
            .into_owned();
        rows.push(FileRow {
            name,
            kind,
            size: meta.len(),
            modified: meta.mtime(),
            mode: meta.mode(),
            uid: meta.uid(),
            gid: meta.gid(),
        });
    }
    rows.sort_by_key(|r| {
        (
            !matches!(
                r.kind,
                FileKind::Folder { .. } | FileKind::Link { folder: true, .. }
            ),
            r.name.to_lowercase(),
        )
    });
    Ok(rows)
}

/// The slot's logical partitions and how each shows now, for the mount page.
/// A mounted partition is in use when a program holds it, or when one of
/// `services` this phone's build of the hardware runs is run from it: those
/// are started again from there whenever they end. A device with no slots
/// shows its one set of partitions, named without a suffix.
fn read_mounts(services: &[Service]) -> Result<Vec<skyward_ui::app::MountRow>> {
    use skyward_ui::app::MountRow;
    let slot = skyward_vab::current_slot()?.unwrap_or(skyward_vab::Slot::Single);
    let shown = skyward_vab::mounted_partitions(slot)?;
    let holders = skyward_block::mount::holders()?;
    let props = skyward_info::installed_props(slot)?;
    let services: Vec<&Service> = services.iter().filter(|s| s.runs_on(&props)).collect();
    let mut rows = Vec::new();
    for base in skyward_vab::slot_bases(slot)? {
        let point = skyward_vab::mount_point(&base);
        let name = format!("{base}{}", slot.suffix());
        let mounted = shown.iter().find(|m| m.partition == name);
        let mut using = BTreeSet::new();
        if let Some(m) = mounted {
            using.extend(
                holders
                    .get(&skyward_block::devnum(&m.device)?)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            for s in services.iter().filter(|s| !s.oneshot && s.uses(&point)) {
                let program = Path::new(&s.path)
                    .file_name()
                    .with_context(|| format!("{} names no program", s.path))?;
                using.insert(program.to_string_lossy().into_owned());
            }
        }
        rows.push(MountRow {
            base,
            point: point.display().to_string(),
            mounted: mounted.is_some(),
            holders: using.into_iter().collect(),
            note: None,
            toggleable: true,
        });
    }
    // The phone's physical filesystem partitions beside super's:
    // cust/cache/persist and their kind toggle read-only like the
    // logical rows; data and metadata show state only (data is the
    // decrypt flow's to open, metadata holds its keys). Absent ones
    // (odm on PD2031) are hidden; one already listed from super is
    // not listed twice. A table that cannot be read (vendor not
    // mounted yet) falls back to by-name presence.
    let entries = fstab::table().unwrap_or_default();
    let specs = fstab::physical_specs(&entries, |partition| {
        Path::new(skyward_block::BY_NAME).join(partition).exists()
    });
    for spec in specs {
        if rows.iter().any(|r| r.base == spec.name) {
            continue;
        }
        let point = PathBuf::from(&spec.point);
        let mounted = mount::is_mount_point(&point).unwrap_or(false);
        let mut using = BTreeSet::new();
        if mounted && let Ok(Some(shown)) = mount::visible(&point) {
            using.extend(holders.get(&shown.device).into_iter().flatten().cloned());
        }
        let note = match (spec.name.as_str(), mounted) {
            ("data", true) => Some("已挂载，解密流程管理".to_string()),
            ("data", false) => Some("未解密/未挂载，去解密页打开".to_string()),
            ("metadata", true) => Some("已挂载，FBE 密钥".to_string()),
            ("metadata", false) => Some("未挂载，FBE 密钥".to_string()),
            _ => None,
        };
        rows.push(MountRow {
            base: spec.name,
            point: spec.point,
            mounted,
            holders: using.into_iter().collect(),
            note,
            toggleable: spec.toggleable,
        });
    }
    Ok(rows)
}

/// Mount or unmount a physical partition from the mount page,
/// read-only like the logical rows. Data and metadata refuse here
/// too, whatever the page sent: data is opened by the decrypt flow
/// and metadata is left as that flow keeps it. Raw partitions are
/// not in the physical list at all.
fn toggle_physical(base: &str, mounting: bool) -> Result<()> {
    ensure!(
        !matches!(base, "data" | "userdata" | "metadata"),
        "{base} 由解密流程管理，不在这里挂载/卸载"
    );
    let entries = fstab::table().unwrap_or_default();
    let specs = fstab::physical_specs(&entries, |partition| {
        Path::new(skyward_block::BY_NAME).join(partition).exists()
    });
    let spec = specs
        .iter()
        .find(|s| s.name == base)
        .with_context(|| format!("这台手机没有 {base} 物理分区"))?;
    let point = PathBuf::from(&spec.point);
    if mounting {
        if mount::is_mount_point(&point)? {
            return Ok(());
        }
        let device = Path::new(skyward_block::BY_NAME).join(&spec.partition);
        ensure!(device.exists(), "{} 不存在", device.display());
        std::fs::create_dir_all(&point).with_context(|| format!("make {}", point.display()))?;
        // Read-only, first filesystem the kernel accepts, as the
        // logical rows mount; the table's own options (discard,
        // checkpoint and their kind) are for a writable system mount.
        mount::mount_ro(&device, &point)
            .with_context(|| format!("mount {} ro on {}", spec.partition, spec.point))?;
        let _ = skyward_sys::kmsg(&format!(
            "mount page: {} mounted ro on {}",
            spec.partition, spec.point
        ));
    } else if mount::is_mount_point(&point)? {
        mount::umount(&point)
            .with_context(|| format!("unmount {} from {}", spec.partition, spec.point))?;
        let _ = skyward_sys::kmsg(&format!(
            "mount page: {} unmounted from {}",
            spec.partition, spec.point
        ));
    }
    Ok(())
}

/// Whether `base` is one of the mount page's physical partitions
/// rather than a logical partition in super.
fn is_physical(base: &str) -> bool {
    matches!(
        base,
        "odm" | "cust" | "vgc" | "cache" | "metadata" | "data" | "persist"
    ) && skyward_vab::slot_bases(
        skyward_vab::current_slot()
            .ok()
            .flatten()
            .unwrap_or(skyward_vab::Slot::Single),
    )
    .map(|bases| !bases.iter().any(|b| b == base))
    .unwrap_or(true)
}

/// What the phone's boot control holds of the slots, or why it cannot be
/// asked.
fn read_slots() -> Result<skyward_vab::BootSlots, String> {
    let read = || -> Result<skyward_vab::BootSlots> {
        let (binder, hardware) = (
            skyward_binder::driver::Binder::open()?,
            skyward_binder::driver::Binder::hardware()?,
        );
        let control = skyward_vab::boot::BootControl::open(&binder, &hardware)?;
        control.slots()
    };
    read().map_err(|e| format!("{e:#}"))
}

/// Have the bootloader start `slot` next and give what the boot control
/// holds of the slots then, unless an update is in flight: it set the
/// slot it needs itself.
fn set_slot(slot: skyward_vab::Slot) -> Result<skyward_vab::BootSlots, String> {
    let set = || -> Result<skyward_vab::BootSlots> {
        let state = skyward_vab::snapshot_state()?;
        ensure!(
            state == skyward_vab::SnapshotState::None,
            "an update is in flight ({state:?}), and it set the slot it needs"
        );
        // The second system starts only from the slot its boot set was put
        // in, and the installed system's goes back there first.
        skyward_systems::install::ensure_installed()?;
        let (binder, hardware) = (
            skyward_binder::driver::Binder::open()?,
            skyward_binder::driver::Binder::hardware()?,
        );
        let control = skyward_vab::boot::BootControl::open(&binder, &hardware)?;
        control.set_active(slot)?;
        skyward_sys::kmsg(&format!("slot {} starts next", slot.letter()))?;
        control.slots()
    };
    set().map_err(|e| format!("{e:#}"))
}

/// What has to happen before an update writes over the installed system's
/// partitions: the files the phone's own programs run from stay in memory,
/// and the booted slot's partitions come off.
fn detach(services: Vec<Service>) -> Detach {
    Box::new(move || {
        // A phone with no slots has one set of partitions, named without
        // a suffix: moving off them is the same work.
        let slot = skyward_vab::current_slot()?.unwrap_or(skyward_vab::Slot::Single);
        let mounted = skyward_vab::mounted_partitions(slot)?;
        let busy = services::pin(&services, &mounted)?;
        skyward_vab::release_partitions(slot, &busy)
    })
}

/// What an install does besides installing, as the install page's switches
/// are set: puts Skyward back into the recovery partitions it writes over,
/// on a phone that has them, and checks a zip's signature before its
/// install script runs.
fn install_options(app: &App) -> Options {
    Options {
        keep: app.state.keep_recovery && app.state.recovery_partitions,
        signed: app.state.check_signature,
    }
}

/// How often the WLAN page scans while it shows.
const SCAN_EVERY: Duration = Duration::from_secs(10);

fn wlan_worker(w: &Option<wlan::Worker>) -> Result<&wlan::Worker> {
    w.as_ref().context("the phone's WLAN is not brought up")
}

/// The installed system, as the update server is told of it.
fn installed(cfg: &DeviceConfig, info: &skyward_info::DeviceInfo) -> Result<Installed> {
    // A phone with no slots has one set of partitions, named without a
    // suffix: the installed system is read from it.
    let slot = info.slot.unwrap_or(skyward_vab::Slot::Single);
    let props = skyward_info::installed_props(slot)?;
    let prop = |name: &str| {
        props
            .get(name)
            .cloned()
            .with_context(|| format!("the installed system says no {name}"))
    };
    Ok(Installed {
        device: prop("ro.product.mod_device")?,
        version: prop(&cfg.device.os_version_prop)?,
        android: prop("ro.build.version.release")?,
        unlocked: skyward_block::boot_param("androidboot.flash.locked")?.as_deref() == Some("0"),
    })
}

/// Where `release`'s full package is downloaded to.
fn downloaded(release: &Release) -> PathBuf {
    Path::new(skyward_crypto::data::SDCARD)
        .join(DOWNLOADS)
        .join(&release.name)
}

/// What internal storage holds of `release`'s full package; nothing while it
/// cannot be read.
fn have(app: &App, release: &Release) -> Have {
    if !app.state.data.storage_open() {
        return Have::Nothing;
    }
    let path = downloaded(release);
    let size = |p: &Path| match fs::metadata(p) {
        Ok(m) => Some(m.len()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!("read {}: {e}", p.display()));
            None
        }
    };
    match (size(&path), size(&download::partial(&path))) {
        (Some(whole), _) => Have::Whole(whole),
        (None, Some(part)) => Have::Part(part),
        (None, None) => Have::Nothing,
    }
}

/// Wait until a device, the installer or the recovery socket has something,
/// or `timeout_ms` passes.
fn wait(fds: &[i32], timeout_ms: i32) -> Result<()> {
    let mut polls: Vec<libc::pollfd> = fds
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let n = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, timeout_ms) };
    if n < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err).context("poll input devices");
        }
    }
    Ok(())
}

/// How work on files ended, as its page tells it.
fn job_end(end: filework::End) -> JobEnd {
    match end {
        filework::End::Done(0) => JobEnd::Done,
        filework::End::Done(skipped) => JobEnd::DoneSkipped(skipped),
        filework::End::Stopped => JobEnd::Stopped,
        filework::End::Failed(why) => JobEnd::Failed(why),
    }
}

/// Run the pages. What `request`, read from misc, asks for decides the
/// first of them; asking for nothing, they start at `start`. `programs`
/// are the phone's own that the recovery keeps running: the
/// configuration's, and those the phone's partitions name for its keys.
/// `kept` is what the settings file held as the recovery started.
// What this program is handed, in the order it is handed it: a struct for
// them would move the same list into a struct's field.
#[allow(clippy::too_many_arguments)]
pub fn run(
    cfg: &DeviceConfig,
    programs: &[Service],
    font: &Path,
    mono: &Path,
    brand: &Path,
    kept: Kept,
    request: bcb::Request,
    start: Screen,
    dump: Option<&Path>,
) -> Result<()> {
    let mut pages = Pages::open(cfg, programs, font, mono, brand, kept, request, start, dump)?;
    pages.begin()?;
    // The phone sleeps while its screen is off and nothing needs it awake.
    let sleeper = Sleeper::start()?;
    // A uevent may be a charger or a computer attached or taken away: the
    // battery is read at once, and the phone stays awake until it is.
    let uevents = uevent::Listener::open()?;
    loop {
        pages.turn(&sleeper, &uevents)?;
    }
}

/// The pages, and all the loop that runs them holds from one turn to the
/// next: the panel and what is drawn on it, what the phone tells of
/// itself, the request from misc, and the work under way, each on a thread
/// of its own.
/// The WPE bundle work, under way: the worker that downloads
/// and unpacks it on a thread of its own, and the progress
/// the prompt shows, so a new event does not rewrite the sheet
/// with nothing new to say.
struct WpeWork {
    worker: crate::wpe_test::Worker,
    /// The work was asked to stop: the worker is ending, and the
    /// prompt is already put away, as with a download.
    cancelling: bool,
    phase: crate::wpe_test::Phase,
    index: usize,
    total_chunks: usize,
    done: u64,
    total: u64,
    temporary: bool,
}

/// Songs in the phone's music folders: mp3/flac/wav the mmap player
/// can decode, gathered a few folders deep from the usual places
/// shared storage keeps them, sorted by name.
/// media50: run one audio-probe helper mode, its stderr lines
/// to the log (amp50/browser-audio evidence), bounded. Returns
/// the exit success; timeout kills the child and reads false.
fn audio_probe_run(mode: &str, percent: u32, timeout_ms: u64) -> bool {
    use std::io::Read;
    let mut child = match std::process::Command::new("/system/bin/audio-probe")
        .arg(mode)
        .arg(percent.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!("amp50/browser-audio: {mode} spawn failed: {e}"));
            return false;
        }
    };
    let mut pipe = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = pipe.as_mut() {
            let _ = pipe.read_to_string(&mut text);
        }
        let _ = tx.send(text);
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Err(_) => break None,
        }
    };
    if let Ok(text) = rx.recv_timeout(Duration::from_millis(500)) {
        for line in text.lines() {
            let _ = skyward_sys::kmsg(line);
        }
    }
    match status {
        Some(status) => {
            let _ = skyward_sys::kmsg(&format!(
                "amp50/browser-audio: {mode} percent={percent} exit={status}"
            ));
            status.success()
        }
        None => {
            let _ = skyward_sys::kmsg(&format!(
                "amp50/browser-audio: {mode} percent={percent} timed out/killed"
            ));
            false
        }
    }
}

/// media50 browser-audio gate: prep must reach amp Init
/// complete (audio-probe exit 0) before tinyalsasink is ranked
/// in. Bounded at 12 s (calibrate cap 3 s + poll 3 s + route).
fn browser_audio_prep(percent: u32) -> bool {
    audio_probe_run("browser-audio-prep", percent, 12_000)
}

/// Fade-in ramp / live volume: detached so the UI never waits
/// on mixer writes; lines still land in the log.
fn audio_probe_detached(mode: &'static str, percent: u32) {
    std::thread::spawn(move || {
        audio_probe_run(mode, percent, 6_000);
    });
}

fn scan_music() -> Vec<MusicSong> {
    const ROOTS: [&str; 6] = [
        "/sdcard/Music",
        "/sdcard/Download",
        "/data/media/0/Music",
        "/data/media/0/Download",
        "/mnt/user/0/primary/Music",
        "/storage/emulated/0/Music",
    ];
    fn walk(dir: &Path, depth: usize, out: &mut Vec<MusicSong>) {
        if depth > 3 || out.len() >= 500 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, depth + 1, out);
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".mp3") || lower.ends_with(".flac") || lower.ends_with(".wav") {
                let song = MusicSong {
                    name: name.to_string(),
                    path: path.to_string_lossy().into_owned(),
                    dur_sec: 0,
                };
                if !out.iter().any(|s| s.path == song.path) {
                    out.push(song);
                }
            }
        }
    }
    let mut songs = Vec::new();
    for root in ROOTS {
        walk(Path::new(root), 0, &mut songs);
    }
    songs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let _ = skyward_sys::kmsg(&format!("music: scan found {} songs", songs.len()));
    songs
}

struct Pages<'a> {
    cfg: &'a DeviceConfig,
    /// The phone's own programs that the recovery keeps running.
    programs: &'a [Service],
    /// What misc asked for as the recovery started.
    request: bcb::Request,
    /// Where each frame shown is written as well.
    dump: Option<&'a Path>,
    app: App,
    info: skyward_info::DeviceInfo,
    /// Whether the pages have been told a battery at all. The first read is
    /// told them whatever it says, even where it is what they came up
    /// holding: a phone started on a nearly empty battery must say so before
    /// the level changes.
    battery_said: bool,
    unread: Untaken,
    fonts: Fonts,
    /// The display, held for the life of the pages. The browser used
    /// to take it while it ran and put it back when it ended, but the
    /// panel never came back that way on this phone — the display
    /// driver has no lastclose hook, so letting go of the display
    /// never hands it back to the framebuffer — and the loop was
    /// inside the launch until the browser ended, so nothing else
    /// ran while it was gone. The browser no longer takes it; the
    /// field stays an Option so a display lost any other way can be
    /// taken back again (see `show`).
    surface: Option<KmsSurface>,
    /// The earliest time (monotonic ms, as `show` is told) at which a
    /// lost display may be tried for again. A display that is gone is
    /// retried at most once a second, so a lost panel comes back on
    /// its own instead of leaving the phone blind.
    surface_retry_at: u64,
    /// The frame last drawn.
    screen: Canvas,
    inputs: Inputs,
    started: Instant,
    /// Whether the wait for a touch panel to come up is over.
    touch_known: bool,
    /// adbd and fastbootd ask over it to go over to fastboot and back.
    control: Option<Control>,
    /// The vibration motor and the backlight, where each opened.
    haptics: Option<Haptics>,
    backlight: Option<Backlight>,
    keeper: Keeper,
    /// Keeps the file of the WLAN networks joined as the settings' is kept.
    networks: Keeper<SavedNetworks>,
    shown_clock: String,
    /// The day the lock screen names under its clock, in the settings'
    /// language and zone, kept so a redraw compares against something.
    shown_date: String,
    /// The page shown first, until it has been told it shows.
    arriving: Option<Incoming>,
    /// The readings are taken again on a thread of their own; those taken
    /// here as work ends say how it left the phone, and readings started
    /// before them are out of date.
    readings: Readings,
    read_at: Instant,
    /// When the battery was asked for at once, after a uevent; the phone
    /// stays awake until it is read.
    asked: Option<Instant>,
    /// Whether the panel's frame memory has been blacked out for an off
    /// panel; cleared once a real frame is shown again.
    blanked: bool,
    /// Whether the parent has been told that a frame reached the panel. Said
    /// once, on the first frame: it is what tells "it never started" from "it
    /// crashed while running" when this process is gone.
    said_up: bool,
    /// When the parent was last told that the loop is still turning. A loop
    /// that stops turning is a system that is not there, and silence is the
    /// only thing a stop without an exit can leave behind.
    beat_at: u64,
    /// Started for fastboot, the port goes to the phone's own fastbootd. The
    /// page says whether it came up and how far a computer has the port;
    /// why it did not come up goes to the kernel log and on screen.
    fastboot: bool,
    port_at: Instant,
    /// When fastboot took the port, and the last layer-by-layer snapshot
    /// told in the log, so a drop is logged with how long the port held
    /// and which layer changed first.
    fastboot_since: Option<Instant>,
    fastboot_seen: String,
    /// File transfer runs while its switch is on, and offers internal
    /// storage while that is open; one that does not start says why on
    /// screen, and the recovery carries on.
    transfer: Option<Transfer>,
    /// Restarts of file transfer since it last settled, and when the
    /// next is due while its switch is on and no service runs.
    transfer_restarts: u8,
    transfer_retry_at: Option<Instant>,
    /// Work on the USB port under way away from the pages, and whether
    /// the port is owed another go to rest once it ends because a
    /// switch was turned meanwhile. One piece of port work at a time:
    /// two handing the port over at once would fight over it.
    transfer_work: Option<Receiver<PortDone>>,
    port_dirty: bool,
    /// A sideload has the port, which goes back to rest once it ends.
    sideloading: bool,
    misc: PathBuf,
    /// Work the request asks for that goes on keeps the request in misc,
    /// so a restart halfway comes back to it, until it is done or the user
    /// leaves it for somewhere else.
    kept: bool,
    /// Once the work the system asked for is done, the page shows it for a
    /// moment; then the phone starts the system, or powers off where the
    /// request says to.
    leave: Target,
    leave_at: Option<u64>,
    installer: Option<Installer>,
    /// The install the system asked for, until the data partition it is in
    /// opens, or the user whose own files hold it unlocks them.
    pending: Option<Pending>,
    /// Where rescue asked the phone to leave for, once it lets USB go.
    rescue_leaves: Option<(Target, bool)>,
    eraser: Option<Eraser>,
    /// Measuring the data partition for the wipe pages, while they show.
    measurer: Option<Measurer>,
    /// Erasing the system asked for leaves on its own once it is done, as
    /// does erasing an update asked for, sideloaded with a restart after it;
    /// what the user chose waits for them.
    erase_leaves: bool,
    /// Erasing all user data rescue asked for, whose end goes back to rescue
    /// rather than to a page of its own.
    rescue_erasing: bool,
    /// Opening the data partition, or a user's own files in it, under way,
    /// and the users whose own files are still closed once it is open.
    decryptor: Option<Decryptor>,
    closed: Vec<Closed>,
    /// Whether the data partition has been opened by itself once this
    /// boot, and when it was last looked at: the key service the opening
    /// needs registers some seconds after the pages come up, so the loop
    /// looks once a second until it has, then starts the opening exactly
    /// once and never again — a start that fails leaves the manual
    /// decrypt page as the way in, not a loop.
    auto_decrypt_tried: bool,
    auto_decrypt_at: Instant,
    /// Work on whole partitions under way.
    part_worker: Option<partwork::Worker>,
    /// Copying, moving or deleting under way.
    worker: Option<filework::Worker>,
    /// Giving the data partition's files their SELinux labels under way.
    relabeler: Option<filework::Worker>,
    /// Backing up or restoring under way.
    backuper: Option<backup::Worker>,
    /// Exporting the logs under way, on its own thread.
    log_exporter: Option<skyward_sys::worker::Worker<LogExportEvent>>,
    /// An update's merge followed: one the recovery found under way, which
    /// the kernel took up again as the snapshots were mapped, or one started
    /// on the update page.
    merger: Option<merge::Merger>,
    /// The second system's work, on a phone that can hold one.
    systems_worker: Option<systems::Worker>,
    /// A switch the system asked for, under way; then the phone starts the
    /// system switched to.
    switch_asked: bool,
    /// A switch went through and the phone is restarting into the system.
    switched: bool,
    /// The DNS servers the network joined gave, for looking names up.
    servers: Servers,
    /// The WLAN, on a phone whose driver the recovery brings up.
    wlan: Option<wlan::Worker>,
    /// The networks the WLAN was last told to ask for by name in its
    /// scans: those kept that hide their names.
    named: Vec<Vec<u8>>,
    scanned_at: Instant,
    /// Asking the update server, and downloading the full package.
    checker: Option<updates::Worker>,
    downloader: Option<updates::Worker>,
    /// The WPE browser work under way, behind its prompt.
    wpe: Option<WpeWork>,
    /// The browser standing over the pages, where it is open.
    /// It draws into the same screen canvas the pages do, so
    /// presenting and screenshots take it as it stands; the
    /// pages' own overlays (power menu, lock, sheet) draw over
    /// it and take its touches while they stand.
    browser: Option<crate::wpe_browser_ui::Browser>,
    /// Where the standing browser's bundle lives (/data or the
    /// temporary folder), for relaunch on prefs change.
    browser_root: std::path::PathBuf,
    /// Temporary-download confirmations given so far (0, 1 or 2):
    /// downloading into RAM needs two explicit confirmations.
    browser_temp_confirms: u8,
    /// An overlay stood over the browser at the last show, so
    /// its coming and going redraw the right one of the two.
    browser_overlay: bool,
    /// A toast stood over the browser at the last show, so its
    /// going redraws the browser without it.
    browser_toast: bool,
    /// media50: browser audio gate verdict for the standing
    /// session (prep reached amp Init complete) and the media
    /// volume step last handed to the ADDA cap, so volume keys
    /// act live on browser sound too.
    browser_audio_on: bool,
    browser_volume_written: Option<u8>,
    /// Asking GitHub for Skyward's newest release, and updating to it.
    skyward_checker: Option<updates::Worker>,
    skyward_updater: Option<updates::Worker>,
    /// The terminal page's shell, from when the page first asks for one.
    shell: Option<pty::Shell>,
    /// The USB drive plugged in, looked for each second.
    plugged: Option<Plugged>,
    seen: Option<String>,
    drive_at: Instant,
    /// The music player process (`audio-probe play`), while a song
    /// is loaded; paused with SIGSTOP, resumed with SIGCONT.
    music_child: Option<std::process::Child>,
    /// Online music work (search/stream) reporting back.
    music_rx: Option<std::sync::mpsc::Receiver<MusicMsg>>,
    /// Aether store work (catalogue/download) reporting back.
    store_rx: Option<std::sync::mpsc::Receiver<StoreMsg>>,
    /// Cancels the running store download.
    store_cancel: Arc<std::sync::atomic::AtomicBool>,
    /// The file the player is decoding (local, or the stream
    /// cache file), for seek restarts.
    music_file: Option<String>,
    /// Stops the stream download thread of the last online song.
    music_stream_stop: Arc<std::sync::atomic::AtomicBool>,
    /// The playing song's known length, handed to the player so
    /// its progress bar shows a real duration from the first
    /// second (a streaming file's size cannot say it yet).
    music_dur: u32,
    /// media41 anti-respawn: when the player last spawned, and
    /// how many times in a row it died almost instantly.
    music_spawned_at: Option<Instant>,
    music_rapid_exits: u32,
    music_last_spawn: Option<(String, u32, Instant)>,
    /// media49: the media volume step last written to the
    /// player's control file, so it is written on change only.
    music_volume_written: Option<u8>,
}

/// What Aether store work tells the pages.
enum StoreMsg {
    Catalog(
        Vec<skyward_net::store::App>,
        Vec<String>,
        Vec<(String, String)>,
        String,
    ),
    Progress(String, f32),
    Installed(
        skyward_net::store::App,
        Option<String>,
        Option<String>,
        String,
    ),
    Uninstalled(String, String),
    Failed(String),
}

/// What online music work tells the pages.
enum MusicMsg {
    Search(Vec<MusicSong>, String),
    Status(String),
    /// An online song resolved (possibly after rotating past
    /// trial clips) and its stream is downloading into `file`:
    /// start the player on it and name it as now playing.
    PlayFile {
        file: String,
        song: MusicSong,
    },
}

impl<'a> Pages<'a> {
    /// Bring up the panel, the touchscreen and the pages, as the settings
    /// `kept` from the starts before leave them, with none of the work the
    /// request asks for started yet.
    // The same list `run` is given, passed on whole.
    #[allow(clippy::too_many_arguments)]
    fn open(
        cfg: &'a DeviceConfig,
        programs: &'a [Service],
        font: &Path,
        mono: &Path,
        brand: &Path,
        kept: Kept,
        request: bcb::Request,
        start: Screen,
        dump: Option<&'a Path>,
    ) -> Result<Pages<'a>> {
        if cfg.display.density == 0 {
            return Err(anyhow!(
                "{}: [display] density is required to lay out the UI",
                cfg.device.codename
            ));
        }
        // The startup markers: each step of coming up says where it got to
        // in the kept log, so a start that never reaches the panel leaves
        // the step it stopped at instead of silence.
        let _ = skyward_sys::kmsg("startup: the pages are opening");
        // The pages come up without a battery that cannot be read, as while no
        // driver for it is loaded; the readings taken each second bring it in
        // once it can.
        let mut unread = Untaken::default();
        let battery = skyward_info::battery_now();
        untaken(&mut unread.battery, "the battery", battery.as_ref().err())?;
        let battery = battery.unwrap_or_default();
        // So do they without the phone's details, with what its
        // configuration tells of it until a later reading brings them; and
        // without the vibration motor or the backlight where either does
        // not open. The home page tells what they came up without.
        let mut missing = Vec::new();
        let details = skyward_info::collect_with(cfg, battery.clone());
        untaken(
            &mut unread.details,
            "the phone's details",
            details.as_ref().err(),
        )?;
        let info = details.unwrap_or_else(|_| {
            missing.push(Missing::Details);
            skyward_info::DeviceInfo::of_config(cfg, battery)
        });
        let fonts = Fonts::load(font, 0, mono, brand)?;
        let mut surface = KmsSurface::open("/dev/dri/card0")?;
        let (w, h) = surface.size();
        let _ = skyward_sys::kmsg(&format!("startup: the display is open, {w} by {h}"));
        // A touch controller that follows the panel wakes as the panel goes
        // from rest to running, and at no other time. The recovery service
        // running again finds it as the earlier run left it, at rest where the
        // panel rested then, so the panel is put to rest and woken with a dark
        // frame, as every later wake wakes it, before the touchscreen is taken
        // in and told its settings: a controller at rest answers none of them.
        if skyward_sys::runs_again() {
            surface.rest()?;
            surface.present(&Canvas::new(w, h))?;
            surface.settle()?;
        }
        eprintln!("display {}", surface.describe());
        let inputs = Inputs::open(w, h, cfg.touch.writes.clone())?;
        let started = Instant::now();
        let control = Control::open()?;
        let haptics = match cfg.haptics.as_ref().map(Haptics::open).transpose() {
            Ok(haptics) => haptics,
            Err(e) => {
                skyward_sys::kmsg(&format!(
                    "the vibration motor did not open, and the pages come up without it: {e:#}"
                ))?;
                missing.push(Missing::Vibration);
                None
            }
        };
        let backlight = match Backlight::open() {
            Ok(backlight) => {
                if backlight.is_none() {
                    missing.push(Missing::Brightness);
                }
                backlight
            }
            Err(e) => {
                skyward_sys::kmsg(&format!(
                    "the backlight did not open, and the panel stays as bright as it is: {e:#}"
                ))?;
                missing.push(Missing::Brightness);
                None
            }
        };
        let first = match &request.work {
            Work::Fastboot => Screen::Fastboot,
            Work::PromptWipeData => Screen::CantStart,
            Work::Unsupported(_) => Screen::Unhandled,
            // The reset page opens over the home page, and leads on to
            // the decrypt page itself.
            Work::Reset { .. } => Screen::Home,
            Work::Menu
            | Work::Exit
            | Work::Update(_)
            | Work::WipeData { .. }
            | Work::WipeCache { .. }
            | Work::WipeAb { .. }
            | Work::Sideload { .. }
            | Work::Rescue
            | Work::UnshareBlocks
            | Work::SwitchSystem { .. }
            | Work::SystemStopped => start,
        };
        let mut app = App::new(first, w, h, cfg.display.density as f32 / 160.0);
        app.state.wallpaper_names = wallpaper_names();
        app.state.sound_names = sound_names();
        app.set_screen_corners(cfg.display.corner_radius as f32);
        // The settings kept from the starts before, read before the port came
        // up, are back before the first frame, and before file transfer
        // starts with its switch and the time zone. The pages speak the
        // language chosen then, or else the one the system named with the
        // work it asks for, or the one the installed system is built to
        // start in, or else the one they last spoke.
        if kept == Kept::Unreadable {
            missing.push(Missing::Settings);
        }
        // A locale that does not read as one names no language.
        let locale = request.locale.as_deref().or(info.locale.as_deref());
        let named = match locale.map(Lang::for_locale).transpose() {
            Ok(named) => named,
            Err(e) => {
                skyward_sys::kmsg(&format!("the locale named tells no language: {e:#}"))?;
                None
            }
        };
        app.take_settings(kept.held(), named);
        for what in missing {
            app.started_without(what);
        }
        // The home page's arrangement kept from the starts before; one that
        // does not read, or is in a shape this version does not know, leaves
        // the page as the code lists it. Entries the file does not place go
        // to the group the page keeps, so one a later version adds shows.
        if let Some(page) = crate::rechome::read()? {
            app.state.home = page;
        }
        app.state.home.merged(&skyward_ui::rechome::HOME_ENTRIES);
        // The pictures come after the settings are back: a key kept from
        // last time wins, and with no key saved the names file's first entry
        // is the default. Changing that order changes the starting picture.
        // Each load says which key it took and what it ended with, so a
        // start that stops here leaves the picture it stopped on.
        let desk_key = app.state.wallpaper_key(true).to_string();
        let desk_default = app.state.default_wallpaper_key(true).to_string();
        let _ = skyward_sys::kmsg(&format!(
            "startup: loading the desk wallpaper {desk_key} (default {desk_default})"
        ));
        if let Some(picture) = wallpaper(true, &desk_key, &desk_default) {
            let _ = skyward_sys::kmsg(&format!(
                "startup: the desk wallpaper is {} by {}",
                picture.w, picture.h
            ));
            app.set_wallpaper(picture);
        } else {
            let _ = skyward_sys::kmsg("startup: no desk wallpaper, the desk stays bare");
        }
        let lock_key = app.state.wallpaper_key(false).to_string();
        let lock_default = app.state.default_wallpaper_key(false).to_string();
        let _ = skyward_sys::kmsg(&format!(
            "startup: loading the lock wallpaper {lock_key} (default {lock_default})"
        ));
        if let Some(picture) = wallpaper(false, &lock_key, &lock_default) {
            let _ = skyward_sys::kmsg(&format!(
                "startup: the lock wallpaper is {} by {}",
                picture.w, picture.h
            ));
            app.set_lock_wallpaper(picture);
        } else {
            let _ = skyward_sys::kmsg("startup: no lock wallpaper, the lock stays bare");
        }
        app.refresh();
        let keeper = Keeper::new(&kept);
        // So are the WLAN networks joined then, which the WLAN joins again
        // by itself once it is on.
        let kept_networks = settings::read_networks()?;
        app.set_saved(kept_networks.held().cloned().unwrap_or_default());
        let networks = Keeper::new(&kept_networks);
        skyward_sys::kmsg(&format!(
            "the pages speak {:?}, {}, and the locale named is {}",
            app.state.lang,
            if app.state.language_chosen {
                "the language chosen"
            } else {
                "with none chosen"
            },
            locale.unwrap_or("none")
        ))?;
        // The clock follows the time zone the installed system was last
        // seen set to, or else the one it is built to start in, until the
        // data partition opens and tells which it is set to now. A phone
        // with no system names none, and keeps the zone chosen.
        if app.state.system_zone.is_none() {
            follow_system_zone(&mut app, None, &info)?;
        }
        app.set_now(unix_now()?);
        // The home page tells of a restart into the slot the system does not
        // run from now: an update or a switch left for the next boot.
        if info.slot.is_some() {
            app.set_boot_slots(read_slots());
        }
        app.set_asked(asked(&request));
        let screen = Canvas::new(w, h);
        // A page sliding over another draws on three screens' worth of canvas
        // besides the panel's: made ready now, the first slide finds them so.
        Canvas::keep_ready(w, h, 3);
        let readings = Readings::start(cfg)?;
        let read_at = Instant::now();
        let fastboot = first == Screen::Fastboot;
        let port_at = Instant::now();
        let mut transfer: Option<Transfer> = None;
        let mut transfer_restarts = 0;
        let mut transfer_retry_at = None;
        if app.state.file_transfer {
            match Transfer::start(cfg, &info, app.state.zone()) {
                Ok(t) => transfer = Some(t),
                Err(e) => {
                    // The switch stays on and the start is tried again
                    // once the pages run: turning it off here would
                    // keep it off at every start after.
                    skyward_sys::kmsg(&format!(
                        "file transfer did not start: {e:#}; its switch stays on and it is tried again"
                    ))?;
                    app.report(
                        &skyward_ui::fmt::transfer_failed(app.state.lang, &format!("{e:#}")),
                        monotonic_ms(),
                    );
                    transfer_restarts = 1;
                    transfer_retry_at = Some(Instant::now() + TRANSFER_RETRY);
                }
            }
        }
        let mut fastboot_since = None;
        let mut fastboot_seen = String::new();
        if fastboot {
            // fastbootd needs the boot and health HALs (slot control and
            // battery for getvar/flash); the stock rules start them only
            // on recovery.fastboot_mode=1, which the stock recovery sets
            // as it enters fastboot. Nothing here set it, so the HALs
            // never ran and fastbootd served the port without them until
            // it dropped off the bus (PD2031, 2026-12-13). Ask before the
            // port switches, so they are up when the computer arrives.
            match skyward_sys::set_prop("recovery.fastboot_mode", "1") {
                Ok(()) => {
                    let _ = skyward_sys::kmsg(
                        "fastboot: recovery.fastboot_mode=1, boot and health HALs asked for",
                    );
                }
                Err(e) => {
                    let _ = skyward_sys::kmsg(&format!(
                        "fastboot: recovery.fastboot_mode not set: {e:#}"
                    ));
                }
            }
            if let Err(e) = skyward_sys::usb::switch_fastboot(USB_TIMEOUT) {
                skyward_sys::kmsg(&format!("fastbootd has not taken the port: {e:#}"))?;
                app.report(&format!("{e:#}"), monotonic_ms());
            }
            fastboot_since = Some(Instant::now());
            fastboot_seen = fastboot_snapshot();
            let _ = skyward_sys::kmsg(&format!("fastboot: port handed over: {fastboot_seen}"));
            let (running, link) = fastboot_status()?;
            app.set_fastboot(running, link);
        }
        // The wipe page offers the cache partition where the phone's table has
        // one; a table that does not read leaves it out, and the page still
        // works.
        app.state.cache_partition = match wipe::cache() {
            Ok(cache) => cache.is_some(),
            Err(e) => {
                skyward_sys::kmsg(&format!(
                    "whether the phone has a cache partition is not known: {e:#}"
                ))?;
                false
            }
        };
        app.state.phone_logs = cfg.wipe.logs.len();
        // Skyward lives in a recovery partition of each slot where the phone
        // has them, and the install page then offers to keep it there. Such a
        // phone holds a second system where it also has boot and init_boot
        // partitions in both slots, which a switch writes.
        let by_name = Path::new(skyward_block::BY_NAME);
        let both = |base: &str| -> Result<bool> {
            Ok(by_name.join(format!("{base}_a")).try_exists()?
                && by_name.join(format!("{base}_b")).try_exists()?)
        };
        app.state.recovery_partitions = both("recovery")?;
        app.state.recovery_single =
            !app.state.recovery_partitions && by_name.join("recovery").try_exists()?;
        app.state.edl = cfg.device.edl;
        app.state.dual_boot = app.state.recovery_partitions && both("boot")? && both("init_boot")?;
        // The second system's work; the systems are read at once, for the home
        // page to name the one that starts, once a switch cut off before is
        // finished.
        let systems_worker = match app.state.dual_boot {
            true => Some(systems::Worker::start(cfg.device.os_version_prop.clone())?),
            false => None,
        };
        // fastbootd may write the boot partitions, which the installed system's
        // boot set goes back into first, and finds /metadata as it was; why the
        // boot set could not go back is shown, and fastboot goes on, as the way
        // left to repair the phone.
        if fastboot && app.state.dual_boot {
            let metadata = Path::new("/metadata");
            let mounted = mount::is_mount_point(metadata)?;
            let put_back = skyward_systems::install::ensure_installed();
            if !mounted && mount::is_mount_point(metadata)? {
                mount::umount(metadata)?;
            }
            if let Err(e) = put_back {
                skyward_sys::kmsg(&format!(
                    "the installed system's boot set did not go back before fastboot: {e:#}"
                ))?;
                app.report(&format!("{e:#}"), monotonic_ms());
            }
        }
        let _ = skyward_sys::kmsg("startup: the pages are open, the first frame is next");
        Ok(Pages {
            cfg,
            programs,
            dump,
            app,
            info,
            battery_said: false,
            unread,
            fonts,
            surface: Some(surface),
            surface_retry_at: 0,
            screen,
            inputs,
            started,
            touch_known: false,
            control,
            haptics,
            backlight,
            keeper,
            networks,
            shown_clock: String::new(),
            shown_date: String::new(),
            arriving: Some(Incoming::Arrived),
            readings,
            read_at,
            asked: None,
            blanked: false,
            said_up: false,
            beat_at: 0,
            fastboot,
            port_at,
            fastboot_since,
            fastboot_seen,
            transfer,
            transfer_restarts,
            transfer_retry_at,
            transfer_work: None,
            port_dirty: false,
            sideloading: false,
            misc: bcb::misc(),
            kept: request.work.lasts(),
            leave: if request.shutdown_after {
                Target::PowerOff
            } else {
                Target::System
            },
            leave_at: None,
            request,
            installer: None,
            pending: None,
            rescue_leaves: None,
            eraser: None,
            measurer: None,
            erase_leaves: false,
            rescue_erasing: false,
            decryptor: None,
            closed: Vec::new(),
            auto_decrypt_tried: false,
            auto_decrypt_at: Instant::now(),
            part_worker: None,
            worker: None,
            relabeler: None,
            backuper: None,
            log_exporter: None,
            merger: None,
            systems_worker,
            switch_asked: false,
            switched: false,
            servers: Arc::new(Mutex::new(Vec::new())),
            wlan: None,
            named: Vec::new(),
            scanned_at: Instant::now(),
            checker: None,
            downloader: None,
            wpe: None,
            browser: None,
            browser_root: std::path::PathBuf::from(crate::wpe_test::ROOT),
            browser_temp_confirms: 0,
            browser_overlay: false,
            browser_toast: false,
            browser_audio_on: false,
            browser_volume_written: None,
            skyward_checker: None,
            skyward_updater: None,
            shell: None,
            plugged: None,
            seen: None,
            drive_at: Instant::now(),
            music_child: None,
            music_rx: None,
            store_rx: None,
            store_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            music_file: None,
            music_stream_stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            music_dur: 0,
            music_spawned_at: None,
            music_rapid_exits: 0,
            music_last_spawn: None,
            music_volume_written: None,
        })
    }

    /// Start the work the request in misc asks for, take up what an earlier
    /// start left under way, and bring the port and the WLAN to where the
    /// pages start from.
    fn begin(&mut self) -> Result<()> {
        let cfg = self.cfg;
        match &self.request.work {
            Work::WipeData { reformat } => {
                self.eraser = Some(factory_reset(
                    &mut self.app,
                    self.request.keep_memtag_mode,
                    true,
                    reformat.clone(),
                )?);
                self.erase_leaves = true;
            }
            Work::WipeCache { reformat } => {
                self.eraser = Some(parts_wipe(
                    &mut self.app,
                    vec![Step::Cache],
                    &cfg.wipe.logs,
                    true,
                    reformat.clone(),
                    false,
                )?);
                self.erase_leaves = true;
            }
            Work::Sideload { .. } => {
                self.app.start_sideload();
                self.installer = Some(Installer::start(
                    detach(self.programs.to_vec()),
                    install_options(&self.app),
                )?);
                self.sideloading = true;
            }
            Work::Rescue => {
                self.app.start_rescue();
                self.installer = Some(Installer::rescue(
                    detach(self.programs.to_vec()),
                    install_options(&self.app),
                )?);
                self.sideloading = true;
            }
            Work::Update(update) => {
                self.app
                    .start_asked(update.security, update.package.clone());
                let retry = update.retry > 0;
                if !retry && panicked() {
                    skyward_sys::kmsg(
                        "the phone came here after its kernel stopped, so the update asked for is not installed",
                    )?;
                    self.app.install(
                        skyward_install::Event::Finished(skyward_install::Outcome::Refused(
                            skyward_install::Refusal::Panicked,
                        )),
                        monotonic_ms(),
                    );
                    bcb::clear(&self.misc)?;
                    self.kept = false;
                } else {
                    let (package, needs) =
                        asked::locate(&update.package, self.app.state.cache_partition);
                    skyward_sys::kmsg(&format!(
                        "the update asked for is {package:?}, which needs {needs:?}"
                    ))?;
                    let wanted = Pending {
                        package,
                        needs,
                        retry,
                    };
                    match needs {
                        Needs::Data | Needs::User(_) => {
                            self.app.asked_opening();
                            self.decryptor = Some(Decryptor::start(decrypt::Job::Open)?);
                            self.pending = Some(wanted);
                        }
                        Needs::Nothing | Needs::Cache => {
                            self.installer = Some(install_asked(self.programs, &self.app, wanted)?)
                        }
                    }
                }
            }
            Work::WipeAb { package_size } => {
                self.app.part_work_started(PartKind::Disable, true);
                self.part_worker = Some(partwork::Worker::start(partwork::Task::Disable {
                    package_size: *package_size,
                })?);
            }
            Work::UnshareBlocks => match skyward_vab::current_slot()? {
                Some(slot) => {
                    self.app.part_work_started(PartKind::Unshare, true);
                    self.part_worker =
                        Some(partwork::Worker::start(partwork::Task::Unshare { slot })?);
                }
                // Blocks are only shared by an update's snapshots, and a
                // phone with no slots never has one: there is nothing to
                // undo, and the request is done with.
                None => {
                    let _ = skyward_sys::kmsg(
                        "misc asked to undo shared blocks, and this phone has no slots, so there is nothing to undo",
                    );
                }
            },
            // The installed system is asked for by a word, and the second by
            // its id.
            Work::SwitchSystem { to } => match self.systems_worker.as_mut() {
                Some(worker) => {
                    self.app.switch_asked(if to == "installed" {
                        Who::Installed
                    } else {
                        Who::Other
                    });
                    worker.send(systems::Task::SwitchNamed(to.clone()));
                    self.switch_asked = true;
                }
                // A phone that cannot hold a second system has none to switch
                // to, and the request is done with.
                None => {
                    skyward_sys::kmsg(&format!(
                        "asked to switch to the system {to:?}, which this phone cannot hold"
                    ))?;
                    bcb::clear(&self.misc)?;
                    self.kept = false;
                }
            },
            // The second system's start stopped and brought the recovery up to
            // say why; it still starts next, unless the user switches.
            Work::SystemStopped => {
                let why = self.request.reason.clone().unwrap_or_default();
                skyward_sys::kmsg(&format!("the second system's start stopped: {why}"))?;
                if self.app.state.dual_boot {
                    self.app.system_stopped(why);
                }
            }
            // A reset that keeps files, cut off part way, is gone on with
            // on its page once the user's screen lock has opened their
            // files: it shows as it was set.
            Work::Reset { keeps, systems } => {
                let keep = match keeps {
                    Keeps::Storage => Keep::Storage,
                    Keeps::Backups => Keep::Backups,
                };
                let systems = *systems;
                skyward_sys::kmsg(&format!(
                    "a factory reset keeping {keeps:?} was cut off, and its page shows to go on with it"
                ))?;
                let asked = self.app.reset_cut_off(keep, systems);
                self.carry_out(asked, monotonic_ms())?;
            }
            Work::Menu
            | Work::Exit
            | Work::Fastboot
            | Work::PromptWipeData
            | Work::Unsupported(_) => {}
        }
        // A switch asked for finishes one cut off before itself; fastboot leaves
        // /metadata to fastbootd until the recovery's pages come up.
        if let (Some(worker), false, false) = (
            self.systems_worker.as_mut(),
            self.switch_asked,
            self.fastboot,
        ) {
            worker.send(systems::Task::Resume);
        }
        // The port came up without file transfer, which it offers at rest.
        if self.transfer.is_some()
            && !self.fastboot
            && !self.sideloading
            && let Err(e) = skyward_sys::usb::come_to_rest(USB_TIMEOUT)
        {
            skyward_sys::kmsg(&format!("the port did not take file transfer: {e:#}"))?;
            self.app.report(&format!("{e:#}"), monotonic_ms());
        }
        if let Some(slot) = self.info.slot {
            let standing = skyward_vab::standing(slot)?;
            if matches!(standing, Standing::Merging(_)) && skyward_vab::snapshots_mapped(slot)? {
                skyward_sys::kmsg("the update's merge goes on")?;
                self.merger = Some(merge::Merger::start(slot, false)?);
            }
            self.app.set_update(standing);
        }
        // Without the bundle of the vendor interface's libraries the
        // supplicant does not start, and the WLAN page says why. The WLAN
        // comes on where its switch was left on at the start before, and
        // the pages start with nothing asked of them: work the system asked
        // for goes on with the WLAN off, and fastboot shows no pages until
        // it is left.
        if let Some(w) = &cfg.wlan {
            self.app.state.wlan = Some(Wlan::default());
            let modules = cfg
                .modules
                .sources
                .iter()
                .map(|s| skyward_modules::source_dir(s))
                .collect::<Result<Vec<_>>>()?;
            let libraries = secure::libraries().unwrap_or_else(|e| {
                let _ = skyward_sys::kmsg(&format!(
                    "the vendor interface's libraries are not open: {e:#}"
                ));
                None
            });
            self.wlan = Some(wlan::Worker::start(
                w.clone(),
                modules,
                libraries,
                self.servers.clone(),
            )?);
            if !self.fastboot && !self.request.work.lasts() {
                self.resume_wlan()?;
            }
        }
        self.scanned_at = Instant::now();
        self.app.state.update_server = cfg.update.is_some();
        self.drive_at = Instant::now();
        let _ = skyward_sys::kmsg("startup: begin is done, the loop starts");
        Ok(())
    }

    /// One turn of the loop: the page is shown as it stands, the loop waits
    /// for something to happen, and what happened is taken in. What the work
    /// under way told comes first, so a touch acts on the page as it now
    /// stands.
    fn turn(&mut self, sleeper: &Sleeper, uevents: &uevent::Listener) -> Result<()> {
        let now = monotonic_ms();
        // A loop that keeps turning is a system that is still there, and this
        // is how it says so: the parent is watching for silence, and a page
        // waiting for a touch produces nothing else for it to watch. A beat
        // that cannot be written costs one report of being alive, not the
        // page.
        if now.saturating_sub(self.beat_at) >= crate::supervise::BEAT_EVERY {
            self.beat_at = now;
            if let Err(e) = crate::supervise::beat() {
                eprintln!("heartbeat: {e:#}");
            }
        }
        if self.leave_at.is_some_and(|at| now >= at) {
            self.leave_at = None;
            self.leave_to(self.leave, now);
        }
        if !self.touch_known && self.started.elapsed() >= TOUCH_WAIT {
            self.touch_known = true;
            if !self.inputs.has_panel() {
                skyward_sys::kmsg("no touch panel came up; the pages are worked with the keys")?;
                self.app.touchscreen_missing();
            }
        }
        self.tick(now)?;
        self.take_readings(now)?;
        // In fastboot the page follows fastbootd and the cable each second.
        if self.fastboot && self.port_at.elapsed().as_secs() >= 1 {
            let (running, link) = fastboot_status()?;
            self.app.set_fastboot(running, link);
            self.port_at = Instant::now();
            // A drop names its layer: whichever field changed first
            // between snapshots is where the port went (daemon, gadget,
            // controller, or a switch away), with how long it held.
            let seen = fastboot_snapshot();
            if seen != self.fastboot_seen {
                let held = self
                    .fastboot_since
                    .map(|t| t.elapsed().as_secs())
                    .unwrap_or(0);
                let _ = skyward_sys::kmsg(&format!(
                    "fastboot: after {held}s: {seen} (was: {})",
                    self.fastboot_seen
                ));
                self.fastboot_seen = seen;
            }
        }
        let (lit, shown) = self.show(now)?;
        self.wait(sleeper, uevents, now, lit, shown)?;
        let now = monotonic_ms();
        for slept in sleeper.slept() {
            match slept {
                // The clock the pages count on stood still meanwhile, and
                // the phone's secure hardware went on counting its wait.
                Slept::Woke => {
                    skyward_sys::kmsg("the phone slept and woke")?;
                    if let Data::Locked { user, .. } = self.app.state.data {
                        self.app
                            .held_off(decrypt::held_off(user)?.unwrap_or(0), now);
                    }
                }
                Slept::Refused(why) => {
                    skyward_sys::kmsg(&format!("the phone did not sleep: {why}"))?
                }
            }
        }
        if uevents.heard()? {
            self.readings.ask();
            self.asked = Some(Instant::now());
        }
        let mut drive_told = None;
        if self.drive_at.elapsed().as_secs() >= 1 {
            drive_told = look_for_drive(&mut self.plugged, &mut self.seen)?;
            self.drive_at = Instant::now();
        }
        self.installer_told(now)?;
        self.eraser_told(now)?;
        self.measurer_told();
        self.files_told(now)?;
        self.relabel_told(now);
        self.parts_told(now)?;
        self.backup_told(now);
        self.logs_told(now);
        self.merge_told(now)?;
        self.systems_told(now)?;
        self.wlan_told(now)?;
        self.keep_settings(now)?;
        self.updates_told(now)?;
        self.wpe_told(now)?;
        self.browser_told(now);
        self.skyward_told(now)?;
        self.decrypt_told(now)?;
        self.auto_decrypt()?;
        self.shell_told()?;
        self.music_told();
        self.store_told();
        self.take_in(drive_told, now)?;
        self.offer_storage(now)
    }

    /// What time passing asks for: the motor's clicks and ticks, what a key
    /// of the on-screen keyboard held down types again and again, and the
    /// status bar's clock drawn again as its minute turns.
    fn tick(&mut self, now: u64) -> Result<()> {
        let effects = self.app.tick(now);
        self.carry_out(effects, now)?;
        self.read_clock()
    }

    /// Read the system clock for the pages, and have the status bar's
    /// clock drawn again where it shows another minute.
    fn read_clock(&mut self) -> Result<()> {
        let unix = unix_now()?;
        self.app.set_now(unix);
        let zone = self.app.state.zone();
        let time = skyward_ui::fmt::clock(unix, zone);
        let date = skyward_ui::fmt::lock_date(self.app.state.lang, unix, zone);
        if time != self.shown_clock || date != self.shown_date {
            self.shown_clock = time;
            self.shown_date = date;
            self.app.redraw();
        }
        Ok(())
    }

    /// One click of the motor, as strong as the settings say.
    fn click(&mut self) -> Result<()> {
        if let Some(h) = &mut self.haptics {
            h.click(self.app.state.vibration)?;
        }
        Ok(())
    }

    /// The motor's ticks of the screen going off.
    fn ticks(&mut self) -> Result<()> {
        if let Some(h) = &mut self.haptics {
            h.ticks()?;
        }
        Ok(())
    }

    /// The timer's long note, started with its notice and stopped by its
    /// key. It is a notice rather than a touch, so the touch-vibration
    /// switch does not quiet it; the strength slider still does.
    fn timer_alarm(&mut self, on: bool) -> Result<()> {
        if let Some(h) = &mut self.haptics {
            if on {
                h.alarm(self.app.state.vibration)?;
            } else {
                h.stop_alarm()?;
            }
        }
        Ok(())
    }

    /// Take in the readings taken since the last turn.
    fn take_readings(&mut self, now: u64) -> Result<()> {
        for reading in self.readings.taken() {
            match reading {
                Reading::Battery(battery, at) => {
                    if self.asked.is_some_and(|asked| at >= asked) {
                        self.asked = None;
                    }
                    untaken(
                        &mut self.unread.battery,
                        "the battery",
                        battery.as_ref().err(),
                    )?;
                    if let Ok(battery) = battery
                        && (!self.battery_said || battery != self.info.battery)
                    {
                        plug(&mut self.app, &self.info.battery, &battery, now)?;
                        self.app.battery(battery.as_ref());
                        self.battery_said = battery.is_some();
                        self.info.battery = battery;
                        self.app.refresh();
                    }
                }
                Reading::All(all, at) => {
                    if self.asked.is_some_and(|asked| at >= asked) {
                        self.asked = None;
                    }
                    untaken(
                        &mut self.unread.details,
                        "the phone's details",
                        all.as_ref().as_ref().err(),
                    )?;
                    if all.is_ok() {
                        self.app.came(Missing::Details);
                    }
                    if let Ok(all) = *all
                        && at >= self.read_at
                        && all != self.info
                    {
                        plug(&mut self.app, &self.info.battery, &all.battery, now)?;
                        self.app.battery(all.battery.as_ref());
                        self.info = all;
                        self.app.refresh();
                    }
                }
            }
        }
        Ok(())
    }

    /// Put the page on the panel where it changed, and light the panel,
    /// rest it or turn it off as the page asks. Gives whether the panel is
    /// lit, and whether a frame was shown.
    fn show(&mut self, now: u64) -> Result<(bool, bool)> {
        let panel = self.app.panel(now);
        let mut shown = false;
        // The display is gone: it was lost, not lent — the browser no
        // longer takes it. Try to take it back, at most once a second,
        // so a lost panel comes back on its own instead of leaving the
        // phone blind with the pages still turning. A display that will
        // not come back is reported in the kernel log, and the turn
        // ends with nothing shown rather than stopping the pages over
        // it; the next turn tries again.
        if self.surface.is_none() && now >= self.surface_retry_at {
            self.surface_retry_at = now + 1000;
            match KmsSurface::open("/dev/dri/card0") {
                Ok(surface) => {
                    self.surface = Some(surface);
                }
                Err(e) => {
                    let _ = skyward_sys::kmsg(&format!("the display did not come back: {e:#}"));
                    return Ok((panel.is_some(), false));
                }
            }
        }
        let Some(surface) = self.surface.as_mut() else {
            return Ok((panel.is_some(), false));
        };
        // The browser stands over the pages, and the pages'
        // overlays over it: whichever of the two is on top is
        // the one composed, and a change of top redraws.
        let overlay = self.browser.is_some() && self.app.overlay_open(now);
        if overlay != self.browser_overlay {
            self.browser_overlay = overlay;
            if overlay {
                if let Some(browser) = &mut self.browser {
                    browser.cancel_finger(now);
                }
                self.app.redraw();
            } else if let Some(browser) = &mut self.browser {
                browser.mark_dirty();
            }
        }
        let browser_visible = self.browser.is_some() && !overlay;
        let toast = self.app.toast(now).map(str::to_string);
        if toast.is_some() != self.browser_toast {
            self.browser_toast = toast.is_some();
            if let Some(browser) = &mut self.browser {
                browser.mark_dirty();
            }
        }
        if panel.is_some() {
            // A display turned off comes on again with a frame drawn for it.
            // The browser redraws on its own changes and on the
            // pages' — the clock turning, a battery reading — so
            // its status bar stays live between snapshot frames.
            let app_dirty = self.app.take_dirty();
            let browser_dirty =
                browser_visible && self.browser.as_mut().is_some_and(|b| b.needs_draw(now));
            if app_dirty || browser_dirty || !surface.is_on() {
                let t0 = Instant::now();
                if browser_visible {
                    let theme = self.app.theme();
                    let bar = self.app.bar(&self.shown_clock, &self.info);
                    if let Some(browser) = &mut self.browser {
                        browser.draw(
                            &mut self.screen,
                            &theme,
                            &self.fonts,
                            &bar,
                            toast.as_deref(),
                            now,
                        );
                    }
                } else {
                    self.app.compose(
                        &mut self.screen,
                        &self.fonts,
                        &self.info,
                        &self.shown_clock,
                        &self.shown_date,
                        now,
                    );
                }
                // A display can refuse a frame: one just back from a sleep,
                // before its driver has resumed, most of all. One refused
                // frame is not the end of the pages — the panel is left as
                // it was and the next turn draws it again.
                if let Err(e) = surface.present(&self.screen) {
                    skyward_sys::kmsg(&format!("the panel did not take a frame: {e:#}"))?;
                    return Ok((panel.is_some(), false));
                }
                // media35: this logged every presented frame to
                // the run log file (a write syscall in the present
                // path, up to 60/s in the browser). Slow frames
                // only; the present-skyward line carries cadence.
                let frame_ms = t0.elapsed().as_millis();
                if frame_ms > 40 {
                    eprintln!("frame {:?} in {} ms (slow)", self.app.screen(), frame_ms);
                }
                if let Some(path) = self.dump {
                    fs::write(path, &self.screen.data)
                        .with_context(|| format!("write {}", path.display()))?;
                }
                // A frame is on the panel: from here on the phone has a
                // system that can be said to have been running. Written once,
                // and never worth stopping the pages over.
                if !self.said_up {
                    self.said_up = true;
                    if let Err(e) = fs::write(crate::supervise::up(), b"") {
                        // Losing this costs the difference between the two
                        // failure screens, not the pages: a system that ran
                        // and then stopped would be reported as one that
                        // never started, which is one line of a panel that
                        // is about to be drawn anyway.
                        let _ =
                            skyward_sys::kmsg(&format!("could not say the panel came up: {e:#}"));
                    }
                    let _ = skyward_sys::kmsg("startup: the first frame is on the panel");
                }
                shown = true;
            }
            self.blanked = false;
        } else if !self.blanked {
            // Black out the panel's frame memory before the backlight goes
            // to 0, so an OLED that floors the backlight above zero rather
            // than cutting it shows nothing as it goes off. A frame the
            // display refuses here is nothing to end the pages over: it is
            // dark either way.
            self.screen.data.fill(0);
            let _ = surface.present(&self.screen);
            let _ = surface.settle();
            self.blanked = true;
        }
        // After the frame is on the panel, so a panel coming back on lights
        // with what it should show now, never with what it showed when it
        // went off.
        if let Some(backlight) = &mut self.backlight {
            if backlight.level == 0 && panel.is_some() {
                surface.settle()?;
            }
            backlight.show(panel)?;
        }
        if panel.is_some() {
            // Lit, a panel that came on again switches to its fastest
            // refresh.
            surface.speed_up()?;
        } else {
            // With the backlight off, the panel rests, and the touch
            // controller following it stops drawing power. One resting
            // already is left as it is: the display is never turned off
            // from here, so that a key always lights it again (the note
            // above says why).
            surface.rest()?;
        }
        Ok((panel.is_some(), shown))
    }

    /// Wait until something the loop listens to has something, or the page
    /// is due to change; the phone is let sleep meanwhile where nothing
    /// needs it awake. `lit` and `shown` are as [`Pages::show`] gave them.
    fn wait(
        &mut self,
        sleeper: &Sleeper,
        uevents: &uevent::Listener,
        now: u64,
        lit: bool,
        shown: bool,
    ) -> Result<()> {
        // A page at rest draws the rows it has yet to while nothing else
        // is to be done, a band at a time, looking for input between bands.
        let ahead = lit
            && !shown
            && (self.browser.is_none() || self.browser_overlay)
            && self.app.draw_ahead(&self.fonts, &self.info);
        // A frame shown has waited for the one before it to reach the
        // panel, which keeps the loop to the panel's pace; otherwise the CPU
        // gets at least a millisecond.
        let floor = if shown { 0 } else { 1 };
        // The page has been drawn since `now` was taken, so what is left to
        // wait is what the deadline has left, not the whole of what it asked
        // for when it was: a frame that costs a while would otherwise be
        // added to every frame's pace.
        let until_due = self
            .app
            .deadline(now)
            .map(|d| d.saturating_sub(monotonic_ms()) as i32);
        let timeout = if ahead {
            0
        } else {
            until_due.map_or(1000, |t| t.clamp(floor, 1000))
        };
        // The browser's snapshot stream is a file, not a
        // descriptor the wait can hear: while it stands, the
        // loop turns at least every 12 ms to poll it — a
        // snapshot costs ~182 ms to make, so this adds no
        // pressure the launcher feels, and touch, keys and the
        // status bar stay live between frames. Under an
        // overlay it only needs its crash heard promptly.
        let timeout = if self.browser.is_some() && lit {
            // Wake at the next present slot (never past the
            // old 12 ms poll): a frame landing just after a
            // slot used to wait out a whole extra poll period
            // before it was even read, which held presented
            // fps near 37 and added its wait to every age.
            let due = self
                .browser
                .as_ref()
                .map_or(12, |b| b.present_due_in_ms(monotonic_ms()).min(12) as i32);
            timeout.min(if self.browser_overlay {
                100
            } else {
                due.max(1)
            })
        } else {
            timeout
        };
        sleeper.allow(self.may_sleep()?);
        let mut fds = vec![self.inputs.fd(), uevents.fd(), sleeper.fd()];
        if let Some(i) = &self.installer {
            fds.push(i.fd());
        }
        if let Some(c) = &self.control {
            fds.push(c.fd());
        }
        if let Some(e) = &self.eraser {
            fds.push(e.fd());
        }
        if let Some(m) = &self.measurer {
            fds.push(m.fd());
        }
        if let Some(sh) = &self.shell {
            fds.extend(sh.fds());
        }
        if let Some(w) = &self.worker {
            fds.push(w.fd());
        }
        if let Some(r) = &self.relabeler {
            fds.push(r.fd());
        }
        if let Some(b) = &self.backuper {
            fds.push(b.fd());
        }
        if let Some(l) = &self.log_exporter {
            fds.push(l.fd());
        }
        if let Some(m) = &self.merger {
            fds.push(m.fd());
        }
        if let Some(d) = &self.decryptor {
            fds.push(d.fd());
        }
        if let Some(p) = &self.part_worker {
            fds.push(p.fd());
        }
        if let Some(w) = &self.wlan {
            fds.push(w.fd());
        }
        if let Some(c) = &self.checker {
            fds.push(c.fd());
        }
        if let Some(d) = &self.downloader {
            fds.push(d.fd());
        }
        if let Some(w) = &self.wpe {
            fds.push(w.worker.fd());
        }
        if let Some(b) = &self.browser {
            fds.push(b.event_fd());
        }
        if let Some(c) = &self.skyward_checker {
            fds.push(c.fd());
        }
        if let Some(u) = &self.skyward_updater {
            fds.push(u.fd());
        }
        if let Some(s) = &self.systems_worker {
            fds.push(s.fd());
        }
        fds.push(self.readings.fd());
        wait(&fds, timeout)
    }

    /// Whether the phone may sleep. With the display off, it sleeps unless
    /// something needs it awake: work under way, fastboot or sideload, a
    /// restart on its way, a command running in the terminal, a network
    /// being joined, the battery read after a uevent, or a computer on the
    /// USB port, whose adb and file transfer stay up.
    fn may_sleep(&self) -> Result<bool> {
        let systems_busy = self
            .systems_worker
            .as_ref()
            .is_some_and(systems::Worker::busy);
        let busy = self.installer.is_some()
            || self.eraser.is_some()
            || self.worker.is_some()
            || self.relabeler.is_some()
            || self.backuper.is_some()
            || self.log_exporter.is_some()
            || self.merger.is_some()
            || self.decryptor.is_some()
            || self.part_worker.is_some()
            || self.checker.is_some()
            || self.downloader.is_some()
            || self.wpe.is_some()
            || self.browser.is_some()
            || self.skyward_checker.is_some()
            || self.skyward_updater.is_some()
            || systems_busy;
        let joining = self
            .app
            .state
            .wlan
            .as_ref()
            .and_then(|w| w.joined.as_ref())
            .is_some_and(|j| matches!(j.stage, Joining::Joining | Joining::Addressing));
        let running = match &self.shell {
            Some(sh) => !sh.waiting()?,
            None => false,
        };
        // The display is never turned off now, only rested, so this is
        // nought and the phone is not suspended at all: a suspend takes the
        // display's driver with it, and the commit that lights the panel
        // again is the one that was being refused. It comes back as a whole
        // once resting alone is seen to light every time.
        Ok(self.surface.as_ref().is_some_and(|s| s.is_off())
            && !busy
            && !self.fastboot
            && !self.sideloading
            && self.leave_at.is_none()
            && !joining
            && !running
            && self.asked.is_none()
            && usb_link()? != UsbLink::Connected)
    }

    /// The request in misc is done with: a restart from here on starts the
    /// system rather than coming back to what it asked.
    fn done_with_request(&mut self) -> Result<()> {
        // A reset that keeps files and is not through has its own request
        // in misc, which stays: the phone comes back to it until it is.
        if self.kept && !self.app.state.reset_unfinished {
            bcb::clear(&self.misc)?;
            self.kept = false;
        }
        Ok(())
    }

    /// The mount page shows the partitions as they are when it opens and
    /// after each change; why they cannot be read is the page's to say.
    fn mounts(&self) -> Result<Vec<skyward_ui::app::MountRow>, String> {
        read_mounts(self.programs).map_err(|e| format!("{e:#}"))
    }
}

/// What the work under way told since the last turn, each kind of work
/// taken in by a method of its own.
impl Pages<'_> {
    /// What the installer told: its page follows it, and its end starts
    /// what the package, the request or rescue asked for after it.

    /// Play `path` with the mmap player, replacing any song already
    /// loaded. The player's stderr goes to the recovery log through
    /// kmsg-tagged lines it writes itself. An online song's path
    /// is `netease:<id>`: its stream address is resolved on a
    /// thread (rotating past any that fail), then streamed into
    /// the cache file while the player decodes it.
    fn music_play(&mut self, path: &str) {
        self.music_stop();
        self.music_dur = self.app.music_song_dur(path);
        if path.starts_with("netease:") || path.starts_with("gd:") {
            // Candidates from the tapped song onward, at most
            // five: a stream that fails (or turns out to be a
            // trial clip after all) rotates to the next free
            // song instead of stopping.
            let online = self.app.music_online_songs();
            let at = online.iter().position(|s| s.path == path).unwrap_or(0);
            let candidates: Vec<MusicSong> = online.into_iter().skip(at).take(5).collect();
            let candidates = if candidates.is_empty() {
                vec![MusicSong {
                    name: path.to_string(),
                    path: path.to_string(),
                    dur_sec: self.music_dur,
                }]
            } else {
                candidates
            };
            self.music_stream_stop
                .store(false, std::sync::atomic::Ordering::Relaxed);
            let stop = self.music_stream_stop.clone();
            let servers = self.servers.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.music_rx = Some(rx);
            std::thread::spawn(move || {
                use skyward_net::music::{OnlineSong, Resolved, Source};
                let agent = skyward_net::http::agent_timed(
                    servers.clone(),
                    Duration::from_secs(8),
                    Duration::from_secs(10),
                );
                for song in &candidates {
                    if stop.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    let (source, id) = match song.path.split_once(':') {
                        Some(("netease", id)) => (Source::Netease, id.to_string()),
                        Some(("gd", id)) => (Source::Gd, id.to_string()),
                        _ => continue,
                    };
                    let ask = OnlineSong {
                        title: song.name.clone(),
                        artist: String::new(),
                        album: String::new(),
                        dur_sec: song.dur_sec,
                        source,
                        id,
                    };
                    let _ = tx.send(MusicMsg::Status(format!(
                        "正在取流《{}》· {}…",
                        song.name,
                        source.label()
                    )));
                    match skyward_net::music::resolve(&agent, &ask) {
                        Ok(Resolved::Trial(why)) => {
                            let _ = skyward_sys::kmsg(&format!(
                                "music: {} {} is a trial clip ({why}), rotating",
                                source.label(),
                                song.path
                            ));
                            let _ = tx.send(MusicMsg::Status(format!(
                                "《{}》是{why}，已跳过，换下一首…",
                                song.name
                            )));
                            continue;
                        }
                        Ok(Resolved::Url(url)) => {
                            use std::hash::{Hash, Hasher};
                            let mut hasher = std::collections::hash_map::DefaultHasher::new();
                            song.path.hash(&mut hasher);
                            let file = format!("/tmp/skyward-music/{:016x}.mp3", hasher.finish());
                            let done = format!("{file}.done");
                            let cached = std::fs::metadata(&file).is_ok_and(|m| m.len() > 0)
                                && std::path::Path::new(&done).exists();
                            if !cached {
                                let _ = std::fs::remove_file(&done);
                                let stream_tx = tx.clone();
                                let stream_stop = stop.clone();
                                let stream_servers = servers.clone();
                                let target = std::path::PathBuf::from(&file);
                                let label = source.label();
                                std::thread::spawn(move || {
                                    let agent = skyward_net::http::agent(stream_servers);
                                    let mut last = 0u64;
                                    let result = skyward_net::music::stream_to(
                                        &agent,
                                        &url,
                                        &target,
                                        &stream_stop,
                                        &mut |done_b, total| {
                                            if done_b / (256 * 1024) != last {
                                                last = done_b / (256 * 1024);
                                                let _ = stream_tx.send(MusicMsg::Status(
                                                    if total > 0 {
                                                        format!(
                                                            "在线播放中（已缓冲 {}%）· {label}",
                                                            done_b * 100 / total
                                                        )
                                                    } else {
                                                        format!("在线播放中… · {label}")
                                                    },
                                                ));
                                            }
                                        },
                                    );
                                    if let Err(e) = result {
                                        let _ = skyward_sys::kmsg(&format!(
                                            "music: stream failed: {e:#}"
                                        ));
                                        let _ = stream_tx.send(MusicMsg::Status(format!(
                                            "在线流失败：{e:#}（检查 WiFi/网络）"
                                        )));
                                    }
                                });
                            }
                            let _ = tx.send(MusicMsg::PlayFile {
                                file,
                                song: song.clone(),
                            });
                            return;
                        }
                        Err(e) => {
                            let _ = skyward_sys::kmsg(&format!(
                                "music: resolve {} {} failed: {e:#}",
                                source.label(),
                                song.path
                            ));
                            let _ = tx.send(MusicMsg::Status(format!(
                                "《{}》取流失败：{e:#}，换下一首…",
                                song.name
                            )));
                            continue;
                        }
                    }
                }
                let _ = tx.send(MusicMsg::Status(
                    "这几首取流失败，换个关键词或点后面的歌试试".to_string(),
                ));
            });
            return;
        }
        self.music_play_file(path, 0);
    }

    /// media49: hand the persisted media volume (0..15 steps,
    /// the music page slider / volume keys / panel) to the
    /// player as a percent in its control file. The player polls
    /// it per chunk and gains in software, so a change sounds at
    /// once without restarting the song; written before spawn
    /// and on every change while playing (`music_told`).
    fn music_volume_file(&mut self) {
        let step = self.app.state.media_volume.min(15);
        if self.music_volume_written == Some(step) {
            return;
        }
        let percent = step as u32 * 100 / 15;
        match std::fs::write("/tmp/skyward-music-volume", format!("{percent}\n")) {
            Ok(()) => {
                self.music_volume_written = Some(step);
                let _ = skyward_sys::kmsg(&format!(
                    "music: volume step {step}/15 -> {percent}% to player"
                ));
            }
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!("music: volume file write failed: {e}"));
            }
        }
    }

    fn music_play_file(&mut self, file: &str, start_sec: u32) {
        // media41: never spawn at/past the end (instant EOF ->
        // respawn loop, 38 spawns in media40 log), and debounce
        // an identical spawn within 2 s / after rapid exits.
        let start_sec = if self.music_dur > 0 && start_sec >= self.music_dur {
            0
        } else {
            start_sec
        };
        if let Some((f, sec, at)) = &self.music_last_spawn {
            if f == file && *sec == start_sec && at.elapsed().as_secs() < 2 {
                let _ = skyward_sys::kmsg("music: spawn debounced (identical play <2s)");
                return;
            }
        }
        if self.music_rapid_exits >= 3 {
            if let Some(at) = self.music_spawned_at {
                if at.elapsed().as_secs() < 10 {
                    let _ = skyward_sys::kmsg(
                        "music: player failing instantly, backing off 10s (no auto-respawn)",
                    );
                    self.app.music_ended();
                    return;
                }
            }
            self.music_rapid_exits = 0;
        }
        self.music_last_spawn = Some((file.to_string(), start_sec, Instant::now()));
        self.music_file = Some(file.to_string());
        self.music_volume_file();
        match std::process::Command::new("/system/bin/audio-probe")
            .arg("play")
            .arg(file)
            .arg(start_sec.to_string())
            .arg(self.music_dur.to_string())
            .spawn()
        {
            Ok(child) => {
                let _ = skyward_sys::kmsg(&format!(
                    "music: playing {file} from {start_sec}s dur={}s pid={}",
                    self.music_dur,
                    child.id()
                ));
                self.music_spawned_at = Some(Instant::now());
                self.music_child = Some(child);
            }
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!("music: cannot start player for {file}: {e}"));
                self.app.music_ended();
            }
        }
    }

    /// Fetch the Aether catalogue from ovo1179 on a thread;
    /// results land via `store_told`.
    fn store_load(&mut self) {
        let servers = self.servers.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.store_rx = Some(rx);
        std::thread::spawn(move || {
            let agent = skyward_net::http::agent_timed(
                servers,
                Duration::from_secs(8),
                Duration::from_secs(15),
            );
            let msg = match skyward_net::store::fetch_catalog(&agent) {
                Ok(catalog) => {
                    // Both registries: the real one on /data
                    // and the temp one generic files use
                    // while /data is encrypted. /data wins a
                    // shared id (it is the lasting record).
                    let mut paths: Vec<(String, String)> = Vec::new();
                    for dir in [
                        skyward_net::store::TEMP_STORE_DIR,
                        skyward_net::store::STORE_DIR,
                    ] {
                        let reg = skyward_net::store::Registry::load(Path::new(dir));
                        for entry in reg.installed {
                            paths.retain(|(id, _)| id != &entry.id);
                            paths.push((entry.id, entry.path));
                        }
                    }
                    let installed: Vec<String> =
                        paths.iter().map(|(id, _)| id.clone()).collect();
                    let status = format!("ovo1179 商店 · {} 个应用", catalog.apps.len());
                    StoreMsg::Catalog(catalog.apps, installed, paths, status)
                }
                Err(e) => {
                    let full = format!("{e:#}");
                    let _ = skyward_sys::kmsg(&format!("store: catalogue failed: {full}"));
                    StoreMsg::Failed(format!(
                        "商店加载失败：{full}（检查 WiFi 是否已连，再点重试）"
                    ))
                }
            };
            let _ = tx.send(msg);
        });
    }

    /// Download, hash-verify and install one store app on a
    /// thread. Zip/update kinds only download + verify here;
    /// the installer is handed the file solely after the
    /// owner's confirm tap on the detail page.
    fn store_install(&mut self, app: skyward_net::store::App) {
        let servers = self.servers.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.store_rx = Some(rx);
        self.store_cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let cancel = self.store_cancel.clone();
        std::thread::spawn(move || {
            let msg = (|| -> StoreMsg {
                // No decrypted /data, no store — except a
                // generic file, which the owner asked to land
                // in Download or, failing that, the temp
                // folder (media52). Everything else refuses
                // plainly instead of installing into RAM.
                let data_dir = Path::new(skyward_net::store::STORE_DIR);
                let data_ready = std::fs::create_dir_all(data_dir).is_ok()
                    && crate::wpe_test::data_writable();
                if !data_ready && app.kind != skyward_net::store::Kind::File {
                    return StoreMsg::Failed(
                        "数据分区还没解密，商店装不了东西。先解密 /data 再来。".to_string(),
                    );
                }
                let dir = if data_ready {
                    data_dir
                } else {
                    Path::new(skyward_net::store::TEMP_STORE_DIR)
                };
                // Collisions step aside; the app's own
                // previous file (either registry) or same
                // bytes may be overwritten.
                let own = [
                    skyward_net::store::STORE_DIR,
                    skyward_net::store::TEMP_STORE_DIR,
                ]
                .iter()
                .filter_map(|d| {
                    skyward_net::store::Registry::load(Path::new(d))
                        .installed
                        .into_iter()
                        .find(|i| i.id == app.id)
                        .map(|i| PathBuf::from(i.path))
                })
                .next();
                let dest = skyward_net::store::unique_dest(
                    &skyward_net::store::dest_path(&app, data_ready),
                    &app.sha256,
                    own.as_deref(),
                );
                let agent = skyward_net::http::agent_timed(
                    servers,
                    Duration::from_secs(8),
                    Duration::from_secs(30),
                );
                let id = app.id.clone();
                let tx2 = tx.clone();
                let mut last = 0.0f32;
                let fetched = skyward_net::download::fetch(
                    &agent,
                    &app.url,
                    &dest,
                    &skyward_net::download::Sum::Sha256(app.sha256.clone()),
                    Some(app.size),
                    &cancel,
                    &mut |progress| {
                        let (done, total) = match progress {
                            skyward_net::download::Progress::Checking { done, total }
                            | skyward_net::download::Progress::Downloading { done, total } => {
                                (done, total)
                            }
                        };
                        let share = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        if (share - last).abs() > 0.02 || share >= 1.0 {
                            last = share;
                            let _ = tx2.send(StoreMsg::Progress(id.clone(), share));
                        }
                    },
                );
                if let Err(e) = fetched {
                    let full = format!("{e:#}");
                    let _ = skyward_sys::kmsg(&format!("store: install {} failed: {full}", app.id));
                    // A hash mismatch never leaves the file in
                    // place (download::fetch renames only on a
                    // verified digest); say so plainly.
                    return StoreMsg::Failed(format!("下载/校验失败，已拒绝安装：{full}"));
                }
                let mut reg = skyward_net::store::Registry::load(dir);
                reg.record(&app, &dest);
                if let Err(e) = reg.save(dir) {
                    return StoreMsg::Failed(format!("装好了但记录没写上：{e:#}"));
                }
                let pending = if app.kind.needs_confirm() {
                    Some(dest.to_string_lossy().into_owned())
                } else {
                    None
                };
                let saved = Some(dest.to_string_lossy().into_owned());
                let status = match app.kind {
                    skyward_net::store::Kind::Wallpaper => {
                        format!("{} 已下载，正在设为桌面壁纸…", app.name)
                    }
                    skyward_net::store::Kind::Zip => {
                        format!("{} 已下载并校验通过，点「确认刷入」才进安装页", app.name)
                    }
                    skyward_net::store::Kind::Update => format!(
                        "{} 已下载并校验通过，点「确认安装更新」才进安装页",
                        app.name
                    ),
                    skyward_net::store::Kind::Music => {
                        format!("{} 已装到 /sdcard/Music", app.name)
                    }
                    skyward_net::store::Kind::Book => {
                        format!("{} 已装到 /sdcard/Books", app.name)
                    }
                    skyward_net::store::Kind::File if data_ready => {
                        format!("{} 已下载到 {}", app.name, dest.display())
                    }
                    skyward_net::store::Kind::File => format!(
                        "{} 已下载到临时文件夹 {}，重启后消失",
                        app.name,
                        dest.display()
                    ),
                };
                StoreMsg::Installed(app, pending, saved, status)
            })();
            let _ = tx.send(msg);
        });
    }

    /// Remove an installed store app's file + registry entry.
    fn store_uninstall(&mut self, app: skyward_net::store::App) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.store_rx = Some(rx);
        std::thread::spawn(move || {
            // Either registry may hold it: /data, or the
            // temp one a generic file used while encrypted.
            let mut found = false;
            let mut failure: Option<String> = None;
            for dir in [
                skyward_net::store::STORE_DIR,
                skyward_net::store::TEMP_STORE_DIR,
            ] {
                let dir = Path::new(dir);
                let mut reg = skyward_net::store::Registry::load(dir);
                if let Some(installed) = reg.forget(&app.id) {
                    found = true;
                    let _ = std::fs::remove_file(&installed.path);
                    if let Err(e) = reg.save(dir) {
                        failure = Some(format!("卸载记录没写上：{e:#}"));
                    }
                }
            }
            let msg = match (found, failure) {
                (true, None) => {
                    StoreMsg::Uninstalled(app.id.clone(), format!("{} 已卸载", app.name))
                }
                (true, Some(why)) => StoreMsg::Failed(why),
                (false, _) => StoreMsg::Failed("这个应用不在已安装记录里".to_string()),
            };
            let _ = tx.send(msg);
        });
    }

    /// Store work reporting back: catalogue, progress,
    /// install/uninstall outcomes. A wallpaper install is
    /// applied here, on the UI thread, through the same
    /// custom-wallpaper path the personalization page uses.
    fn store_told(&mut self) {
        let msgs: Vec<StoreMsg> = match self.store_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for msg in msgs {
            match msg {
                StoreMsg::Catalog(apps, installed, paths, status) => {
                    self.app.set_store_catalog(apps, installed, paths, status)
                }
                StoreMsg::Progress(id, share) => self.app.set_store_progress(&id, share),
                StoreMsg::Installed(app, pending, saved, status) => {
                    if app.kind == skyward_net::store::Kind::Wallpaper {
                        let path = skyward_net::store::install_path(&app);
                        let applied = (|| -> Result<()> {
                            let bytes = std::fs::read(&path)?;
                            let picture = Canvas::from_png_bounded(
                                &bytes,
                                Canvas::WALLPAPER_MAX_SIDE,
                                Canvas::WALLPAPER_MAX_PIXELS,
                            )
                            .context("wallpaper is not a PNG the phone can hold")?;
                            stored::write_bytes(&custom_wallpaper_path(true), &bytes)
                                .context("wallpaper was not kept")?;
                            self.app.state.desk_wallpaper =
                                skyward_ui::app::CUSTOM_WALLPAPER_KEY.to_string();
                            self.app.set_wallpaper(picture);
                            Ok(())
                        })();
                        let status = match applied {
                            Ok(()) => format!("{} 已设为桌面壁纸", app.name),
                            Err(e) => format!("壁纸下载好了但没设上：{e:#}"),
                        };
                        self.app.store_installed_done(&app.id, pending, saved, status);
                    } else {
                        self.app.store_installed_done(&app.id, pending, saved, status);
                    }
                }
                StoreMsg::Uninstalled(id, status) => self.app.store_uninstalled_done(&id, status),
                StoreMsg::Failed(status) => self.app.store_failed(status),
            }
        }
    }

    /// Search NetEase free music on a thread;
    /// results land via `music_told`. The full error goes to the
    /// log; the status line carries it whole too (the page wraps
    /// it), with a plain timeout message where that is the cause.
    fn music_search(&mut self, query: &str) {
        let servers = self.servers.clone();
        let query = query.to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        self.music_rx = Some(rx);
        std::thread::spawn(move || {
            let agent = skyward_net::http::agent_timed(
                servers,
                Duration::from_secs(8),
                Duration::from_secs(10),
            );
            let msg = match skyward_net::music::search(&agent, &query) {
                Ok(found) => {
                    let source = found.first().map(|s| s.source.label()).unwrap_or("在线");
                    let songs: Vec<MusicSong> = found
                        .into_iter()
                        .map(|s| MusicSong {
                            name: if s.artist.is_empty() {
                                s.title.clone()
                            } else {
                                format!("{} - {}", s.title, s.artist)
                            },
                            path: s.path(),
                            dur_sec: s.dur_sec,
                        })
                        .collect();
                    let status = if songs.is_empty() {
                        // Search lists completely free songs
                        // only, so an empty answer usually
                        // means everything found was VIP/paid.
                        "没搜到免费版（VIP/付费歌已过滤），换个关键词（歌名/歌手）".to_string()
                    } else {
                        format!("{} 首 · {}非官方免费源，点播在线流", songs.len(), source)
                    };
                    MusicMsg::Search(songs, status)
                }
                Err(e) => {
                    let full = format!("{e:#}");
                    let _ = skyward_sys::kmsg(&format!("music: search {query:?} failed: {full}"));
                    let lower = full.to_lowercase();
                    let status = if lower.contains("timeout") || lower.contains("timed out") {
                        format!(
                            "搜索超时：源站没在时限内回答（检查 WiFi 是否已连、网络是否通畅），再试一次。详情：{full}"
                        )
                    } else {
                        format!("搜索失败：{full}（检查 WiFi 是否已连）")
                    };
                    MusicMsg::Search(Vec::new(), status)
                }
            };
            let _ = tx.send(msg);
        });
    }

    /// Seek: restart the decoder at the chosen second (the
    /// stream download, if any, keeps running).
    fn music_seek(&mut self, sec: u32) {
        let sec = if self.music_dur > 0 {
            sec.min(self.music_dur.saturating_sub(1))
        } else {
            sec
        };
        if let Some(file) = self.music_file.clone() {
            if let Some(mut child) = self.music_child.take() {
                unsafe {
                    libc::kill(child.id() as libc::pid_t, libc::SIGCONT);
                    libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
                }
                let _ = child.wait();
            }
            self.music_play_file(&file, sec);
        }
    }

    fn music_pause(&mut self, paused: bool) {
        if let Some(child) = self.music_child.as_ref() {
            let sig = if paused { libc::SIGSTOP } else { libc::SIGCONT };
            unsafe {
                libc::kill(child.id() as libc::pid_t, sig);
            }
            let _ = skyward_sys::kmsg(&format!(
                "music: {} pid={}",
                if paused { "paused" } else { "resumed" },
                child.id()
            ));
        }
    }

    fn music_stop(&mut self) {
        self.music_stream_stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(mut child) = self.music_child.take() {
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGCONT);
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
            let _ = child.wait();
        }
    }

    /// Reap the player when the song ends on its own, so the
    /// controls stop claiming it is playing.
    fn music_told(&mut self) {
        self.music_volume_file();
        self.browser_volume_told();
        // Collected first: handling PlayFile starts the player,
        // which borrows self mutably.
        let msgs: Vec<MusicMsg> = match self.music_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        {
            for msg in msgs {
                match msg {
                    MusicMsg::Search(songs, status) => self.app.set_music_online(songs, status),
                    MusicMsg::Status(status) => self
                        .app
                        .set_music_online(self.app.music_online_songs(), status),
                    MusicMsg::PlayFile { file, song } => {
                        self.music_dur = song.dur_sec;
                        self.app.music_now_playing(song);
                        self.music_play_file(&file, 0);
                    }
                }
            }
        }
        if self.music_child.is_some() {
            if let Ok(text) = std::fs::read_to_string("/tmp/skyward-music-pos") {
                let mut it = text.split_whitespace();
                if let (Some(pos), Some(dur)) = (
                    it.next().and_then(|v| v.parse::<u32>().ok()),
                    it.next().and_then(|v| v.parse::<u32>().ok()),
                ) {
                    self.app.set_music_progress(pos, dur);
                }
            }
        }
        if let Some(child) = self.music_child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    // media41: instant exit = failure, not song
                    // end. Count it; never auto-advance/respawn.
                    let lived = self
                        .music_spawned_at
                        .map(|at| at.elapsed().as_secs())
                        .unwrap_or(99);
                    if lived < 3 {
                        self.music_rapid_exits += 1;
                    } else {
                        self.music_rapid_exits = 0;
                    }
                    let _ = skyward_sys::kmsg(&format!(
                        "music: player ended {status} after {lived}s rapid_exits={} (no auto-advance)",
                        self.music_rapid_exits
                    ));
                    self.music_child = None;
                    self.app.music_ended();
                }
                Ok(None) => {}
                Err(_) => {
                    self.music_child = None;
                    self.app.music_ended();
                }
            }
        }
    }

    fn installer_told(&mut self, now: u64) -> Result<()> {
        use skyward_install::{Event as Told, Outcome};
        let told = self
            .installer
            .as_ref()
            .map(Installer::events)
            .unwrap_or_default();
        for ev in told {
            let finished = matches!(ev, Told::Finished(_));
            let installed = matches!(
                ev,
                Told::Finished(Outcome::Installed { .. } | Outcome::Ran { .. })
            );
            let wipe_after = matches!(ev, Told::Finished(Outcome::Installed { wipe: true, .. }));
            let script_cache = matches!(
                ev,
                Told::Finished(Outcome::Ran {
                    wipe_cache: true,
                    ..
                })
            );
            // A second system installed is read for the pages to show.
            if matches!(
                ev,
                Told::Done(Outcome::SystemInstalled { .. })
                    | Told::Finished(Outcome::SystemInstalled { .. })
            ) {
                self.systems_worker
                    .as_mut()
                    .context("a second system went in on a phone that cannot hold one")?
                    .send(systems::Task::Read);
            }
            eprintln!("install {ev:?}");
            match &ev {
                // Rescue's own erasing tells rescue how it went once it
                // ends; file transfer that will not let internal
                // storage go keeps it from starting.
                Told::Wipe => {
                    ensure!(self.eraser.is_none(), "erasing is under way already");
                    if withhold(&mut self.transfer, &mut self.app, now)? {
                        self.eraser = Some(rescue_wipe(&mut self.app)?);
                        self.rescue_erasing = true;
                    } else {
                        self.installer
                            .as_ref()
                            .context("rescue asked for erasing")?
                            .wiped(false);
                    }
                }
                Told::Reboot(target) => self.rescue_leaves = Some(rescue_target(target)),
                _ => {}
            }
            self.app.install(ev, now);
            if finished {
                self.installer = None;
                self.sideloading = false;
                // A sideload or an update the system asked for is done
                // with however it went, and so is rescue, once its page
                // is left or the computer asks the phone to leave. A
                // sideload asked to leaves on its own after it, and an
                // update that went in does, once what the package or the
                // request asked to be erased is.
                if matches!(
                    self.request.work,
                    Work::Sideload { .. } | Work::Update(_) | Work::Rescue
                ) {
                    self.done_with_request()?;
                }
                let (leaves, cache_after) = match &self.request.work {
                    Work::Sideload { auto_reboot } => (*auto_reboot, script_cache),
                    Work::Update(update) => {
                        (installed, script_cache || (installed && update.wipe_cache))
                    }
                    _ => (false, script_cache),
                };
                if cache_after && !self.app.state.cache_partition {
                    skyward_sys::kmsg(
                        "the install asked for the cache partition to be erased, and the phone has none",
                    )?;
                }
                if wipe_after {
                    ensure!(self.eraser.is_none(), "erasing is under way already");
                    self.eraser = Some(factory_reset(&mut self.app, false, false, None)?);
                    self.erase_leaves = leaves;
                } else if cache_after && self.app.state.cache_partition {
                    ensure!(self.eraser.is_none(), "erasing is under way already");
                    self.eraser = Some(parts_wipe(
                        &mut self.app,
                        vec![Step::Cache],
                        &self.cfg.wipe.logs,
                        false,
                        None,
                        false,
                    )?);
                    self.erase_leaves = leaves;
                } else if leaves {
                    self.leave_at = Some(now + LEAVE_AFTER_MS);
                }
                // Rescue asked to come back is told so in misc, as
                // Android's own recovery tells it.
                if let Some((target, again)) = self.rescue_leaves.take() {
                    if again {
                        bcb::write(
                            &self.misc,
                            &bcb::Bcb {
                                command: "boot-rescue".into(),
                                args: Vec::new(),
                            },
                        )?;
                    }
                    self.leave_to(target, now);
                }
            }
        }
        Ok(())
    }

    /// What the eraser told: its page follows it, or rescue's does, and
    /// its end is the end of what asked for it.
    fn eraser_told(&mut self, now: u64) -> Result<()> {
        let told = self.eraser.as_ref().map(Eraser::events).unwrap_or_default();
        let mut erased = false;
        for ev in told {
            match ev {
                // Rescue's page says only that erasing is under way.
                wipe::Event::At(_) | wipe::Event::Progress(..) if self.rescue_erasing => {}
                wipe::Event::Size(_) if self.rescue_erasing => {}
                wipe::Event::At(step) => self.app.erase_at(part(step)),
                wipe::Event::Size(bytes) => self.app.erase_size(bytes),
                wipe::Event::Progress(done, total) => self.app.erase_progress(done, total),
                // Rescue stays on: its request stays in misc, and the
                // computer hears how erasing went.
                wipe::Event::Ended(outcome) if self.rescue_erasing => {
                    let said = outcome
                        .as_ref()
                        .map_or_else(wipe::said, |_| "done".to_string());
                    skyward_sys::kmsg(&format!("erasing for rescue ended: {said}"))?;
                    self.installer
                        .as_ref()
                        .context("rescue waits for erasing to end")?
                        .wiped(outcome.is_ok());
                    self.app.rescue_wiped(outcome.map_err(erase_stop), now);
                    if self.app.state.data == Data::Erased {
                        self.closed.clear();
                    }
                    self.rescue_erasing = false;
                    erased = true;
                }
                wipe::Event::Opened(opening) => {
                    if let Some(mounted) = &opening.mounted {
                        log_mounted(mounted)?;
                    }
                    self.closed = opening.closed;
                    show_closed(&mut self.app, &self.closed, now)?;
                    follow_system_zone(&mut self.app, kept_time_zone()?.as_deref(), &self.info)?;
                }
                wipe::Event::Ended(outcome) => {
                    let said = outcome
                        .as_ref()
                        .map_or_else(wipe::said, |_| "done".to_string());
                    skyward_sys::kmsg(&format!("erasing ended: {said}"))?;
                    // As with the phone's own recovery, the request is
                    // done with either way, so a restart starts the
                    // system rather than erasing again. A factory
                    // reset done is what an update that asked for one
                    // asked, too. The page hears of the end first: a
                    // reset that keeps files and stopped part way keeps
                    // its own request in misc.
                    let done = outcome.is_ok();
                    self.app.erase_ended(outcome.map_err(erase_stop), now);
                    self.done_with_request()?;
                    if done && self.app.state.erase.reset {
                        bcb::clear(&self.misc)?;
                    }
                    if done && self.erase_leaves {
                        self.leave_at = Some(now + LEAVE_AFTER_MS);
                    }
                    // Users of a data partition erased whole have no
                    // files left to open.
                    if self.app.state.data == Data::Erased {
                        self.closed.clear();
                    }
                    erased = true;
                }
            }
        }
        // Erasing all data makes /metadata afresh.
        if erased {
            self.eraser = None;
            self.metadata_remade()?;
        }
        Ok(())
    }

    /// /metadata may have been erased or made afresh. The settings the
    /// pages show are written there again. The networks kept go with what
    /// was erased, passwords and all: with their file gone the pages keep
    /// none, and with it still there they keep theirs, which it is brought
    /// in step with.
    fn metadata_remade(&mut self) -> Result<()> {
        self.keeper.remade();
        let kept = settings::read_networks()?;
        if kept == Kept::Nothing {
            skyward_sys::kmsg("the file of networks is gone, and the networks kept with it")?;
            self.app.set_saved(SavedNetworks::default());
        }
        self.networks = Keeper::new(&kept);
        Ok(())
    }

    /// What copying, moving or deleting told; once it has ended, the
    /// folder shown is read again for what the work changed.
    fn files_told(&mut self, now: u64) -> Result<()> {
        let told = self
            .worker
            .as_ref()
            .map(filework::Worker::events)
            .unwrap_or_default();
        let mut worked = false;
        for ev in told {
            match ev {
                filework::Event::Progress(p) => self.app.file_progress(
                    (p.bytes, p.total_bytes),
                    (p.entries, p.total_entries),
                    p.finished,
                ),
                filework::Event::Relabeling(_) => unreachable!("work on files gives no labels"),
                filework::Event::Ended(end) => {
                    self.app.file_job_ended(job_end(end), now);
                    worked = true;
                }
            }
        }
        if worked {
            self.worker = None;
            let folder = self.app.state.files.path.clone();
            list(&mut self.app, folder)?;
        }
        Ok(())
    }

    /// What giving the data partition's files their labels told.
    fn relabel_told(&mut self, now: u64) {
        let told = self
            .relabeler
            .as_ref()
            .map(filework::Worker::events)
            .unwrap_or_default();
        let mut relabeled = false;
        for ev in told {
            match ev {
                filework::Event::Relabeling(p) => {
                    self.app.relabel_progress(p.checked, p.total, p.changed)
                }
                filework::Event::Progress(_) => unreachable!("relabeling moves no bytes"),
                filework::Event::Ended(end) => {
                    self.app.relabel_ended(job_end(end), now);
                    relabeled = true;
                }
            }
        }
        if relabeled {
            self.relabeler = None;
        }
    }

    /// What the work on whole partitions told.
    fn parts_told(&mut self, now: u64) -> Result<()> {
        let told = self
            .part_worker
            .as_ref()
            .map(partwork::Worker::events)
            .unwrap_or_default();
        let mut parted = false;
        for ev in told {
            match ev {
                partwork::Event::Listed(names) => self.app.part_listed(names),
                partwork::Event::At(index) => self.app.part_at(index),
                partwork::Event::Ended(index, item, said) => {
                    skyward_sys::kmsg(&format!("partition work: item {index} ended as {item:?}"))?;
                    self.app.part_ended(index, item_end(item), &said);
                }
                partwork::Event::Done(done) => {
                    skyward_sys::kmsg(&format!("partition work ended: {done:?}"))?;
                    let work = self
                        .app
                        .state
                        .part_work
                        .as_ref()
                        .context("partition work shows on its page")?;
                    let whole = done.is_ok()
                        && !work
                            .items
                            .iter()
                            .any(|(_, s)| matches!(s, ItemState::Ended(ItemEnd::Failed(_))));
                    let data = work.items.iter().any(|(name, _)| name == DATA_PARTITION);
                    let asked = work.asked;
                    // What the system asked for is done with either way,
                    // and the phone leaves on its own once it went
                    // through every partition.
                    if asked {
                        self.done_with_request()?;
                        if whole {
                            self.leave_at = Some(now + LEAVE_AFTER_MS);
                        }
                    }
                    // Work on the data partition leaves it closed.
                    if data {
                        self.closed.clear();
                    }
                    self.app.part_work_ended(done.map_err(part_stop), now);
                    parted = true;
                }
            }
        }
        // Work on whole partitions may have erased or made afresh the one
        // the settings are kept on.
        if parted {
            self.part_worker = None;
            self.metadata_remade()?;
        }
        Ok(())
    }

    /// What backing up or restoring told.
    fn backup_told(&mut self, now: u64) {
        let told = self
            .backuper
            .as_ref()
            .map(backup::Worker::events)
            .unwrap_or_default();
        let mut backed = false;
        for ev in told {
            match ev {
                backup::Event::Plan(plan) => self.app.backup_plan(plan),
                backup::Event::At {
                    item,
                    done,
                    of,
                    checking,
                } => self.app.backup_at(BackupAt {
                    item,
                    done,
                    of,
                    checking,
                }),
                backup::Event::Ended(end) => {
                    self.app.backup_ended(backup_end(end), now);
                    backed = true;
                }
            }
        }
        if backed {
            self.backuper = None;
        }
    }

    /// What exporting the logs told: the page follows its steps, and
    /// its end is reported over the pages, wherever they have gone
    /// meanwhile. Logs that cannot be saved are that report's to say;
    /// the recovery carries on.
    fn logs_told(&mut self, now: u64) {
        let told = self
            .log_exporter
            .as_ref()
            .map(skyward_sys::worker::Worker::events)
            .unwrap_or_default();
        let mut ended = false;
        for ev in told {
            match ev {
                LogExportEvent::Progress(done, total) => self.app.logs_export_progress(done, total),
                LogExportEvent::Ended(outcome) => {
                    self.app.logs_export_ended();
                    let lang = self.app.state.lang;
                    let said = match &outcome {
                        Ok(folder) => {
                            skyward_ui::fmt::exported(lang, &folder.display().to_string())
                        }
                        Err(why) => skyward_ui::fmt::export_failed(lang, why),
                    };
                    let _ = skyward_sys::kmsg(&format!("logs export: {said}"));
                    self.app.report(&said, now);
                    ended = true;
                }
            }
        }
        if ended {
            // The thread has told its end and is finishing; letting it
            // go waits only for that.
            self.log_exporter = None;
        }
    }

    /// What the merge followed told.
    fn merge_told(&mut self, now: u64) -> Result<()> {
        let Some(m) = &self.merger else { return Ok(()) };
        // The merger only starts where a slot was read.
        let Some(slot) = self.info.slot else {
            return Ok(());
        };
        for ev in m.events() {
            match ev {
                merge::Event::Looked(look) => {
                    eprintln!("merge {look:?}");
                    self.app.set_update(match look {
                        Merge::Going(done) => Standing::Merging(done),
                        Merge::Done | Merge::NeedsReboot => Standing::Merged,
                        Merge::Failed(code) => Standing::Failed(code),
                        Merge::Cancelled | Merge::Idle(_) => skyward_vab::standing(slot)?,
                    });
                }
                merge::Event::Failed(why) => {
                    skyward_sys::kmsg(&format!("the update did not merge: {why}"))?;
                    self.app.report(
                        &skyward_ui::fmt::merge_failed(self.app.state.lang, &why),
                        now,
                    );
                    self.app.set_update(skyward_vab::standing(slot)?);
                }
            }
        }
        // Merged or not, the phone's readings say where the update
        // stands now.
        if m.ended() {
            self.merger = None;
            self.read_at = Instant::now();
            read_details(
                self.cfg,
                &mut self.info,
                &mut self.unread.details,
                &mut self.app,
            )?;
            self.app.refresh();
        }
        Ok(())
    }

    /// What the work on the two systems told.
    fn systems_told(&mut self, now: u64) -> Result<()> {
        let Some(worker) = &mut self.systems_worker else {
            return Ok(());
        };
        for ev in worker.events() {
            let lang = self.app.state.lang;
            match ev {
                systems::Event::Resumed(to) => {
                    skyward_sys::kmsg(&format!(
                        "a switch cut off before is finished, and the {to:?} system starts next"
                    ))?;
                    self.app.report(skyward_ui::fmt::switch_resumed(lang), now);
                }
                systems::Event::NotResumed(why) => {
                    skyward_sys::kmsg(&format!("a switch cut off before is not finished: {why}"))?;
                    self.app
                        .report(&skyward_ui::fmt::switch_unfinished(lang, &why), now);
                }
                systems::Event::Switched(to) => {
                    skyward_sys::kmsg(&format!("the {to:?} system starts next"))?;
                    // A switch the system asked for is done with.
                    if self.switch_asked {
                        self.done_with_request()?;
                    }
                    self.switch_asked = false;
                    self.switched = true;
                    power(Target::System)?;
                }
                systems::Event::Failed(why) => {
                    skyward_sys::kmsg(&format!("work on the systems failed: {why}"))?;
                    if self.switch_asked {
                        self.done_with_request()?;
                    }
                    self.switch_asked = false;
                    self.app.systems_work_failed(&why, now);
                }
                // The page stays as it is while the phone restarts.
                systems::Event::Read(read) => {
                    if !self.switched {
                        self.app.set_systems(read);
                    }
                }
            }
        }
        Ok(())
    }

    /// What the WLAN told; its page scans again now and then while it
    /// shows, as the stock settings do. A system clock set to the time a
    /// server gave shows in the status bar at once.
    fn wlan_told(&mut self, now: u64) -> Result<()> {
        if let Some(said) = self.wlan.as_ref().map(wlan::Worker::told) {
            for network in said.joined {
                skyward_sys::kmsg(&format!("joined {}, which is kept", network.name()))?;
                self.app.wlan_joined(network);
            }
            // With no network chosen, the pages ask for one kept to be
            // joined.
            if let Some(w) = said.wlan {
                let effects = self.app.set_wlan(w, now);
                self.carry_out(effects, now)?;
            }
            if let Some(t) = said.traffic {
                self.app.set_traffic(t);
            }
            if said.clock_set {
                self.read_clock()?;
            }
        }
        // The networks kept that hide their names are asked for by name
        // in each scan.
        if let Some(worker) = &self.wlan {
            let named = self.app.state.saved.hidden();
            if named != self.named {
                worker.send(wlan::Command::Named(named.clone()));
                self.named = named;
            }
        }
        let wlan_on = self
            .app
            .state
            .wlan
            .as_ref()
            .is_some_and(|w| w.power == WlanPower::On);
        if self.app.screen() == Screen::Wlan && wlan_on && self.scanned_at.elapsed() >= SCAN_EVERY {
            self.scanned_at = Instant::now();
            wlan_worker(&self.wlan)?.send(wlan::Command::Scan);
        }
        Ok(())
    }

    /// Settings changed go into their file a moment after the last change,
    /// while nothing else has /metadata: not in fastboot, whose fastbootd
    /// may, nor while an install, a merge, erasing, a backup or work on
    /// whole partitions is under way. So do the WLAN networks joined, into
    /// theirs.
    fn keep_settings(&mut self, now: u64) -> Result<()> {
        let metadata_busy = self.fastboot
            || self.installer.is_some()
            || self.merger.is_some()
            || self.eraser.is_some()
            || self.backuper.is_some()
            || self.part_worker.is_some()
            || self
                .systems_worker
                .as_ref()
                .is_some_and(systems::Worker::busy);
        if metadata_busy {
            return Ok(());
        }
        if let Some(due) = self.keeper.due(self.app.settings(), now) {
            match settings::write(&due) {
                Ok(()) => {
                    skyward_sys::kmsg("the settings are kept")?;
                    self.keeper.written(due);
                }
                Err(e) => {
                    skyward_sys::kmsg(&format!("the settings were not kept: {e:#}"))?;
                    self.keeper.failed();
                }
            }
        }
        if let Some(due) = self.networks.due(self.app.state.saved.clone(), now) {
            match settings::write_networks(&due) {
                Ok(()) => {
                    skyward_sys::kmsg(&format!("{} networks are kept", due.all().len()))?;
                    self.networks.written(due);
                }
                Err(e) => {
                    skyward_sys::kmsg(&format!("the networks were not kept: {e:#}"))?;
                    self.networks.failed();
                }
            }
        }
        Ok(())
    }

    /// What asking the update server, and downloading the system's full
    /// package, told.
    fn updates_told(&mut self, now: u64) -> Result<()> {
        let told = self
            .checker
            .as_ref()
            .map(updates::Worker::events)
            .unwrap_or_default();
        let mut checked = false;
        for ev in told {
            let updates::Event::Checked(answer) = ev else {
                unreachable!("asking the server downloads nothing")
            };
            let have = match &answer {
                Ok(Some(release)) => have(&self.app, release),
                _ => Have::Nothing,
            };
            self.app.update_checked(answer, have);
            checked = true;
        }
        if checked {
            self.checker = None;
        }
        let told = self
            .downloader
            .as_ref()
            .map(updates::Worker::events)
            .unwrap_or_default();
        let mut fetched = false;
        for ev in told {
            match ev {
                updates::Event::Progress(progress, rate) => {
                    self.app.download_progress(progress, rate)
                }
                updates::Event::Waiting(waiting) => self.app.download_waiting(waiting),
                updates::Event::Ended(end) => {
                    let release = self
                        .app
                        .state
                        .newest()
                        .context("a download is of the newest system")?
                        .clone();
                    let end = match end {
                        updates::End::Downloaded => DownloadEnd::Downloaded,
                        updates::End::Stopped => DownloadEnd::Stopped,
                        updates::End::Failed(why) => DownloadEnd::Failed(why),
                        updates::End::Updated(_)
                        | updates::End::LowCharge(_)
                        | updates::End::NotWritten(_)
                        | updates::End::WriteFailed(..) => {
                            unreachable!("a system's full package is only downloaded")
                        }
                    };
                    skyward_sys::kmsg(&format!("downloading {} ended: {end:?}", release.name))?;
                    let have = have(&self.app, &release);
                    self.app.download_ended(end, have, now);
                    fetched = true;
                }
                updates::Event::Checked(_)
                | updates::Event::SkywardChecked(_)
                | updates::Event::Writing { .. } => {
                    unreachable!("a download asks nothing of its own, and writes nothing")
                }
            }
        }
        if fetched {
            self.downloader = None;
        }
        Ok(())
    }

    /// What asking GitHub for Skyward's newest release, and updating to it,
    /// told.
    fn skyward_told(&mut self, now: u64) -> Result<()> {
        let told = self
            .skyward_checker
            .as_ref()
            .map(updates::Worker::events)
            .unwrap_or_default();
        let mut asked = false;
        for ev in told {
            let updates::Event::SkywardChecked(answer) = ev else {
                unreachable!("asking GitHub downloads nothing")
            };
            skyward_sys::kmsg(&format!(
                "GitHub told of Skyward's newest release: {answer:?}"
            ))?;
            self.app.skyward_checked(answer);
            asked = true;
        }
        if asked {
            self.skyward_checker = None;
        }
        let told = self
            .skyward_updater
            .as_ref()
            .map(updates::Worker::events)
            .unwrap_or_default();
        let mut updated = false;
        for ev in told {
            match ev {
                updates::Event::Progress(progress, rate) => self
                    .app
                    .skyward_progress(SkywardStage::Download(progress), rate),
                updates::Event::Waiting(waiting) => self.app.skyward_waiting(waiting),
                updates::Event::Writing { done, total } => self
                    .app
                    .skyward_progress(SkywardStage::Write { done, total }, 0),
                updates::Event::Ended(end) => {
                    let end = match end {
                        updates::End::Updated(slots) => SkywardEnd::Updated(slots),
                        updates::End::Stopped => SkywardEnd::Stopped,
                        updates::End::Failed(why) => SkywardEnd::Download(why),
                        updates::End::LowCharge(low) => SkywardEnd::LowCharge {
                            level: low.level,
                            charging: low.charging,
                        },
                        updates::End::NotWritten(why) => SkywardEnd::NotWritten(why),
                        updates::End::WriteFailed(slots, why) => {
                            SkywardEnd::WriteFailed(slots, why)
                        }
                        updates::End::Downloaded => {
                            unreachable!("Skyward's build is written once it is downloaded")
                        }
                    };
                    skyward_sys::kmsg(&format!("updating Skyward ended: {end:?}"))?;
                    self.app.skyward_ended(end, now);
                    updated = true;
                }
                updates::Event::Checked(_) | updates::Event::SkywardChecked(_) => {
                    unreachable!("an update asks nothing of its own")
                }
            }
        }
        if updated {
            self.skyward_updater = None;
        }
        Ok(())
    }

    /// Open the data partition by itself once this boot, as soon as the
    /// key service it needs has registered: the user asked for no manual
    /// step on entering the recovery. It runs on the decryptor's own
    /// worker thread, so the first frame and the desktop are never held
    /// up by it, and the decrypt page shows it opening the same way a
    /// manual open does (`auto_opening` sets only `Data::Opening`, not
    /// the install state). It starts exactly once: an opening already
    /// under way, a partition already open, or one already failed by
    /// hand all count as tried, and a start that fails is left to the
    /// manual decrypt page, not tried again. While an install or a
    /// sideload is in flight, or fastboot holds the pages, it waits —
    /// starting then would overwrite the install's own opening — and
    /// looks again on the next second.
    fn auto_decrypt(&mut self) -> Result<()> {
        if self.auto_decrypt_tried || self.auto_decrypt_at.elapsed().as_secs() < 1 {
            return Ok(());
        }
        self.auto_decrypt_at = Instant::now();
        if self.decryptor.is_some()
            || !matches!(self.app.state.data, Data::Closed | Data::Failed(_))
        {
            self.auto_decrypt_tried = true;
            return Ok(());
        }
        if self.installer.is_some() || self.pending.is_some() || self.sideloading || self.fastboot {
            return Ok(());
        }
        if !crate::services::registered_hardware(
            "android.hardware.keymaster@4.0::IKeymasterDevice/default",
        ) {
            return Ok(());
        }
        self.auto_decrypt_tried = true;
        let _ = skyward_sys::kmsg(
            "the data partition opens by itself now that the key service is ready",
        );
        self.app.auto_opening();
        self.decryptor = Some(Decryptor::start(decrypt::Job::Open)?);
        Ok(())
    }

    /// How opening the data partition, or a user's own files in it, ended.
    fn decrypt_told(&mut self, now: u64) -> Result<()> {
        let Some(ended) = self.decryptor.as_ref().and_then(Decryptor::ended) else {
            return Ok(());
        };
        self.decryptor = None;
        match ended {
            decrypt::Ended::Opened(Ok(opening)) => {
                if let Some(mounted) = &opening.mounted {
                    log_mounted(mounted)?;
                }
                self.closed = opening.closed;
                show_closed(&mut self.app, &self.closed, now)?;
                follow_system_zone(&mut self.app, kept_time_zone()?.as_deref(), &self.info)?;
            }
            decrypt::Ended::Opened(Err(why)) => {
                skyward_sys::kmsg(&format!("the data partition stays closed: {why}"))?;
                // The update the system asked for cannot be read, and
                // is done with.
                if self.pending.take().is_some() {
                    let failed = skyward_install::Outcome::Failed(
                        skyward_install::Failure::Unreadable(why.clone()),
                    );
                    self.app
                        .install(skyward_install::Event::Finished(failed), now);
                    self.done_with_request()?;
                }
                self.app.data_failed(why);
            }
            decrypt::Ended::Unlocked {
                still: Ok(still), ..
            } => {
                self.closed = still;
                show_closed(&mut self.app, &self.closed, now)?;
            }
            decrypt::Ended::Unlocked {
                user,
                still: Err(decrypt::NotOpened::Refused { how, at }),
            } => {
                skyward_sys::kmsg(&format!(
                    "what was entered did not open the files of user {user}: {how}"
                ))?;
                let why = match how {
                    Refused::Wrong => NotUnlocked::Wrong,
                    Refused::HoldingOff(None) => NotUnlocked::HeldOff(None),
                    // The wait runs from the hardware's answer, and is kept
                    // for a recovery service started again to find.
                    Refused::HoldingOff(Some(wait)) => {
                        let until = at + wait.as_millis() as u64;
                        decrypt::hold_off(user, until)?;
                        NotUnlocked::HeldOff(Some(until.saturating_sub(decrypt::boottime_ms())))
                    }
                };
                self.app.unlock_failed(why, now);
            }
            decrypt::Ended::Unlocked {
                user,
                still: Err(decrypt::NotOpened::Failed(why)),
            } => {
                skyward_sys::kmsg(&format!(
                    "what was entered did not open the files of user {user}: {why}"
                ))?;
                self.app.unlock_failed(NotUnlocked::Failed(why), now);
            }
        }
        // Screenshots taken while internal storage was closed go into
        // the gallery's once it opens.
        if self.app.state.place_open(Place::Storage)
            && let Err(e) = keep_held_screenshots()
        {
            let why = format!("{e:#}");
            skyward_sys::kmsg(&format!(
                "the screenshots held did not go into the gallery's: {why}"
            ))?;
            self.app.screenshots_not_kept(&why, now);
        }
        // The update the system asked for starts once what holds it is
        // open; until the user whose own files hold it unlocks them,
        // its page says to.
        if let Some(wanted) = self.pending.take() {
            match wanted.needs {
                Needs::User(user) if self.closed.iter().any(|c| c.user == user) => {
                    self.app.asked_locked(user, now);
                    self.pending = Some(wanted);
                }
                _ => self.installer = Some(install_asked(self.programs, &self.app, wanted)?),
            }
        }
        Ok(())
    }

    /// What the terminal's shell wrote, and its end.
    fn shell_told(&mut self) -> Result<()> {
        let Some(sh) = &mut self.shell else {
            return Ok(());
        };
        let wrote = sh.read()?;
        if !wrote.is_empty() {
            self.app.term_output(&wrote);
        }
        if let Some(status) = sh.ended()? {
            // What it wrote last shows before its end does.
            let last = sh.read()?;
            if !last.is_empty() {
                self.app.term_output(&last);
            }
            self.app.term_ended(pty::how(status));
            self.shell = None;
        }
        Ok(())
    }

    /// File transfer's service ended, or would not start: it is started
    /// again a few times with its switch left on, and only where every
    /// restart fails is the switch turned off, which the page says.
    fn transfer_failed(&mut self, now: u64, why: &anyhow::Error) -> Result<()> {
        if self.transfer_restarts < TRANSFER_RESTARTS {
            self.transfer_restarts += 1;
            self.transfer_retry_at = Some(Instant::now() + TRANSFER_RETRY);
            skyward_sys::kmsg(&format!(
                "file transfer is started again ({} of {TRANSFER_RESTARTS}); its switch stays on",
                self.transfer_restarts
            ))?;
            self.app.report(
                &skyward_ui::fmt::transfer_stopped(self.app.state.lang, &format!("{why:#}")),
                now,
            );
        } else {
            self.transfer_restarts = 0;
            self.transfer_retry_at = None;
            skyward_sys::kmsg("file transfer would not stay up; its switch is turned off")?;
            self.app.file_transfer_failed(
                false,
                &skyward_ui::fmt::transfer_stopped(self.app.state.lang, &format!("{why:#}")),
                now,
            );
        }
        Ok(())
    }

    /// Internal storage goes to the computer while it is open, and no
    /// erasing or installing could take it away. File transfer that does
    /// not follow, or whose service ended, is started again with its
    /// switch left on; only restarts that keep failing turn it off.
    fn offer_storage(&mut self, now: u64) -> Result<()> {
        self.port_told(now)?;
        if self
            .transfer
            .as_ref()
            .is_some_and(|t| t.started.elapsed() >= TRANSFER_SETTLED)
        {
            self.transfer_restarts = 0;
        }
        // A restart come due, while the port rests: a port fastboot, a
        // sideload or an install has takes file transfer when it comes
        // back to rest.
        if self.transfer.is_none()
            && self.transfer_work.is_none()
            && self.app.state.file_transfer
            && !self.fastboot
            && !self.sideloading
            && self.installer.is_none()
            && self.eraser.is_none()
            && self
                .transfer_retry_at
                .is_some_and(|at| Instant::now() >= at)
        {
            self.transfer_retry_at = None;
            self.start_transfer(now, true);
        }
        let kept = match &mut self.transfer {
            Some(t) if !t.service.running() => Err(anyhow!("the file transfer service ended")),
            Some(t) => {
                let offer = self.app.state.data.storage_open()
                    && self.eraser.is_none()
                    && self.installer.is_none();
                t.offer(offer, self.app.state.lang).and_then(|()| {
                    if &t.zone != self.app.state.zone() {
                        t.zone = self.app.state.zone().clone();
                        t.service.set_zone(t.zone.clone())?;
                    }
                    Ok(())
                })
            }
            None => Ok(()),
        };
        if let Err(e) = kept {
            // Stopping goes away from the pages too; why it did not
            // stop cleanly is told when that work ends, and the restart
            // owed is only started once it has.
            let t = self
                .transfer
                .take()
                .expect("only file transfer that runs fails");
            skyward_sys::kmsg(&format!("file transfer stops: {e:#}"))?;
            self.stop_transfer_asked(now, t, !self.fastboot && !self.sideloading, false);
            self.transfer_failed(now, &e)?;
        }
        Ok(())
    }
}

/// What comes in to the pages, and what they ask for in answer.
impl Pages<'_> {
    /// Hand the pages what came in since the last turn: the first page
    /// showing, a USB drive plugged in or pulled out, what programs asked on
    /// the recovery socket, each answered as the recovery stands when its
    /// turn comes, and touches and keys. What the pages ask for is done in
    /// the order they ask.
    fn take_in(&mut self, drive_told: Option<Option<UsbDrive>>, now: u64) -> Result<()> {
        let requests = match &self.control {
            Some(c) => c.requests()?,
            None => Vec::new(),
        };
        let incoming = self
            .arriving
            .take()
            .into_iter()
            .chain(drive_told.map(Incoming::Drive))
            .chain(requests.into_iter().map(Incoming::Asked))
            .chain(self.inputs.read()?.into_iter().map(Incoming::Input));
        for came in incoming {
            let effects = match came {
                Incoming::Arrived => self.app.arrive(),
                Incoming::Drive(drive) => self.app.set_usb_drive(drive),
                Incoming::Asked(asked) => {
                    skyward_sys::kmsg(&format!("asked on the recovery socket: {asked:?}"))?;
                    answer(asked, self.fastboot)
                }
                Incoming::Input(Event::Touch(t, at)) => {
                    // The browser takes touches while it stands and
                    // no overlay covers it; the keys stay the
                    // phone's — screenshot chord, power, volume —
                    // except back, which is the browser's own.
                    if self.browser.is_some() && !self.app.overlay_open(now) {
                        match self.browser.as_mut().map(|b| b.touch(t, at)) {
                            Some(true) => vec![Effect::Haptic],
                            _ => Vec::new(),
                        }
                    } else {
                        // A finger lands on the page as it now stands: one
                        // that what came in before it changed is drawn
                        // first, so the finger finds the control under it.
                        if self.app.display_on() && matches!(t, Touch::Down(..)) {
                            self.app.frame(&self.fonts, &self.info);
                        }
                        self.app.touch(t, &self.fonts, at)
                    }
                }
                Incoming::Input(Event::Key(skyward_ui::app::Key::Back, true))
                    if self.browser.is_some() && !self.app.overlay_open(now) =>
                {
                    if let Some(browser) = &mut self.browser {
                        browser.hardware_back(now);
                    }
                    Vec::new()
                }
                Incoming::Input(Event::Key(k, true)) => {
                    let fx = self.app.key(k, now);
                    if self.browser.is_some() && !self.app.overlay_open(now) {
                        // No control under the browser stands lit
                        // for a later power press to work blind.
                        self.app.keys_off();
                    }
                    fx
                }
                Incoming::Input(Event::Key(k, false)) => {
                    let fx = self.app.key_up(k, now);
                    if self.browser.is_some() && !self.app.overlay_open(now) {
                        self.app.keys_off();
                    }
                    fx
                }
            };
            self.carry_out(effects, now)?;
        }
        Ok(())
    }

    /// Ask the phone to leave, and keep a restart that did not go through on
    /// the page it was asked from.
    ///
    /// A property that will not take its write is not the system stopping:
    /// the pages are still there and still answer, and a failure screen over
    /// a restart that did not happen would be a report of something that did
    /// not occur.
    fn leave_to(&mut self, target: Target, now: u64) {
        if let Err(e) = power(target) {
            let said = format!("{e:#}");
            // The black-out the power menu left goes with it: the pages are
            // still there and have to be read, the word about this included.
            self.app.leave_failed();
            self.app.report(&said, now);
        }
    }

    /// Start the WPE browser: where the bundle already stands
    /// verified against the manifest it launches at once;
    /// where it does not, the bundle is downloaded and
    /// unpacked behind its prompt first, and the browser
    /// follows. No frame test stands in front of it any more:
    /// the gralloc real-frame route is proven on this phone,
    /// and the browser session sets those levers itself,
    /// falling back to snapshots silently (log only) where
    /// real frames do not flow. This is the browser entry —
    /// there is no other browser behind it.
    fn start_browser(&mut self, now: u64) -> Result<()> {
        use skyward_ui::app::Action;
        use skyward_ui::lang::{Text, tri};
        if self.browser.is_some() {
            return Ok(());
        }
        // GStreamer's downloadbuffer (progressive MP4, e.g.
        // Baidu Baike) makes its temp file under /var/tmp,
        // which recovery has not got: the file fails, the
        // video errors ERR_SRC_NOT_SUPPORTED. MSE never
        // touches it, which is why bilibili played. Make the
        // folder (ramdisk, writable) before the launcher and
        // its WebProcess start; TMPDIR already names the
        // bundle's tmp in the session environment.
        let _ = std::fs::create_dir_all("/var/tmp");
        let _ = std::fs::create_dir_all("/data/wpe/tmp");
        // Work or a cancellation already under way: a second one
        // is not started, as with a download.
        if let Some(w) = &self.wpe {
            if w.worker.ended() {
                self.wpe = None;
            } else if w.cancelling {
                self.app.report(
                    self.app.state.lang.pick(tri(
                        "正在取消 WPE 浏览器，请稍候",
                        "正在取消 WPE 瀏覽器，請稍候",
                        "Cancelling the WPE browser, please wait",
                    )),
                    now,
                );
                return Ok(());
            } else {
                return Ok(());
            }
        }
        // The marker naming this manifest's archive, with the
        // launcher and helper runnable, is the whole check:
        // a verified bundle is never downloaded again.
        if crate::wpe_test::verified(Path::new(crate::wpe_test::ROOT), &crate::wpe_test::MANIFEST) {
            crate::wpe_test::cleanup_temporary();
            self.browser_temp_confirms = 0;
            self.launch_browser(now, None, Path::new(crate::wpe_test::ROOT).to_path_buf());
            return Ok(());
        }
        let data_ok = crate::wpe_test::data_writable();
        if !data_ok
            && crate::wpe_test::verified(
                Path::new(crate::wpe_test::TMP_ROOT),
                &crate::wpe_test::MANIFEST,
            )
        {
            self.browser_temp_confirms = 0;
            self.launch_browser(
                now,
                None,
                Path::new(crate::wpe_test::TMP_ROOT).to_path_buf(),
            );
            return Ok(());
        }
        // Downloading into the temporary folder (RAM, gone at
        // reboot, ~51 MB down and ~200 MB unpacked) needs two
        // explicit confirmations before a byte comes down.
        if !data_ok && self.browser_temp_confirms < 2 {
            self.show_temp_confirm(now);
            return Ok(());
        }
        let temporary = !data_ok;
        self.browser_temp_confirms = 0;
        let worker = match crate::wpe_test::Worker::start(&self.servers) {
            Ok(worker) => worker,
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!("the WPE download work did not start: {e:#}"));
                self.app.report(
                    self.app.state.lang.pick(tri(
                        "WPE 浏览器启动失败",
                        "WPE 瀏覽器啟動失敗",
                        "The WPE browser did not start",
                    )),
                    now,
                );
                return Ok(());
            }
        };
        self.wpe = Some(WpeWork {
            worker,
            cancelling: false,
            phase: crate::wpe_test::Phase::Checking,
            index: 0,
            total_chunks: crate::wpe_test::MANIFEST.chunks.len(),
            done: 0,
            total: 0,
            temporary,
        });
        let title: Text = tri("WPE 浏览器", "WPE 瀏覽器", "WPE browser");
        let rows: Vec<Vec<(Text, Action)>> =
            vec![vec![(tri("取消", "取消", "Cancel"), Action::BrowserCancel)]];
        self.app
            .show_browser_prompt(title, self.wpe_body(), rows, now);
        Ok(())
    }

    /// One of the two confirmations before the bundle downloads
    /// into the temporary folder: the first says what temporary
    /// means, the second asks again plainly. Cancel at either
    /// step downloads nothing.
    fn show_temp_confirm(&mut self, now: u64) {
        use skyward_ui::app::Action;
        use skyward_ui::lang::{Text, tri};
        let lang = self.app.state.lang;
        let (title, body, yes): (Text, String, Text) = if self.browser_temp_confirms == 0 {
            (
                tri("下载到临时文件夹？", "下載到臨時資料夾？", "Download to the temporary folder?"),
                lang.pick(tri(
                    "/data 还不能解密，浏览器包可以下载到临时文件夹（内存）里使用。\n约下载 51 MB、解压后约 200 MB 占内存，重启后消失、需重新下载；浏览器设置仍会保存。\n要继续吗？",
                    "/data 還不能解密，瀏覽器包可以下載到臨時資料夾（記憶體）裡使用。\n約下載 51 MB、解壓後約 200 MB 佔記憶體，重新啟動後消失、需重新下載；瀏覽器設定仍會儲存。\n要繼續嗎？",
                    "/data cannot be decrypted yet, so the browser bundle can download into the temporary folder (RAM).\nAbout 51 MB down and 200 MB unpacked in memory, gone at reboot; browser settings still persist.\nContinue?",
                )).to_string(),
                tri("继续", "繼續", "Continue"),
            )
        } else {
            (
                tri("再次确认", "再次確認", "Confirm again"),
                lang.pick(tri(
                    "确认把浏览器包下载到临时文件夹？\n这会占用约 200 MB 内存，重启后消失。",
                    "確認把瀏覽器包下載到臨時資料夾？\n這會佔用約 200 MB 記憶體，重新啟動後消失。",
                    "Really download the browser bundle into the temporary folder?\nIt takes about 200 MB of RAM and is gone at reboot.",
                )).to_string(),
                tri("确认下载", "確認下載", "Download"),
            )
        };
        let rows = vec![vec![
            (yes, Action::BrowserTempConfirm),
            (tri("取消", "取消", "Cancel"), Action::BrowserCancel),
        ]];
        self.app.show_browser_prompt(title, body, rows, now);
    }

    /// media50: volume keys/slider while the browser stands
    /// move the ADDA cap live (the browser sink's samples are
    /// not ours to scale). Skipped while music plays: the
    /// player owns ADDA at stock and gains in software.
    fn browser_volume_told(&mut self) {
        if self.browser.is_none() || !self.browser_audio_on {
            return;
        }
        if self.music_child.is_some() {
            return;
        }
        let step = self.app.state.media_volume.min(15);
        if self.browser_volume_written == Some(step) {
            return;
        }
        self.browser_volume_written = Some(step);
        let percent = step as u32 * 100 / 15;
        let _ = skyward_sys::kmsg(&format!(
            "amp50/browser-audio: volume step {step}/15 -> {percent}% to ADDA cap"
        ));
        audio_probe_detached("adda-volume", percent);
    }

    /// Launch the browser session on the verified bundle and
    /// put it over the pages. A launch that fails — the vendor
    /// graphics library gone, a FIFO that will not make — is
    /// said in the prompt with a retry, never faked.
    fn launch_browser(&mut self, now: u64, start_url: Option<&str>, root: std::path::PathBuf) {
        use skyward_ui::app::Action;
        use skyward_ui::lang::{Text, tri};
        self.app.close_browser_prompt(now);
        self.app.keys_off();
        let (w, h) = (self.screen.w, self.screen.h);
        let px_per_dp = self.cfg.display.density as f32 / 160.0;
        let prefs = crate::wpe_browser::BrowserPrefs {
            zoom_percent: self.app.state.browser_zoom_percent,
            pinch: self.app.state.browser_pinch,
            desktop: self.app.state.browser_desktop,
        };
        self.browser_root = root.clone();
        // media50: browser sound gate. Prep (route + amp-start
        // recipe + ADDA cap at 0) must reach Init complete
        // before the sink is ranked in; any failure keeps the
        // muted rank-0 browser. The fade-in ramp runs after
        // spawn so first samples never blast.
        let step = self.app.state.media_volume.min(15);
        let percent = step as u32 * 100 / 15;
        let audio_on = browser_audio_prep(percent);
        let _ = skyward_sys::kmsg(&format!(
            "amp50/browser-audio: decision audio_on={audio_on} step={step}/15 percent={percent}"
        ));
        match crate::wpe_browser_ui::Browser::launch(
            &root,
            w,
            h,
            px_per_dp,
            self.app.state.lang,
            prefs,
            start_url,
            audio_on,
        ) {
            Ok(browser) => {
                let _ = skyward_sys::kmsg("the WPE browser session is open");
                self.browser_audio_on = audio_on;
                self.browser_volume_written = Some(step);
                if audio_on {
                    audio_probe_detached("adda-ramp", percent);
                }
                self.browser = Some(browser);
                self.browser_overlay = false;
                self.browser_toast = false;
            }
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!("the WPE browser did not launch: {e:#}"));
                let title: Text = tri(
                    "浏览器启动失败",
                    "瀏覽器啟動失敗",
                    "The browser did not start",
                );
                let body = self.app.state.lang.among(
                    format!(
                        "WPE 浏览器没能启动：\n{e:#}\n日志：{}/run.log",
                        root.display()
                    ),
                    format!(
                        "WPE 瀏覽器沒能啟動：\n{e:#}\n日誌：{}/run.log",
                        root.display()
                    ),
                    format!(
                        "The WPE browser could not start:\n{e:#}\nLog: {}/run.log",
                        root.display()
                    ),
                );
                let rows = vec![vec![
                    (tri("重试", "重試", "Retry"), Action::BrowserRetry),
                    (tri("关闭", "關閉", "Close"), Action::BrowserCancel),
                ]];
                self.app.show_browser_prompt(title, body, rows, now);
            }
        }
    }

    /// The browser session, one turn on: its events and frames
    /// taken in, its leaving finished, and a crash said in the
    /// prompt with a retry once the pages stand again.
    fn browser_told(&mut self, now: u64) {
        use crate::wpe_browser_ui::Outcome;
        use skyward_ui::app::Action;
        use skyward_ui::lang::{Text, tri};
        // Choices changed in the browser's settings sheet go
        // into the pages' state, where the settings keeper
        // writes them to the settings file as it does the rest.
        if let Some(prefs) = self.browser.as_mut().and_then(|b| b.take_prefs()) {
            self.app.state.browser_zoom_percent = prefs.zoom_percent;
            self.app.state.browser_pinch = prefs.pinch;
            self.app.state.browser_desktop = prefs.desktop;
        }
        // Zoom/desktop changed: relaunch on the same page
        // with the new choices (the launcher reads them from
        // its environment at spawn).
        if let Some(url) = self.browser.as_mut().and_then(|b| b.take_restart()) {
            self.browser = None;
            self.browser_overlay = false;
            self.browser_toast = false;
            let _ = skyward_sys::kmsg("the WPE browser relaunches for new zoom/desktop choices");
            let root = self.browser_root.clone();
            self.launch_browser(now, Some(&url), root);
            return;
        }
        let Some(browser) = &mut self.browser else {
            return;
        };
        match browser.poll(now) {
            Outcome::Standing => {}
            Outcome::Closed => {
                self.browser = None;
                self.browser_overlay = false;
                self.browser_toast = false;
                let _ = skyward_sys::kmsg("the WPE browser session is closed");
                self.app.refresh();
            }
            Outcome::Crashed(why) => {
                self.browser = None;
                self.browser_overlay = false;
                self.browser_toast = false;
                let _ = skyward_sys::kmsg(&format!("the WPE browser crashed: {why}"));
                self.app.refresh();
                let title: Text = tri("浏览器已退出", "瀏覽器已退出", "The browser exited");
                let rows = vec![vec![
                    (tri("重新打开", "重新打開", "Reopen"), Action::BrowserRetry),
                    (tri("关闭", "關閉", "Close"), Action::BrowserCancel),
                ]];
                self.app.show_browser_prompt(title, why, rows, now);
            }
        }
    }

    /// The WPE prompt's body, from the progress the work last
    /// reported: what is under way, and how far it has come.
    fn wpe_body(&self) -> String {
        use crate::wpe_test::Phase;
        use skyward_ui::lang::tri;
        let Some(w) = &self.wpe else {
            return String::new();
        };
        let lang = self.app.state.lang;
        let pct = (w.done * 100).checked_div(w.total).unwrap_or(0).min(100);
        match w.phase {
            Phase::Checking => lang.pick(tri("正在检查 /data 和已下载的部分…", "正在檢查 /data 和已下載的部分…", "Checking /data and what is already downloaded…")).to_string(),
            // Several chunks download at once, so the count is
            // the chunks standing verified whole, not a chunk
            // under way.
            Phase::Downloading => lang.among(
                format!("正在通过 WiFi 下载 WPE 浏览器包{}（已完成分块 {}/{}）\n已下载 {} / {} 字节（{}%）", if w.temporary { "到临时文件夹（重启后需重新下载）" } else { "" }, w.index, w.total_chunks, w.done, w.total, pct),
                format!("正在透過 WiFi 下載 WPE 瀏覽器包（已完成分塊 {}/{}）\n已下載 {} / {} 位元組（{}%）", w.index, w.total_chunks, w.done, w.total, pct),
                format!("Downloading the WPE browser bundle over WiFi ({} of {} chunks done)\n{} / {} bytes ({}%)", w.index, w.total_chunks, w.done, w.total, pct),
            ),
            Phase::Assembling => lang.among(
                format!("正在拼装并校验测试包…\n{} / {} 字节（{}%）", w.done, w.total, pct),
                format!("正在拼裝並校驗測試包…\n{} / {} 位元組（{}%）", w.done, w.total, pct),
                format!("Assembling and checking the bundle…\n{} / {} bytes ({}%)", w.done, w.total, pct),
            ),
            Phase::Extracting => lang.among(
                format!("正在解压到{}…\n{} / {} 字节（{}%）", if w.temporary { "临时文件夹" } else { "/data/wpe" }, w.done, w.total, pct),
                format!("正在解壓到 /data/wpe…\n{} / {} 位元組（{}%）", w.done, w.total, pct),
                format!("Unpacking to /data/wpe…\n{} / {} bytes ({}%)", w.done, w.total, pct),
            ),
        }
    }

    /// Take what the WPE download work told, and act on it:
    /// rewrite the prompt as it moves, launch the browser when
    /// the bundle stands verified, and say why it could not
    /// be had when it ends any other way.
    fn wpe_told(&mut self, now: u64) -> Result<()> {
        use crate::wpe_test::{End, Event};
        use skyward_ui::app::Action;
        use skyward_ui::lang::{Text, tri};
        let told = self
            .wpe
            .as_ref()
            .map(|w| w.worker.events())
            .unwrap_or_default();
        let mut ended: Option<End> = None;
        for ev in told {
            match ev {
                Event::Progress {
                    phase,
                    index,
                    total_chunks,
                    done,
                    total,
                } => {
                    if let Some(w) = self.wpe.as_mut() {
                        w.phase = phase;
                        w.index = index;
                        w.total_chunks = total_chunks;
                        w.done = done;
                        w.total = total;
                    }
                    if self.app.browser_prompt_open() {
                        self.app.set_browser_prompt_body(self.wpe_body());
                    }
                }
                Event::Ended(end) => ended = Some(end),
            }
        }
        let Some(end) = ended else { return Ok(()) };
        // The work is over: the worker goes, whatever the
        // ending, and the prompt with it. Dropping the worker
        // waits for its thread, which has already told its end.
        self.wpe = None;
        self.app.close_browser_prompt(now);
        let retry_rows = |again: Text| -> Vec<Vec<(Text, Action)>> {
            vec![vec![
                (again, Action::BrowserRetry),
                (tri("关闭", "關閉", "Close"), Action::BrowserCancel),
            ]]
        };
        match end {
            End::Ready(root) => self.launch_browser(now, None, root),
            End::Cancelled => {}
            End::NoNetwork => {
                let title: Text = tri("没有网络", "沒有網路", "No network");
                let body = self
                    .app
                    .state
                    .lang
                    .pick(tri(
                        "未连接 WiFi，无法下载 WPE 浏览器包。\n请连接 WiFi 后重试。",
                        "未連接 WiFi，無法下載 WPE 瀏覽器包。\n請連接 WiFi 後重試。",
                        "WiFi is not joined, so the WPE browser bundle cannot be downloaded.\nJoin WiFi and try again.",
                    ))
                    .to_string();
                let rows = retry_rows(tri("重试", "重試", "Retry"));
                self.app.show_browser_prompt(title, body, rows, now);
            }
            End::NoSpace {
                needed,
                free,
                temporary,
            } => {
                let title: Text = tri("空间不足", "空間不足", "Not enough room");
                let needed_mb = needed / 1_000_000;
                let free_mb = free / 1_000_000;
                let body = self.app.state.lang.among(
                    if temporary { format!("临时文件夹（内存）空间不足：还需要约 {needed_mb} MB，只剩约 {free_mb} MB。\n请先解密 /data，或重启释放内存后重试。") } else { format!("/data 空间不足：还需要约 {needed_mb} MB，只剩约 {free_mb} MB。\nWPE 浏览器包解压后约 179 MB，下载峰值超过 200 MB，请先清理空间再重试。") },
                    format!("/data 空間不足：還需要約 {needed_mb} MB，只剩約 {free_mb} MB。\nWPE 瀏覽器包解壓後約 179 MB，下載峰值超過 200 MB，請先清理空間再重試。"),
                    format!("/data has too little room: about {needed_mb} MB more are needed and about {free_mb} MB are free.\nThe WPE bundle unpacks to about 179 MB and peaks past 200 MB while downloading; free some room and try again."),
                );
                let rows = retry_rows(tri("重试", "重試", "Retry"));
                self.app.show_browser_prompt(title, body, rows, now);
            }
            End::DataNotReady(why) => {
                let title: Text = tri("/data 还不能用", "/data 還不能用", "/data is not ready");
                let body = self.app.state.lang.among(
                    format!("WPE 浏览器包要放在 /data 里，但现在还不能写：\n{why}\n请先解密 /data 后重试。"),
                    format!("WPE 瀏覽器包要放在 /data 裡，但現在還不能寫：\n{why}\n請先解密 /data 後重試。"),
                    format!("The WPE bundle lives on /data, which cannot be written yet:\n{why}\nDecrypt /data and try again."),
                );
                let rows = retry_rows(tri("重试", "重試", "Retry"));
                self.app.show_browser_prompt(title, body, rows, now);
            }
            End::Failed(why) => {
                let title: Text = tri(
                    "WPE 浏览器包下载失败",
                    "WPE 瀏覽器包下載失敗",
                    "The WPE bundle download failed",
                );
                let body = self.app.state.lang.among(
                    format!("WPE 浏览器包没能下载完成：\n{why}\n已下载并校验的分块会保留，重试会续传。"),
                    format!("WPE 瀏覽器包沒能下載完成：\n{why}\n已下載並校驗的分塊會保留，重試會續傳。"),
                    format!("The WPE bundle could not be downloaded:\n{why}\nVerified chunks are kept, so a retry resumes."),
                );
                let rows = retry_rows(tri("重试", "重試", "Retry"));
                self.app.show_browser_prompt(title, body, rows, now);
            }
        }
        Ok(())
    }

    /// Stop the WPE download work and put its prompt away. The
    /// worker is not dropped here: its thread may be in a
    /// network read or a launcher run, and dropping it waits for
    /// that. It goes once it tells its end, in `wpe_told`. With
    /// no work under way this only puts the prompt away.
    fn cancel_browser_work(&mut self, now: u64) {
        self.browser_temp_confirms = 0;
        if let Some(w) = self.wpe.as_mut() {
            w.worker.stop();
            w.cancelling = true;
        }
        self.app.close_browser_prompt(now);
    }

    /// Try the browser again, after a failure or a crash.
    fn retry_browser(&mut self, now: u64) -> Result<()> {
        self.app.close_browser_prompt(now);
        self.start_browser(now)
    }

    /// Do what the pages ask for, in the order they ask; what they ask for
    /// in answer to the work done goes on after it.
    fn carry_out(&mut self, effects: Vec<Effect>, now: u64) -> Result<()> {
        let mut queue = VecDeque::from(effects);
        while let Some(fx) = queue.pop_front() {
            eprintln!("effect {fx:?}");
            queue.extend(self.effect(fx, now)?);
        }
        Ok(())
    }

    /// Turn the WLAN on where its switch was left on at the start before.
    fn resume_wlan(&mut self) -> Result<()> {
        let effects = self.app.resume_wlan();
        self.carry_out(effects, monotonic_ms())
    }

    /// Do what a page asks for, and give what the pages ask for in answer
    /// to it.
    fn effect(&mut self, fx: Effect, now: u64) -> Result<Vec<Effect>> {
        let cfg = self.cfg;
        match fx {
            // Leaving is the user's answer to whatever the request
            // still kept in misc asked.
            Effect::Reboot(target) => {
                self.done_with_request()?;
                self.leave_to(target, now);
            }
            Effect::Dismiss => self.done_with_request()?,
            // The system stops because it was asked for something it has not
            // got: an app on the desktop that is not built. The parent that
            // started this process is the only thing left that can say so, so
            // the word for the app goes into a note first — an exit code
            // cannot carry a name — and then this process ends. The panel
            // is handed back clean first: std::process::exit never runs
            // destructors, so the surface's Drop cannot do it, and the
            // parent needs a CRTC that is off — not one left active and
            // scanning freed framebuffers — to open the display for the
            // failure screen.
            Effect::Stop { code, reason } => {
                if let Some(surface) = self.surface.as_mut() {
                    surface.shutdown();
                }
                stop(code, reason)?
            }
            Effect::Browser => self.start_browser(now)?,
            Effect::BrowserCancel => self.cancel_browser_work(now),
            Effect::BrowserRetry => self.retry_browser(now)?,
            Effect::BrowserTempConfirm => {
                self.browser_temp_confirms = self.browser_temp_confirms.saturating_add(1);
                self.start_browser(now)?;
            }
            Effect::FactoryReset { keep, systems } => self.reset(keep, systems, now)?,
            Effect::Wipe(chosen) => self.wipe(chosen, now)?,
            Effect::MeasureWipe => self.measure_wipe()?,
            Effect::Install => self
                .installer
                .as_ref()
                .context("no installer holds an update")?
                .install(),
            Effect::StartShell(folder) => self.start_shell(&folder, now)?,
            // A shell that will not take keys is the page's to report; the
            // recovery carries on.
            Effect::TermInput(bytes) => {
                let sh = self
                    .shell
                    .as_mut()
                    .context("keys went to a shell that has ended")?;
                if let Err(e) = sh.write(&bytes) {
                    self.app.report(&format!("{e:#}"), now);
                }
            }
            Effect::ShellTo(folder) => self.shell_to(&folder, now)?,
            Effect::Haptic => self.click()?,
            Effect::TimerAlarm { on } => self.timer_alarm(on)?,
            Effect::Ticks => self.ticks()?,
            // A wallpaper chosen on the personalization page: the pages
            // carry its key, and the picture itself is read here where the
            // ramdisk is. One that will not open leaves the picture as it
            // was, rather than blanking the page.
            // The home page's arrangement is kept as the page shows it. A
            // file that cannot be written is the page's to report, rather
            // than a failure that stops the recovery.
            Effect::SaveHome => {
                if let Err(e) = crate::rechome::write(&self.app.state.home) {
                    self.app.report(&format!("{e:#}"), now);
                }
            }
            Effect::RemoveHome => {
                if let Err(e) = crate::rechome::remove() {
                    self.app.report(&format!("{e:#}"), now);
                }
            }
            // Everything a recovery starts with, put back the moment the
            // card's key is touched. The language is not among them: a page
            // that changed tongue under the finger would be a page the
            // person who asked for this could not read back.
            //
            // The wallpapers are cleared rather than set, so that each place
            // falls back to the first name the ramdisk writes — the picture
            // a phone that never chose one shows. `Settings::default()`
            // names none, and `apply` leaves an empty key alone so that an
            // older file does not blank the screen.
            Effect::RestoreSettings => {
                skyward_ui::settings::Settings::default().apply(&mut self.app.state);
                self.app.state.desk_wallpaper.clear();
                self.app.state.lock_wallpaper.clear();
                for desk in [true, false] {
                    let key = self.app.state.wallpaper_key(desk).to_string();
                    match wallpaper(desk, &key, self.app.state.default_wallpaper_key(desk)) {
                        Some(picture) if desk => self.app.set_wallpaper(picture),
                        Some(picture) => self.app.set_lock_wallpaper(picture),
                        None => {
                            let _ = skyward_sys::kmsg(&format!(
                                "wallpaper {key} is not shown: no picture was read"
                            ));
                        }
                    }
                }
                self.app.refresh();
            }
            Effect::Wallpaper { desk, key } => {
                if let Some(picture) =
                    wallpaper(desk, &key, self.app.state.default_wallpaper_key(desk))
                {
                    if desk {
                        self.app.set_wallpaper(picture);
                    } else {
                        self.app.set_lock_wallpaper(picture);
                    }
                    self.app.refresh();
                } else {
                    let _ = skyward_sys::kmsg(&format!(
                        "wallpaper {key} is not shown: no picture was read"
                    ));
                }
            }
            // A picture of the owner's own as one of the two wallpapers.
            // The file is read and decoded first, and only a picture that
            // decodes is kept on /metadata and drawn: anything else leaves
            // the wallpaper as it was, and the owner is told why. The
            // picture is kept as its own file, not the decoded pixels, so
            // the choice survives a restart and the picture is drawn again
            // from it at the next start. The key is saved in the state, and
            // the settings file keeps it across restarts on its own.
            Effect::WallpaperFile { desk, place, path } => {
                use skyward_ui::lang::tri;
                const WALLPAPER_SET: skyward_ui::lang::Text =
                    tri("壁纸已更换。", "桌布已更換。", "Wallpaper changed.");
                const WALLPAPER_NOT_SET: skyward_ui::lang::Text = tri(
                    "壁纸没有换成",
                    "桌布沒有換成",
                    "The wallpaper was not changed",
                );
                let l = self.app.state.lang;
                let full = in_place(place, &path);
                let set = (|| -> Result<()> {
                    let meta = std::fs::metadata(&full)
                        .with_context(|| format!("read {}", full.display()))?;
                    ensure!(
                        meta.len() <= 32 * 1024 * 1024,
                        "the picture is larger than 32 MB"
                    );
                    let bytes =
                        std::fs::read(&full).with_context(|| format!("read {}", full.display()))?;
                    let picture = Canvas::from_png_bounded(
                        &bytes,
                        Canvas::WALLPAPER_MAX_SIDE,
                        Canvas::WALLPAPER_MAX_PIXELS,
                    )
                    .with_context(|| "the picture is not a PNG the phone can hold")?;
                    stored::write_bytes(&custom_wallpaper_path(desk), &bytes)
                        .with_context(|| "the picture was not kept")?;
                    if desk {
                        self.app.state.desk_wallpaper =
                            skyward_ui::app::CUSTOM_WALLPAPER_KEY.to_string();
                        self.app.set_wallpaper(picture);
                    } else {
                        self.app.state.lock_wallpaper =
                            skyward_ui::app::CUSTOM_WALLPAPER_KEY.to_string();
                        self.app.set_lock_wallpaper(picture);
                    }
                    self.app.refresh();
                    Ok(())
                })();
                match set {
                    Ok(()) => self.app.report(l.pick(WALLPAPER_SET), now),
                    Err(e) => self
                        .app
                        .report(&format!("{}: {e:#}", l.pick(WALLPAPER_NOT_SET)), now),
                }
            }
            // The panel shows the last frame drawn, which is what is
            // saved; one that cannot be is the page's to report.
            Effect::Screenshot { storage } => {
                let t0 = Instant::now();
                let saved = save_screenshot(&self.screen, storage, self.app.state.zone())
                    .map_err(|e| format!("{e:#}"));
                eprintln!("screenshot {saved:?} in {} ms", t0.elapsed().as_millis());
                self.app.screenshot_saved(saved, now);
            }
            Effect::Sideload => {
                if self.may_install(now)? {
                    self.installer = Some(Installer::start(
                        detach(self.programs.to_vec()),
                        install_options(&self.app),
                    )?);
                    self.sideloading = true;
                }
            }
            Effect::InstallFile(place, path) => {
                if self.may_install(now)? {
                    self.installer = Some(Installer::open(
                        in_place(place, &path),
                        detach(self.programs.to_vec()),
                        install_options(&self.app),
                    )?);
                }
            }
            Effect::InstallPath(path) => {
                if self.may_install(now)? {
                    self.installer = Some(Installer::open(
                        PathBuf::from(path),
                        detach(self.programs.to_vec()),
                        install_options(&self.app),
                    )?);
                }
            }
            Effect::Flash {
                partition,
                place,
                pick,
            } => {
                // A phone with no slots has one set of partitions, named
                // without a suffix: the image goes straight into it.
                let slot = skyward_vab::current_slot()?.unwrap_or(skyward_vab::Slot::Single);
                self.installer
                    .as_ref()
                    .context("no installer holds an image")?
                    .flash(partition, pick.slots(place, slot));
            }
            Effect::Cancel => self.cancel_install(now)?,
            Effect::ReadMounts => self.app.set_mounts(self.mounts()),
            Effect::MusicScan => self.app.set_music_songs(scan_music()),
            Effect::MusicPlay(path) => self.music_play(&path),
            Effect::MusicPause(paused) => self.music_pause(paused),
            Effect::MusicSearch(query) => self.music_search(&query),
            Effect::StoreLoad => self.store_load(),
            Effect::StoreInstall(app) => self.store_install(app),
            Effect::StoreUninstall(app) => self.store_uninstall(app),
            Effect::StoreCancel => {
                self.store_cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Effect::MusicSeek(sec) => self.music_seek(sec),
            Effect::ReadMagiskModules => self
                .app
                .set_magisk_modules(skyward_ui::magisk::list_modules()),
            Effect::MagiskSetEnabled { id, enabled } => {
                match skyward_ui::magisk::set_enabled(&id, enabled) {
                    Ok(()) => self
                        .app
                        .set_magisk_modules(skyward_ui::magisk::list_modules()),
                    Err(why) => self.app.report(&why.to_string(), now),
                }
            }
            Effect::MagiskRemove { id } => match skyward_ui::magisk::remove(&id) {
                Ok(()) => self
                    .app
                    .set_magisk_modules(skyward_ui::magisk::list_modules()),
                Err(why) => self.app.report(&why.to_string(), now),
            },
            // The vivo anti-su patch runs on the UI thread: reading and
            // writing a hundred megabytes takes a few seconds, and the page
            // shows the result when it comes back. A background job with
            // progress would be better; this is the honest first cut.
            Effect::VivoAutopatch {
                su,
                mount,
                do_mount_check,
            } => {
                let outcome = skyward_install::autopatch::run(
                    Path::new(skyward_install::autopatch::HELPER),
                    Path::new(skyward_install::autopatch::BOOT_DEV),
                    &skyward_install::autopatch::backup_dir(),
                    su,
                    mount,
                    do_mount_check,
                );
                let l = self.app.state.lang;
                let result = match outcome {
                    Ok(outcome) if outcome.already_patched => l
                        .among(
                            "已是补丁过的内核，无需再刷（{selection}），boot 未改动，无需备份",
                            "已是補丁過的內核，無需再刷（{selection}），boot 未改動，無需備份",
                            "Already patched, nothing to flash ({selection}); boot left as it was, no backup needed",
                        )
                        .replace("{selection}", &outcome.selection),
                    Ok(outcome) => l
                        .among("刷入成功（{selection}）。原 boot 已备份到：{backup}", "刷入成功（{selection}）。原 boot 已備份到：{backup}", "Flashed ({selection}). Stock boot backed up to: {backup}")
                        .replace("{selection}", &outcome.selection)
                        .replace("{backup}", &outcome.backup.as_ref().expect("a flash writes a backup").display().to_string()),
                    Err(why) => l.among("刷入失败：{why}", "刷入失敗：{why}", "Flash failed: {why}").replace("{why}", &format!("{why:#}")),
                };
                self.app.set_vivo_result(result);
            }
            Effect::ReadSlots => self.app.set_boot_slots(read_slots()),
            Effect::SetSlot(slot) => self.app.slot_switched(set_slot(slot), now),
            Effect::ReadSystems => match self.systems_worker.as_mut() {
                Some(worker) => worker.send(systems::Task::Read),
                // The page is only offered where a second system can be
                // held, so this is reached only where the page was left
                // open as the phone's state changed.
                None => self
                    .app
                    .report(&skyward_ui::fmt::no_slots(self.app.state.lang), now),
            },
            // An install still under way may yet write the boot
            // partitions; a switch waits for it.
            Effect::SwitchSystem(to) => {
                if self.installer.is_some() {
                    self.app
                        .systems_work_failed(self.app.state.lang.pick(INSTALL_UNFINISHED), now);
                } else if let Some(worker) = self.systems_worker.as_mut() {
                    skyward_sys::kmsg(&format!(
                        "switching to the {to:?} system, as the systems page asked"
                    ))?;
                    worker.send(systems::Task::Switch(to));
                } else {
                    self.app
                        .report(&skyward_ui::fmt::no_slots(self.app.state.lang), now);
                }
            }
            Effect::RemoveSystem => {
                if self.installer.is_some() {
                    self.app
                        .systems_work_failed(self.app.state.lang.pick(INSTALL_UNFINISHED), now);
                } else if let Some(worker) = self.systems_worker.as_mut() {
                    skyward_sys::kmsg("removing the second system, as the systems page asked")?;
                    worker.send(systems::Task::Remove);
                } else {
                    self.app
                        .report(&skyward_ui::fmt::no_slots(self.app.state.lang), now);
                }
            }
            Effect::InstallSystem { size } => self
                .installer
                .as_ref()
                .context("no installer holds a system")?
                .install_system(size),
            // The decrypt page shows meanwhile that the work is
            // under way, and takes nothing more until it is done.
            Effect::OpenData => {
                ensure!(
                    self.decryptor.is_none(),
                    "the data partition is being opened already"
                );
                self.decryptor = Some(Decryptor::start(decrypt::Job::Open)?);
            }
            Effect::Unlock { user, code } => {
                ensure!(
                    self.decryptor.is_none(),
                    "the data partition is being opened already"
                );
                let job = decrypt::Job::Unlock {
                    closed: self.closed.clone(),
                    user,
                    credential: code.into_bytes(),
                };
                self.decryptor = Some(Decryptor::start(job)?);
            }
            Effect::ReadDir(folder) => list(&mut self.app, folder)?,
            Effect::ReadPlace(place, folder) => list_place(&mut self.app, place, folder)?,
            Effect::Paste {
                op,
                paths,
                into,
                clash,
            } => self.paste(op, paths, into, clash, now)?,
            Effect::Delete(paths) => {
                ensure!(self.worker.is_none(), "work on files is under way already");
                self.worker = Some(filework::Worker::start(filework::Task::Delete {
                    paths: paths.iter().map(PathBuf::from).collect(),
                })?);
                self.app.file_job_started(FileTask::Delete { paths });
            }
            Effect::StopJob => self
                .worker
                .as_ref()
                .context("there is no work on files to stop")?
                .stop(),
            Effect::Relabel => self.relabel(now)?,
            Effect::StopRelabel => self
                .relabeler
                .as_ref()
                .context("there is no relabeling to stop")?
                .stop(),
            // Partitions that cannot be read are the page's to say.
            Effect::ReadFilesystems => self
                .app
                .set_filesystems(read_filesystems().map_err(|e| format!("{e:#}"))),
            Effect::Filesystem { name, action } => self.filesystem(&name, action, now)?,
            Effect::Backup {
                parts,
                place,
                compress,
                verify,
                name,
                note,
            } => self.back_up(parts, place, compress, verify, (name, note), now)?,
            Effect::Restore { place, name, parts } => self.restore(place, &name, parts, now)?,
            Effect::FindBackups { storage, usb } => find_backups(&mut self.app, storage, usb, now),
            Effect::DeleteBackup { place, name } => {
                let deleted = delete_backup(place, &backups_in(place).join(&name))
                    .map_err(|e| format!("{e:#}"));
                return Ok(self.app.backup_deleted(deleted, now));
            }
            Effect::NameBackup {
                place,
                folder,
                name,
                note,
            } => {
                let named = name_backup(
                    place,
                    &backups_in(place).join(&folder),
                    name.as_deref(),
                    note.as_deref(),
                )
                .map_err(|e| format!("{e:#}"));
                self.app.backup_named(named, now);
            }
            Effect::StopBackup => self
                .backuper
                .as_ref()
                .context("there is no backup or restore to stop")?
                .stop(),
            Effect::ReadUpdate => {
                // A merge followed tells where it stands itself.
                if self.merger.is_none() {
                    match self.info.slot {
                        Some(slot) => self.app.set_update(skyward_vab::standing(slot)?),
                        // A phone with no slots never has an update to
                        // merge: the page says there is none, and why.
                        None => {
                            self.app.set_update(Standing::None);
                            self.app
                                .report(&skyward_ui::fmt::no_slots(self.app.state.lang), now);
                        }
                    }
                }
                // An update in the other slot starts with that slot,
                // which a system's updater may not have set yet.
                self.app.set_boot_slots(read_slots());
            }
            Effect::Merge => {
                ensure!(self.merger.is_none(), "the update is being merged already");
                match self.info.slot {
                    Some(slot) => {
                        skyward_sys::kmsg("merging the update, as the update page asked")?;
                        self.merger = Some(merge::Merger::start(slot, true)?);
                    }
                    // Merging needs a second slot to merge into, and
                    // this phone has none: say so, and stay on the page.
                    None => self
                        .app
                        .report(&skyward_ui::fmt::no_slots(self.app.state.lang), now),
                }
            }
            Effect::Wlan(on) => wlan_worker(&self.wlan)?.send(if on {
                wlan::Command::On
            } else {
                wlan::Command::Off
            }),
            Effect::ScanWlan => {
                self.scanned_at = Instant::now();
                wlan_worker(&self.wlan)?.send(wlan::Command::Scan);
            }
            Effect::JoinWlan {
                ssid,
                name,
                security,
                password,
                hidden,
            } => wlan_worker(&self.wlan)?.send(wlan::Command::Join {
                ssid,
                name,
                security,
                password: password.0,
                hidden,
            }),
            Effect::LeaveWlan => wlan_worker(&self.wlan)?.send(wlan::Command::Leave),
            Effect::CheckUpdate => self.check_update()?,
            Effect::Download(release) => self.download(release, now)?,
            Effect::StopDownload => self
                .downloader
                .as_ref()
                .context("there is no download to stop")?
                .stop(),
            Effect::CheckSkyward => {
                ensure!(
                    self.skyward_checker.is_none(),
                    "GitHub is being asked already"
                );
                let probe = cfg
                    .wlan
                    .as_ref()
                    .context("the phone's WLAN is not brought up")?
                    .probe
                    .clone();
                let task = updates::Task::CheckSkyward {
                    probe,
                    codename: cfg.device.codename.clone(),
                };
                self.skyward_checker = Some(updates::Worker::start(task, self.servers.clone())?);
            }
            // The zip goes into the recovery's own folder, which is
            // in memory, before its image goes into the recovery
            // partitions.
            Effect::UpdateSkyward(build) => {
                ensure!(
                    self.skyward_updater.is_none(),
                    "Skyward is being updated already"
                );
                ensure!(self.installer.is_none(), "an installer is running already");
                skyward_sys::kmsg(&format!("updating Skyward to {}", build.name))?;
                let path = Path::new(skyward_sys::RUN).join(&build.name);
                let probe = cfg
                    .wlan
                    .as_ref()
                    .context("the phone's WLAN is not brought up")?
                    .probe
                    .clone();
                let task = updates::Task::UpdateSkyward {
                    build,
                    probe,
                    codename: cfg.device.codename.clone(),
                    path,
                };
                self.skyward_updater = Some(updates::Worker::start(task, self.servers.clone())?);
            }
            Effect::StopSkywardUpdate => self
                .skyward_updater
                .as_ref()
                .context("Skyward is not being updated")?
                .stop(),
            // The export itself — reading the logs, waiting on logcat,
            // syncing each file to storage — runs on its own thread, so
            // the pages stay live however long it takes; its steps and
            // its end come back as events. Logs that cannot be saved
            // are the report of that end to say; the recovery carries on.
            Effect::ExportLogs { logs, storage } => {
                let into = match storage {
                    true => Path::new(skyward_crypto::data::SDCARD).join(STORAGE_LOGS),
                    false => PathBuf::from(TMP_LOGS),
                };
                let info = self.info.clone();
                let zone = self.app.state.zone().clone();
                let started = start_log_export(move |progress| {
                    let device = info.report(&skyward_info::reported_props());
                    export_logs(&logs, &device, &into, &zone, progress)
                });
                match started {
                    Ok(exporter) => self.log_exporter = Some(exporter),
                    Err(e) => {
                        self.app.logs_export_ended();
                        self.app.report(
                            &skyward_ui::fmt::export_failed(self.app.state.lang, &format!("{e:#}")),
                            now,
                        );
                    }
                }
            }
            // Logs that cannot be looked for are not offered, and the
            // kernel log says why.
            Effect::ReadLogSources => match log_sources() {
                Ok(sources) => self.app.set_log_sources(sources),
                Err(e) => {
                    skyward_sys::kmsg(&format!(
                        "the logs the phone has besides its own and the kernel's were not found: {e:#}"
                    ))?;
                    self.app.set_log_sources(LogSources::default());
                }
            },
            Effect::SetMode { path, mode } => {
                let outcome =
                    skyward_files::set_mode(Path::new(&path), mode).map_err(|e| format!("{e:#}"));
                self.app.mode_set(mode, outcome, now);
            }
            Effect::OpenText(path) => {
                let read =
                    skyward_files::read_up_to(Path::new(&path), skyward_ui::editor::MAX_BYTES)
                        .map_err(|e| format!("{e:#}"));
                self.app.text_opened(&self.fonts, path, read, now);
            }
            // The folder is listed again, for the file's new size
            // and time.
            Effect::SaveText { path, bytes } => {
                match skyward_files::replace(Path::new(&path), &bytes) {
                    Ok(()) => {
                        self.app.text_saved(Ok(()), now);
                        let folder = self.app.state.files.path.clone();
                        list(&mut self.app, folder)?;
                    }
                    Err(e) => self.app.text_saved(Err(format!("{e:#}")), now),
                }
            }
            Effect::Rename { path, name } => match skyward_files::rename(Path::new(&path), &name) {
                Ok(_) => {
                    self.app.renamed(Ok(()), now);
                    let folder = self.app.state.files.path.clone();
                    list(&mut self.app, folder)?;
                }
                Err(e) if e.is::<skyward_files::Taken>() => {
                    self.app.renamed(Err(RenameRefused::Taken), now)
                }
                Err(e) => self
                    .app
                    .renamed(Err(RenameRefused::Failed(format!("{e:#}"))), now),
            },
            // The new folder is given what the folder it is made in gives
            // its own, and that folder is listed again before the page is
            // told, which finds the new one in the list.
            Effect::MakeFolder { into, name } => {
                let at = Path::new(&into);
                match ownership(at)
                    .and_then(|ownership| skyward_files::make_folder(at, &name, ownership))
                {
                    Ok(_) => {
                        list(&mut self.app, into)?;
                        self.app.folder_made(Ok(name), now);
                    }
                    Err(e) => self.app.folder_made(Err(folder_refused(&e)), now),
                }
            }
            // So is a new file, which then opens in the editor.
            Effect::MakeFile { into, name } => {
                let at = Path::new(&into);
                match ownership(at)
                    .and_then(|ownership| skyward_files::new_file(at, &name, ownership))
                {
                    Ok(_) => {
                        list(&mut self.app, into)?;
                        self.app.file_made(&self.fonts, Ok(name), now);
                    }
                    Err(e) => self
                        .app
                        .file_made(&self.fonts, Err(folder_refused(&e)), now),
                }
            }
            // A partition that will not mount, or is in use, is the
            // page's to report; the recovery carries on.
            Effect::Mount(base) => {
                let slot = skyward_vab::current_slot()?.unwrap_or(skyward_vab::Slot::Single);
                let done = if is_physical(&base) {
                    toggle_physical(&base, true)
                } else {
                    skyward_vab::mount_one(slot, &base).map(|_| ())
                };
                if let Err(e) = done {
                    self.app.mount_failed(MountFailure {
                        mounting: true,
                        base,
                        detail: format!("{e:#}"),
                    });
                }
                self.app.set_mounts(self.mounts());
            }
            Effect::Unmount(base) => {
                let slot = skyward_vab::current_slot()?.unwrap_or(skyward_vab::Slot::Single);
                let done = if is_physical(&base) {
                    toggle_physical(&base, false)
                } else {
                    skyward_vab::unmount_one(slot, &base)
                };
                if let Err(e) = done {
                    self.app.mount_failed(MountFailure {
                        mounting: false,
                        base,
                        detail: format!("{e:#}"),
                    });
                }
                self.app.set_mounts(self.mounts());
            }
            Effect::EnterRecovery => self.enter_recovery()?,
            Effect::FileTransfer(on) => self.file_transfer(on, now)?,
            Effect::Adb(on) => self.adb(on, now)?,
        }
        Ok(Vec::new())
    }

    /// Whether an install may start: none runs, and file transfer has let
    /// internal storage go, which the page is told otherwise.
    fn may_install(&mut self, now: u64) -> Result<bool> {
        ensure!(self.installer.is_none(), "an installer is running already");
        withhold(&mut self.transfer, &mut self.app, now)
    }

    /// Carry out the factory reset its page set: with nothing kept, the
    /// data partition is erased whole; with files kept, all else in it is
    /// deleted. A reset that answers the system, which could not start and
    /// still waits in misc, leaves on its own once it is done. Opening the
    /// data partition and erasing it are not to cross; the page says to
    /// wait for the one under way.
    fn reset(&mut self, keep: Keep, systems: bool, now: u64) -> Result<()> {
        ensure!(self.eraser.is_none(), "erasing is under way already");
        if self.decryptor.is_some() {
            self.app.report(self.app.state.lang.pick(DATA_OPENING), now);
            return Ok(());
        }
        if !withhold(&mut self.transfer, &mut self.app, now)? {
            return Ok(());
        }
        self.stop_measuring();
        let asked = self.kept && self.request.work == Work::PromptWipeData;
        self.eraser = Some(match keep {
            Keep::Nothing => factory_reset(
                &mut self.app,
                asked && self.request.keep_memtag_mode,
                asked,
                None,
            )?,
            Keep::Storage | Keep::Backups => keeping_reset(&mut self.app, keep, systems, asked)?,
        });
        self.erase_leaves = asked;
        Ok(())
    }

    /// Measure the data partition for the wipe pages, from the start, and
    /// tell which update holds a factory reset back. A partition that is
    /// not open, or is being erased or opened, is not measured.
    fn measure_wipe(&mut self) -> Result<()> {
        self.stop_measuring();
        self.app.reset_held(wipe::update_hold()?);
        if self.eraser.is_none() && self.decryptor.is_none() && self.app.state.data != Data::Erased
        {
            self.measurer = Some(Measurer::start(&self.cfg.wipe.logs)?);
        }
        Ok(())
    }

    /// Stop measuring the data partition, so that nothing of this program
    /// holds it.
    fn stop_measuring(&mut self) {
        if let Some(measurer) = self.measurer.take() {
            measurer.stop();
        }
    }

    /// What measuring found since the last turn. The wipe pages are the
    /// only ones that show it, and it stops once neither shows.
    fn measurer_told(&mut self) {
        let Some(measurer) = &self.measurer else {
            return;
        };
        for found in measurer.events() {
            match found {
                wipe::Found::Size(step, bytes) => self.app.wipe_measured(part(step), bytes),
                wipe::Found::Others(users) => self.app.wipe_others(users),
                wipe::Found::Modules(there) => self.app.wipe_modules(there),
            }
        }
        if measurer.ended() || !matches!(self.app.screen(), Screen::Wipe | Screen::FactoryReset) {
            self.stop_measuring();
        }
    }

    /// Erase what the wipe page chose. Opening the data partition and
    /// erasing it are not to cross; the page says to wait for the one under
    /// way.
    fn wipe(&mut self, chosen: Vec<Wipe>, now: u64) -> Result<()> {
        ensure!(self.eraser.is_none(), "erasing is under way already");
        if self.decryptor.is_some() {
            self.app.report(self.app.state.lang.pick(DATA_OPENING), now);
            return Ok(());
        }
        if !withhold(&mut self.transfer, &mut self.app, now)? {
            return Ok(());
        }
        self.stop_measuring();
        self.erase_leaves = false;
        if chosen.iter().any(|&w| w != Wipe::Cache) && self.app.state.data == Data::Erased {
            self.app.erase_started(false, false, Vec::new());
            self.app.erase_ended(Err(EraseStop::Erased), now);
        } else {
            let steps = chosen.into_iter().map(step).collect();
            let keep_backups = self.app.state.keeps_backups();
            self.eraser = Some(parts_wipe(
                &mut self.app,
                steps,
                &self.cfg.wipe.logs,
                false,
                None,
                keep_backups,
            )?);
        }
        Ok(())
    }

    /// Start the terminal's shell in `folder`. A shell that will not start
    /// is the page's to report; the recovery carries on.
    fn start_shell(&mut self, folder: &str, now: u64) -> Result<()> {
        ensure!(self.shell.is_none(), "a shell runs already");
        let (rows, cols) = self.app.term_size(&self.fonts);
        match pty::Shell::start(rows, cols, &self.cfg.device.codename, Path::new(folder)) {
            Ok(sh) => {
                self.shell = Some(sh);
                self.app.term_started(rows, cols);
            }
            Err(e) => {
                skyward_sys::kmsg(&format!("no shell for the terminal: {e:#}"))?;
                self.app.report(&format!("{e:#}"), now);
            }
        }
        Ok(())
    }

    /// Have the terminal's shell go to `folder`, while it waits for a
    /// command; one that will not is the page's to report.
    fn shell_to(&mut self, folder: &str, now: u64) -> Result<()> {
        let sh = self
            .shell
            .as_mut()
            .context("a folder went to a shell that has ended")?;
        let went = match sh.waiting() {
            Ok(true) => sh.change_to(folder),
            Ok(false) => {
                self.app.report(
                    self.app.state.lang.pick(skyward_ui::fmt::TERMINAL_BUSY),
                    now,
                );
                Ok(())
            }
            Err(e) => Err(e),
        };
        if let Err(e) = went {
            self.app.report(&format!("{e:#}"), now);
        }
        Ok(())
    }

    /// Stop waiting for the computer, for where an image goes, or for an
    /// update to be agreed to.
    fn cancel_install(&mut self, now: u64) -> Result<()> {
        match &self.installer {
            Some(i) => i.cancel()?,
            // The update the system asked for, waiting on the
            // lock of the user whose files hold it, is given up
            // as its page is left, and is done with.
            None => {
                ensure!(self.pending.take().is_some(), "no installer to cancel");
                skyward_sys::kmsg("the update asked for is given up, its page left")?;
                self.done_with_request()?;
                let cancelled =
                    skyward_install::Event::Finished(skyward_install::Outcome::Cancelled);
                self.app.install(cancelled, now);
            }
        }
        Ok(())
    }

    /// Copy or move the entries at `paths` into the folder `into`. A name
    /// taken where one of them goes is the user's to decide on before
    /// anything is written.
    fn paste(
        &mut self,
        op: FileOp,
        paths: Vec<String>,
        into: String,
        clash: Option<ClashChoice>,
        now: u64,
    ) -> Result<()> {
        ensure!(self.worker.is_none(), "work on files is under way already");
        let from: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        // Work that touches the owner's own files before their screen
        // lock has opened them can only fail cryptically, or worse,
        // land in the ramdisk folder standing at /sdcard. Say what is
        // wanted instead, as the places that offer storage do.
        if !self.app.state.data.storage_open()
            && (in_owner_files(Path::new(&into)) || from.iter().any(|p| in_owner_files(p)))
        {
            skyward_sys::kmsg(&format!(
                "copying {paths:?} into {into} waits for the owner's files to open"
            ))?;
            self.app
                .report(self.app.state.lang.pick(DECRYPT_FIRST), now);
            return Ok(());
        }
        let clash = match clash {
            Some(choice) => clash_rule(choice),
            None => match skyward_files::clashes(&from, Path::new(&into)) {
                Ok(taken) if taken.is_empty() => skyward_files::Clash::Refuse,
                Ok(taken) => {
                    let names = taken
                        .iter()
                        .map(|t| {
                            t.file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                        })
                        .collect();
                    // A folder can go into the folder of its name.
                    let is_folder = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
                    let going = |there: &Path| {
                        from.iter()
                            .any(|p| p.file_name() == there.file_name() && is_folder(p))
                    };
                    let folders = taken.iter().any(|there| is_folder(there) && going(there));
                    self.app.file_clash(op, paths, into, names, folders);
                    return Ok(());
                }
                Err(e) => {
                    self.app.report(&format!("{e:#}"), now);
                    return Ok(());
                }
            },
        };
        let ownership = match ownership(Path::new(&into)) {
            Ok(ownership) => ownership,
            Err(e) => {
                self.app.report(&format!("{e:#}"), now);
                return Ok(());
            }
        };
        let to = PathBuf::from(&into);
        let (task, shown) = match op {
            FileOp::Copy => (
                filework::Task::Copy {
                    from,
                    into: to,
                    clash,
                    ownership,
                },
                FileTask::Copy { paths, into },
            ),
            FileOp::Move => (
                filework::Task::Move {
                    from,
                    into: to,
                    clash,
                    ownership,
                },
                FileTask::Move { paths, into },
            ),
        };
        self.worker = Some(filework::Worker::start(task)?);
        self.app.file_job_started(shown);
        Ok(())
    }

    /// Give the data partition's files the labels the installed system's
    /// rules give them. Rules kept on a partition that is not mounted are
    /// the page's to report, with what to do first.
    fn relabel(&mut self, now: u64) -> Result<()> {
        ensure!(self.relabeler.is_none(), "relabeling is under way already");
        // A phone with no slots has one set of partitions, named without
        // a suffix: the rules are read from it.
        let slot = skyward_vab::current_slot()?.unwrap_or(skyward_vab::Slot::Single);
        match relabel::rule_files(slot) {
            Ok(rules) => {
                self.relabeler = Some(filework::Worker::start(filework::Task::Relabel { rules })?);
                self.app.relabel_started();
            }
            Err(e) => match e.downcast_ref::<relabel::Unmounted>() {
                Some(relabel::Unmounted(base)) => self.app.report(
                    &skyward_ui::fmt::mount_first(self.app.state.lang, base),
                    now,
                ),
                None => self.app.report(
                    &skyward_ui::fmt::rules_unread(self.app.state.lang, &format!("{e:#}")),
                    now,
                ),
            },
        }
        Ok(())
    }

    /// Repair the filesystem of the partition `name`, or make it afresh.
    /// The data partition made afresh as another filesystem is a factory
    /// reset, as the system asks for one; the rest is work on one
    /// partition. Opening the data partition and working on it are not to
    /// cross, and file transfer lets internal storage go first.
    fn filesystem(&mut self, name: &str, action: FsAction, now: u64) -> Result<()> {
        ensure!(
            self.eraser.is_none() && self.part_worker.is_none(),
            "work on partitions is under way already"
        );
        if name == DATA_PARTITION && self.decryptor.is_some() {
            self.app.report(self.app.state.lang.pick(DATA_OPENING), now);
            return Ok(());
        }
        if name == DATA_PARTITION && !withhold(&mut self.transfer, &mut self.app, now)? {
            return Ok(());
        }
        let part = fs_part(name)?;
        let (kind, task) = match action {
            FsAction::Remake(filesystem) if name == DATA_PARTITION => {
                self.erase_leaves = false;
                self.eraser = Some(factory_reset(
                    &mut self.app,
                    false,
                    false,
                    Some(filesystem),
                )?);
                return Ok(());
            }
            FsAction::Repair => (PartKind::Repair, partwork::Task::Repair(part)),
            FsAction::Remake(filesystem) => (
                PartKind::Remake(filesystem.clone()),
                partwork::Task::Remake(part, filesystem),
            ),
        };
        skyward_sys::kmsg(&format!(
            "{kind:?} the filesystem of {name}, as the filesystem page asked"
        ))?;
        self.app.part_work_started(kind, false);
        self.part_worker = Some(partwork::Worker::start(task)?);
        Ok(())
    }

    /// Back the parts chosen up into `place`, the backup called and noted
    /// as `called` gives its name and note. An install still stopping may
    /// yet write; a backup waits for it.
    fn back_up(
        &mut self,
        parts: [bool; 5],
        place: Place,
        compress: bool,
        verify: bool,
        called: (Option<String>, Option<String>),
        now: u64,
    ) -> Result<()> {
        ensure!(
            self.backuper.is_none(),
            "a backup or restore is under way already"
        );
        if self.installer.is_some() {
            self.app
                .report(self.app.state.lang.pick(INSTALL_UNFINISHED), now);
            return Ok(());
        }
        let into = backups_in(place);
        let there = into
            .ancestors()
            .find(|p| p.exists())
            .context("the root is always there")?;
        let ownership = match ownership(there) {
            Ok(ownership) => ownership,
            Err(e) => {
                self.app.report(&format!("{e:#}"), now);
                return Ok(());
            }
        };
        let made = unix_now()?;
        let (name, note) = called;
        let task = backup::BackupTask {
            parts,
            stamp: skyward_ui::fmt::stamp(made, self.app.state.zone()),
            name,
            note,
            into,
            ownership,
            compress,
            verify,
            remount: (place == Place::UsbDrive).then(|| PathBuf::from(USB_DRIVE)),
            made,
            device: self.cfg.device.codename.clone(),
            system: self.info.os_version.clone(),
            android: self.info.android.clone(),
            efs: self.cfg.backup.efs.clone(),
            skipped: self.cfg.backup.data_skipped.clone(),
        };
        self.backuper = Some(backup::Worker::start(backup::Task::Backup(task))?);
        self.app.backup_started(false, place, verify);
        Ok(())
    }

    /// Restore the parts chosen of the backup `name` in `place`. An install
    /// still stopping may yet write; a restore waits for it.
    fn restore(&mut self, place: Place, name: &str, parts: [bool; 5], now: u64) -> Result<()> {
        ensure!(
            self.backuper.is_none(),
            "a backup or restore is under way already"
        );
        if self.installer.is_some() {
            self.app
                .report(self.app.state.lang.pick(INSTALL_UNFINISHED), now);
            return Ok(());
        }
        let task = backup::RestoreTask {
            folder: backups_in(place).join(name),
            parts,
            device: self.cfg.device.codename.clone(),
            android: self.info.android.clone(),
            skipped: self.cfg.backup.data_skipped.clone(),
            detach: detach(self.programs.to_vec()),
        };
        self.backuper = Some(backup::Worker::start(backup::Task::Restore(task))?);
        self.app.backup_started(true, place, true);
        Ok(())
    }

    /// Ask the update server for the newest system. What the installed
    /// system is called is the page's to report when it cannot be read.
    fn check_update(&mut self) -> Result<()> {
        ensure!(
            self.checker.is_none(),
            "the update server is being asked already"
        );
        let server = self
            .cfg
            .update
            .as_ref()
            .context("the phone's update server is not known")?
            .server
            .clone();
        let probe = self
            .cfg
            .wlan
            .as_ref()
            .context("the phone's WLAN is not brought up")?
            .probe
            .clone();
        match installed(self.cfg, &self.info) {
            Ok(installed) => {
                self.checker = Some(updates::Worker::start(
                    updates::Task::Check {
                        server,
                        probe,
                        installed,
                    },
                    self.servers.clone(),
                )?)
            }
            Err(e) => self
                .app
                .update_checked(Err(Unanswered::Failed(format!("{e:#}"))), Have::Nothing),
        }
        Ok(())
    }

    /// Download `release`'s full package into internal storage.
    fn download(&mut self, release: Release, now: u64) -> Result<()> {
        ensure!(
            self.downloader.is_none(),
            "the full package is being downloaded already"
        );
        let server = self
            .cfg
            .update
            .as_ref()
            .context("the phone's update server is not known")?
            .server
            .clone();
        let probe = self
            .cfg
            .wlan
            .as_ref()
            .context("the phone's WLAN is not brought up")?
            .probe
            .clone();
        let path = downloaded(&release);
        match installed(self.cfg, &self.info) {
            Ok(installed) => {
                let task = updates::Task::Download {
                    server,
                    probe,
                    installed,
                    release,
                    path,
                };
                self.downloader = Some(updates::Worker::start(task, self.servers.clone())?);
            }
            Err(e) => {
                let have = have(&self.app, &release);
                self.app.download_ended(
                    DownloadEnd::Failed(Failure::Other(format!("{e:#}"))),
                    have,
                    now,
                );
            }
        }
        Ok(())
    }

    /// Leave fastboot for the recovery's pages. init stops fastbootd as the
    /// port goes through "none"; then the slot's partitions come up as at
    /// boot.
    fn enter_recovery(&mut self) -> Result<()> {
        skyward_sys::usb::come_to_rest(USB_TIMEOUT)?;
        // The boot and health HALs were asked for fastboot alone; put
        // them down with it, so nothing of fastboot's is left serving
        // beside the recovery's pages.
        let _ = skyward_sys::set_prop("recovery.fastboot_mode", "0");
        for service in ["vendor.boot-hal-1-0", "health-hal-2-0"] {
            let _ = skyward_sys::set_prop("ctl.stop", service);
        }
        let _ = skyward_sys::kmsg(&format!(
            "fastboot: left, boot and health HALs stopped: {}",
            fastboot_snapshot()
        ));
        self.fastboot_since = None;
        self.fastboot_seen = String::new();
        let slot = skyward_vab::current_slot()?.unwrap_or(skyward_vab::Slot::Single);
        crate::prepare(self.cfg, slot)?;
        self.read_at = Instant::now();
        read_details(
            self.cfg,
            &mut self.info,
            &mut self.unread.details,
            &mut self.app,
        )?;
        self.fastboot = false;
        self.app.enter_recovery();
        if let Some(w) = self.systems_worker.as_mut() {
            w.send(systems::Task::Resume);
        }
        self.resume_wlan()
    }

    /// Do work on the USB port away from the pages, one piece at a
    /// time. Work asked for while another piece runs is not queued as
    /// itself: the port is owed a go to rest when that piece ends, and
    /// the switches' own state — kept in the resting word and the
    /// pages — says what that rest must offer. Whether the work was
    /// started.
    fn port_job(&mut self, now: u64, work: impl FnOnce(Sender<PortDone>) + Send + 'static) -> bool {
        if self.transfer_work.is_some() {
            self.port_dirty = true;
            return false;
        }
        let (tell, told) = std::sync::mpsc::channel();
        match thread::Builder::new()
            .name("usb-port".into())
            .spawn(move || work(tell))
        {
            Ok(_) => {
                self.transfer_work = Some(told);
                true
            }
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!("the USB port thread did not start: {e}"));
                self.app.report(&format!("{e}"), now);
                false
            }
        }
    }

    /// Start file transfer away from the pages; where the port rests it
    /// is handed over there too. The answer is taken in by
    /// [`Self::port_told`].
    fn start_transfer(&mut self, now: u64, rests: bool) {
        let cfg = self.cfg.clone();
        let info = self.info.clone();
        let zone = self.app.state.zone().clone();
        let started = self.port_job(now, move |tell| {
            let started = Transfer::start(&cfg, &info, &zone);
            let (started, port) = match started {
                Ok(t) => {
                    let port = if rests {
                        skyward_sys::usb::come_to_rest(USB_TIMEOUT)
                            .err()
                            .map(|e| format!("{e:#}"))
                    } else {
                        None
                    };
                    (Ok(t), port)
                }
                Err(e) => (Err(format!("{e:#}")), None),
            };
            let _ = tell.send(PortDone::Started(started, port));
        });
        if !started && self.transfer_work.is_none() {
            // The thread itself would not start; tried again shortly.
            self.transfer_retry_at = Some(Instant::now() + TRANSFER_RETRY);
        }
    }

    /// Stop file transfer away from the pages. `asked` is whether the
    /// switch asked, which is how an unclean stop is told.
    fn stop_transfer(&mut self, now: u64, t: Transfer, rests: bool) {
        self.stop_transfer_asked(now, t, rests, true);
    }

    fn stop_transfer_asked(&mut self, now: u64, t: Transfer, rests: bool, asked: bool) {
        if self.transfer_work.is_some() {
            // Another piece of port work runs and this stop is not
            // queued as itself: the service is dropped away from the
            // pages instead, which stops it within the same bound.
            // The port is owed a rest when the running work ends.
            self.port_dirty = true;
            let _ = skyward_sys::kmsg(
                "file transfer stops beside other port work; the port rests after it",
            );
            skyward_sys::usb::set_mtp(false);
            thread::spawn(move || drop(t));
            return;
        }
        self.port_job(now, move |tell| {
            let why = t.stop(rests).err().map(|e| format!("{e:#}"));
            let _ = tell.send(PortDone::Stopped(why, asked));
        });
    }

    /// Hand the port to what it offers at rest, away from the pages.
    fn rest_port(&mut self, now: u64) {
        self.port_job(now, move |tell| {
            let why = skyward_sys::usb::come_to_rest(USB_TIMEOUT)
                .err()
                .map(|e| format!("{e:#}"));
            let _ = tell.send(PortDone::Rested(why));
        });
    }

    /// Take in what work on the USB port told, once it ends. The
    /// switch may have been turned again meanwhile; what it says now
    /// is what stands.
    fn port_told(&mut self, now: u64) -> Result<()> {
        let Some(work) = &self.transfer_work else {
            return Ok(());
        };
        let done = match work.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => {
                self.transfer_work = None;
                let _ = skyward_sys::kmsg("the USB port work ended without saying how");
                return Ok(());
            }
        };
        self.transfer_work = None;
        match done {
            PortDone::Started(Ok(t), port) => {
                if self.app.state.file_transfer {
                    self.transfer = Some(t);
                    if let Some(why) = port {
                        skyward_sys::kmsg(&format!("the port did not take file transfer: {why}"))?;
                        self.app.report(&why, now);
                    }
                } else {
                    // Turned off while it started: stop what came up.
                    let rests = !self.fastboot && !self.sideloading;
                    self.stop_transfer(now, t, rests);
                    return Ok(());
                }
            }
            PortDone::Started(Err(why), _) => {
                skyward_sys::kmsg(&format!(
                    "file transfer did not start: {why}; its switch stays on and it is tried again"
                ))?;
                if self.app.state.file_transfer {
                    self.app.report(
                        &skyward_ui::fmt::transfer_failed(self.app.state.lang, &why),
                        now,
                    );
                    self.transfer_failed(now, &anyhow!(why))?;
                }
            }
            PortDone::Stopped(why, asked) => {
                if let Some(why) = why {
                    skyward_sys::kmsg(&format!("file transfer did not stop cleanly: {why}"))?;
                    if asked {
                        self.app.report(
                            &skyward_ui::fmt::transfer_left_on(self.app.state.lang, &why),
                            now,
                        );
                    }
                }
                if self.app.state.file_transfer && self.transfer.is_none() {
                    // Turned back on while it stopped, or a restart is
                    // owed: start again once the retry comes due.
                    if self.transfer_retry_at.is_none() {
                        self.transfer_retry_at = Some(Instant::now());
                    }
                }
            }
            PortDone::Rested(why) => {
                if let Some(why) = why {
                    skyward_sys::kmsg(&format!("the port did not go to rest: {why}"))?;
                    self.app.report(&why, now);
                }
            }
        }
        if self.port_dirty {
            self.port_dirty = false;
            if !self.fastboot && !self.sideloading && self.transfer_work.is_none() {
                self.rest_port(now);
            }
        }
        Ok(())
    }

    /// Turn file transfer on or off. The switch answers at once; the
    /// port work goes on away from the pages. A port that something
    /// else has takes file transfer on, or leaves it, when it comes
    /// back to rest.
    fn file_transfer(&mut self, on: bool, now: u64) -> Result<()> {
        let rests = !self.fastboot && !self.sideloading;
        match (on, self.transfer.take()) {
            (true, None) => {
                if self.transfer_work.is_some() {
                    // Port work runs — a stop, most likely. Start once
                    // it ends: the retry comes due at once and the
                    // restart path waits for the work to finish.
                    self.port_dirty = true;
                    self.transfer_retry_at = Some(Instant::now());
                } else {
                    self.start_transfer(now, rests);
                }
            }
            (true, Some(t)) => self.transfer = Some(t),
            (false, Some(t)) => {
                self.transfer_restarts = 0;
                self.transfer_retry_at = None;
                self.stop_transfer(now, t, rests);
            }
            // Turned off while a restart was owed, or while it was
            // still starting: no service is kept, and none is started
            // again. One still starting is stopped when it comes up.
            (false, None) => {
                self.transfer_restarts = 0;
                self.transfer_retry_at = None;
                skyward_sys::usb::set_mtp(false);
                if rests {
                    self.rest_port(now);
                }
            }
        }
        Ok(())
    }

    /// Turn adb on or off. A port at rest goes over through "none",
    /// which ends adbd and every program a computer started through
    /// it; file transfer comes back by itself where it is on. The
    /// handing over goes on away from the pages, as file transfer's
    /// does. A port that something else has takes adb on, or leaves
    /// it, when it comes back to rest.
    fn adb(&mut self, on: bool, now: u64) -> Result<()> {
        skyward_sys::usb::set_adb(on);
        skyward_sys::kmsg(if on {
            "adb is turned on"
        } else {
            "adb is turned off"
        })?;
        if !self.fastboot && !self.sideloading {
            self.rest_port(now);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skyward_ui::app::LOGS;

    #[test]
    fn the_owners_own_files_are_told_from_the_rest() {
        for at in [
            "/sdcard",
            "/sdcard/DCIM",
            "/data/media/0",
            "/data/user/0",
            "/data/data",
        ] {
            assert!(in_owner_files(Path::new(at)), "{at}");
        }
        for at in [
            "/data",
            "/data/wpe",
            "/data/user_de/0",
            "/data/mediax",
            "/sdcardx",
            "/mnt/usb",
        ] {
            assert!(!in_owner_files(Path::new(at)), "{at}");
        }
    }

    /// The names of what `folder` holds, in their order.
    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn on_the_phone_an_export_holds_the_logs_chosen_and_what_is_known_of_the_phone() {
        let into = Path::new(skyward_sys::RUN).join(format!("logs-test-{}", std::process::id()));
        let sources = log_sources().unwrap();
        assert!(sources.system, "logd runs beside the recovery");
        let device = skyward_info::DeviceInfo::of_config(
            &DeviceConfig::load("/skyward/device.toml").unwrap(),
            None,
        )
        .report(&skyward_info::reported_props());
        assert!(
            device.contains("[init.svc.logd]: [running]"),
            "the services init runs are told: {device}"
        );
        assert!(
            !device.contains(&skyward_sys::prop("ro.serialno").unwrap()),
            "and nothing that tells this phone from another"
        );

        let mut steps = Vec::new();
        let all = export_logs(
            &LOGS,
            &device,
            &into.join("all"),
            &TimeZone::UTC,
            &mut |done, total| steps.push((done, total)),
        )
        .unwrap();
        assert_eq!(
            steps,
            [(1, 5), (2, 5), (3, 5), (4, 5), (5, 5)],
            "each step is told: the phone's details, then each log"
        );
        assert_eq!(fs::read_to_string(all.join("device.txt")).unwrap(), device);
        assert!(!fs::read(all.join("recovery.log")).unwrap().is_empty());
        assert!(!fs::read(all.join("kernel.log")).unwrap().is_empty());
        let logcat = fs::read_to_string(all.join("logcat.log")).unwrap();
        assert!(
            logcat.starts_with("--------- beginning of "),
            "as logcat prints what logd keeps: {}",
            logcat.lines().next().unwrap_or_default()
        );
        match sources.kept {
            0 => assert!(
                !all.join(KEPT_RECORDS).exists(),
                "a kernel that kept nothing leaves no folder"
            ),
            kept => assert_eq!(names_in(&all.join(KEPT_RECORDS)).len(), kept),
        }

        let one = export_logs(
            &[Log::Kernel],
            &device,
            &into.join("one"),
            &TimeZone::UTC,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(
            names_in(&one),
            ["device.txt", "kernel.log"],
            "only what is chosen, with the phone's details"
        );
        fs::remove_dir_all(&into).unwrap();
    }

    #[test]
    fn an_export_runs_off_the_pages_thread_and_tells_its_steps_and_end() {
        use std::sync::mpsc;
        let (go, gone) = mpsc::channel::<()>();
        let exporter = start_log_export(move |progress| {
            progress(1, 2);
            // Held here, as logcat or a sync to storage holds an export:
            // starting it must already have given the pages back.
            gone.recv().unwrap();
            progress(2, 2);
            Ok(PathBuf::from("/skyward/run/logs/test"))
        })
        .unwrap();
        let mut told = Vec::new();
        // The first step arrives while the work is still held.
        for _ in 0..1000 {
            told.extend(exporter.events());
            if !told.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            matches!(told.as_slice(), [LogExportEvent::Progress(1, 2)]),
            "its first step, and no end yet"
        );
        go.send(()).unwrap();
        for _ in 0..1000 {
            told.extend(exporter.events());
            if matches!(told.last(), Some(LogExportEvent::Ended(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            matches!(
                told.as_slice(),
                [LogExportEvent::Progress(1, 2), LogExportEvent::Progress(2, 2), LogExportEvent::Ended(Ok(folder))]
                    if folder == Path::new("/skyward/run/logs/test")
            ),
            "every step in order, then the folder made"
        );
    }
}
