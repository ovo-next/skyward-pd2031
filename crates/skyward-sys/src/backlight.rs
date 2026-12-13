//! The panel backlight's brightness files: where they live under a sysfs
//! root, and whether the whole range is the normal maximum.

use std::fs;
use std::path::{Path, PathBuf};

/// The directory holding the panel backlight's brightness files under
/// `sys`, and whether its whole range is its normal maximum: the
/// backlight class device first — panel0-backlight on Qualcomm, else the
/// first entry — then the leds-class lcd-backlight MediaTek panels
/// expose, whose whole range is its normal maximum. None where the phone
/// exposes no backlight node at all.
pub fn locate(sys: &Path) -> Option<(PathBuf, bool)> {
    let mut dirs: Vec<PathBuf> = match fs::read_dir(sys.join("class/backlight")) {
        Ok(entries) => entries
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<_>>()
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    dirs.sort();
    // Qualcomm panels expose panel0-backlight; take it when present.
    if let Some(dir) = dirs
        .iter()
        .find(|d| d.file_name().is_some_and(|n| n == "panel0-backlight"))
        .or(dirs.first())
    {
        return Some((dir.clone(), false));
    }
    // MediaTek panels expose the backlight as a leds-class device, with
    // the same brightness and max_brightness files.
    let leds = sys.join("class/leds/lcd-backlight");
    (leds.join("brightness").is_file() && leds.join("max_brightness").is_file())
        .then_some((leds, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake /sys for a test, with a backlight class device named `name`,
    /// a leds-class lcd-backlight, or neither.
    fn sys(backlight: Option<&str>, leds: bool) -> tempfile::TempDir {
        let sys = tempfile::tempdir().unwrap();
        if let Some(name) = backlight {
            let dir = sys.path().join("class/backlight").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("brightness"), "100").unwrap();
            fs::write(dir.join("max_brightness"), "255").unwrap();
        }
        if leds {
            let dir = sys.path().join("class/leds/lcd-backlight");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("brightness"), "2047").unwrap();
            fs::write(dir.join("max_brightness"), "2047").unwrap();
        }
        sys
    }

    #[test]
    fn no_backlight_node_at_all() {
        let sys = sys(None, false);
        assert_eq!(locate(sys.path()), None);
    }

    #[test]
    fn leds_backlight_is_found_with_its_whole_range() {
        let sys = sys(None, true);
        assert_eq!(
            locate(sys.path()),
            Some((sys.path().join("class/leds/lcd-backlight"), true))
        );
    }

    #[test]
    fn a_backlight_class_device_beats_the_leds_one() {
        let sys = sys(Some("panel0-backlight"), true);
        assert_eq!(
            locate(sys.path()),
            Some((sys.path().join("class/backlight/panel0-backlight"), false))
        );
    }

    #[test]
    fn panel0_backlight_is_preferred_over_another_class_entry() {
        let sys = tempfile::tempdir().unwrap();
        for name in ["acpi_video0", "panel0-backlight"] {
            fs::create_dir_all(sys.path().join("class/backlight").join(name)).unwrap();
        }
        assert_eq!(
            locate(sys.path()),
            Some((sys.path().join("class/backlight/panel0-backlight"), false))
        );
    }

    #[test]
    fn an_empty_backlight_folder_falls_through_to_leds() {
        let sys = sys(None, true);
        fs::create_dir_all(sys.path().join("class/backlight")).unwrap();
        assert_eq!(
            locate(sys.path()),
            Some((sys.path().join("class/leds/lcd-backlight"), true))
        );
    }
}
