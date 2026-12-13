//! Whether a phone's own partitions carry the files named, read where they
//! lie in the stock build's full update package on its server. A recovery
//! looks for a few of them before it starts anything: the modules it loads,
//! the programs it runs, and the files those programs open. Asking the
//! package is cheaper than asking a phone, and answers before an image is
//! built on a guess.

use crate::described::Partition;
use anyhow::{Context, Result, bail};
use fs_erofs::{FileType, Filesystem};
use std::path::Path;
use std::sync::Arc;
use unpayload::{ImageOptions, Payload};

/// Say of each of `paths` whether each of `partitions` carries it. A path
/// is given from the top of its partition, with or without the leading
/// slash. Given somewhere to write them, also copy each one found there,
/// under its partition's name.
pub fn look(
    package: &str,
    partitions: &[String],
    paths: &[String],
    save: Option<&Path>,
) -> Result<()> {
    let payload = Payload::open_url(package).with_context(|| format!("open {package}"))?;
    let mut found = 0;
    for name in partitions {
        let image = payload
            .open_image(name, &ImageOptions::default())
            .with_context(|| format!("open the {name} partition of {package}"))?;
        let filesystem = Filesystem::open(Arc::new(Partition::new(image)))
            .with_context(|| format!("read the filesystem of the {name} partition"))?;
        for path in paths {
            let within = path.trim_start_matches('/');
            match filesystem.lookup_path(within) {
                Ok(inode) => {
                    found += 1;
                    println!(
                        "{name}: /{within} is there ({} bytes, {:?})",
                        inode.size,
                        inode.file_type()
                    );
                    if let Some(dir) = save {
                        save_file(&filesystem, name, within, &inode, dir)?;
                    }
                }
                // A path through a link that leads off the partition is not
                // one the partition carries either.
                Err(fs_erofs::Error::NotFound | fs_erofs::Error::NotADirectory) => {
                    println!("{name}: /{within} is not there");
                }
                Err(e) => {
                    return Err(e)
                        .with_context(|| format!("look for /{within} on the {name} partition"));
                }
            }
        }
    }
    println!(
        "{found} of the {} asked for are there",
        paths.len() * partitions.len()
    );
    Ok(())
}

/// Write the file `inode` holds at `to`, under the partition it came from.
fn save_file(
    filesystem: &Filesystem,
    partition: &str,
    within: &str,
    inode: &fs_erofs::Inode,
    dir: &Path,
) -> Result<()> {
    if inode.file_type() != FileType::RegularFile {
        bail!(
            "/{within} of the {partition} partition is a {:?}, not a file to copy out",
            inode.file_type()
        );
    }
    let to = dir.join(partition).join(within);
    let parent = to.parent().context("a file goes into a folder")?;
    std::fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
    let size = usize::try_from(inode.size).context("a file too large to hold")?;
    let mut data = vec![0u8; size];
    filesystem
        .read_file(inode, 0, &mut data)
        .context("read it")?;
    std::fs::write(&to, data).with_context(|| format!("write {}", to.display()))?;
    println!("wrote {}", to.display());
    Ok(())
}
