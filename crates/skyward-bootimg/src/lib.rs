//! Android boot images with header versions 2, 3 and 4, and the newc archives
//! their ramdisks are: read, changed and written again, by the image packer
//! on a computer and by the recovery on the phone.

mod image;
mod ramdisk;

pub use image::BootImage;
pub use ramdisk::{Entry, Ramdisk, lz4_legacy};
