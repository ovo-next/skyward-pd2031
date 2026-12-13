use abootimg_oxide::{Header, HeaderV0Versioned, HeaderV3, binrw::io::Cursor};
use anyhow::{Context, Result, anyhow};
use std::fs;
use std::path::Path;

const PAGE: usize = 4096;

/// A boot image with header version 2, 3 or 4 (`boot`, `init_boot`, `recovery`)
/// split into its header, kernel and ramdisk. Header v0-2 images also keep
/// their second stage bootloader, recovery DTBO and DTB, which a version 3
/// or 4 image does not have.
pub struct BootImage {
    pub header: Header,
    pub kernel: Vec<u8>,
    pub ramdisk: Vec<u8>,
    /// Second stage bootloader (header v0-2 only).
    pub second: Vec<u8>,
    /// Recovery DTBO/ACPIO (header v1-2 only).
    pub recovery_dtbo: Vec<u8>,
    /// Device tree blob (header v2 only).
    pub dtb: Vec<u8>,
}

fn section(bytes: &[u8], at: usize, len: u32, what: &str) -> Result<Vec<u8>> {
    let end = at + len as usize;
    bytes
        .get(at..end)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| anyhow!("{what} runs past the end of the image"))
}

/// The bytes a section of `size` takes in the image, padded up to `page`.
fn padded(size: usize, page: usize) -> usize {
    size + (page - size % page) % page
}

impl BootImage {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        BootImage::parse(&bytes).with_context(|| format!("read {}", path.display()))
    }

    /// The image `bytes` hold, as a partition holds it: the image, then
    /// whatever fills the partition after it.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let header = Header::parse(&mut Cursor::new(bytes)).context("header")?;
        match &header {
            Header::V3(h) => {
                let kernel = section(bytes, HeaderV3::kernel_position(), h.kernel_size, "kernel")?;
                let ramdisk = section(bytes, h.ramdisk_position(), h.ramdisk_size, "ramdisk")?;
                Ok(BootImage {
                    header,
                    kernel,
                    ramdisk,
                    second: Vec::new(),
                    recovery_dtbo: Vec::new(),
                    dtb: Vec::new(),
                })
            }
            Header::V0(h) => {
                let kernel = section(bytes, h.kernel_position(), h.kernel_size, "kernel")?;
                let ramdisk = section(bytes, h.ramdisk_position(), h.ramdisk_size, "ramdisk")?;
                let second = section(
                    bytes,
                    h.second_bootloader_position(),
                    h.second_bootloader_size,
                    "second stage bootloader",
                )?;
                let (dtbo_size, dtb_size) = match &h.versioned {
                    HeaderV0Versioned::V0 => (0, 0),
                    HeaderV0Versioned::V1 {
                        recovery_dtbo_size, ..
                    } => (*recovery_dtbo_size, 0),
                    HeaderV0Versioned::V2 {
                        recovery_dtbo_size,
                        dtb_size,
                        ..
                    } => (*recovery_dtbo_size, *dtb_size),
                };
                let recovery_dtbo = section(
                    bytes,
                    h.recovery_dtbo_position(),
                    dtbo_size,
                    "recovery DTBO",
                )?;
                // The DTB follows the recovery DTBO. abootimg-oxide's
                // `dtb_position()` works it out from the second bootloader's
                // position instead, leaving the second bootloader out, so
                // it is wrong whenever one is present; work it out here.
                let dtb_at =
                    h.recovery_dtbo_position() + padded(dtbo_size as usize, h.page_size as usize);
                let dtb = if dtb_size == 0 {
                    Vec::new()
                } else {
                    section(bytes, dtb_at, dtb_size, "DTB")?
                };
                Ok(BootImage {
                    header,
                    kernel,
                    ramdisk,
                    second,
                    recovery_dtbo,
                    dtb,
                })
            }
        }
    }

    /// The image with sizes taken from its parts. A version 4 header keeps its
    /// version but carries no boot signature; unlocked bootloaders do not ask
    /// for one. A version 0-2 header keeps its version and its page size,
    /// and its second stage bootloader, recovery DTBO and DTB.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        match &self.header {
            Header::V3(h) => {
                let mut header = h.clone();
                header.kernel_size = u32::try_from(self.kernel.len()).context("kernel size")?;
                header.ramdisk_size = u32::try_from(self.ramdisk.len()).context("ramdisk size")?;
                header.v4_signature_size = header.v4_signature_size.map(|_| 0);
                let mut out = Vec::new();
                Header::V3(header).write(&mut out).context("write header")?;
                pad(&mut out);
                out.extend_from_slice(&self.kernel);
                pad(&mut out);
                out.extend_from_slice(&self.ramdisk);
                pad(&mut out);
                Ok(out)
            }
            Header::V0(h) => {
                let mut header = h.clone();
                header.kernel_size = u32::try_from(self.kernel.len()).context("kernel size")?;
                header.ramdisk_size = u32::try_from(self.ramdisk.len()).context("ramdisk size")?;
                header.second_bootloader_size =
                    u32::try_from(self.second.len()).context("second stage bootloader size")?;
                header.versioned = match header.versioned {
                    HeaderV0Versioned::V0 => HeaderV0Versioned::V0,
                    HeaderV0Versioned::V1 {
                        recovery_dtbo_addr, ..
                    } => HeaderV0Versioned::V1 {
                        recovery_dtbo_size: u32::try_from(self.recovery_dtbo.len())
                            .context("recovery DTBO size")?,
                        recovery_dtbo_addr,
                    },
                    HeaderV0Versioned::V2 {
                        recovery_dtbo_addr,
                        dtb_addr,
                        ..
                    } => HeaderV0Versioned::V2 {
                        recovery_dtbo_size: u32::try_from(self.recovery_dtbo.len())
                            .context("recovery DTBO size")?,
                        recovery_dtbo_addr,
                        dtb_size: u32::try_from(self.dtb.len()).context("DTB size")?,
                        dtb_addr,
                    },
                };
                let page = header.page_size as usize;
                let mut out = Vec::new();
                Header::V0(header.clone())
                    .write(&mut out)
                    .context("write header")?;
                // Each section starts where `parse` reads it from, worked
                // out from the header's own positions, so a written image
                // reads back to the same parts.
                out.resize(header.kernel_position(), 0);
                out.extend_from_slice(&self.kernel);
                out.resize(header.ramdisk_position(), 0);
                out.extend_from_slice(&self.ramdisk);
                out.resize(header.second_bootloader_position(), 0);
                out.extend_from_slice(&self.second);
                out.resize(header.recovery_dtbo_position(), 0);
                out.extend_from_slice(&self.recovery_dtbo);
                if !self.dtb.is_empty() {
                    out.resize(
                        header.recovery_dtbo_position() + padded(self.recovery_dtbo.len(), page),
                        0,
                    );
                    out.extend_from_slice(&self.dtb);
                }
                out.resize(out.len().div_ceil(page) * page, 0);
                Ok(out)
            }
        }
    }
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().div_ceil(PAGE) * PAGE, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use abootimg_oxide::{HeaderV0, OsVersionPatch};

    /// A header version 2 image, built by hand, reads back to the same
    /// parts and writes back to the same bytes: kernel, ramdisk, second
    /// stage bootloader, recovery DTBO and DTB, at page 2048.
    #[test]
    fn a_version_2_image_round_trips() {
        let header = HeaderV0 {
            kernel_size: 100,
            kernel_addr: 0x40080000,
            ramdisk_size: 3000,
            ramdisk_addr: 0x47c80000,
            second_bootloader_size: 10,
            second_bootloader_addr: 0x4bc80000,
            tags_addr: 0x4bc80000,
            page_size: 2048,
            osversionpatch: OsVersionPatch(0),
            board_name: [0; 16],
            hash_digest: [0; 32],
            cmdline: Box::new([0; 1536]),
            versioned: HeaderV0Versioned::V2 {
                recovery_dtbo_size: 500,
                recovery_dtbo_addr: 0x4bc80000,
                dtb_size: 700,
                dtb_addr: 0x4bc80000,
            },
        };
        let mut bytes = Vec::new();
        Header::V0(header).write(&mut bytes).unwrap();
        let page = 2048usize;
        let mut put = |bytes: &mut Vec<u8>, part: &[u8]| {
            bytes.resize(bytes.len().div_ceil(page) * page, 0);
            bytes.extend_from_slice(part);
        };
        put(&mut bytes, &[0xAA; 100]);
        put(&mut bytes, &[0xBB; 3000]);
        put(&mut bytes, &[0xCC; 10]);
        put(&mut bytes, &[0xDD; 500]);
        put(&mut bytes, &[0xEE; 700]);
        bytes.resize(bytes.len().div_ceil(page) * page, 0);

        let image = BootImage::parse(&bytes).unwrap();
        assert_eq!(image.header.header_version(), 2);
        assert_eq!(image.kernel, vec![0xAA; 100]);
        assert_eq!(image.ramdisk, vec![0xBB; 3000]);
        assert_eq!(image.second, vec![0xCC; 10]);
        assert_eq!(image.recovery_dtbo, vec![0xDD; 500]);
        assert_eq!(image.dtb, vec![0xEE; 700]);
        assert_eq!(
            image.to_bytes().unwrap(),
            bytes,
            "the image writes back byte for byte"
        );
    }
}
