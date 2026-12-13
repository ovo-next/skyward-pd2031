//! The panel backlight: its brightness file, the raw level at the top of
//! the slider, and the raw level last written. Where the phone exposes no
//! backlight node at all, the watcher runs without one and leaves the
//! brightness as the bootloader left it, rather than failing to start over
//! brightness control.
//!
//! The watcher lights the panel after the system has stopped: a failure
//! screen nobody can see is no report at all. This is kept here, rather than
//! reached through the UI crate, so the program that owns the panel while
//! there is no system still depends on nothing but the scanout and the sysfs.

use anyhow::{Context, Result, ensure};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) struct Backlight {
    path: PathBuf,
    /// The raw level at the top of the slider: the panel's normal maximum.
    top: u32,
    /// The raw level last written; at first the one the bootloader left.
    level: u32,
}

impl Backlight {
    pub(crate) fn open() -> Result<Option<Self>> {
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
        // A leds-class backlight has no device-tree normal maximum to scale
        // by: its whole range is its normal maximum. A class device scales
        // by the device tree's; without one to read, the whole range stands
        // rather than failing the recovery over brightness.
        let max = read("max_brightness")?;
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
            eprintln!("asmoday: backlight {raw}");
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
        .ok_or_else(|| anyhow::anyhow!("panel {name} is not in the device tree"))?;
    let cell = |prop: &str| -> Result<u32> {
        let path = node.join(prop);
        let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        let cell: [u8; 4] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("{} is not one cell", path.display()))?;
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
