//! The WPE browser: download its bundle over WiFi, unpack it on
//! the data partition, and launch it, all behind a prompt.
//!
//! This is the browser entry's whole work. The bundle is far too
//! large for the ramdisk (about 179 MB unpacked), so it comes
//! down in chunks from a CDN with nodes in China, several at
//! once, is checked chunk by chunk and whole, and is cached at
//! `/data/wpe`, where
//! it survives a reboot. A tap with the cache verified launches
//! at once; a tap without it downloads first. There is no silent
//! fallback: no data partition, no network, too little room, or
//! a bundle that does not check out is said plainly, with a
//! retry offered.
//!
//! The frame tests this file once ran answered their
//! questions — gralloc-backed real frames flow on this phone
//! (the browser session sets those levers itself and falls
//! back to snapshots silently where they do not), and
//! snapshots rasterise real pixels — so no test stands in
//! front of the browser any more: the work here ends at a
//! verified bundle, and the browser session itself (chrome,
//! input, real-frame and snapshot present) is
//! `crate::wpe_browser` and its UI. The matrix code stands
//! below for the record and its tests; nothing in the live
//! flow runs it.

use anyhow::{Context, Result, anyhow, bail};
use flate2::read::GzDecoder;
use sha2::Digest;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(target_os = "android")]
use skyward_net::download::{self, Progress as NetProgress, Sum};
#[cfg(target_os = "android")]
use skyward_net::http::{self, Servers};
#[cfg(target_os = "android")]
use skyward_sys::worker::{Teller, Worker as SysWorker};
#[cfg(target_os = "android")]
use std::net::Ipv4Addr;
#[cfg(target_os = "android")]
use std::os::fd::RawFd;
use std::sync::Mutex;

/// Where the unpacked bundle lives: the archive's root is `wpe/`,
/// so it unpacks to `/data/wpe`, the place the validation run
/// expects. It survives a reboot and a recovery reflash.
pub const ROOT: &str = "/data/wpe";

/// Where the bundle lives while /data cannot be decrypted or
/// written: the ramdisk's /tmp. The browser then works without
/// decryption; the bundle, its cache and profile last only
/// until reboot and download again next time. Browser choices
/// (zoom/pinch/desktop) still persist — they live in the
/// settings file on /metadata, not in the bundle.
pub const TMP_ROOT: &str = "/tmp/skyward-wpe/wpe";
#[cfg(target_os = "android")]
const TMP_STAGE: &str = "/tmp/skyward-wpe/download";
#[cfg(target_os = "android")]
const TMP_EXTRACT: &str = "/tmp/skyward-wpe/extract.tmp";
#[cfg(target_os = "android")]
const TMP_OLD: &str = "/tmp/skyward-wpe/old.tmp";

/// RAM kept back beyond the bundle peak in temporary mode, for
/// the engine, the UI and the kernel: filling memory to the
/// brim to hold a browser would kill the browser.
#[cfg(target_os = "android")]
const TMP_RAM_RESERVE: u64 = 384 * 1024 * 1024;

/// The paths one bundle work runs on: /data's, or the ramdisk
/// temporary set where /data is not usable.
#[cfg(target_os = "android")]
struct Paths {
    root: PathBuf,
    stage_root: PathBuf,
    extract_tmp: PathBuf,
    old_tmp: PathBuf,
    temporary: bool,
}

#[cfg(target_os = "android")]
impl Paths {
    fn data() -> Paths {
        Paths { root: ROOT.into(), stage_root: STAGE.into(), extract_tmp: EXTRACT_TMP.into(), old_tmp: OLD_TMP.into(), temporary: false }
    }
    fn temporary() -> Paths {
        Paths { root: TMP_ROOT.into(), stage_root: TMP_STAGE.into(), extract_tmp: TMP_EXTRACT.into(), old_tmp: TMP_OLD.into(), temporary: true }
    }
}

/// Whether /data is mounted and writable right now.
#[cfg(target_os = "android")]
pub fn data_writable() -> bool {
    data_ready().is_ok()
}

/// Host builds have no /data to ask about.
#[cfg(not(target_os = "android"))]
pub fn data_writable() -> bool {
    true
}

/// Take the temporary bundle away, freeing its RAM: called
/// once a verified /data bundle stands, so memory is not held
/// by a copy nothing will launch again.
pub fn cleanup_temporary() {
    let _ = fs::remove_dir_all("/tmp/skyward-wpe");
}

/// MemAvailable from /proc/meminfo, in bytes.
fn mem_available(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with("MemAvailable:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

/// Where the chunks and the assembled archive wait while they are
/// downloaded and checked: beside the bundle, not inside it, so
/// replacing the bundle never takes the download with it, and a
/// verified chunk left here is resumed rather than fetched again.
/// Inside it, each archive stages in a folder named by its own
/// hash ([`stage_dir`]), so a new bundle never resumes — or
/// mistakes for its own — the chunks or partials of the bundle
/// before it; the old folders are pruned once a download of the
/// new one is really under way.
#[cfg(target_os = "android")]
const STAGE: &str = "/data/wpe-download";

/// Where the archive is unpacked before it takes the bundle's
/// place: a half-unpacked tree never stands at [`ROOT`].
#[cfg(target_os = "android")]
const EXTRACT_TMP: &str = "/data/wpe-extract.tmp";

/// Where an unverified bundle waits while its replacement is put
/// in place, so a failed swap can put it back.
#[cfg(target_os = "android")]
const OLD_TMP: &str = "/data/wpe-old.tmp";

/// The file in the bundle that says it was downloaded whole,
/// checked, and unpacked by this code: it holds the archive's
/// SHA-256, and a bundle whose marker names another archive — or
/// no marker at all, as one pushed by hand would — is not trusted
/// as verified and is downloaded again.
const MARKER: &str = ".skyward-wpe-verified";

/// How long the whole chunk download may take: tens of MB over a
/// hotspot is minutes, not seconds, and the per-read stall
/// timeout (30 s) bounds each connection; this bounds the whole
/// attempt, so a link that crawls does not spin forever.
#[cfg(target_os = "android")]
const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(20 * 60);

/// How many times one chunk is tried before the download fails:
/// a hiccup in DNS or a connection is common on a hotspot, and
/// one failure must not lose the chunks already down.
#[cfg(target_os = "android")]
const TRIES: usize = 3;

/// How many chunks come down at once. One connection to the CDN
/// is the slow path the first on-device run reported: a single
/// stream leaves the WiFi link's headroom unused where the edge
/// throttles or stalls per connection. The media11 Gitee run
/// (2026-12-13, 25 chunks of 2 MiB, four workers) measured
/// every stream at 0.37-0.70 MB/s, ~0.47 typical, for 1.81 MB/s
/// together over 28.1 s — the streams did not slow each other,
/// so the bound stood per connection, not on the link, and
/// four workers left the same headroom unused again. Eight
/// streams ask twice as much of that per-connection bound;
/// each worker holds one connection, one 1 MiB read buffer in
/// the fetch, and writes its own chunk file, so CPU, memory
/// and f2fs write streams stay small beside the unpacking
/// that follows, and the work queue keeps a short last chunk
/// from leaving workers idle. More would mostly contend for
/// the same storage and invite the host to throttle the
/// address as a whole; eight is where the next on-device run
/// can say whether the aggregate followed the streams up.
const DOWNLOAD_WORKERS: usize = 8;

/// Pause between tries of one chunk, in milliseconds, growing
/// with the try.
#[cfg(target_os = "android")]
const RETRY_WAIT_MS: u64 = 1000;

/// Domestic DNS servers, asked after the network's own: 114DNS
/// and AliDNS, as the browser's resource download asks them.
/// Google's 8.8.8.8 is slow from the mainland and is not used.
#[cfg(target_os = "android")]
const DOMESTIC_DNS: [Ipv4Addr; 3] = [Ipv4Addr::new(114, 114, 114, 114), Ipv4Addr::new(223, 5, 5, 5), Ipv4Addr::new(223, 6, 6, 6)];

/// Room kept over the bundle's own peak, for the frame dump, the
/// engine's caches and log, and the filesystem's own overhead.
const SPACE_MARGIN: u64 = 16 * 1024 * 1024;

/// How long one launcher attempt is given for the proof page,
/// as the launcher's own timeout argument. The launcher ends
/// itself 15 s after the proof title where no frame came; 22 s
/// leaves that room where the title comes promptly, as it did
/// on device, without making the ten matrix attempts below
/// a long wait.
#[allow(dead_code)]
const LAUNCHER_TIMEOUT_SECS: u64 = 22;

/// How long one attempt may run before Skyward ends it whole
/// and moves to the next matrix entry: the launcher's own
/// timeout and a few seconds' grace to finish and say its
/// result. One hung attempt must not eat the whole matrix.
#[allow(dead_code)]
const ATTEMPT_BOUND: Duration = Duration::from_secs(25);

/// How long the test waits for all launcher attempts before
/// ending the one under way: ten attempts at their own
/// bound, and room for each to finish and say its result.
#[cfg(target_os = "android")]
#[allow(dead_code)]
const RUN_BOUND: Duration = Duration::from_secs(265);

// ---------------------------------------------------------------------
// The bundle manifest.
//
// The archive is the WPE validation bundle (trimmed WebKit, the
// launcher, helper and stubs, and the proof page) as a tar.xz —
// or tar.gz, which unpacks by the other decoder — whose root is
// `wpe/`, split into 14 MiB chunks because jsDelivr serves no
// single file over 20 MB. xz at preset 6 is the format to host:
// the same bundle is about 44 MB as tar.xz against about 70 MB
// as tar.gz, and preset 6's 8 MiB dictionary is what the phone
// decodes within; higher presets buy little and ask a 64 MiB
// dictionary of the decoder. The URLs are pinned to the hosting
// commit, so what comes down is the bundle that was checked,
// never whatever a branch later holds. Every chunk and the
// whole archive carry their size and SHA-256: a wrong or
// truncated download is never unpacked, and a chunk already down
// and verified is never fetched again.
//
// Hosting a new bundle is filling in MANIFEST alone: the
// archive's name (which names the decoder, the chunks and the
// staging folder), its size and SHA-256, what it unpacks to,
// and each chunk's pinned GitHub path, size and SHA-256. Nothing else
// in this file names the bundle's bytes. A new archive hash is
// also what makes a phone holding the old bundle download
// again: the verified marker names the old hash, and the old
// staging is pruned, so the stale bundle is replaced whole.

/// One chunk of the archive, as hosted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
    /// Where the chunk stands on GitHub, as
    /// `owner/repo@commit/file`: the mirrors in [`MIRRORS`]
    /// each turn it into the address they serve it at, so no
    /// mirror is trusted with anything the SHA-256 below does
    /// not check. Empty where the chunk is not on GitHub.
    pub path: &'static str,
    /// Where the chunk stands in an npm package, as
    /// `package@version/file`: the npm mirrors in [`MIRRORS`]
    /// (npmmirror's per-file CDN and the jsDelivr kin's npm
    /// paths) turn it into the address they serve it at.
    /// Empty where the chunk is not published to npm yet —
    /// those mirrors are then skipped for this chunk, and
    /// the GitHub mirrors carry it alone.
    pub npm_path: &'static str,
    /// Where the chunk stands on Gitee, as
    /// `user/repo/branch/file`: the Gitee mirror turns it
    /// into `gitee.com/user/repo/raw/branch/file` (which
    /// redirects to a signed raw.giteeusercontent.com
    /// address; the download agent follows redirects and
    /// range reads survive them — both verified against a
    /// public repo 2026-12-13). Empty where the chunk is
    /// not on Gitee yet.
    pub gitee_path: &'static str,
    /// The chunk's size in bytes.
    pub size: u64,
    /// The chunk's SHA-256, hex.
    pub sha256: &'static str,
}

/// The bundle as hosted: the archive the chunks assemble into,
/// and what it unpacks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Manifest {
    /// The archive's file name; the chunks are named after it.
    pub archive_name: &'static str,
    /// The archive's size in bytes: the chunks' sizes together.
    pub archive_size: u64,
    /// The archive's SHA-256, hex.
    pub archive_sha256: &'static str,
    /// What the archive unpacks to, in file bytes: the room the
    /// unpacked bundle takes, for the free-space check.
    pub unpacked_size: u64,
    /// The chunks, in the order they assemble.
    pub chunks: &'static [Chunk],
}

/// The bundle this build downloads.
pub const MANIFEST: Manifest = Manifest {
    archive_name: "wpe-device-bundle.tar.xz",
    archive_size: 50_864_640,
    archive_sha256: "599a16bc41d02ddd89a1a3cfcfcf934301385822c1d668abc88cbeac1d3f7a16",
    unpacked_size: 199_971_392,
    chunks: &[
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part00",
            size: 2_097_152,
            sha256: "8037b0fd76ce00f3b99cbc1d6524bee9468b6e302095ca4eb9f60a2a4ae6f73d",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part01",
            size: 2_097_152,
            sha256: "24e4eaf306866bb3941a1ff4fb2d210b0f1c56ca27078c661433b39a09888b73",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part02",
            size: 2_097_152,
            sha256: "80a884fd9485e74b80d752261565d1d313c1b9d555919b6d9b650ec6e5a4d790",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part03",
            size: 2_097_152,
            sha256: "750efb28999785e26a8cf7a5ab6efb05127ac40227b3345f6120cdc6905d2fdc",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part04",
            size: 2_097_152,
            sha256: "ae53533607bc37100b891af8d226e9e068cda8b2045083a92e941ac64c63aaf7",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part05",
            size: 2_097_152,
            sha256: "5b437217152d2d3dbe4e716e3070c7ea3cc0dd5031c2447a64ec20b32d168051",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part06",
            size: 2_097_152,
            sha256: "3c5fbd9f96a7b00ed56d232290f293e8a9a4ea02997d95f21f300b1d76b301f1",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part07",
            size: 2_097_152,
            sha256: "64f909d2455aac3cf902891ffde447e6277cbf22a234c0c952162cf8e4876cd4",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part08",
            size: 2_097_152,
            sha256: "42e07fd37a1f892c28371cfd49d9769807f71e94db156f6680e7bcde929cb483",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part09",
            size: 2_097_152,
            sha256: "7d93f977adbab6856670f731ee89131716e50beda5258239ac4c870d61aaf911",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part10",
            size: 2_097_152,
            sha256: "c7136dcb1cbe36b6b398208e356a396cabfb457d3ac62ad828775fd99f063482",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part11",
            size: 2_097_152,
            sha256: "b4301c2c5ba91865f1cb728ed4fae9b08f7f8818437712f83d4b3102930869a5",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part12",
            size: 2_097_152,
            sha256: "223110afc63f79d8a699279f8799564970592827467692f505ba777185b03417",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part13",
            size: 2_097_152,
            sha256: "785b36b6a8917ece6e3e7c8af2f51d4bf0d975abb7befe2d4ce7a5741f9413bd",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part14",
            size: 2_097_152,
            sha256: "6a61b5499d5e83a9efbab076f0df2bab61f621ca3430331880edeb65efa95aa2",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part15",
            size: 2_097_152,
            sha256: "ba6aa12fd01604d9ffbcb684460134ca05fda2c55ce313472ab3db49c3f17d8a",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part16",
            size: 2_097_152,
            sha256: "8077f1e86c6e6511bc2ace034037ec736f2475c2502e2c83b0838bcf16075c36",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part17",
            size: 2_097_152,
            sha256: "b02952a685058563403034d1b2a63d186036a1baaf355ad72c414df9dae01975",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part18",
            size: 2_097_152,
            sha256: "06b29960eb398eb2c2d6a05bbcfc2063d275e23ea6c702082bba46a73661cd8f",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part19",
            size: 2_097_152,
            sha256: "18ba25149b7f0e7b4396250af0fe9fe5900f8c9d47dc464b5c88cc6292db7143",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part20",
            size: 2_097_152,
            sha256: "fdd6bbab85f66e16f19b7a2925970f2cf21e8cc5a45f849df46ca5792e10ecd8",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part21",
            size: 2_097_152,
            sha256: "dd63f9bbf73a353dfa5090d2019f1cb883b22127b4fb39814e82d37feb110e48",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part22",
            size: 2_097_152,
            sha256: "b8508885fca555c5153f4e7f42fd8634f35a143ae457f89f8ae4d54693dad780",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part23",
            size: 2_097_152,
            sha256: "f826923e4e7599653f4bd77a7acf92d67d5e8815a4f8a91a78485f287a36f71d",
        },
        Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo-1145/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part24",
            size: 532_992,
            sha256: "b32c490e5e8ae72b17c75fd560fe58a4eab4edf831e168a559f716e9362d6012",
        },
    ],
};

/// How a mirror spells a chunk's address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorForm {
    /// `owner/repo@commit/file` hung off the base (jsDelivr
    /// and its kin, GitHub paths).
    Gh,
    /// `raw.githubusercontent.com/owner/repo/commit/file`
    /// proxied: the base already carries the host, and the
    /// chunk's `@` becomes a `/`.
    GhRaw,
    /// `package@version/file` hung off the base (the jsDelivr
    /// kin's npm paths).
    Npm,
    /// npmmirror's per-file CDN: the base, then
    /// `package/version/files/file`, turned out of the chunk's
    /// `package@version/file`.
    NpmFiles,
    /// Gitee raw: `user/repo/branch/file` becomes
    /// `gitee.com/user/repo/raw/branch/file`.
    Gitee,
}

/// One place the chunks are fetched from: a mirror of the
/// GitHub or npm paths the manifest pins. No mirror is
/// trusted — every chunk is checked against its pinned size
/// and SHA-256 whatever mirror served it, and a mirror that
/// answers with anything else simply fails that chunk over
/// to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mirror {
    /// How the log names it.
    pub name: &'static str,
    /// The address every chunk's path hangs off.
    pub base: &'static str,
    /// How this mirror spells a chunk's address.
    pub form: MirrorForm,
    /// Whether it is a China mirror: those are probed first
    /// and preferred, the rest are last-resort fallback.
    pub china: bool,
}

impl Mirror {
    /// The address this mirror serves `chunk` at, or nothing
    /// where the chunk is not hosted in this mirror's form
    /// (an npm mirror for a chunk not yet published to npm,
    /// say): such a mirror is skipped, never guessed at.
    pub fn url_for(&self, chunk: &Chunk) -> Option<String> {
        match self.form {
            MirrorForm::Gh => {
                (!chunk.path.is_empty()).then(|| format!("{}{}", self.base, chunk.path))
            }
            MirrorForm::GhRaw => (!chunk.path.is_empty())
                .then(|| format!("{}{}", self.base, chunk.path.replacen('@', "/", 1))),
            MirrorForm::Npm => {
                (!chunk.npm_path.is_empty()).then(|| format!("{}{}", self.base, chunk.npm_path))
            }
            MirrorForm::NpmFiles => {
                // `package@version/file` -> `package/version/files/file`
                let (package, rest) = chunk.npm_path.split_once('@')?;
                let (version, file) = rest.split_once('/')?;
                if package.is_empty() || version.is_empty() || file.is_empty() {
                    return None;
                }
                Some(format!("{}{package}/{version}/files/{file}", self.base))
            }
            MirrorForm::Gitee => {
                // `user/repo/branch/file` -> `user/repo/raw/branch/file`
                let mut parts = chunk.gitee_path.splitn(3, '/');
                let (user, repo, rest) = (parts.next()?, parts.next()?, parts.next()?);
                if user.is_empty() || repo.is_empty() || rest.is_empty() {
                    return None;
                }
                Some(format!("{}{user}/{repo}/raw/{rest}", self.base))
            }
        }
    }
}

/// The mirrors, China first — the phone is in China, and a
/// mirror fast there is the whole point; the overseas ones
/// stand only so a download still finishes where every China
/// mirror is down. Each was checked from the build machine
/// against the pinned commit paths (status, range, and a
/// whole chunk's SHA-256); that proves they serve the bytes,
/// not their speed in China — the per-chunk MB/s the log
/// records on the phone is that verdict. Two candidates are
/// deliberately absent: mirror.ghproxy.com did not answer at
/// all, and cdn.statically.io trickled 128 KiB in two
/// minutes, which would only stall a fallback chain.
pub const MIRRORS: &[Mirror] = &[
    // npm hosting (ovo's GitHub account was suspended
    // 2026-12-13; the bundle moves to an npm package served
    // by China's npmmirror CDN and jsdmirror's npm path —
    // both verified 2026-12-13 serving 11 MiB package files
    // with range reads). Skipped until MANIFEST pins npm
    // paths, which waits on the package being published.
    // Gitee (ovo switched 2026-12-13 after npm's signup
    // IP-block; GitHub account suspended). Raw form verified
    // 2026-12-13 against a public repo: 302 to signed
    // raw.giteeusercontent.com, Accept-Ranges: bytes, range
    // 206; ureq follows redirects by default. Free quotas
    // (help.gitee.com): 500 MB per repo, 50 MB per file,
    // 5 GB total — a 51 MB round of 10 MB chunks fits, a
    // fresh repo per round keeps history from accumulating.
    // Skipped until MANIFEST pins gitee paths, which waits
    // on the upload.
    Mirror { name: "gitee", base: "https://gitee.com/", form: MirrorForm::Gitee, china: true },
    Mirror { name: "npmmirror", base: "https://cdn.npmmirror.com/packages/", form: MirrorForm::NpmFiles, china: true },
    Mirror { name: "jsdmirror-npm", base: "https://cdn.jsdmirror.com/npm/", form: MirrorForm::Npm, china: true },
    Mirror { name: "jsdmirror", base: "https://cdn.jsdmirror.com/gh/", form: MirrorForm::Gh, china: true },
    Mirror { name: "gh-proxy", base: "https://gh-proxy.com/https://raw.githubusercontent.com/", form: MirrorForm::GhRaw, china: true },
    Mirror { name: "ghfast", base: "https://ghfast.top/https://raw.githubusercontent.com/", form: MirrorForm::GhRaw, china: true },
    Mirror { name: "fastly.jsdelivr", base: "https://fastly.jsdelivr.net/gh/", form: MirrorForm::Gh, china: false },
    Mirror { name: "gcore.jsdelivr", base: "https://gcore.jsdelivr.net/gh/", form: MirrorForm::Gh, china: false },
    Mirror { name: "testingcf.jsdelivr", base: "https://testingcf.jsdelivr.net/gh/", form: MirrorForm::Gh, china: false },
    Mirror { name: "jsdelivr", base: "https://cdn.jsdelivr.net/gh/", form: MirrorForm::Gh, china: false },
    Mirror { name: "jsdelivr-npm", base: "https://cdn.jsdelivr.net/npm/", form: MirrorForm::Npm, china: false },
    Mirror { name: "raw.githubusercontent", base: "https://raw.githubusercontent.com/", form: MirrorForm::GhRaw, china: false },
];

/// The order mirrors are tried for one chunk, given the one
/// currently preferred (the probe's winner, or the last that
/// served a chunk whole): the preferred first, then the rest
/// in [`MIRRORS`] order, so a fallback still prefers China.
fn mirror_order(preferred: usize) -> Vec<usize> {
    let first = preferred.min(MIRRORS.len() - 1);
    let mut order = vec![first];
    order.extend((0..MIRRORS.len()).filter(|at| *at != first));
    order
}

/// The China mirrors that actually host `chunk`, in
/// [`MIRRORS`] order: a mirror whose form the chunk has no
/// path for (the npm and GitHub mirrors for a Gitee-only
/// bundle, as media11 stands) does not race and is not
/// probed. Where exactly one stands, probing it can only
/// spend its handshake and a quarter megabyte to choose the
/// only choice there is — the media11 run paid 1.56 s for
/// that — so the probe is skipped and it leads outright;
/// the per-chunk fallback rounds still sort out a failure.
fn china_mirrors_for(chunk: &Chunk) -> Vec<usize> {
    MIRRORS
        .iter()
        .enumerate()
        .take_while(|(_, mirror)| mirror.china)
        .filter(|(_, mirror)| mirror.url_for(chunk).is_some())
        .map(|(at, _)| at)
        .collect()
}

/// A probe's rate in MB/s with the time to first byte left
/// out: the lookup, handshake and redirect a probe pays once
/// say nothing about how fast the mirror then sends, and at
/// 256 KiB they are most of the clock — the media11 probe
/// read 0.17 MB/s of a mirror that then served every chunk
/// at ~0.47 MB/s. Where the first byte took the whole probe
/// (a mirror that answered and stalled), the whole clock
/// stands, so a stall is never dressed as speed.
fn probe_rate(got: u64, secs: f64, first_byte_secs: f64) -> f64 {
    let sending = secs - first_byte_secs;
    let counted = if sending > 0.01 { sending } else { secs };
    got as f64 / counted.max(0.001) / 1_000_000.0
}

/// Whether `sha256` is a SHA-256 in hex, and not the all-zeroes
/// a placeholder carries.
fn sha256_written(sha256: &str) -> bool {
    sha256.len() == 64 && sha256.chars().all(|c| c.is_ascii_hexdigit()) && sha256.chars().any(|c| c != '0')
}

/// Whether the manifest is whole enough to download by: every
/// chunk named on the CDN with its size and hash, the chunks
/// together the archive's size, and the archive itself named and
/// hashed. A manifest that fails this is never downloaded by —
/// the failure is said, not worked around.
pub fn validate(manifest: &Manifest) -> Result<(), String> {
    if manifest.archive_name.is_empty() || manifest.archive_name.contains('/') || !(manifest.archive_name.ends_with(".tar.xz") || manifest.archive_name.ends_with(".tar.gz")) {
        return Err(format!("the archive is not named as a tar.xz or tar.gz: {}", manifest.archive_name));
    }
    if manifest.archive_size == 0 || !sha256_written(manifest.archive_sha256) {
        return Err("the archive's size or hash is not filled in".to_string());
    }
    if manifest.unpacked_size == 0 {
        return Err("the unpacked size is not filled in".to_string());
    }
    if manifest.chunks.is_empty() {
        return Err("the bundle has no chunks".to_string());
    }
    let mut total = 0u64;
    for (at, chunk) in manifest.chunks.iter().enumerate() {
        // A chunk stands on GitHub, in an npm package, on
        // Gitee, or several; each path it carries must be
        // well-formed under the archive's name, and at least
        // one must stand, or no mirror could serve it.
        let suffix = format!("/{}.part{at:02}", manifest.archive_name);
        let gh_ok = !chunk.path.contains("://") && chunk.path.contains('@') && chunk.path.ends_with(&suffix);
        let npm_ok = !chunk.npm_path.contains("://")
            && chunk.npm_path.split_once('@').is_some_and(|(package, rest)| {
                !package.is_empty() && rest.split_once('/').is_some_and(|(version, _)| !version.is_empty())
            })
            && chunk.npm_path.ends_with(&suffix);
        let gitee_ok = !chunk.gitee_path.contains("://")
            && chunk.gitee_path.split('/').count() == 4
            && chunk.gitee_path.split('/').all(|part| !part.is_empty())
            && chunk.gitee_path.ends_with(&suffix);
        if (!chunk.path.is_empty() && !gh_ok)
            || (!chunk.npm_path.is_empty() && !npm_ok)
            || (!chunk.gitee_path.is_empty() && !gitee_ok)
            || (chunk.path.is_empty() && chunk.npm_path.is_empty() && chunk.gitee_path.is_empty())
        {
            return Err(format!(
                "chunk {at} is not a GitHub, npm or Gitee path under the archive's name: {} / {} / {}",
                chunk.path, chunk.npm_path, chunk.gitee_path
            ));
        }
        if chunk.size == 0 || !sha256_written(chunk.sha256) {
            return Err(format!("chunk {at}'s size or hash is not filled in"));
        }
        total = total.checked_add(chunk.size).ok_or("the chunks' sizes overflow")?;
    }
    if total != manifest.archive_size {
        return Err(format!("the chunks come to {total} bytes, not the archive's {}", manifest.archive_size));
    }
    Ok(())
}

/// The room the download, assembly and unpacking need beyond
/// what is already taken, in bytes. The peaks are the chunks and
/// the assembled archive together, then the archive and the
/// unpacked bundle together — the chunks are deleted once the
/// archive checks out, so they never stand with the unpacked
/// bundle. `have_chunks` is verified chunk bytes already down,
/// which the room already excludes; where the archive itself is
/// already down and verified, only the unpacking needs room. A
/// margin rides on top either way.
pub fn needed_space(manifest: &Manifest, have_chunks: u64, archive_ready: bool) -> u64 {
    if archive_ready {
        return manifest.unpacked_size + SPACE_MARGIN;
    }
    let have = have_chunks.min(manifest.archive_size);
    let assembling = 2 * manifest.archive_size - have;
    let unpacking = manifest.archive_size - have + manifest.unpacked_size;
    assembling.max(unpacking) + SPACE_MARGIN
}

// ---------------------------------------------------------------------
// What the work tells the loop, and how it ended.

/// Which part of the work is under way, for the prompt to name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub enum Phase {
    /// What is already down is being checked.
    Checking,
    /// A chunk is coming down.
    Downloading,
    /// The chunks are being assembled into the archive.
    Assembling,
    /// The archive is being unpacked.
    Extracting,
}

/// What the work tells the loop.
#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub enum Event {
    /// The work moved: `phase` says what is under way, `index`
    /// how many chunks stand verified whole (of `total_chunks`)
    /// where chunks are meant — several download at once, so no
    /// single chunk is "the" chunk — and `done`/`total` the
    /// bytes — or, while running, the seconds — of that part.
    Progress { phase: Phase, index: usize, total_chunks: usize, done: u64, total: u64 },
    /// The work is over, one way or the other.
    Ended(End),
}

/// What the frame test said, read back from the launcher's log.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct TestResult {
    /// The proof page's verdict: true where it said
    /// WPE-PROOF-PASS, false where WPE-PROOF-FAIL, and none
    /// where it said neither before the launcher ended.
    pub proof: Option<bool>,
    /// The first frame's buffer type, as the launcher named it
    /// (`WPEBufferSHM`, `WPEBufferAndroid`, …); none where no
    /// frame was delivered at all.
    pub first_frame: Option<String>,
    /// How many frames were delivered, where the launcher said.
    pub frames: Option<u64>,
    /// How the launcher ended: its exit code, or none where a
    /// signal ended it.
    pub exit_code: Option<i32>,
    /// The launcher was ended for running past its bound.
    pub timed_out: bool,
    /// Where the launcher's words are kept.
    pub log_path: PathBuf,
    /// Where the first frame was dumped, and how large the dump
    /// is; none where no frame was dumped.
    pub frame_path: PathBuf,
    pub frame_bytes: Option<u64>,
    /// Every attempt the matrix walked, in order, as each one
    /// ended (or why it was skipped): the result sheet names
    /// them, so which knob was tried is never guesswork.
    pub attempts: Vec<AttemptSummary>,
    /// The attempt that delivered the first frame, by name;
    /// none where no attempt delivered one.
    pub winning_attempt: Option<String>,
}

/// What one matrix attempt said, for the result sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct AttemptSummary {
    /// The attempt's name, as in the log header.
    pub name: String,
    /// The proof verdict it reported, where it reported one.
    pub proof: Option<bool>,
    /// Its first frame's buffer type, where a frame came.
    pub first_frame: Option<String>,
    /// How many frames it delivered, where it said.
    pub frames: Option<u64>,
    /// How its launcher ended: exit code, or none for a signal
    /// or a skip.
    pub exit_code: Option<i32>,
    /// Skyward ended it at the attempt bound.
    pub timed_out: bool,
    /// Why it never ran, where it was skipped.
    pub skipped: Option<String>,
}

/// How the work ended.
#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub enum End {
    /// The bundle stands verified — already, or just
    /// downloaded and unpacked — and the browser may launch.
    Ready(PathBuf),
    /// No network to download from: the network gave no DNS
    /// server, so WiFi is not joined.
    NoNetwork,
    /// The data partition has too little room: `needed` bytes
    /// more are wanted, `free` are there.
    NoSpace { needed: u64, free: u64, temporary: bool },
    /// The data partition is not there to write to: not
    /// decrypted yet, not mounted, or not writable. The string
    /// is why.
    DataNotReady(String),
    /// The download, the unpacking or the test could not be
    /// carried out; the string is why.
    Failed(String),
    /// The user cancelled. Verified chunks stay down, so a retry
    /// resumes rather than starting over.
    Cancelled,
}

/// The work, on a thread of its own: the UI stays responsive
/// while it runs, and the loop takes its events. Letting it go
/// waits for the work to end, so cancel first: stopping sets the
/// flag the work checks, and the thread ends promptly — a
/// launcher under way is ended with its whole process group.
#[cfg(target_os = "android")]
pub struct Worker {
    worker: SysWorker<Event>,
    stop: Arc<AtomicBool>,
}

#[cfg(target_os = "android")]
impl Worker {
    /// Start the work on a thread of its own.
    pub fn start(servers: &Servers) -> Result<Worker> {
        let servers = servers.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let worker = SysWorker::start("wpe-test", move |tell| {
            let end = run_all(&servers, &stopping, &tell);
            tell.tell(Event::Ended(end));
        })?;
        Ok(Worker { worker, stop })
    }

    /// Ask the work to stop. The thread ends promptly: the
    /// download checks the flag on every chunk of bytes, the
    /// unpacking on every entry, and a running launcher is ended
    /// outright.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Readable while events wait.
    pub fn fd(&self) -> RawFd {
        self.worker.fd()
    }

    /// The events since the last call.
    pub fn events(&self) -> Vec<Event> {
        self.worker.events()
    }

    /// Whether the work has ended.
    pub fn ended(&self) -> bool {
        self.worker.ended()
    }
}

/// Say a line where the recovery log keeps it, on the phone.
#[cfg(target_os = "android")]
fn note(text: &str) {
    let _ = skyward_sys::kmsg(text);
}

#[cfg(not(target_os = "android"))]
fn note(_text: &str) {}

// ---------------------------------------------------------------------
// Checking what is already there.

/// The SHA-256, hex, of what `path` holds; none where it cannot
/// be read.
fn sha256_of(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hash = sha2::Sha256::new();
    std::io::copy(&mut file, &mut hash).ok()?;
    Some(hex::encode(hash.finalize()))
}

/// Whether `path` holds exactly `size` bytes with `sha256`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn file_checks(path: &Path, size: u64, sha256: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == size) && sha256_of(path).as_deref() == Some(sha256)
}

/// What the marker holds for an archive with this hash.
fn marker_contents(archive_sha256: &str) -> String {
    format!("{archive_sha256}\n")
}

/// Whether a marker's contents name this archive.
fn marker_matches(contents: &str, archive_sha256: &str) -> bool {
    contents.trim() == archive_sha256
}

/// Whether `path` is a file that can be run.
fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Whether the bundle at `root` is the verified one: its marker
/// names this manifest's archive, and the launcher and the
/// helper are there and runnable. The proof page the frame
/// test loaded is not asked for: a browser bundle need not
/// carry it, and asking would download such a bundle again
/// forever. A
/// bundle without the marker — pushed by hand, or left by a
/// download that never finished — is not verified, however whole
/// it looks: nothing checked it whole.
pub fn verified(root: &Path, manifest: &Manifest) -> bool {
    let marker = fs::read_to_string(root.join(MARKER)).unwrap_or_default();
    marker_matches(&marker, manifest.archive_sha256) && runnable(&root.join("out/wpe-launcher")) && runnable(&root.join("out/wpe-helper"))
}

/// Whether `mounts` — `/proc/mounts` as read — mounts something
/// at `mountpoint`. A data partition that is not mounted leaves
/// an empty folder on the ramdisk, which is writable and would
/// take the bundle into memory; only the mount says the real
/// partition is there.
fn mounted_at(mounts: &str, mountpoint: &str) -> bool {
    mounts.lines().any(|line| line.split_whitespace().nth(1).is_some_and(|at| at.replace("\\040", " ") == mountpoint))
}

/// Whether the data partition is mounted and writable, and why
/// not where it is not. The staging folder is made and a probe
/// written in it: a partition that is mounted read-only, or not
/// decrypted into a filesystem at all, fails here rather than
/// halfway down a tens-of-MB download.
#[cfg(target_os = "android")]
fn data_ready() -> Result<(), String> {
    let mounts = fs::read_to_string("/proc/mounts").map_err(|e| format!("the mounts cannot be read: {e}"))?;
    if !mounted_at(&mounts, "/data") {
        return Err("the data partition is not mounted yet — decrypt it first".to_string());
    }
    fs::create_dir_all(STAGE).map_err(|e| format!("{STAGE} cannot be made: {e}"))?;
    let probe = Path::new(STAGE).join(".probe");
    fs::write(&probe, b"wpe").map_err(|e| format!("/data is not writable: {e}"))?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

/// Where this manifest's chunks and archive stage: a folder
/// under `root` named by the archive's hash. A new bundle — a
/// new archive hash, whatever its file name — stages apart from
/// the old, so no verified chunk, partial download or assembled
/// archive of the old bundle can be resumed into, or mistaken
/// for, the new one; the same bundle stages in the same folder
/// every time, so its verified chunks resume as before.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn stage_dir(root: &Path, manifest: &Manifest) -> PathBuf {
    let tag: String = manifest.archive_sha256.chars().take(16).collect();
    root.join(tag)
}

/// Take away everything staged under `root` that is not `keep`:
/// the previous bundle's staging folder, and the flat chunks an
/// older build left directly in `root`. The room they held is
/// the new download's to use, and nothing in them can serve the
/// new archive — its chunks are checked against its own hashes
/// in its own folder. Best effort: what cannot be removed is
/// left, and the space check says plainly if it then does not
/// fit.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn prune_stage(root: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep {
            continue;
        }
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Where chunk `at` waits, named after the archive.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn chunk_path(stage: &Path, manifest: &Manifest, at: usize) -> PathBuf {
    stage.join(format!("{}.part{at:02}", manifest.archive_name))
}

/// Where the assembled archive waits.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn archive_path(stage: &Path, manifest: &Manifest) -> PathBuf {
    stage.join(manifest.archive_name)
}

// ---------------------------------------------------------------------
// Assembling and unpacking, checked and kept inside /data.

/// Assemble the chunks at `chunks` into the archive at
/// `archive`, in order, checking the whole against its size and
/// hash before it takes its name. What is written first is a
/// temporary beside it, so a cancelled or failed assembly never
/// leaves a half archive under the archive's name. Progress is
/// told in bytes assembled.
fn assemble(chunks: &[PathBuf], archive: &Path, manifest: &Manifest, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let tmp = {
        let mut name = archive.file_name().expect("the archive has a name").to_os_string();
        name.push(".tmp");
        archive.with_file_name(name)
    };
    let done = assemble_inner(chunks, &tmp, manifest, stop, progress);
    match done {
        Ok(()) => fs::rename(&tmp, archive).with_context(|| format!("name {} {}", tmp.display(), archive.display())),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn assemble_inner(chunks: &[PathBuf], tmp: &Path, manifest: &Manifest, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let mut out = fs::File::create(tmp).with_context(|| format!("make {}", tmp.display()))?;
    let mut hash = sha2::Sha256::new();
    let mut done = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    for chunk in chunks {
        let mut file = fs::File::open(chunk).with_context(|| format!("open {}", chunk.display()))?;
        loop {
            if stop.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let n = file.read(&mut buf).with_context(|| format!("read {}", chunk.display()))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).with_context(|| format!("write {}", tmp.display()))?;
            hash.update(&buf[..n]);
            done += n as u64;
            if done > manifest.archive_size {
                bail!("the chunks come to more than the archive's {} bytes", manifest.archive_size);
            }
            progress(done, manifest.archive_size);
        }
    }
    out.sync_all().with_context(|| format!("write {} through", tmp.display()))?;
    if done != manifest.archive_size {
        bail!("the chunks come to {done} bytes, not the archive's {}", manifest.archive_size);
    }
    let sum = hex::encode(hash.finalize());
    if sum != manifest.archive_sha256 {
        bail!("the assembled archive does not have its hash ({sum})");
    }
    Ok(())
}

/// The path an archive entry may be unpacked to, relative to the
/// folder the archive unpacks into: the entry must stand under
/// the archive's `wpe/` root and nowhere else — no absolute
/// paths, no `..`, nothing outside the root. None where the
/// entry names anywhere else.
fn safe_entry_path(path: &Path) -> Option<PathBuf> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.first().is_none_or(|first| first != "wpe") {
        return None;
    }
    Some(parts.iter().collect())
}

/// Whether a symlink at `link` (relative, as [`safe_entry_path`]
/// gave it) may point at `target`: the target must be relative
/// and, followed from the link's folder, stay inside `wpe/`. The
/// bundle's links are the ICU library names pointing at their
/// versioned files beside them; a link out of the bundle is
/// refused, so nothing unpacked later can be written through it
/// to elsewhere on the phone.
fn safe_link_target(link: &Path, target: &Path) -> bool {
    if target.is_absolute() {
        return false;
    }
    let mut at: Vec<std::ffi::OsString> = link
        .parent()
        .map(|parent| {
            parent
                .components()
                .filter_map(|part| match part {
                    Component::Normal(name) => Some(name.to_os_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    for part in target.components() {
        match part {
            Component::Normal(name) => at.push(name.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                if at.pop().is_none() {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    at.first().is_some_and(|first| first == "wpe")
}

/// How much decompressed tar the xz decoder may hold ahead of
/// the unpacking: a few pieces, so the decoder and the writing
/// overlap without the tar standing in memory.
const XZ_AHEAD: usize = 8;

/// One piece of decompressed tar, as the xz decoder hands it on.
const XZ_PIECE: usize = 64 * 1024;

/// The writing end of the xz decoder's hand-off: what the
/// decoder writes is sent on in pieces, and a reader gone —
/// the unpacking refused the archive — is a broken pipe that
/// ends the decoder with it.
struct PieceWriter(std::sync::mpsc::SyncSender<Vec<u8>>);

impl Write for PieceWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        for piece in bytes.chunks(XZ_PIECE) {
            self.0.send(piece.to_vec()).map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the unpacking has stopped reading"))?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The reading end: the tar as the xz decoder produces it.
struct PieceReader {
    pieces: std::sync::mpsc::Receiver<Vec<u8>>,
    held: std::io::Cursor<Vec<u8>>,
}

impl Read for PieceReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let read = self.held.read(out)?;
            if read > 0 {
                return Ok(read);
            }
            match self.pieces.recv() {
                Ok(piece) => self.held = std::io::Cursor::new(piece),
                Err(_) => return Ok(0),
            }
        }
    }
}

/// Unpack the archive at `archive` — tar.xz or tar.gz, as its
/// name in the manifest says — into `dest`, entry by entry,
/// refusing anything that would land outside `dest/wpe`: paths
/// are checked by [`safe_entry_path`], links by
/// [`safe_link_target`], and kinds other than file, folder and
/// symlink are refused outright. Modes are kept masked to
/// 0o777, so nothing unpacks setuid. The unpacked total is held
/// to the manifest's size with room to spare, so a lying archive
/// cannot fill the partition. Progress is told in bytes
/// unpacked. `dest` is made fresh by the caller.
///
/// The archive is read to its end and the decoder's own word
/// taken, not just the tar's: a stream cut short or corrupted
/// past the tar's last entry is refused, however whole the
/// entries looked. (The archive reaching here has already
/// checked out against the manifest's SHA-256, which is also
/// what bounds the xz dictionary the decoder allocates: it is
/// the hosted archive's, preset 6's 8 MiB.)
fn extract(archive: &Path, dest: &Path, manifest: &Manifest, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let file = fs::File::open(archive).with_context(|| format!("open {}", archive.display()))?;
    if manifest.archive_name.ends_with(".tar.xz") {
        // lzma-rs decodes push-style, writing what it makes;
        // the unpacking pulls. A thread decodes and hands the
        // tar over a bounded channel, so neither the tar nor
        // more than a few pieces of it stand in memory, and
        // decoding overlaps the writing to /data.
        let (send, pieces) = std::sync::mpsc::sync_channel(XZ_AHEAD);
        let decoder = std::thread::spawn(move || {
            let mut input = std::io::BufReader::new(file);
            let mut output = PieceWriter(send);
            lzma_rs::xz_decompress(&mut input, &mut output).map_err(|e| anyhow!("the xz stream does not decode whole: {e}"))
        });
        let mut reader = PieceReader { pieces, held: std::io::Cursor::new(Vec::new()) };
        let unpacked = extract_tar(&mut reader, dest, manifest, stop, progress);
        match unpacked {
            Ok(()) => {
                // Read the stream out: what stands past the
                // tar's end must still decode, or the archive
                // was cut short.
                let drained = std::io::copy(&mut reader, &mut std::io::sink()).context("read the archive to its end");
                drop(reader);
                let decoded = decoder.join().unwrap_or_else(|_| Err(anyhow!("the xz decoder thread did not end whole")));
                drained?;
                decoded
            }
            Err(e) => {
                // The reader going ends the decoder by broken
                // pipe; its word on a refused archive adds
                // nothing to the refusal.
                drop(reader);
                let _ = decoder.join();
                Err(e)
            }
        }
    } else {
        let mut decoder = GzDecoder::new(file);
        let unpacked = extract_tar(&mut decoder, dest, manifest, stop, progress);
        match unpacked {
            Ok(()) => std::io::copy(&mut decoder, &mut std::io::sink()).map(|_| ()).context("the gzip stream does not decode whole"),
            Err(e) => Err(e),
        }
    }
}

/// [`extract`]'s tar work, over the decompressed stream.
fn extract_tar(reader: impl Read, dest: &Path, manifest: &Manifest, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut tar = tar::Archive::new(reader);
    let limit = manifest.unpacked_size + SPACE_MARGIN;
    let mut done = 0u64;
    for entry in tar.entries().context("read the archive")? {
        if stop.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let mut entry = entry.context("read an entry of the archive")?;
        let path = entry.path().context("read an entry's path")?.into_owned();
        let Some(rel) = safe_entry_path(&path) else {
            bail!("the archive holds a path outside wpe/: {}", path.display());
        };
        let to = dest.join(&rel);
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(&to).with_context(|| format!("make {}", to.display()))?;
            let _ = fs::set_permissions(&to, fs::Permissions::from_mode(0o755));
        } else if kind.is_symlink() {
            let target = entry.link_name().context("read a link's target")?.ok_or_else(|| anyhow!("the link {} names no target", path.display()))?.into_owned();
            if !safe_link_target(&rel, &target) {
                bail!("the archive holds a link out of wpe/: {} -> {}", path.display(), target.display());
            }
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
            }
            let _ = fs::remove_file(&to);
            std::os::unix::fs::symlink(&target, &to).with_context(|| format!("link {} to {}", to.display(), target.display()))?;
        } else if kind.is_file() {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
            }
            // A file standing where a link was left would be
            // written through the link; take whatever is there
            // away first, so the bytes land in a file of their own.
            if fs::symlink_metadata(&to).is_ok_and(|m| m.file_type().is_symlink()) {
                let _ = fs::remove_file(&to);
            }
            let size = entry.size();
            done = done.checked_add(size).ok_or_else(|| anyhow!("the archive unpacks past counting"))?;
            if done > limit {
                bail!("the archive unpacks to more than its {} bytes", manifest.unpacked_size);
            }
            let mut out = fs::File::create(&to).with_context(|| format!("make {}", to.display()))?;
            std::io::copy(&mut entry, &mut out).with_context(|| format!("unpack {}", path.display()))?;
            let mode = entry.header().mode().unwrap_or(0o644) & 0o777;
            let _ = out.set_permissions(fs::Permissions::from_mode(mode));
            progress(done, manifest.unpacked_size);
        } else {
            bail!("the archive holds a {} entry: {}", kind_name(kind), path.display());
        }
    }
    Ok(())
}

/// What an entry kind is called, for the refusal that names it.
fn kind_name(kind: tar::EntryType) -> &'static str {
    match kind {
        tar::EntryType::Link => "hard-link",
        tar::EntryType::Char => "character-device",
        tar::EntryType::Block => "block-device",
        tar::EntryType::Fifo => "fifo",
        _ => "other",
    }
}

/// Make the bundle's runnable files runnable: the launcher, the
/// helper, and the run script where the bundle carries it.
fn make_runnable(root: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for name in ["out/wpe-launcher", "out/wpe-helper", "run_device.sh"] {
        let path = root.join(name);
        if path.exists() {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).with_context(|| format!("make {} runnable", path.display()))?;
        }
    }
    Ok(())
}

/// Put the unpacked bundle at `tmp_root` in place at `root`,
/// write the verified marker into it, and take the old bundle
/// away. The old bundle waits beside until the new one stands,
/// so a swap that fails puts it back rather than leaving none.
/// The marker is written only here — after the whole archive
/// checked out and unpacked whole — and synced, so a reboot
/// cannot leave a marker over a tree that never landed.
fn install_bundle(tmp_root: &Path, root: &Path, old_tmp: &Path, manifest: &Manifest) -> Result<()> {
    make_runnable(tmp_root)?;
    for name in ["out/wpe-launcher", "out/wpe-helper"] {
        if !tmp_root.join(name).exists() {
            bail!("the unpacked bundle has no {name}");
        }
    }
    let _ = fs::remove_dir_all(old_tmp);
    let had_old = root.exists();
    if had_old {
        fs::rename(root, old_tmp).with_context(|| format!("set {} aside", root.display()))?;
    }
    if let Err(e) = fs::rename(tmp_root, root) {
        if had_old {
            let _ = fs::rename(old_tmp, root);
        }
        return Err(e).with_context(|| format!("put the bundle at {}", root.display()));
    }
    make_runnable(root)?;
    let marker = root.join(MARKER);
    let mut file = fs::File::create(&marker).with_context(|| format!("write {}", marker.display()))?;
    file.write_all(marker_contents(manifest.archive_sha256).as_bytes()).with_context(|| format!("write {}", marker.display()))?;
    file.sync_all().with_context(|| format!("write {} through", marker.display()))?;
    drop(file);
    let _ = fs::remove_dir_all(old_tmp);
    Ok(())
}

// ---------------------------------------------------------------------
// Running the frame test.

/// One way the frame test is tried. Round three (5c696259)
/// settled the EGL question: the vendor Mali library links and
/// runs (Mali-G57 MC3, GLES 3.2, context and pbuffer made),
/// the proof passes, and still no frame is delivered — the
/// blocker is the compositor-to-platform buffer handoff, not
/// GL. The vendor-system route crashed and the plain stub is
/// proven frameless, so both are dropped. What is left to vary
/// is the compositor's own knobs, one at a time against the
/// proven vendor route, in the order most likely to matter:
///
/// 1. accelerated compositing off — never tried with real GL;
///    with it off the compositor may hand over SHM buffers
///    instead of GL textures the platform cannot take.
/// 2. `WPE_FORMATS=both` — offer the DMA-BUF/Android formats
///    beside mapping-only AR24, in case the handoff wants a
///    format mapping alone does not name.
/// 3. both together.
/// 4. without `WEBKIT_SKIA_ENABLE_CPU_RENDERING` — CPU tile
///    painting beside a GPU compositor may be the mismatch;
///    let Skia paint on the Mali GPU too.
/// 5. no-accel without CPU rendering.
/// 6. `WPE_USE_HEADLESS=1` — env passthrough only: this asks
///    the launcher/WebKit for a headless display path if it
///    honours the name; if nothing reads it, the attempt is a
///    baseline repeat and says so by behaving as one.
/// 7. the round-three baseline again with debug logging
///    (`G_MESSAGES_DEBUG`/`WEBKIT_DEBUG`), so a frameless
///    matrix still ends with the deepest log, and ten
///    snapshots to re-measure the snapshot path's timing.
///
/// The walk stops at the first attempt that delivers a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameAttempt {
    /// How the attempt is named in the log and result sheet.
    name: &'static str,
    /// `WPE_EGL_MODE`, as `run_device.sh` names it.
    egl_mode: &'static str,
    /// `WPE_FEATURES_OFF`, where the attempt sets it.
    features_off: Option<&'static str>,
    /// `WPE_FORMATS`: `mapping` (round three's) or `both`.
    formats: &'static str,
    /// Whether `WEBKIT_SKIA_ENABLE_CPU_RENDERING=1` is set.
    cpu_rendering: bool,
    /// Whether `WPE_USE_HEADLESS=1` is set.
    headless: bool,
    /// Whether debug logging env is set.
    debug: bool,
    /// `WPE_SNAPSHOT_REPEAT`: small while walking the matrix
    /// (the timing is already measured: median 182 ms on
    /// device), ten on the last attempt to re-measure it.
    snapshot_repeat: u32,
    /// Extra launcher env levers (round four platform audit:
    /// EGL display, screen announce/scale, feature-on, vblank).
    extra_env: &'static [(&'static str, &'static str)],
}

/// Accelerated compositing and canvas drawing off, as the
/// launcher's `WPE_FEATURES_OFF` names them.
#[allow(dead_code)]
const NO_ACCEL: Option<&'static str> = Some("AcceleratedCompositing;CanvasUsesAcceleratedDrawing");

/// A vendor attempt with round three's defaults; the matrix
/// names only what each entry changes.
const fn vendor_attempt(name: &'static str) -> FrameAttempt {
    FrameAttempt {
        name,
        egl_mode: "vendor",
        features_off: None,
        formats: "mapping",
        cpu_rendering: true,
        headless: false,
        debug: false,
        snapshot_repeat: 3,
        extra_env: &[],
    }
}

#[allow(dead_code)]
const FRAME_ATTEMPTS: [FrameAttempt; 10] = [
    FrameAttempt { features_off: NO_ACCEL, ..vendor_attempt("vendor-no-accel") },
    FrameAttempt { extra_env: &[("WPE_EGL_DISPLAY", "real")], ..vendor_attempt("vendor-egl-display") },
    FrameAttempt { extra_env: &[("WPE_SCREEN_ADDED", "1"), ("WPE_SCALE", "1"), ("WPE_REASSERT_STATE", "1")], ..vendor_attempt("vendor-screen-scale1") },
    FrameAttempt { extra_env: &[("WPE_SCREEN_ADDED", "1"), ("WPE_SCALE", "3"), ("WPE_REASSERT_STATE", "1")], ..vendor_attempt("vendor-screen-scale3") },
    FrameAttempt { extra_env: &[("WPE_FEATURES_ON", "ForceCompositingMode")], ..vendor_attempt("vendor-force-compositing") },
    FrameAttempt { formats: "both", ..vendor_attempt("vendor-formats-both") },
    FrameAttempt { features_off: NO_ACCEL, formats: "both", ..vendor_attempt("vendor-no-accel-formats-both") },
    FrameAttempt { cpu_rendering: false, ..vendor_attempt("vendor-no-cpu-rendering") },
    FrameAttempt { extra_env: &[("WEBKIT_FORCE_VBLANK_TIMER", "1")], ..vendor_attempt("vendor-vblank-timer") },
    FrameAttempt { debug: true, snapshot_repeat: 10, ..vendor_attempt("vendor-baseline-debug") },
];

/// The environment one launcher attempt runs with:
/// `run_device.sh`'s, with the bundle at `root` and the
/// attempt's knobs named. Every matrix attempt is the vendor
/// route, with exactly round three attempt 1's library path:
/// the `egl-real` links [`prepare_egl_links`] made stand
/// before the stub folder, so `libEGL.so` and `libGLESv2.so`
/// resolve to the vendor Mali library itself, and the stub
/// folder (`out/`) stands before the real system libraries —
/// so the stub `libandroid.so` still wins and AHardwareBuffer
/// stays unsupported, keeping the SHM buffer route. After
/// `out/` come the mounted partitions' libraries in system,
/// system_ext, product, vendor order — the real system
/// libraries whose absence killed the vendor route's link in
/// round two (`android.hardware.graphics.common@1.0.so` not
/// found) — and the ramdisk's own `/system/lib64` last. The
/// shim rides in front of libc for the symbols the API 31
/// bundle wants and API 29 has not got. PATH is the one
/// addition: the script inherits a shell's, and the recovery
/// service has none worth inheriting.
///
/// What varies per attempt is only the compositor knobs:
/// `WPE_FORMATS`, `WPE_FEATURES_OFF` where set,
/// `WEBKIT_SKIA_ENABLE_CPU_RENDERING` where CPU rendering is
/// on (absent, not `0`, where it is off — an unset variable
/// is the one state no reader can mistake), `WPE_USE_HEADLESS`
/// and the debug names where set, and the snapshot repeat.
fn run_env_for(root: &Path, attempt: &FrameAttempt) -> Vec<(String, String)> {
    let at = |rest: &str| root.join(rest).display().to_string();
    let library_path = format!(
        "{}:{}:{}:/mnt/system/system/lib64:/mnt/system_ext/lib64:/product/lib64:/vendor/lib64/egl:/vendor/lib64:/system/lib64",
        at("lib"),
        at("egl-real"),
        at("out")
    );
    let mut env = vec![
        ("PATH".into(), "/system/bin:/vendor/bin:/system/xbin".into()),
        ("HOME".into(), at("home")),
        ("XDG_CACHE_HOME".into(), at("cache")),
        ("XDG_CONFIG_HOME".into(), at("config")),
        ("XDG_DATA_HOME".into(), at("data")),
        ("TMPDIR".into(), at("tmp")),
        ("LD_LIBRARY_PATH".into(), library_path),
        ("LD_PRELOAD".into(), at("out/libwpe_shim.so")),
        ("FONTCONFIG_PATH".into(), at("etc/fonts")),
        ("GIO_EXTRA_MODULES".into(), at("lib/gio/modules")),
        ("WPE_HELPER".into(), at("out/wpe-helper")),
        ("WPE_EGL_MODE".into(), attempt.egl_mode.into()),
        ("WPE_FORMATS".into(), attempt.formats.into()),
        ("WPE_SNAPSHOT_REPEAT".into(), attempt.snapshot_repeat.to_string()),
        ("WEBKIT_INJECTED_BUNDLE_PATH".into(), at("lib/wpe-webkit-2.0/injected-bundle")),
        ("WEBKIT_INSPECTOR_RESOURCES_PATH".into(), at("lib/wpe-webkit-2.0/injected-bundle")),
        ("XDG_DATA_DIRS".into(), at("share")),
        // GStreamer plugins ARE bundled now (appsink/autodetect/
        // coreelements/playback/libav... under lib/gstreamer-1.0);
        // pointing SYSTEM_PATH at /nonexistent was why video died
        // with "appsink not found". Registry name bumped so a stale
        // cache from the plugin-less bundle cannot hide them.
        ("GST_PLUGIN_SYSTEM_PATH".into(), at("lib/gstreamer-1.0")),
        // media6: registry bumped again (audiofx/subenc/opengl
        // wrappers added); ANDROID_ROOT is where Skia looks for
        // font files ($ANDROID_ROOT/fonts/<file>), and
        // WPE_USE_EXPLICIT_SYNC is the engine's own fence gate.
        ("GST_REGISTRY".into(), at("cache/gst-registry-v4.bin")),
        ("ANDROID_ROOT".into(), "/system".into()),
        ("WPE_USE_EXPLICIT_SYNC".into(), "1".into()),
    ];
    if attempt.cpu_rendering {
        env.push(("WEBKIT_SKIA_ENABLE_CPU_RENDERING".into(), "1".into()));
    }
    if let Some(features) = attempt.features_off {
        env.push(("WPE_FEATURES_OFF".into(), features.into()));
    }
    if attempt.headless {
        env.push(("WPE_USE_HEADLESS".into(), "1".into()));
    }
    for (key, value) in attempt.extra_env {
        env.push(((*key).into(), (*value).into()));
    }
    if attempt.debug {
        env.push(("G_MESSAGES_DEBUG".into(), "all".into()));
        env.push(("WEBKIT_DEBUG".into(), "all".into()));
    }
    env
}

/// The base environment a browser session runs with: the
/// vendor route's, as the matrix's proven attempt had it —
/// vendor Mali EGL through the `egl-real` links, CPU rendering
/// on — without the matrix's snapshot repeat, which the
/// browser protocol's own SNAPSHOT command replaces. The
/// compositor knobs in it (mapping formats) are the matrix's,
/// not the session's: `Session::spawn_with_env` replaces them
/// with the gralloc real-frame lever set the frame test
/// proved, as it adds the browser-mode names (`WPE_BROWSER`,
/// the FIFOs, the viewport). Where the vendor Mali library is
/// not there, the error names it: there is no frameless
/// fallback to fall back to.
pub fn browser_env(root: &Path, audio_on: bool) -> Result<Vec<(String, String)>> {
    let attempt = vendor_attempt("browser");
    make_runnable(root)?;
    if let Some(missing) = prepare_egl_links(root, &attempt)? {
        bail!("the vendor graphics library {} is not there", missing.display());
    }
    let mut env = run_env_for(root, &attempt);
    env.retain(|(key, _)| key != "WPE_SNAPSHOT_REPEAT");
    // Skyward spawns the launcher directly (not run_device.sh), so
    // the browser-mode network names the script would set stand
    // here: the shim's direct domestic DNS (bionic getaddrinfo
    // wants netd, which recovery has not got) and the bundle's
    // CA store for TLS.
    env.push(("WPE_DNS_SHIM".into(), "1".into()));
    // media50: browser sound, gated. The bundle sink is the
    // media39 PCM_MMAP-patched tinyalsasink (WRITEI ioctl never
    // issued); DMA consumption (period4096) and the amp-start
    // recipe are proven since media48/49. Skyward runs
    // audio-probe browser-audio-prep (route + amp start + ADDA
    // volume cap) before spawn and passes audio_on only when
    // dsp-state reached Init complete; otherwise rank 0 keeps
    // the media40 honest silent browser, smooth video, no
    // stall/panic path. Bundle manifest unchanged.
    if audio_on {
        // Period-shape shim (ramdisk): forces the sink's
        // pcm_open to the player's proven period4096x4 +
        // start_threshold 4096 and PCM_MMAP, ahead of the
        // bundle's own wpe shim in LD_PRELOAD order.
        for (key, value) in env.iter_mut() {
            if key == "LD_PRELOAD" {
                *value = format!(
                    "/system/lib64/libskyward-browser-audio.so:{value}"
                );
            }
        }
    }
    env.push((
        "GST_PLUGIN_FEATURE_RANK".into(),
        if audio_on {
            "tinyalsasink:256".into()
        } else {
            "tinyalsasink:0".into()
        },
    ));
    env.push(("SSL_CERT_FILE".into(), root.join("etc/ssl/certs/ca-certificates.crt").display().to_string()));
    Ok(env)
}

/// Make a vendor attempt's EGL links under the bundle, as
/// `run_device.sh` makes them: for `vendor`, `libEGL.so` and
/// `libGLESv2.so` in `egl-real/`, both naming the vendor Mali
/// library; for `vendor-system`, the same names in `egl-sys/`,
/// naming the system loader's own `libEGL.so` and
/// `libGLESv2.so` under `/mnt/system/system/lib64/`. `Ok(None)`
/// where the links stand (or the attempt needs none, as the
/// stub does not); `Ok(Some(missing))` where a library the
/// links would name is not there — the attempt is then skipped
/// and the log names the missing path.
fn prepare_egl_links(root: &Path, attempt: &FrameAttempt) -> Result<Option<PathBuf>> {
    let (dir_name, links): (&str, [(&str, &Path); 2]) = match attempt.egl_mode {
        // libEGL.so is our forwarding shim (out/libEGL-shim.so,
        // SONAME libEGL.so): libepoxy dlopens "libEGL.so" by name
        // and dlsyms from the handle, so LD_PRELOAD interposition
        // cannot add the EGL_ANDROID_get_native_client_buffer
        // extension Mali lacks -- the shim in libEGL.so's place
        // forwards everything to Mali except eglQueryString /
        // eglGetProcAddress. libGLESv2.so stays straight Mali.
        "vendor" => (
            "egl-real",
            [
                ("libGLESv2.so", Path::new("/vendor/lib64/egl/libGLES_mali.so")),
                ("libEGL.so", Path::new("out/libEGL-shim.so")),
            ],
        ),
        "vendor-system" => (
            "egl-sys",
            [
                ("libEGL.so", Path::new("/mnt/system/system/lib64/libEGL.so")),
                ("libGLESv2.so", Path::new("/mnt/system/system/lib64/libGLESv2.so")),
            ],
        ),
        _ => return Ok(None),
    };
    for (_, target) in &links {
        let resolved = if target.is_absolute() {
            target.to_path_buf()
        } else {
            root.join(target)
        };
        if !resolved.exists() {
            return Ok(Some(resolved));
        }
    }
    let dir = root.join(dir_name);
    fs::create_dir_all(&dir).with_context(|| format!("make {}", dir.display()))?;
    for (name, target) in &links {
        let resolved = if target.is_absolute() {
            target.to_path_buf()
        } else {
            root.join(target)
        };
        let link = dir.join(name);
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&resolved, &link).with_context(|| format!("link {} to {}", link.display(), resolved.display()))?;
    }
    Ok(None)
}

/// What the vendor's EGL folder holds, as `ls -l` would say it:
/// the run script lists it before starting, so the log says
/// whether a real Mali EGL was there to prefer. None where the
/// folder is not there.
#[allow(dead_code)]
fn vendor_egl_listing() -> Option<String> {
    let mut names: Vec<_> = fs::read_dir("/vendor/lib64/egl").ok()?.flatten().collect();
    names.sort_by_key(|entry| entry.file_name());
    let mut out = String::from("=== /vendor/lib64/egl ===\n");
    for entry in names.iter().take(20) {
        let name = entry.file_name().to_string_lossy().into_owned();
        match fs::symlink_metadata(entry.path()) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(entry.path()).map(|t| t.display().to_string()).unwrap_or_default();
                out.push_str(&format!("{name} -> {target}\n"));
            }
            Ok(meta) => out.push_str(&format!("{name} {} bytes\n", meta.len())),
            Err(_) => out.push_str(&format!("{name}\n")),
        }
    }
    Some(out)
}

/// What the mounted partitions hold for the vendor routes, for
/// the run log's header: whether the system graphics libraries
/// the Mali library depends on are really at
/// `/mnt/system/system/lib64/`, what gralloc/graphics libraries
/// system and vendor carry, and whether the partitions are
/// mounted where the library path expects them. Bounded (the
/// gralloc/graphics listing is capped) and failure-tolerant: a
/// folder or file that is not there is one line saying so, not
/// an error — this is evidence for the next round, gathered
/// before any attempt runs.
#[allow(dead_code)]
fn system_graphics_diagnostics() -> String {
    let mut out = String::from("=== system graphics diagnostics ===\n");
    for name in [
        "libEGL.so",
        "libGLESv2.so",
        "android.hardware.graphics.common@1.0.so",
        "libui.so",
        "libgui.so",
        "android.hardware.graphics.mapper@2.0.so",
        "android.hardware.graphics.allocator@2.0.so",
        // libGLES_mali.so's own DT_NEEDED list, read from the
        // library itself: the MTK vendor libraries below are
        // checked in /vendor/lib64, libnativewindow here.
        "libnativewindow.so",
    ] {
        let path = Path::new("/mnt/system/system/lib64").join(name);
        match fs::metadata(&path) {
            Ok(meta) => out.push_str(&format!("{} {} bytes\n", path.display(), meta.len())),
            Err(_) => out.push_str(&format!("{} absent\n", path.display())),
        }
    }
    for name in [
        "libged.so",
        "libgpu_aux.so",
        "libgpud.so",
        "libgralloc_extra.so",
        "libladder.so",
        "libion_mtk.so",
    ] {
        let path = Path::new("/vendor/lib64").join(name);
        match fs::metadata(&path) {
            Ok(meta) => out.push_str(&format!("{} {} bytes\n", path.display(), meta.len())),
            Err(_) => out.push_str(&format!("{} absent\n", path.display())),
        }
    }
    // The gralloc/graphics libraries system and vendor carry,
    // name and size, capped so the header stays a header.
    const CAP: usize = 30;
    let mut shown = 0usize;
    let mut held_back = 0usize;
    for dir in ["/mnt/system/system/lib64", "/vendor/lib64"] {
        match fs::read_dir(dir) {
            Ok(entries) => {
                let mut names: Vec<_> = entries
                    .flatten()
                    .filter(|entry| {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        name.contains("gralloc") || name.contains("graphics")
                    })
                    .collect();
                names.sort_by_key(|entry| entry.file_name());
                for entry in names {
                    if shown >= CAP {
                        held_back += 1;
                        continue;
                    }
                    shown += 1;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    match fs::metadata(entry.path()) {
                        Ok(meta) => out.push_str(&format!("{dir}/{name} {} bytes\n", meta.len())),
                        Err(_) => out.push_str(&format!("{dir}/{name}\n")),
                    }
                }
            }
            Err(_) => out.push_str(&format!("{dir} is not there\n")),
        }
    }
    if held_back > 0 {
        out.push_str(&format!("... and {held_back} more gralloc/graphics libraries\n"));
    }
    // Whether the partitions stand where the library path
    // expects them.
    match fs::read_to_string("/proc/mounts") {
        Ok(mounts) => {
            let mut any = false;
            for line in mounts.lines() {
                if line.split_whitespace().nth(1).is_some_and(|at| matches!(at, "/mnt/system" | "/mnt/system_ext" | "/vendor" | "/product")) {
                    any = true;
                    out.push_str(&format!("mount: {line}\n"));
                }
            }
            if !any {
                out.push_str("mount: none of /mnt/system, /mnt/system_ext, /vendor, /product is mounted\n");
            }
        }
        Err(e) => out.push_str(&format!("mount: /proc/mounts cannot be read: {e}\n")),
    }
    out
}

/// Read what the launcher said, out of its log: the proof
/// verdict, the first frame's buffer type, and the frame count.
/// Where the log says a thing twice, the last word stands.
#[allow(dead_code)]
pub fn parse_result(log: &str) -> (Option<bool>, Option<String>, Option<u64>) {
    let proof = match (log.rfind("WPE-PROOF-PASS"), log.rfind("WPE-PROOF-FAIL")) {
        (Some(pass), Some(fail)) => Some(pass > fail),
        (Some(_), None) => Some(true),
        (None, Some(_)) => Some(false),
        (None, None) => None,
    };
    let mut first_frame = None;
    let mut frames = None;
    for line in log.lines() {
        if let Some(kind) = line.split("FIRST FRAME buffer type=").nth(1).and_then(|rest| rest.split_whitespace().next()) {
            first_frame = Some(kind.to_string());
        }
        if let Some(rest) = line.split("RESULT frames=").nth(1) {
            let mut words = rest.split_whitespace();
            if let Some(count) = words.next().and_then(|w| w.parse().ok()) {
                frames = Some(count);
            }
            // The RESULT line names the first buffer too, where
            // the FIRST FRAME line was somehow lost.
            if first_frame.is_none()
                && let Some(kind) = rest.split("first_buffer=").nth(1).and_then(|w| w.split_whitespace().next()).filter(|kind| *kind != "none" && !kind.is_empty() && !kind.contains('='))
            {
                first_frame = Some(kind.to_string());
            }
        }
    }
    (proof, first_frame, frames)
}

/// Run the frame test against the bundle at `root`: the
/// launcher on the proof page, tried each way
/// [`FRAME_ATTEMPTS`] names until one delivers a frame, its
/// words kept in `run.log`, bounded by `bound` across all
/// attempts and ended whole — process group and all — where
/// the bound or a cancel says so. None where the user
/// cancelled. Progress is told in seconds run across attempts.
#[allow(dead_code)]
fn run_frame_test(root: &Path, stop: &AtomicBool, bound: Duration, progress: &mut dyn FnMut(u64, u64)) -> Result<Option<TestResult>> {
    run_frame_test_attempts(root, stop, bound, &FRAME_ATTEMPTS, progress)
}

/// [`run_frame_test`] over a named attempt list: the matrix on
/// the phone, a stub list in the host tests, where no Mali
/// library stands for the vendor attempts to run against.
#[allow(dead_code)]
fn run_frame_test_attempts(root: &Path, stop: &AtomicBool, bound: Duration, attempts: &[FrameAttempt], progress: &mut dyn FnMut(u64, u64)) -> Result<Option<TestResult>> {
    use std::os::unix::process::CommandExt;
    for dir in ["home", "cache", "config", "data", "tmp"] {
        fs::create_dir_all(root.join(dir)).with_context(|| format!("make {}", root.join(dir).display()))?;
    }
    make_runnable(root)?;
    let log_path = root.join("run.log");
    let frame_path = root.join("frame.ppm");
    // An old frame dump must not be read as this run's.
    let _ = fs::remove_file(&frame_path);
    let _ = fs::remove_file(root.join("frame.ppm.snapshot.ppm"));
    let mut log = fs::File::create(&log_path).with_context(|| format!("make {}", log_path.display()))?;
    let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let _ = writeln!(log, "=== wpe validation start (unix {started}) ===");
    if let Some(listing) = vendor_egl_listing() {
        let _ = write!(log, "{listing}");
    } else {
        let _ = writeln!(log, "=== /vendor/lib64/egl is not there ===");
    }
    let _ = write!(log, "{}", system_graphics_diagnostics());
    let _ = log.sync_all();

    let launcher = root.join("out/wpe-launcher");
    let proof_uri = format!("file://{}/modern-proof.html", root.display());
    let began_all = Instant::now();
    let mut proof: Option<bool> = None;
    let mut first_frame: Option<String> = None;
    let mut frames: Option<u64> = None;
    let mut exit_code = None;
    let mut summaries: Vec<AttemptSummary> = Vec::new();
    let mut winning_attempt: Option<String> = None;
    let mut bound_reached = false;
    let mut any_attempt_timed_out = false;

    for (index, attempt) in attempts.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            let _ = writeln!(log, "=== wpe validation cancelled ===");
            let _ = log.sync_all();
            return Ok(None);
        }
        if began_all.elapsed() >= bound {
            bound_reached = true;
            let _ = writeln!(log, "=== wpe validation bound reached before attempt {} ({}) ===", index + 1, attempt.name);
            break;
        }
        if matches!(attempt.egl_mode, "vendor" | "vendor-system") {
            match prepare_egl_links(root, attempt) {
                Ok(None) => {}
                Ok(Some(missing)) => {
                    let why = format!("{} is not there", missing.display());
                    let _ = writeln!(log, "=== wpe attempt {}/{} {} skipped: {why} ===", index + 1, attempts.len(), attempt.name);
                    let _ = log.sync_all();
                    summaries.push(AttemptSummary { name: attempt.name.to_string(), proof: None, first_frame: None, frames: None, exit_code: None, timed_out: false, skipped: Some(why) });
                    continue;
                }
                Err(e) => {
                    let why = format!("EGL links could not be made: {e:#}");
                    let _ = writeln!(log, "=== wpe attempt {}/{} {} skipped: {why} ===", index + 1, attempts.len(), attempt.name);
                    let _ = log.sync_all();
                    summaries.push(AttemptSummary { name: attempt.name.to_string(), proof: None, first_frame: None, frames: None, exit_code: None, timed_out: false, skipped: Some(why) });
                    continue;
                }
            }
        }

        let log_start = fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0) as usize;
        let _ = writeln!(
            log,
            "=== wpe attempt {}/{} {} egl_mode={} formats={} features_off={} cpu_rendering={} headless={} debug={} snapshot_repeat={} extra_env={:?} ===",
            index + 1,
            attempts.len(),
            attempt.name,
            attempt.egl_mode,
            attempt.formats,
            attempt.features_off.unwrap_or("(launcher default)"),
            if attempt.cpu_rendering { "on" } else { "off" },
            attempt.headless,
            attempt.debug,
            attempt.snapshot_repeat,
            attempt.extra_env
        );
        let _ = log.sync_all();

        let mut command = std::process::Command::new(&launcher);
        command
            .arg(&proof_uri)
            .arg(&frame_path)
            .arg(LAUNCHER_TIMEOUT_SECS.to_string())
            .current_dir(root)
            .env_clear()
            .envs(run_env_for(root, attempt))
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone().context("keep the launcher's words")?)
            .stderr(log.try_clone().context("keep the launcher's words")?)
            // Its own process group, so ending the test ends the
            // Web and Network processes it started with it, not
            // just the launcher.
            .process_group(0);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                let why = format!("launcher did not start: {e}");
                let _ = writeln!(log, "=== wpe attempt {} ({}) {why} ===", index + 1, attempt.name);
                let _ = log.sync_all();
                exit_code = None;
                summaries.push(AttemptSummary { name: attempt.name.to_string(), proof: None, first_frame: None, frames: None, exit_code: None, timed_out: false, skipped: Some(why) });
                continue;
            }
        };
        note(&format!("the WPE frame test attempt {} ({}) is running: pid {}", index + 1, attempt.name, child.id()));
        let attempt_began = Instant::now();
        let mut told = u64::MAX;
        let (status, attempt_timed_out, cancelled) = loop {
            if let Some(status) = child.try_wait().context("wait for the launcher")? {
                break (Some(status), false, false);
            }
            let elapsed = began_all.elapsed();
            let secs = elapsed.as_secs();
            if secs != told {
                told = secs;
                progress(secs, bound.as_secs().max(1));
            }
            if stop.load(Ordering::Relaxed) || elapsed >= bound || attempt_began.elapsed() >= ATTEMPT_BOUND {
                let cancelled = stop.load(Ordering::Relaxed);
                // The whole group: a WebProcess left behind would
                // hold the bundle and the display's memory with
                // no one to end it.
                unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
                let status = child.wait().ok();
                break (status, !cancelled, cancelled);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        any_attempt_timed_out |= attempt_timed_out;
        bound_reached |= attempt_timed_out && began_all.elapsed() >= bound;
        exit_code = status.and_then(|s| s.code());
        let _ = log.sync_all();
        let words = fs::read(&log_path).unwrap_or_default();
        let segment = String::from_utf8_lossy(&words[log_start.min(words.len())..]);
        let (attempt_proof, attempt_first_frame, attempt_frames) = parse_result(&segment);
        if attempt_proof == Some(true) || proof.is_none() {
            proof = attempt_proof;
        }
        if first_frame.is_none() {
            first_frame = attempt_first_frame.clone();
        }
        frames = match (frames, attempt_frames) {
            (Some(had), Some(got)) => Some(had.max(got)),
            (had, got) => had.or(got),
        };
        let _ = writeln!(
            log,
            "=== wpe attempt {}/{} {} ended exit={} timed_out={attempt_timed_out} cancelled={cancelled} proof={attempt_proof:?} first_frame={attempt_first_frame:?} frames={attempt_frames:?} ===",
            index + 1,
            attempts.len(),
            attempt.name,
            exit_code.map_or_else(|| "signal".to_string(), |code| code.to_string())
        );
        let _ = log.sync_all();
        summaries.push(AttemptSummary {
            name: attempt.name.to_string(),
            proof: attempt_proof,
            first_frame: attempt_first_frame,
            frames: attempt_frames,
            exit_code,
            timed_out: attempt_timed_out,
            skipped: None,
        });
        if cancelled {
            return Ok(None);
        }
        if attempt_frames.is_some_and(|count| count > 0) {
            winning_attempt = Some(attempt.name.to_string());
            break;
        }
    }
    // The whole test timed out where the overall bound cut it
    // short, or where attempts were ended at their own bound
    // and none delivered a frame anyway; one hung attempt
    // before a delivering one is not the test timing out.
    let timed_out = bound_reached || (winning_attempt.is_none() && any_attempt_timed_out);

    let frame_bytes = fs::metadata(&frame_path).ok().map(|m| m.len());
    let _ = writeln!(
        log,
        "=== wpe validation exit={} timed_out={timed_out} cancelled=false winning_attempt={} ===",
        exit_code.map_or_else(|| "signal".to_string(), |code| code.to_string()),
        winning_attempt.as_deref().unwrap_or("none")
    );
    for (index, summary) in summaries.iter().enumerate() {
        let _ = writeln!(
            log,
            "=== wpe summary {}/{} {} proof={:?} first_frame={:?} frames={:?} exit={:?} timed_out={} skipped={:?} ===",
            index + 1,
            summaries.len(),
            summary.name,
            summary.proof,
            summary.first_frame,
            summary.frames,
            summary.exit_code,
            summary.timed_out,
            summary.skipped
        );
    }
    match frame_bytes {
        Some(bytes) => {
            let _ = writeln!(log, "{} {bytes} bytes", frame_path.display());
        }
        None => {
            let _ = writeln!(log, "{} is not there", frame_path.display());
        }
    }
    let _ = log.sync_all();
    drop(log);
    note(&format!("the WPE frame test ended: proof={proof:?} first_frame={first_frame:?} frames={frames:?} exit={exit_code:?} timed_out={timed_out} winning_attempt={winning_attempt:?}"));
    Ok(Some(TestResult {
        proof,
        first_frame,
        frames,
        exit_code,
        timed_out,
        log_path,
        frame_path,
        frame_bytes,
        attempts: summaries,
        winning_attempt,
    }))
}



// ---------------------------------------------------------------------
// Snapshot-present: the fallback present path.
//
// The engine rasterises real pixels on demand — the snapshot
// API dumped a 1080x2246 frame on device at a measured median
// of 182 ms, about 5.5 fps — even where the compositor never
// hands a frame to the platform. If the matrix above still
// delivers nothing, a browser can be presented by polling
// snapshots: the launcher writes each snapshot out, Skyward
// reads it and presents it through the same surface the pages
// use (`KmsSurface::present_frame` over tightly packed RGBA,
// or `present_ram_overlay` where a status strip rides on
// top). 5.5 fps is no compositor, but it is a readable,
// tappable page, and it needs no buffer handoff at all.
//
// What stands here is the Skyward side that needs no launcher
// change: reading a snapshot PPM into RGBA, noticing a new
// one at a path, and blitting it into a panel-sized buffer.
// It is not wired into the UI loop yet, because the launcher
// today dumps one snapshot at the end of a run, not a stream:
// wiring a poller to a file that changes once would present
// a still and fight the pages' own compose for the panel.
// The launcher contract that would make this live is in the
// round-four report; in short, repeated snapshots written
// atomically (write-then-rename, alternating two names, or a
// sequence number in the name), raw RGBA preferred over PPM
// so no conversion or torn-header question arises, at a path
// and cadence named by environment. The poller below already
// tolerates a torn read — a half-written PPM does not parse
// and is retried on the next poll — so even the naive
// same-path rewrite would mostly work; atomic rename is what
// makes it exact.

/// One snapshot frame, as tightly packed RGBA rows: the form
/// `present_frame` and the canvas both take.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct SnapshotFrame {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

#[allow(dead_code)]
impl SnapshotFrame {
    /// Blit this frame into a `dst_w`x`dst_h` RGBA buffer at
    /// (`dx`, `dy`), cropping at the edges: a 1080x2246
    /// snapshot into the 1080x2400 panel under a status strip
    /// is `dy` = the strip's height, the strip itself drawn by
    /// the caller before or after. Rows outside the
    /// destination are dropped, never wrapped.
    pub fn blit_rgba(&self, dst: &mut [u8], dst_w: u32, dst_h: u32, dx: i32, dy: i32) {
        self.blit_rgba_scaled(dst, dst_w, dst_h, dx, dy, self.w, self.h);
    }

    /// Blit this frame into the `view_w`x`view_h` viewport at
    /// (`dx`, `dy`) of a `dst_w`x`dst_h` RGBA buffer, scaling
    /// where the frame is not the viewport's own size — a
    /// scaled-down readback (`WPE_READBACK_SCALE`, e.g.
    /// 810x1440 for a 1080x1920 viewport) fills the viewport
    /// whole instead of standing in its top-left corner.
    /// Same-size frames take the row-`memcpy` path, one copy
    /// and no resampling. Scaled frames resample nearest: a
    /// fixed-point bilinear pass over two million pixels costs
    /// more of the 16.7 ms present slot than the softness is
    /// worth, and a destination row that maps to the source
    /// row above it is copied from that row instead of being
    /// resampled again. Only the viewport rectangle is
    /// written; chrome above and keyboard below are the
    /// caller's, drawn after.
    #[allow(clippy::too_many_arguments)]
    pub fn blit_rgba_scaled(&self, dst: &mut [u8], dst_w: u32, dst_h: u32, dx: i32, dy: i32, view_w: u32, view_h: u32) {
        if self.w == 0 || self.h == 0 || view_w == 0 || view_h == 0 {
            return;
        }
        // The visible part of the viewport, in destination and
        // in viewport-local coordinates.
        let vx0 = (-dx).max(0);
        let vy0 = (-dy).max(0);
        let vx1 = (dst_w as i32 - dx).min(view_w as i32);
        let vy1 = (dst_h as i32 - dy).min(view_h as i32);
        if vx0 >= vx1 || vy0 >= vy1 {
            return;
        }
        let row_bytes = ((vx1 - vx0) * 4) as usize;
        if self.w == view_w && self.h == view_h {
            for vy in vy0..vy1 {
                let src = ((vy * self.w as i32 + vx0) * 4) as usize;
                let dst_at = (((dy + vy) * dst_w as i32 + dx + vx0) * 4) as usize;
                if src + row_bytes <= self.rgba.len() && dst_at + row_bytes <= dst.len() {
                    dst[dst_at..dst_at + row_bytes].copy_from_slice(&self.rgba[src..src + row_bytes]);
                }
            }
            return;
        }
        // Nearest source column for each visible destination
        // column, mapped once rather than divided per pixel,
        // as runs of one source column: zooming in repeats a
        // column several times, and a run fills with one
        // pattern copy instead of a copy per pixel.
        let mut runs: Vec<(u32, usize)> = Vec::new();
        for vx in vx0..vx1 {
            let sx = scale_map(vx as u32, view_w, self.w);
            match runs.last_mut() {
                Some((last, run)) if *last == sx => *run += 1,
                _ => runs.push((sx, 1)),
            }
        }
        let mut prev_sy: Option<u32> = None;
        for vy in vy0..vy1 {
            let sy = scale_map(vy as u32, view_h, self.h);
            let dst_at = (((dy + vy) * dst_w as i32 + dx + vx0) * 4) as usize;
            if dst_at + row_bytes > dst.len() {
                continue;
            }
            if prev_sy == Some(sy) && vy > vy0 {
                // Upscaling repeats source rows: the row above
                // already holds this row's pixels.
                let above = dst_at - (dst_w as usize * 4);
                dst.copy_within(above..above + row_bytes, dst_at);
                continue;
            }
            prev_sy = Some(sy);
            let src_row = (sy as usize * self.w as usize) * 4;
            if src_row + (self.w as usize * 4) > self.rgba.len() {
                continue;
            }
            let src = &self.rgba[src_row..src_row + self.w as usize * 4];
            let mut at = dst_at;
            for &(sx, run) in &runs {
                let from = sx as usize * 4;
                let px = [src[from], src[from + 1], src[from + 2], src[from + 3]];
                for chunk in dst[at..at + run * 4].as_chunks_mut::<4>().0 {
                    chunk.copy_from_slice(&px);
                }
                at += run * 4;
            }
        }
    }
}

/// The source index a destination index samples when `dst_len`
/// destination pixels show `src_len` source pixels, nearest by
/// pixel centres: destination pixel `i` covers the source span
/// `[i*src/dst, (i+1)*src/dst)`, and its centre's source pixel
/// is the one shown. Exact at both ends, monotonic, and the
/// identity where the lengths match.
#[allow(dead_code)]
pub fn scale_map(dst_at: u32, dst_len: u32, src_len: u32) -> u32 {
    if dst_len == 0 || src_len == 0 {
        return 0;
    }
    (((2 * dst_at as u64 + 1) * src_len as u64) / (2 * dst_len as u64)).min(src_len as u64 - 1) as u32
}

/// Read one stream frame into RGBA, in either form the
/// launcher writes to the same path: a raw real frame —
/// magic `SKFR`, `u32le` width, `u32le` height, then exactly
/// `w*h*4` RGBA bytes — or a binary PPM (`P6`, maxval 255),
/// the snapshot fallback's form. The PPM header may carry
/// comments; its payload must be exactly `w*h*3` bytes (a
/// trailing newline is forgiven). Either way a frame caught
/// half-written is refused whole rather than presented torn,
/// and the dimension bounds are the same for both.
#[allow(dead_code)]
pub fn parse_snapshot_ppm(bytes: &[u8]) -> Result<SnapshotFrame> {
    let mut rgba = Vec::new();
    let (w, h) = parse_snapshot_into(bytes, &mut rgba)?;
    Ok(SnapshotFrame { w, h, rgba })
}

/// [`parse_snapshot_ppm`] into a buffer the caller keeps: at
/// display rate a fresh multi-megabyte allocation a frame is
/// churn the present path does not need, so the poller hands
/// the previous frame's buffer back in. Gives the frame's
/// size; `rgba` holds exactly `w*h*4` bytes on success and
/// is left unspecified on failure.
#[allow(dead_code)]
pub fn parse_snapshot_into(bytes: &[u8], rgba: &mut Vec<u8>) -> Result<(u32, u32)> {
    if bytes.starts_with(b"SKFR") {
        let (w, h, want) = skfr_header(bytes.get(..12).unwrap_or(bytes))?;
        let payload = &bytes[12..];
        if payload.len() != want {
            bail!("the SKFR frame holds {} payload bytes, not the {want} a {w}x{h} frame takes", payload.len());
        }
        rgba.clear();
        rgba.extend_from_slice(payload);
        return Ok((w, h));
    }
    let mut at = 0usize;
    let token = |at: &mut usize| -> Result<&[u8]> {
        loop {
            while *at < bytes.len() && bytes[*at].is_ascii_whitespace() {
                *at += 1;
            }
            if *at < bytes.len() && bytes[*at] == b'#' {
                while *at < bytes.len() && bytes[*at] != b'\n' {
                    *at += 1;
                }
                continue;
            }
            break;
        }
        let start = *at;
        while *at < bytes.len() && !bytes[*at].is_ascii_whitespace() {
            *at += 1;
        }
        if start == *at {
            bail!("the snapshot PPM ends inside its header");
        }
        Ok(&bytes[start..*at])
    };
    if token(&mut at)? != b"P6" {
        bail!("the snapshot is not a binary PPM (P6)");
    }
    let number = |tok: &[u8], what: &str| -> Result<u32> {
        std::str::from_utf8(tok).ok().and_then(|t| t.parse().ok()).ok_or_else(|| anyhow!("the snapshot PPM's {what} is not a number"))
    };
    let w = number(token(&mut at)?, "width")?;
    let h = number(token(&mut at)?, "height")?;
    let maxval = number(token(&mut at)?, "maxval")?;
    if maxval != 255 {
        bail!("the snapshot PPM's maxval is {maxval}, not 255");
    }
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        bail!("the snapshot PPM is {w}x{h}, which no panel here is");
    }
    // One whitespace byte stands between header and payload.
    if at >= bytes.len() || !bytes[at].is_ascii_whitespace() {
        bail!("the snapshot PPM has no payload");
    }
    let payload = &bytes[at + 1..];
    let want = w as usize * h as usize * 3;
    if payload.len() < want || payload.len() > want + 1 {
        bail!("the snapshot PPM holds {} payload bytes, not the {want} a {w}x{h} frame takes", payload.len());
    }
    rgba.clear();
    rgba.reserve(w as usize * h as usize * 4);
    for rgb in payload[..want].as_chunks::<3>().0 {
        rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    Ok((w, h))
}

/// An `SKFR` header's width, height and payload size, where
/// `head` holds the frame's first bytes. Dimensions no panel
/// here is are refused before any payload is read, so a torn
/// or foreign file cannot make the reader chase gigabytes.
fn skfr_header(head: &[u8]) -> Result<(u32, u32, usize)> {
    if head.len() < 12 {
        bail!("the SKFR frame ends inside its header");
    }
    let w = u32::from_le_bytes(head[4..8].try_into().unwrap());
    let h = u32::from_le_bytes(head[8..12].try_into().unwrap());
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        bail!("the SKFR frame is {w}x{h}, which no panel here is");
    }
    Ok((w, h, w as usize * h as usize * 4))
}

/// What form a frame arrived in: a whole frame, a cumulative
/// damage delta over the standing one, or the PPM snapshot
/// fallback. The present log counts them apart because their
/// read costs differ by orders of magnitude — a delta is
/// kilobytes, a full 1080x1920 frame is 8.3 MB — and a window
/// whose read_ms spiked cannot be read without knowing which
/// of them the launcher was sending while the page loaded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum FrameKind {
    #[default]
    Full,
    Delta,
    Ppm,
}

/// What one poller read cost and how old the frame was: the
/// present path's own numbers, for the session's timing log.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[allow(dead_code)]
pub struct FrameRead {
    /// Reading and parsing the frame file, milliseconds.
    pub read_ms: f64,
    /// The file's age at the read (now minus its mtime, which
    /// the launcher's atomic rename leaves at write-complete),
    /// milliseconds; none where the clock would not say.
    pub age_ms: Option<f64>,
    /// Short or torn reads retried before this frame landed
    /// whole, this poll and polls before it since the last
    /// frame: a rename race caught and recovered, counted so
    /// the log can say it happens.
    pub retries: u64,
    /// The form the frame arrived in.
    pub kind: FrameKind,
    /// The frame file's size in bytes: what the read moved.
    pub bytes: u64,
}

/// Watches one snapshot path and hands over each new frame
/// once: a file whose inode, size and mtime stand as last
/// presented is not read again (a 1080x1920 frame is about
/// 8.3 MB; reading it every UI turn would cost more than
/// presenting it). The inode stands in the stamp because the
/// launcher replaces the file by atomic rename: a same-size
/// frame inside one mtime tick is still a new file, and
/// mtime+size alone would call it seen and drop it. Opening
/// the path pins that inode, so a rename landing mid-read
/// cannot tear the frame being read; a short or torn read —
/// an in-place rewrite caught halfway, a file truncated
/// under the reader — is retried once against the path as it
/// then stands, and refused whole (the previous frame stays
/// up, the stamp unremembered) where the retry also fails,
/// so the next poll tries again rather than showing a tear.
#[allow(dead_code)]
pub struct SnapshotPoller {
    path: PathBuf,
    seen: Option<(std::time::SystemTime, u64, u64)>,
    /// Scratch for the PPM fallback's whole-file read, kept
    /// between frames; the SKFR path reads straight into the
    /// frame's own buffer and never touches it.
    scratch: Vec<u8>,
    /// The next frame's pixel buffer, swapped with the
    /// standing frame's on a whole read: the standing frame
    /// is never overwritten until its replacement is whole,
    /// and its old buffer becomes the spare, so no frame
    /// allocates.
    spare: Vec<u8>,
    /// The last frame handed over: its cost and age.
    pub last_read: FrameRead,
    /// Retries since the last frame landed, folded into
    /// [`FrameRead::retries`] when one does.
    pending_retries: u64,
}

#[allow(dead_code)]
impl SnapshotPoller {
    pub fn new(path: PathBuf) -> SnapshotPoller {
        SnapshotPoller { path, seen: None, scratch: Vec::new(), spare: Vec::new(), last_read: FrameRead::default(), pending_retries: 0 }
    }

    /// The next frame, where the file has changed since the
    /// last one handed over and reads whole; none where it
    /// stands as seen, is not there, or is mid-write.
    pub fn poll(&mut self) -> Option<SnapshotFrame> {
        let mut current = None;
        self.poll_into(&mut current).then_some(current).flatten()
    }

    /// [`SnapshotPoller::poll`] recycling the standing frame:
    /// where a new frame lands whole it replaces `current`,
    /// reusing its pixel buffer — the read goes straight into
    /// the buffer the blit then reads, one copy from the file
    /// and one into the canvas, with no intermediate copy of
    /// the payload between. Where nothing new stands, or the
    /// new file will not read whole, `current` is untouched:
    /// the panel keeps the last whole frame. Gives whether a
    /// new frame landed.
    pub fn poll_into(&mut self, current: &mut Option<SnapshotFrame>) -> bool {
        let began = Instant::now();
        for attempt in 0..2 {
            let Ok(meta) = fs::metadata(&self.path) else { return false };
            use std::os::unix::fs::MetadataExt;
            let stamp = (meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len(), meta.ino());
            if self.seen == Some(stamp) {
                return false;
            }
            match self.read_frame(meta.len(), current) {
                Ok(()) => {
                    self.seen = Some(stamp);
                    let age_ms = meta.modified().ok().and_then(|at| std::time::SystemTime::now().duration_since(at).ok()).map(|age| age.as_secs_f64() * 1000.0);
                    self.last_read = FrameRead { read_ms: began.elapsed().as_secs_f64() * 1000.0, age_ms, retries: self.pending_retries, ..FrameRead::default() };
                    self.pending_retries = 0;
                    return true;
                }
                Err(_) => {
                    // Short, torn, or replaced under us: once
                    // more against the path as it now stands,
                    // then leave the stamp unremembered for
                    // the next poll. The standing frame was
                    // only borrowed for its buffer where the
                    // read got far enough to resize it; a
                    // failed read may have overwritten its
                    // pixels, so it is dropped rather than
                    // presented torn — the caller keeps
                    // showing the canvas as last drawn until
                    // a whole frame lands.
                    self.pending_retries += 1;
                    if attempt == 1 {
                        return false;
                    }
                }
            }
        }
        false
    }

    /// Read the file at the path whole into `current`,
    /// replacing it. SKFR reads its payload straight into the
    /// recycled buffer; anything else is read whole into
    /// scratch and parsed (the PPM fallback). A file whose
    /// size is not exactly its header's promise — short,
    /// long, or changed since the metadata that sized it —
    /// is refused, never presented in part.
    fn read_frame(&mut self, file_len: u64, current: &mut Option<SnapshotFrame>) -> Result<()> {
        let mut file = fs::File::open(&self.path)?;
        let mut head = [0u8; 12];
        let head_len = read_up_to(&mut file, &mut head)?;
        if head_len >= 4 && &head[..4] == b"SKFR" {
            let (w, h, want) = skfr_header(&head[..head_len])?;
            if file_len != 12 + want as u64 {
                bail!("the SKFR file holds {file_len} bytes, not the {} a {w}x{h} frame takes", 12 + want);
            }
            // `head` is exactly the header, so the payload
            // follows in the file as it stands. It is read
            // into the spare buffer — one byte past its
            // promise allowed into the read, so trailing junk
            // is caught by the length, not silently cropped —
            // and swaps into the standing frame only whole.
            self.spare.clear();
            self.spare.reserve(want);
            (&mut file).take(want as u64 + 1).read_to_end(&mut self.spare)?;
            if self.spare.len() != want {
                bail!("the SKFR payload holds {} bytes, not the {want} a {w}x{h} frame takes", self.spare.len());
            }
            let mut frame = current.take().unwrap_or(SnapshotFrame { w, h, rgba: Vec::new() });
            frame.w = w;
            frame.h = h;
            std::mem::swap(&mut frame.rgba, &mut self.spare);
            *current = Some(frame);
            return Ok(());
        }
        // Not SKFR: the PPM fallback, read whole. The head
        // already read stands at the scratch's front.
        self.scratch.clear();
        self.scratch.extend_from_slice(&head[..head_len]);
        file.read_to_end(&mut self.scratch)?;
        if self.scratch.len() as u64 != file_len {
            bail!("the frame file changed size while it was read");
        }
        let (w, h) = parse_snapshot_into(&self.scratch, &mut self.spare)?;
        let mut frame = current.take().unwrap_or(SnapshotFrame { w, h, rgba: Vec::new() });
        frame.w = w;
        frame.h = h;
        std::mem::swap(&mut frame.rgba, &mut self.spare);
        *current = Some(frame);
        Ok(())
    }
}

/// Read until `buf` is full or the file ends, giving how many
/// bytes landed: a header shorter than its promise is the
/// caller's to refuse, not a read error.
fn read_up_to(file: &mut fs::File, buf: &mut [u8]) -> Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        match file.read(&mut buf[done..]) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(done)
}

// ---------------------------------------------------------------------
// The whole work, on its thread.

/// How much of the first missing chunk each China mirror is
/// asked for when the download starts, to time it: enough
/// that the rate means something past the handshake, little
/// enough that probing three mirrors costs nothing beside
/// 10 MiB chunks.
#[cfg(target_os = "android")]
const PROBE_BYTES: u64 = 256 * 1024;
/// The least a probe must bring back for its rate to count: a
/// mirror that answers and then stalls is not fast, whatever
/// its first bytes did.
#[cfg(target_os = "android")]
const PROBE_MIN_BYTES: u64 = 64 * 1024;
/// A chunk fetch slower than this, once it has had
/// [`SLOW_AFTER`] to get going, is abandoned for the next
/// mirror: a mirror that trickles would otherwise hold a
/// worker for the whole deadline without ever stalling
/// outright. 32 KiB/s is far under any usable mirror and far
/// over a trickle, so only the hopeless are cut.
#[cfg(target_os = "android")]
const SLOW_RATE: u64 = 32 * 1024;
#[cfg(target_os = "android")]
const SLOW_AFTER: Duration = Duration::from_secs(20);

/// Time the China mirrors against the first missing chunk, in
/// parallel, and say which mirror the download prefers: the
/// fastest China mirror that answered, or the first overseas
/// mirror where none did. The probe is a range read of
/// [`PROBE_BYTES`]; its rate includes looking the name up and
/// the handshake, as a chunk's first bytes would pay them.
/// Every probe's rate goes to the log — on the phone that is
/// the only honest measure of a China mirror. A probe is not
/// a gate: where probing itself cannot run, the first China
/// mirror is preferred and the per-chunk fallback sorts it
/// out.
#[cfg(target_os = "android")]
fn probe_mirrors(list: &Servers, chunk: &Chunk, stop: &AtomicBool) -> usize {
    let china = MIRRORS.iter().take_while(|mirror| mirror.china).count();
    // One China mirror hosts this chunk: it leads unprobed.
    // Probing the only candidate buys no choice, and its
    // bytes are thrown away either way.
    if let [only] = china_mirrors_for(chunk).as_slice() {
        note(&format!(
            "WPE mirror chosen: {} unprobed; it is the only China mirror hosting this bundle",
            MIRRORS[*only].name
        ));
        return *only;
    }
    let mut rates: Vec<Option<f64>> = vec![None; china];
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (at, mirror) in MIRRORS.iter().take(china).enumerate() {
            // A mirror that does not host this chunk's form
            // (npm before the package is published) is not
            // probed; it simply does not race.
            let Some(url) = mirror.url_for(chunk) else { continue };
            let list = list.clone();
            handles.push((at, scope.spawn(move || {
                let agent = http::agent_timed(list, Duration::from_secs(5), Duration::from_secs(5));
                let began = Instant::now();
                let mut response = agent
                    .get(&url)
                    .header("Range", format!("bytes=0-{}", PROBE_BYTES - 1))
                    .call()
                    .map_err(|e| format!("{e}"))?;
                match response.status().as_u16() {
                    200 | 206 => {}
                    status => return Err(format!("answered {status}")),
                }
                let mut body = response.body_mut().with_config().limit(PROBE_BYTES).reader();
                let mut buf = [0u8; 32 * 1024];
                let mut got = 0u64;
                let mut first_byte_secs = 0.0f64;
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return Err("cancelled".to_string());
                    }
                    match body.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if got == 0 {
                                first_byte_secs = began.elapsed().as_secs_f64();
                            }
                            got += n as u64;
                            if got >= PROBE_BYTES {
                                break;
                            }
                        }
                        Err(e) => return Err(format!("{e}")),
                    }
                }
                if got < PROBE_MIN_BYTES {
                    return Err(format!("only {got} bytes came"));
                }
                let secs = began.elapsed().as_secs_f64().max(0.001);
                Ok((got, secs, probe_rate(got, secs, first_byte_secs)))
            })));
        }
        for (at, handle) in handles {
            match handle.join() {
                Ok(Ok((got, secs, rate))) => {
                    note(&format!(
                        "WPE mirror probe {}: {got} bytes in {secs:.2}s = {rate:.2} MB/s",
                        MIRRORS[at].name
                    ));
                    rates[at] = Some(rate);
                }
                Ok(Err(why)) => {
                    note(&format!("WPE mirror probe {} failed: {why}", MIRRORS[at].name));
                }
                Err(_) => {
                    note(&format!("WPE mirror probe {} panicked", MIRRORS[at].name));
                }
            }
        }
    });
    let fastest = rates
        .iter()
        .enumerate()
        .filter_map(|(at, rate)| rate.map(|rate| (at, rate)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    match fastest {
        Some((at, rate)) => {
            note(&format!(
                "WPE mirror chosen: {} at {rate:.2} MB/s by probe; the rest stand as fallback",
                MIRRORS[at].name
            ));
            at
        }
        None => {
            // No China mirror answered the probe: the first
            // overseas mirror leads, and the China mirrors are
            // still tried again per chunk before the later
            // overseas ones, in mirror order.
            let at = MIRRORS
                .iter()
                .enumerate()
                .skip(china)
                .find(|(_, mirror)| mirror.url_for(chunk).is_some())
                .map(|(at, _)| at)
                .unwrap_or_else(|| china.min(MIRRORS.len() - 1));
            note(&format!(
                "WPE mirror probe: no China mirror answered; {} leads, China mirrors still tried per chunk",
                MIRRORS[at].name
            ));
            at
        }
    }
}

/// How many workers a download of `missing` chunks gets: the
/// bound, or fewer where fewer chunks are missing.
fn worker_count(missing: usize) -> usize {
    DOWNLOAD_WORKERS.min(missing)
}

/// The download's progress, gathered from its workers: the
/// verified bytes already down before it started, and each
/// missing chunk's bytes as its worker reports them. The total
/// never goes backwards — a chunk whose fetch restarts from the
/// beginning (a server that will not send from the middle) does
/// not un-download the bytes the prompt already showed — and no
/// chunk counts past its size, however the server answers.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
struct DownloadProgress {
    /// Verified chunk bytes down before the download started.
    base: u64,
    /// Chunks verified whole before the download started.
    already: usize,
    /// Each chunk's size, by chunk index.
    sizes: Vec<u64>,
    /// Each missing chunk's bytes down, by chunk index; a
    /// chunk not missing stands at zero and is in `base`.
    per_chunk: Vec<u64>,
    /// Which missing chunks stand verified whole.
    finished: Vec<bool>,
    /// The largest total told so far.
    peak: u64,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl DownloadProgress {
    fn new(manifest: &Manifest, missing: &[usize], have_chunks: u64) -> DownloadProgress {
        DownloadProgress {
            base: have_chunks,
            already: manifest.chunks.len() - missing.len(),
            sizes: manifest.chunks.iter().map(|chunk| chunk.size).collect(),
            per_chunk: vec![0; manifest.chunks.len()],
            finished: vec![false; manifest.chunks.len()],
            peak: have_chunks,
        }
    }

    /// Chunk `at` has `done` bytes down: the total to tell, and
    /// how many chunks stand verified whole.
    fn update(&mut self, at: usize, done: u64) -> (u64, usize) {
        if !self.finished[at] {
            self.per_chunk[at] = done.min(self.sizes[at]);
        }
        self.snapshot()
    }

    /// Chunk `at` stands verified whole.
    fn finish(&mut self, at: usize) -> (u64, usize) {
        self.finished[at] = true;
        self.per_chunk[at] = self.sizes[at];
        self.snapshot()
    }

    /// The total to tell — never less than one told before —
    /// and how many chunks stand verified whole.
    fn snapshot(&mut self) -> (u64, usize) {
        let total = self.base + self.per_chunk.iter().sum::<u64>();
        self.peak = self.peak.max(total);
        (self.peak, self.already + self.finished.iter().filter(|done| **done).count())
    }
}

/// Run `work` over the chunk indices in `missing`, `workers` at
/// a time, each worker taking the next chunk as it frees — so a
/// short last chunk never leaves the others waiting on a fixed
/// share. `work` is given the chunk index and a flag to stop by:
/// the flag rises where the user cancels (`stop`) or where any
/// chunk fails, so a failure ends the whole download promptly
/// rather than fetching chunks that will not be assembled, and
/// no new chunk starts once it is up. The first failure is the
/// one returned; chunks already verified whole stay down for
/// the retry to resume.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn parallel_chunks(missing: &[usize], workers: usize, stop: &AtomicBool, work: &(dyn Fn(usize, &AtomicBool) -> Result<()> + Sync)) -> Result<()> {
    use std::sync::atomic::AtomicUsize;
    let abort = AtomicBool::new(stop.load(Ordering::Relaxed));
    let next = AtomicUsize::new(0);
    let failure: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // The user's cancel reaches fetches already under way:
        // they watch `abort`, and this watches `stop` for them.
        let watching = scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                if stop.load(Ordering::Relaxed) {
                    abort.store(true, Ordering::Relaxed);
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let mut handles = Vec::new();
        for _ in 0..workers.max(1) {
            handles.push(scope.spawn(|| {
                loop {
                    if abort.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&chunk) = missing.get(at) else {
                        return;
                    };
                    if let Err(e) = work(chunk, &abort) {
                        abort.store(true, Ordering::Relaxed);
                        let mut held = failure.lock().expect("the failure is not held by a thread that panicked");
                        if held.is_none() {
                            *held = Some(e);
                        }
                        return;
                    }
                }
            }));
        }
        for handle in handles {
            let _ = handle.join();
        }
        done.store(true, Ordering::Relaxed);
        let _ = watching.join();
    });
    if let Some(e) = failure.into_inner().expect("the failure is not held by a thread that panicked") {
        return Err(e);
    }
    if stop.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    Ok(())
}

/// The whole work: check the data partition, and where the
/// bundle does not already stand verified, download, assemble
/// and unpack it. Runs on the worker thread, never on the UI
/// thread.
#[cfg(target_os = "android")]
fn run_all(servers: &Servers, stop: &AtomicBool, tell: &Teller<Event>) -> End {
    let end = run_all_body(servers, stop, tell);
    // A failed or cancelled temporary download must not hold
    // its RAM: staging and half-unpacked trees go; a verified
    // temporary bundle stays for the next tap.
    if !matches!(end, End::Ready(_)) && !verified(Path::new(TMP_ROOT), &MANIFEST) {
        cleanup_temporary();
    }
    end
}

#[cfg(target_os = "android")]
fn run_all_body(servers: &Servers, stop: &AtomicBool, tell: &Teller<Event>) -> End {
    match run_all_inner(servers, stop, tell) {
        Ok(end) => end,
        Err(e) => {
            if stop.load(Ordering::Relaxed) {
                End::Cancelled
            } else {
                note(&format!("the WPE bundle work failed: {e:#}"));
                End::Failed(format!("{e:#}"))
            }
        }
    }
}

#[cfg(target_os = "android")]
fn run_all_inner(servers: &Servers, stop: &AtomicBool, tell: &Teller<Event>) -> Result<End> {
    let manifest = &MANIFEST;
    if let Err(why) = validate(manifest) {
        return Ok(End::Failed(format!("the WPE bundle manifest is not ready: {why}")));
    }
    // /data where it can be written; the ramdisk temporary
    // folder where it cannot (not decrypted yet), so the
    // browser works either way. A verified /data bundle is
    // launched by the UI before the worker starts; a verified
    // temporary one launches here without another download.
    let paths = match data_ready() {
        Ok(()) => Paths::data(),
        Err(why) => {
            note(&format!("the WPE bundle goes to the temporary folder: {why}"));
            Paths::temporary()
        }
    };
    let root = paths.root.as_path();
    let stage_root = paths.stage_root.as_path();
    let stage_buf = stage_dir(stage_root, manifest);
    let stage = stage_buf.as_path();
    let progress = |phase: Phase, index: usize, done: u64, total: u64| {
        tell.tell(Event::Progress {
            phase,
            index,
            total_chunks: manifest.chunks.len(),
            done,
            total,
        });
    };

    // A bundle already verified launches at once: no network,
    // no download, however the WiFi stands. (The UI checks
    // this before starting the worker at all, so a verified
    // bundle never even shows the prompt; this stands for a
    // bundle verified between the tap and here.)
    if verified(root, manifest) {
        note("the WPE bundle is already verified; the browser may launch");
        return Ok(End::Ready(paths.root.clone()));
    }

    // What is already down: the assembled archive where it
    // checks out whole, else the chunks that check out one by
    // one. A chunk standing under its name with the wrong bytes
    // is stale — another bundle's, or damaged — and goes, so the
    // fetch resumes its partial rather than trusting it.
    progress(Phase::Checking, 0, 0, manifest.archive_size);
    let archive = archive_path(stage, manifest);
    let archive_ready = file_checks(&archive, manifest.archive_size, manifest.archive_sha256);
    let mut have_chunks = 0u64;
    let mut missing = Vec::new();
    if !archive_ready {
        for (at, chunk) in manifest.chunks.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return Ok(End::Cancelled);
            }
            let path = chunk_path(stage, manifest, at);
            if file_checks(&path, chunk.size, chunk.sha256) {
                have_chunks += chunk.size;
                progress(Phase::Checking, at + 1 - missing.len(), have_chunks, manifest.archive_size);
            } else {
                if path.exists() {
                    let _ = fs::remove_file(&path);
                }
                missing.push(at);
            }
        }
    }

    // No network, no download — but only where a download is
    // needed: an archive or a full set of chunks already down
    // unpacks and runs with the WiFi off. The network's own DNS
    // servers are empty until WiFi joins, and the domestic
    // fallbacks would each be waited on over a dead link.
    if !missing.is_empty() {
        let dhcp = servers.lock().expect("the DNS servers are not held by a thread that panicked").clone();
        if dhcp.is_empty() {
            note("the WPE bundle is not down and the network gave no DNS server");
            return Ok(End::NoNetwork);
        }
    }

    // A download (or an unpacking) of this bundle is really
    // under way, so the previous bundle's staging goes: its
    // chunks can never serve this archive, and the room they
    // held is this download's. Said after the network check, so
    // a tap with the WiFi off takes nothing away.
    prune_stage(stage_root, stage);
    fs::create_dir_all(stage).with_context(|| format!("make {}", stage.display()))?;

    // Room, said plainly before a byte comes down: the bundle
    // unpacks to about 179 MB and the download peaks well past
    // 200 MB with the archive beside it, and a phone nearly
    // full must be told so now, not at 90% unpacked.
    let needed = needed_space(manifest, have_chunks, archive_ready);
    let free = if paths.temporary {
        // Ramdisk room is RAM: statvfs where it reports any
        // (tmpfs), bounded by MemAvailable either way (ramfs
        // reports nothing), less the reserve the running
        // browser and UI need.
        let _ = fs::create_dir_all(stage_root);
        let stat = skyward_block::mount::space(Path::new("/tmp")).map(|space| space.available).unwrap_or(0);
        let mem = fs::read_to_string("/proc/meminfo").ok().and_then(|text| mem_available(&text)).unwrap_or(0);
        let room = if stat > 0 { stat.min(mem) } else { mem };
        room.saturating_sub(TMP_RAM_RESERVE)
    } else {
        skyward_block::mount::space(Path::new("/data")).map(|space| space.available).unwrap_or(0)
    };
    if free < needed {
        note(&format!("the WPE bundle needs {needed} bytes more and {} has {free} free", if paths.temporary { "the temporary folder (RAM)" } else { "/data" }));
        return Ok(End::NoSpace { needed, free, temporary: paths.temporary });
    }

    if !missing.is_empty() {
        download_chunks(servers, manifest, stage, &missing, have_chunks, stop, tell)?;
    }
    if stop.load(Ordering::Relaxed) {
        return Ok(End::Cancelled);
    }

    if !archive_ready {
        let chunks: Vec<PathBuf> = (0..manifest.chunks.len()).map(|at| chunk_path(stage, manifest, at)).collect();
        let telling = tell.clone();
        let total_chunks = manifest.chunks.len();
        assemble(&chunks, &archive, manifest, stop, &mut |done, total| {
            telling.tell(Event::Progress {
                phase: Phase::Assembling,
                index: 0,
                total_chunks,
                done,
                total,
            });
        })
        .context("the WPE chunks did not assemble into the archive")?;
        note("the WPE archive is assembled and checks out whole");
    }
    // The archive checks out whole, so the chunks beside it are
    // only room taken: they go before the unpacking, which is
    // the peak the space check promised. The archive stays until
    // the bundle stands verified, so a failed unpacking retries
    // without another download.
    for at in 0..manifest.chunks.len() {
        let path = chunk_path(stage, manifest, at);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(download::partial(&path));
    }
    if stop.load(Ordering::Relaxed) {
        return Ok(End::Cancelled);
    }

    let extract_tmp = paths.extract_tmp.as_path();
    let _ = fs::remove_dir_all(extract_tmp);
    fs::create_dir_all(extract_tmp).with_context(|| format!("make {}", extract_tmp.display()))?;
    let telling = tell.clone();
    let total_chunks = manifest.chunks.len();
    let unpacked = extract(&archive, extract_tmp, manifest, stop, &mut |done, total| {
        telling.tell(Event::Progress {
            phase: Phase::Extracting,
            index: 0,
            total_chunks,
            done,
            total,
        });
    });
    if let Err(e) = unpacked {
        let _ = fs::remove_dir_all(extract_tmp);
        return Err(e).context("the WPE archive did not unpack");
    }
    if stop.load(Ordering::Relaxed) {
        let _ = fs::remove_dir_all(extract_tmp);
        return Ok(End::Cancelled);
    }
    install_bundle(&extract_tmp.join("wpe"), root, &paths.old_tmp, manifest).context("the WPE bundle could not be put in place")?;
    let _ = fs::remove_dir_all(extract_tmp);
    // The bundle stands verified; the archive that made it is
    // room taken, and goes with its staging folder, and the
    // staging root with it where nothing else stands there.
    let _ = fs::remove_dir_all(stage);
    let _ = fs::remove_dir(stage_root);
    note(&format!("the WPE bundle is unpacked and verified at {}{}", root.display(), if paths.temporary { " (temporary: gone at reboot)" } else { "" }));
    Ok(End::Ready(paths.root.clone()))
}

/// Download the missing chunks, several at once, each checked
/// against its hash and resumed from what an earlier attempt
/// left, reporting the gathered progress byte by byte. The
/// China mirrors are probed first and the fastest leads;
/// every chunk is tried on the preferred mirror first and
/// falls back through the rest (China before overseas) on
/// failure, refusal or a trickle, resuming its partial on
/// whichever mirror serves next, and a mirror that serves a
/// chunk whole becomes the preferred one. Each chunk is
/// fetched by its own agent, so no connection or resolver
/// state is shared between workers; a chunk is only ever
/// counted — or left standing under its name — once its size
/// and hash check out whole, exactly as one at a time.
#[cfg(target_os = "android")]
fn download_chunks(servers: &Servers, manifest: &Manifest, stage: &Path, missing: &[usize], have_chunks: u64, stop: &AtomicBool, tell: &Teller<Event>) -> Result<()> {
    let dhcp = servers.lock().expect("the DNS servers are not held by a thread that panicked").clone();
    let mut all = dhcp;
    for server in DOMESTIC_DNS {
        if !all.contains(&server) {
            all.push(server);
        }
    }
    let list: Servers = Arc::new(Mutex::new(all));
    let deadline = Instant::now() + DOWNLOAD_DEADLINE;
    let progress = Mutex::new(DownloadProgress::new(manifest, missing, have_chunks));
    let total_chunks = manifest.chunks.len();
    let archive_size = manifest.archive_size;
    // The prompt names the state before the first fetch starts:
    // a fetch that fails in its setup — DNS, connect — sends no
    // progress of its own.
    {
        let (done, completed) = progress.lock().expect("the progress is not held by a thread that panicked").snapshot();
        tell.tell(Event::Progress {
            phase: Phase::Downloading,
            index: completed,
            total_chunks,
            done,
            total: archive_size,
        });
    }
    // Progress is told under the lock that gathers it, so the
    // prompt never hears an older total after a newer one; the
    // telling itself never blocks (a channel and a wake pipe).
    let report = |done: u64, completed: usize| {
        tell.tell(Event::Progress {
            phase: Phase::Downloading,
            index: completed,
            total_chunks,
            done: done.min(archive_size),
            total: archive_size,
        });
    };
    // The China mirrors race a probe read of the first missing
    // chunk; the winner leads every chunk, and whichever mirror
    // last served a chunk whole takes its place.
    let preferred = std::sync::atomic::AtomicUsize::new(probe_mirrors(
        &list,
        &manifest.chunks[missing[0]],
        stop,
    ));
    if stop.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    parallel_chunks(missing, worker_count(missing.len()), stop, &|at, abort| {
        let chunk = &manifest.chunks[at];
        if abort.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        if Instant::now() > deadline {
            bail!("the WPE download ran past its deadline");
        }
        let path = chunk_path(stage, manifest, at);
        let name = format!("chunk {}/{}", at + 1, total_chunks);
        let agent = http::agent(list.clone());
        // Rounds over the mirrors: one fetch per mirror per
        // round, so a dead or trickling mirror costs one try,
        // not three, and what it did bring down resumes on the
        // next. TRIES rounds bound the whole thing, as the
        // single-mirror retry was bounded before.
        let mut last: Option<anyhow::Error> = None;
        'rounds: for round in 0..TRIES {
            for mirror_at in mirror_order(preferred.load(Ordering::Relaxed)) {
                if abort.load(Ordering::Relaxed) {
                    bail!("cancelled");
                }
                if Instant::now() > deadline {
                    bail!("the WPE download ran past its deadline");
                }
                let mirror = &MIRRORS[mirror_at];
                // A mirror that does not host this chunk's
                // form is skipped, not tried and failed.
                let Some(url) = mirror.url_for(chunk) else { continue };
                // This attempt's own stop: the user's cancel
                // reaches it through the progress it reports,
                // and the slow watchdog trips it where the
                // mirror trickles.
                let attempt_stop = AtomicBool::new(false);
                let slow = AtomicBool::new(false);
                let began = Instant::now();
                let mut base: Option<u64> = None;
                let mut last_done = 0u64;
                // Progress is told at most every 256 KiB or
                // 100 ms per chunk, not on every read: each
                // telling wakes the UI loop through a pipe,
                // and a read lands per TLS record or so —
                // thousands of wakes a chunk for a bar that
                // cannot show them. The slow watchdog and the
                // cancel check below still run on every read;
                // only the telling is throttled, and the
                // finish is always told.
                let mut told_done = 0u64;
                let mut told_at = Instant::now();
                let mut fetched = |p: NetProgress| {
                    // Checking what an earlier attempt left is
                    // not bytes coming down; the chunk counts
                    // from where its download reports, resumed
                    // bytes included.
                    if let NetProgress::Downloading { done, .. } = p {
                        if base.is_none() {
                            base = Some(done);
                        }
                        if done < last_done {
                            // The mirror would not send from the
                            // middle and the fetch started over:
                            // count new bytes from there, or the
                            // slow watchdog would judge resumed
                            // bytes this mirror never sent.
                            base = Some(done);
                            last_done = done;
                        } else {
                            last_done = done;
                        }
                        if done >= chunk.size
                            || done.saturating_sub(told_done) >= 256 * 1024
                            || told_at.elapsed() >= Duration::from_millis(100)
                        {
                            told_done = done;
                            told_at = Instant::now();
                            let mut gathered = progress.lock().expect("the progress is not held by a thread that panicked");
                            let (total, completed) = gathered.update(at, done);
                            report(total, completed);
                        }
                        if abort.load(Ordering::Relaxed) {
                            attempt_stop.store(true, Ordering::Relaxed);
                        } else if began.elapsed() > SLOW_AFTER
                            && last_done.saturating_sub(base.unwrap_or(0))
                                < began.elapsed().as_secs() * SLOW_RATE
                            && last_done < chunk.size
                        {
                            slow.store(true, Ordering::Relaxed);
                            attempt_stop.store(true, Ordering::Relaxed);
                        }
                    }
                };
                match download::fetch_sized(
                    &agent,
                    &url,
                    &path,
                    &Sum::Sha256(chunk.sha256.to_string()),
                    chunk.size,
                    &attempt_stop,
                    &mut fetched,
                ) {
                    Ok(()) => {
                        let secs = began.elapsed().as_secs_f64().max(0.001);
                        let rate = last_done.saturating_sub(base.unwrap_or(0)) as f64 / secs / 1_000_000.0;
                        note(&format!(
                            "the WPE {name} is downloaded from {} ({} new bytes in {secs:.2}s = {rate:.2} MB/s)",
                            mirror.name,
                            last_done.saturating_sub(base.unwrap_or(0))
                        ));
                        preferred.store(mirror_at, Ordering::Relaxed);
                        break 'rounds;
                    }
                    Err(e) => {
                        if abort.load(Ordering::Relaxed) {
                            bail!("cancelled");
                        }
                        let why = if slow.load(Ordering::Relaxed) {
                            format!(
                                "too slow ({} new bytes in {:.2}s)",
                                last_done.saturating_sub(base.unwrap_or(0)),
                                began.elapsed().as_secs_f64()
                            )
                        } else {
                            format!("{e:#}")
                        };
                        note(&format!(
                            "the WPE {name} from {} failed on round {}: {why}; falling back to the next mirror",
                            mirror.name,
                            round + 1
                        ));
                        last = Some(e);
                    }
                }
            }
            if round + 1 < TRIES {
                let until = Instant::now() + Duration::from_millis(RETRY_WAIT_MS * (round as u64 + 1));
                while Instant::now() < until {
                    if abort.load(Ordering::Relaxed) {
                        bail!("cancelled");
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        if let Some(e) = last.take() {
            // Every mirror, every round, failed — but only
            // where the chunk does not in fact stand whole: a
            // fetch that renamed it into place and then
            // reported failure would be lying, and the check
            // below is the word that counts.
            if !file_checks(&path, chunk.size, chunk.sha256) {
                return Err(e).with_context(|| format!("WPE {name} did not download from any mirror"));
            }
        }
        // The fetch checked the hash; the size is the manifest's
        // word against the server's, and a chunk of another size
        // with a matching hash cannot exist — but say so rather
        // than assemble on trust.
        if !file_checks(&path, chunk.size, chunk.sha256) {
            let _ = fs::remove_file(&path);
            bail!("WPE {name} downloaded with the wrong size or hash");
        }
        {
            let mut gathered = progress.lock().expect("the progress is not held by a thread that panicked");
            let (total, completed) = gathered.finish(at);
            report(total, completed);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn mem_available_reads_kib() {
        assert_eq!(super::mem_available("MemTotal: 8000000 kB\nMemAvailable: 4000000 kB\n"), Some(4_000_000 * 1024));
        assert_eq!(super::mem_available("MemTotal: 1 kB\n"), None);
    }

    use super::*;

    fn sha(byte: u8) -> &'static str {
        // A written-out hash for synthetic manifests: 64 hex
        // digits, not all zeroes. Leaked, as a manifest's hashes
        // are 'static; a test process does not care.
        Box::leak(format!("{:02x}", byte).repeat(32).into_boxed_str())
    }

    fn synthetic() -> Manifest {
        Manifest {
            archive_name: "wpe-device-bundle.tar.gz",
            archive_size: 30,
            archive_sha256: sha(0xaa),
            unpacked_size: 100,
            chunks: Box::leak(
                vec![
                    Chunk {
                        path: "o/r@abc/wpe-device-bundle.tar.gz.part00",
                        npm_path: "",
                        gitee_path: "",
                        size: 20,
                        sha256: sha(0xbb),
                    },
                    Chunk {
                        path: "o/r@abc/wpe-device-bundle.tar.gz.part01",
                        npm_path: "",
                        gitee_path: "",
                        size: 10,
                        sha256: sha(0xcc),
                    },
                ]
                .into_boxed_slice(),
            ),
        }
    }

    #[test]
    fn the_mirrors_serve_the_pinned_paths_china_first() {
        let chunk = &MANIFEST.chunks[0];
        // China mirrors lead, in probe order; overseas only after.
        let china = MIRRORS.iter().take_while(|mirror| mirror.china).count();
        assert_eq!(china, 6);
        assert!(MIRRORS[china..].iter().all(|mirror| !mirror.china));
        // Gitee leads China and serves the pinned media11
        // chunks; the npm mirrors serve nothing until a
        // bundle stands in a package.
        assert_eq!(MIRRORS[0].name, "gitee");
        assert_eq!(MIRRORS[1].name, "npmmirror");
        assert_eq!(MIRRORS[2].name, "jsdmirror-npm");
        let mut parts = chunk.gitee_path.splitn(3, '/');
        let (user, repo, rest) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
        assert_eq!(
            MIRRORS[0].url_for(chunk).as_deref(),
            Some(format!("https://gitee.com/{user}/{repo}/raw/{rest}").as_str())
        );
        assert_eq!(MIRRORS[1].url_for(chunk), None);
        assert_eq!(MIRRORS[2].url_for(chunk), None);
        // The GitHub mirrors serve nothing for a Gitee-only
        // chunk and are skipped in probe and download.
        assert_eq!(MIRRORS[3].name, "jsdmirror");
        assert_eq!(MIRRORS[3].url_for(chunk), None);
        assert_eq!(MIRRORS[4].url_for(chunk), None);
        assert_eq!(MIRRORS[5].url_for(chunk), None);
        // Preferred first, then the rest in mirror order —
        // China before overseas even in fallback.
        assert_eq!(mirror_order(0), (0..MIRRORS.len()).collect::<Vec<_>>());
        assert_eq!(mirror_order(2)[..4], [2, 0, 1, 3]);
        assert_eq!(mirror_order(99)[0], MIRRORS.len() - 1);
    }

    #[test]
    fn only_mirrors_hosting_the_chunk_race_the_probe() {
        // Media11 stands on Gitee alone: one China mirror
        // hosts it, so it leads unprobed and no probe bytes
        // or handshake are spent choosing the only choice.
        assert_eq!(china_mirrors_for(&MANIFEST.chunks[0]), [0]);
        // A GitHub-hosted chunk races the three China GitHub
        // mirrors, never the npm or Gitee forms it has no
        // path for.
        let gh = Chunk {
            path: "o/r@abc/wpe-device-bundle.tar.xz.part00",
            npm_path: "",
            gitee_path: "",
            size: 10,
            sha256: sha(0xdd),
        };
        let names: Vec<&str> = china_mirrors_for(&gh).iter().map(|at| MIRRORS[*at].name).collect();
        assert_eq!(names, ["jsdmirror", "gh-proxy", "ghfast"]);
        // The probe rate leaves the handshake out: 256 KiB
        // whose first byte took 1.0 s of a 1.56 s probe is
        // the ~0.47 MB/s the chunks then saw, not 0.17.
        let rate = probe_rate(262_144, 1.56, 1.0);
        assert!((0.46..0.48).contains(&rate), "{rate}");
        // A stall dressed as a probe keeps the whole clock.
        let stalled = probe_rate(262_144, 1.56, 1.555);
        assert!((0.16..0.18).contains(&stalled), "{stalled}");
    }

    #[test]
    fn the_gitee_mirror_serves_an_uploaded_chunk() {
        // One fresh repo per round, chunks at its root on
        // the default branch.
        let chunk = Chunk {
            path: "",
            npm_path: "",
            gitee_path: "ovo/wpe-pd2031-bundle-media39/master/wpe-device-bundle.tar.xz.part00",
            size: 10_173_648,
            sha256: sha(0xee),
        };
        let gitee = MIRRORS.iter().find(|mirror| mirror.name == "gitee").expect("mirror stands");
        assert_eq!(
            gitee.url_for(&chunk).as_deref(),
            Some("https://gitee.com/ovo/wpe-pd2031-bundle-media39/raw/master/wpe-device-bundle.tar.xz.part00")
        );
        // A path missing its branch/file serves nothing.
        let short = Chunk { gitee_path: "ovo/repo", ..chunk };
        assert_eq!(gitee.url_for(&short), None);
    }

    #[test]
    fn the_npm_mirrors_serve_a_published_chunk() {
        // The media11 package as prepared: one npm package,
        // version per round, chunk files at its root.
        let chunk = Chunk {
            path: "",
            npm_path: "wpe-pd2031-bundle@0.11.0/wpe-device-bundle.tar.xz.part00",
            gitee_path: "",
            size: 10_173_872,
            sha256: sha(0xdd),
        };
        let by_name = |name: &str| MIRRORS.iter().find(|mirror| mirror.name == name).expect("mirror stands");
        assert_eq!(
            by_name("npmmirror").url_for(&chunk).as_deref(),
            Some("https://cdn.npmmirror.com/packages/wpe-pd2031-bundle/0.11.0/files/wpe-device-bundle.tar.xz.part00")
        );
        assert_eq!(
            by_name("jsdmirror-npm").url_for(&chunk).as_deref(),
            Some("https://cdn.jsdmirror.com/npm/wpe-pd2031-bundle@0.11.0/wpe-device-bundle.tar.xz.part00")
        );
        assert_eq!(
            by_name("jsdelivr-npm").url_for(&chunk).as_deref(),
            Some("https://cdn.jsdelivr.net/npm/wpe-pd2031-bundle@0.11.0/wpe-device-bundle.tar.xz.part00")
        );
        // An npm-only chunk stands on no GitHub mirror.
        assert_eq!(by_name("jsdmirror").url_for(&chunk), None);
        // And a manifest of npm-only chunks validates whole.
        let manifest = Manifest {
            archive_name: "wpe-device-bundle.tar.xz",
            archive_size: chunk.size,
            archive_sha256: sha(0xaa),
            unpacked_size: 100,
            chunks: Box::leak(vec![chunk].into_boxed_slice()),
        };
        validate(&manifest).expect("an npm-only manifest validates");
    }

    #[test]
    fn the_manifest_downloaded_by_is_whole() {
        // Whatever bundle is hosted, its manifest stands whole
        // and consistent; hosting a new one refills MANIFEST
        // and nothing here.
        validate(&MANIFEST).expect("the hosted manifest validates");
        assert!(!MANIFEST.chunks.is_empty());
        assert_eq!(MANIFEST.chunks.iter().map(|c| c.size).sum::<u64>(), MANIFEST.archive_size);
    }

    #[test]
    fn a_manifest_not_filled_in_is_refused() {
        let mut manifest = synthetic();
        validate(&manifest).expect("the synthetic manifest validates");
        manifest.archive_sha256 = "0000000000000000000000000000000000000000000000000000000000000000";
        assert!(validate(&manifest).is_err(), "a zero hash is a placeholder");
        let mut manifest = synthetic();
        manifest.archive_size = 31;
        assert!(validate(&manifest).is_err(), "the chunks must come to the archive");
        let mut manifest = synthetic();
        manifest.chunks = Box::leak(
            vec![Chunk {
                path: "https://example.com/wpe-device-bundle.tar.gz.part00",
                npm_path: "",
                gitee_path: "",
                size: 30,
                sha256: sha(0xbb),
            }]
            .into_boxed_slice(),
        );
        assert!(validate(&manifest).is_err(), "a bare address is not a GitHub path");
        // A chunk named for another archive — the old bundle's
        // chunks left in a new manifest — is refused.
        let mut manifest = synthetic();
        manifest.archive_name = "wpe-device-bundle.tar.xz";
        assert!(validate(&manifest).is_err(), "the chunks must be named for this archive");
        // The same manifest with its chunks renamed for the xz
        // archive stands whole.
        manifest.chunks = Box::leak(
            vec![
                Chunk {
                    path: "o/r@abc/wpe-device-bundle.tar.xz.part00",
                    npm_path: "",
                    gitee_path: "",
                    size: 20,
                    sha256: sha(0xbb),
                },
                Chunk {
                    path: "o/r@abc/wpe-device-bundle.tar.xz.part01",
                    npm_path: "",
                    gitee_path: "",
                    size: 10,
                    sha256: sha(0xcc),
                },
            ]
            .into_boxed_slice(),
        );
        validate(&manifest).expect("a tar.xz manifest validates");
    }

    #[test]
    fn the_room_asked_for_is_the_peak_and_no_more() {
        let manifest = synthetic();
        // Nothing down: the archive and the unpacked bundle
        // together (30 + 100) beat the chunks and the archive
        // (30 + 30), and the margin rides on top.
        assert_eq!(needed_space(&manifest, 0, false), 130 + SPACE_MARGIN);
        // One chunk down already: its bytes are not asked for
        // again.
        assert_eq!(needed_space(&manifest, 20, false), 110 + SPACE_MARGIN);
        // The archive down and verified: only the unpacking.
        assert_eq!(needed_space(&manifest, 0, true), 100 + SPACE_MARGIN);
        // The real bundle peaks past 200 MB, as hosted.
        let peak = needed_space(&MANIFEST, 0, false) - SPACE_MARGIN;
        assert_eq!(peak, MANIFEST.archive_size + MANIFEST.unpacked_size);
        assert!((200_000_000..260_000_000).contains(&peak), "{peak}");
    }

    #[test]
    fn the_launcher_s_words_are_read_back() {
        let log = "\
=== wpe validation start ===
[wpe-launcher] title: WPE modern-page proof
[wpe-launcher] FIRST FRAME buffer type=WPEBufferSHM size=1080x2246
[wpe-launcher] title: WPE-PROOF-PASS
[wpe-launcher] done frames=12 first_buffer=WPEBufferSHM exit=0
RESULT frames=12 first_buffer=WPEBufferSHM exit=0
";
        assert_eq!(parse_result(log), (Some(true), Some("WPEBufferSHM".to_string()), Some(12)));
        let failed = "[wpe-launcher] title: WPE-PROOF-FAIL\nRESULT frames=0 first_buffer=none exit=2\n";
        assert_eq!(parse_result(failed), (Some(false), None, Some(0)));
        // The launcher leaves first_buffer empty where no frame
        // came; the exit word after it is not a buffer type.
        let empty = "[wpe-launcher] title: WPE-PROOF-PASS\nRESULT frames=0 first_buffer= exit=0\n";
        assert_eq!(parse_result(empty), (Some(true), None, Some(0)));
        // No frame, no verdict: the timeout's log.
        let silent = "[wpe-launcher] webview created\n";
        assert_eq!(parse_result(silent), (None, None, None));
        // The last verdict stands where both were said.
        let both = "WPE-PROOF-PASS\nWPE-PROOF-FAIL\n";
        assert_eq!(parse_result(both).0, Some(false));
    }

    #[test]
    fn an_entry_outside_wpe_is_refused() {
        assert_eq!(safe_entry_path(Path::new("wpe/lib/libWPEWebKit-2.0.so")), Some(PathBuf::from("wpe/lib/libWPEWebKit-2.0.so")));
        assert_eq!(safe_entry_path(Path::new("wpe")), Some(PathBuf::from("wpe")));
        assert_eq!(safe_entry_path(Path::new("./wpe/out/wpe-launcher")), Some(PathBuf::from("wpe/out/wpe-launcher")));
        for bad in ["../etc/passwd", "wpe/../../etc/passwd", "/data/wpe/out/wpe-launcher", "other/wpe-launcher", ""] {
            assert_eq!(safe_entry_path(Path::new(bad)), None, "{bad}");
        }
    }

    #[test]
    fn a_link_out_of_wpe_is_refused() {
        let link = Path::new("wpe/lib/libicudata.so");
        assert!(safe_link_target(link, Path::new("libicudata.so.70.1")));
        assert!(safe_link_target(link, Path::new("../lib/libicudata.so.70.1")));
        for bad in ["../../etc/passwd", "/etc/passwd", "../../../data/other"] {
            assert!(!safe_link_target(link, Path::new(bad)), "{bad}");
        }
    }

    #[test]
    fn the_marker_names_the_archive() {
        let contents = marker_contents(MANIFEST.archive_sha256);
        assert!(marker_matches(&contents, MANIFEST.archive_sha256));
        assert!(!marker_matches(&contents, sha(0xaa)));
        assert!(!marker_matches("", MANIFEST.archive_sha256));
    }

    #[test]
    fn a_mount_is_found_by_its_point() {
        let mounts = "\
rootfs / rootfs rw 0 0
/dev/block/dm-6 /data f2fs rw,nosuid,nodev 0 0
tmpfs /data/media tmpfs rw 0 0
";
        assert!(mounted_at(mounts, "/data"));
        assert!(!mounted_at(mounts, "/metadata"));
        assert!(!mounted_at("rootfs / rootfs rw 0 0\n", "/data"));
    }

    #[test]
    fn the_environment_is_the_run_script_s() {
        // The matrix walks the vendor route's compositor knobs
        // in order; vendor-system (crashed on device) and the
        // stub (proven frameless) are gone.
        let walked: Vec<&str> = FRAME_ATTEMPTS.iter().map(|attempt| attempt.name).collect();
        assert_eq!(
            walked,
            [
                "vendor-no-accel",
                "vendor-egl-display",
                "vendor-screen-scale1",
                "vendor-screen-scale3",
                "vendor-force-compositing",
                "vendor-formats-both",
                "vendor-no-accel-formats-both",
                "vendor-no-cpu-rendering",
                "vendor-vblank-timer",
                "vendor-baseline-debug"
            ]
        );
        assert!(FRAME_ATTEMPTS.iter().all(|attempt| attempt.egl_mode == "vendor"));
        let env_of = |at: usize| -> std::collections::HashMap<String, String> { run_env_for(Path::new(ROOT), &FRAME_ATTEMPTS[at]).into_iter().collect() };
        // Every attempt keeps round three attempt 1's library
        // path exactly: egl-real before the stub folder, the
        // stub folder before the real system libraries.
        for (at, attempt) in FRAME_ATTEMPTS.iter().enumerate() {
            let env = env_of(at);
            assert_eq!(
                env["LD_LIBRARY_PATH"],
                "/data/wpe/lib:/data/wpe/egl-real:/data/wpe/out:/mnt/system/system/lib64:/mnt/system_ext/lib64:/product/lib64:/vendor/lib64/egl:/vendor/lib64:/system/lib64",
                "{}",
                attempt.name
            );
            assert_eq!(env["WPE_EGL_MODE"], "vendor");
        }
        let env = env_of(0);
        assert_eq!(env["HOME"], "/data/wpe/home");
        assert_eq!(env["XDG_CACHE_HOME"], "/data/wpe/cache");
        assert_eq!(env["XDG_CONFIG_HOME"], "/data/wpe/config");
        assert_eq!(env["XDG_DATA_HOME"], "/data/wpe/data");
        assert_eq!(env["TMPDIR"], "/data/wpe/tmp");
        assert_eq!(env["LD_PRELOAD"], "/data/wpe/out/libwpe_shim.so");
        assert_eq!(env["FONTCONFIG_PATH"], "/data/wpe/etc/fonts");
        assert_eq!(env["GIO_EXTRA_MODULES"], "/data/wpe/lib/gio/modules");
        assert_eq!(env["WPE_HELPER"], "/data/wpe/out/wpe-helper");
        assert_eq!(env["WEBKIT_INJECTED_BUNDLE_PATH"], "/data/wpe/lib/wpe-webkit-2.0/injected-bundle");
        assert_eq!(env["WEBKIT_INSPECTOR_RESOURCES_PATH"], "/data/wpe/lib/wpe-webkit-2.0/injected-bundle");
        assert_eq!(env["XDG_DATA_DIRS"], "/data/wpe/share");
        assert_eq!(env["GST_PLUGIN_SYSTEM_PATH"], "/data/wpe/lib/gstreamer-1.0");
        assert_eq!(env["GST_REGISTRY"], "/data/wpe/cache/gst-registry-v4.bin");
        // 1: no-accel, mapping, CPU rendering on, few snapshots.
        assert_eq!(env["WPE_FEATURES_OFF"], "AcceleratedCompositing;CanvasUsesAcceleratedDrawing");
        assert_eq!(env["WPE_FORMATS"], "mapping");
        assert_eq!(env["WEBKIT_SKIA_ENABLE_CPU_RENDERING"], "1");
        assert_eq!(env["WPE_SNAPSHOT_REPEAT"], "3");
        assert!(!env.contains_key("WPE_USE_HEADLESS"));
        assert!(!env.contains_key("G_MESSAGES_DEBUG"));
        // 2: real EGL display lever.
        let env = env_of(1);
        assert_eq!(env["WPE_EGL_DISPLAY"], "real");
        assert_eq!(env["WPE_FORMATS"], "mapping");
        // 3/4: screen announce + scale levers.
        assert_eq!(env_of(2)["WPE_SCALE"], "1");
        assert_eq!(env_of(3)["WPE_SCALE"], "3");
        assert_eq!(env_of(2)["WPE_SCREEN_ADDED"], "1");
        // 5: force compositing on.
        assert_eq!(env_of(4)["WPE_FEATURES_ON"], "ForceCompositingMode");
        // 6: formats=both alone; 7: with no-accel.
        assert_eq!(env_of(5)["WPE_FORMATS"], "both");
        assert!(!env_of(5).contains_key("WPE_FEATURES_OFF"));
        assert_eq!(env_of(6)["WPE_FORMATS"], "both");
        assert_eq!(env_of(6)["WPE_FEATURES_OFF"], "AcceleratedCompositing;CanvasUsesAcceleratedDrawing");
        // 8: CPU rendering off means the variable is absent.
        let env = env_of(7);
        assert!(!env.contains_key("WEBKIT_SKIA_ENABLE_CPU_RENDERING"));
        assert_eq!(env["WPE_FORMATS"], "mapping");
        // 9: vblank timer lever.
        assert_eq!(env_of(8)["WEBKIT_FORCE_VBLANK_TIMER"], "1");
        // 10: baseline with debug logging and ten snapshots.
        let env = env_of(9);
        assert_eq!(env["G_MESSAGES_DEBUG"], "all");
        assert_eq!(env["WPE_SNAPSHOT_REPEAT"], "10");
        assert_eq!(env["WPE_FORMATS"], "mapping");
        assert!(!env.contains_key("WPE_FEATURES_OFF"));
    }

    #[test]
    fn a_snapshot_ppm_reads_as_rgba_and_blits_cropped() {
        // 2x2, with a comment in the header.
        let mut bytes = b"P6\n# snapshot\n2 2\n255\n".to_vec();
        bytes.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        let frame = parse_snapshot_ppm(&bytes).unwrap();
        assert_eq!((frame.w, frame.h), (2, 2));
        assert_eq!(frame.rgba, [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255]);
        // A torn write is refused whole, not presented partial.
        assert!(parse_snapshot_ppm(&bytes[..bytes.len() - 3]).is_err());
        assert!(parse_snapshot_ppm(b"P3\n2 2\n255\n").is_err());
        assert!(parse_snapshot_ppm(b"P6\n2 2\n65535\n").is_err());
        // Blit under a one-row strip into a 2x3 panel: the
        // snapshot's rows land below the strip, cropped at the
        // panel's bottom.
        let mut panel = vec![9u8; 2 * 3 * 4];
        frame.blit_rgba(&mut panel, 2, 3, 0, 1);
        assert_eq!(&panel[..8], &[9; 8], "the strip row is untouched");
        assert_eq!(&panel[8..16], &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(&panel[16..24], &[0, 0, 255, 255, 255, 255, 255, 255]);
        // A negative offset crops instead of wrapping.
        let mut small = vec![0u8; 4];
        frame.blit_rgba(&mut small, 1, 1, -1, -1);
        assert_eq!(small, [255, 255, 255, 255]);
    }

    #[test]
    fn a_skfr_raw_frame_reads_as_rgba_and_a_torn_one_is_refused() {
        // 2x1 raw RGBA behind the SKFR header, alpha kept.
        let mut bytes = b"SKFR".to_vec();
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[255, 0, 0, 128, 0, 255, 0, 255]);
        let frame = parse_snapshot_ppm(&bytes).unwrap();
        assert_eq!((frame.w, frame.h), (2, 1));
        assert_eq!(frame.rgba, [255, 0, 0, 128, 0, 255, 0, 255]);
        // Truncated payload, trailing junk, a header cut short,
        // and dimensions no panel here is: all refused whole.
        assert!(parse_snapshot_ppm(&bytes[..bytes.len() - 1]).is_err());
        let mut long = bytes.clone();
        long.push(0);
        assert!(parse_snapshot_ppm(&long).is_err());
        assert!(parse_snapshot_ppm(&bytes[..8]).is_err());
        let mut zero = b"SKFR".to_vec();
        zero.extend_from_slice(&0u32.to_le_bytes());
        zero.extend_from_slice(&1u32.to_le_bytes());
        assert!(parse_snapshot_ppm(&zero).is_err());
        let mut huge = b"SKFR".to_vec();
        huge.extend_from_slice(&8193u32.to_le_bytes());
        huge.extend_from_slice(&1u32.to_le_bytes());
        assert!(parse_snapshot_ppm(&huge).is_err());
    }

    #[test]
    fn the_snapshot_poller_hands_each_frame_over_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.ppm.snapshot.ppm");
        let mut poller = SnapshotPoller::new(path.clone());
        assert!(poller.poll().is_none(), "no file, no frame");
        let ppm = |rgb: [u8; 3]| {
            let mut bytes = b"P6\n1 1\n255\n".to_vec();
            bytes.extend_from_slice(&rgb);
            bytes
        };
        fs::write(&path, ppm([10, 20, 30])).unwrap();
        assert_eq!(poller.poll().unwrap().rgba, [10, 20, 30, 255]);
        assert!(poller.poll().is_none(), "the same file is not handed over twice");
        // A torn write is retried, not remembered as seen.
        fs::write(&path, b"P6\n1 1\n255\n\x01\x02").unwrap();
        assert!(poller.poll().is_none());
        let mut wider = b"P6\n2 1\n255\n".to_vec();
        wider.extend_from_slice(&[40, 50, 60, 70, 80, 90]);
        fs::write(&path, wider).unwrap();
        assert_eq!(poller.poll().unwrap().rgba, [40, 50, 60, 255, 70, 80, 90, 255]);
    }

    #[test]
    fn a_scaled_frame_upscales_to_the_viewport() {
        // The scale map: identity at equal lengths, exact at
        // both ends and monotonic for a 0.75 readback.
        for i in 0..1080 {
            assert_eq!(scale_map(i, 1080, 1080), i);
        }
        assert_eq!(scale_map(0, 1080, 810), 0);
        assert_eq!(scale_map(1079, 1080, 810), 809);
        assert_eq!(scale_map(0, 1920, 1440), 0);
        assert_eq!(scale_map(1919, 1920, 1440), 1439);
        let mapped: Vec<u32> = (0..1080).map(|i| scale_map(i, 1080, 810)).collect();
        assert!(mapped.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(*mapped.iter().max().unwrap(), 809);
        // A 2x1 frame into a 4x2 viewport under a one-row
        // strip: columns double, the row repeats, the strip
        // and the row below the viewport stay untouched.
        let frame = SnapshotFrame { w: 2, h: 1, rgba: vec![255, 0, 0, 255, 0, 255, 0, 255] };
        let mut panel = vec![9u8; 4 * 4 * 4];
        frame.blit_rgba_scaled(&mut panel, 4, 4, 0, 1, 4, 2);
        let row: Vec<u8> = [255, 0, 0, 255].repeat(2).into_iter().chain([0, 255, 0, 255].repeat(2)).collect();
        assert_eq!(&panel[..16], &[9; 16], "the strip row is untouched");
        assert_eq!(&panel[16..32], &row[..]);
        assert_eq!(&panel[32..48], &row[..], "the upscaled row repeats");
        assert_eq!(&panel[48..64], &[9; 16], "below the viewport is untouched");
        // Downscaling samples rather than crops: 4x1 into 2x1
        // takes the centres of each pair.
        let wide = SnapshotFrame { w: 4, h: 1, rgba: (0..4).flat_map(|i| [i * 40, 0, 0, 255]).collect() };
        let mut small = vec![0u8; 2 * 4];
        wide.blit_rgba_scaled(&mut small, 2, 1, 0, 0, 2, 1);
        assert_eq!(small, [40, 0, 0, 255, 120, 0, 0, 255]);
    }

    #[test]
    fn the_poller_recycles_and_a_torn_frame_keeps_the_last_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.raw");
        let write_frame = |rgba: &[u8]| {
            let mut bytes = b"SKFR".to_vec();
            bytes.extend_from_slice(&2u32.to_le_bytes());
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(rgba);
            // Rename over, as the launcher does: a new inode
            // each frame, same size, whatever the mtime tick.
            let tmp = dir.path().join("frame.tmp");
            fs::write(&tmp, bytes).unwrap();
            fs::rename(&tmp, &path).unwrap();
        };
        let mut poller = SnapshotPoller::new(path.clone());
        let mut current: Option<SnapshotFrame> = None;
        write_frame(&[255, 0, 0, 255, 0, 255, 0, 255]);
        assert!(poller.poll_into(&mut current));
        assert_eq!(current.as_ref().unwrap().rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
        assert!(!poller.poll_into(&mut current), "the same file is not read twice");
        let capacity = current.as_ref().unwrap().rgba.capacity();
        // A torn frame — header whole, payload short — is
        // refused and the last whole frame stands untouched.
        write_frame(&[1, 2, 3]);
        assert!(!poller.poll_into(&mut current));
        assert_eq!(current.as_ref().unwrap().rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
        // The next whole frame lands, reusing a buffer of the
        // standing capacity rather than allocating afresh,
        // and the torn read is counted in its retries.
        write_frame(&[0, 0, 255, 255, 255, 255, 0, 255]);
        assert!(poller.poll_into(&mut current));
        assert_eq!(current.as_ref().unwrap().rgba, [0, 0, 255, 255, 255, 255, 0, 255]);
        assert!(current.as_ref().unwrap().rgba.capacity() >= capacity);
        assert!(poller.last_read.retries >= 1, "retries: {}", poller.last_read.retries);
        // A scaled-down frame's dimensions parse as they
        // stand; upscaling is the blit's work, tested above.
        let mut bytes = b"SKFR".to_vec();
        bytes.extend_from_slice(&810u32.to_le_bytes());
        bytes.extend_from_slice(&1440u32.to_le_bytes());
        bytes.resize(12 + 810 * 1440 * 4, 7);
        let frame = parse_snapshot_ppm(&bytes).unwrap();
        assert_eq!((frame.w, frame.h, frame.rgba.len()), (810, 1440, 810 * 1440 * 4));
    }

    /// A tar.gz of `entries` — path, bytes, mode — with a symlink
    /// `link` -> `target` beside them where given, written at
    /// `archive`, and the manifest that describes it.
    fn bundle_archive(dir: &Path, entries: &[(&str, &[u8], u32)], link: Option<(&str, &str)>) -> (PathBuf, Manifest) {
        bundle_archive_as(dir, entries, link, false)
    }

    /// [`bundle_archive`], as tar.xz where `xz` says so.
    fn bundle_archive_as(dir: &Path, entries: &[(&str, &[u8], u32)], link: Option<(&str, &str)>, xz: bool) -> (PathBuf, Manifest) {
        let name = if xz { "wpe-device-bundle.tar.xz" } else { "wpe-device-bundle.tar.gz" };
        let archive = dir.join(name);
        let mut unpacked = 0u64;
        // The builder refuses a path with `..` in it, as it
        // should; a hostile archive is made by writing a
        // same-length innocent path and patching the tar bytes
        // back, checksum and all, before gzipping.
        let mut patches: Vec<(String, String)> = Vec::new();
        let mut raw: Vec<u8> = Vec::new();
        {
            let mut tar = tar::Builder::new(&mut raw);
            for (path, bytes, mode) in entries {
                let written = path.replace("..", "xx");
                if written != *path {
                    patches.push((written.clone(), path.to_string()));
                }
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(*mode);
                header.set_cksum();
                tar.append_data(&mut header, &written, *bytes).unwrap();
                unpacked += bytes.len() as u64;
            }
            if let Some((path, target)) = link {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_size(0);
                header.set_mode(0o777);
                header.set_cksum();
                tar.append_link(&mut header, path, target).unwrap();
            }
            tar.finish().unwrap();
        }
        for (written, hostile) in patches {
            let at = raw.windows(written.len()).position(|w| w == written.as_bytes()).expect("the innocent path is in the tar");
            raw[at..at + hostile.len()].copy_from_slice(hostile.as_bytes());
            let block = at - at % 512;
            for byte in &mut raw[block + 148..block + 156] {
                *byte = b' ';
            }
            let sum: u32 = raw[block..block + 512].iter().map(|b| u32::from(*b)).sum();
            let field = format!("{sum:06o}\0 ");
            raw[block + 148..block + 156].copy_from_slice(field.as_bytes());
        }
        {
            let file = fs::File::create(&archive).unwrap();
            if xz {
                let mut input = std::io::Cursor::new(&raw);
                let mut output = std::io::BufWriter::new(file);
                lzma_rs::xz_compress(&mut input, &mut output).unwrap();
                output.flush().unwrap();
            } else {
                let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
                gz.write_all(&raw).unwrap();
                gz.finish().unwrap();
            }
        }
        let size = fs::metadata(&archive).unwrap().len();
        let manifest = Manifest {
            archive_name: name,
            archive_size: size,
            archive_sha256: Box::leak(sha256_of(&archive).unwrap().into_boxed_str()),
            unpacked_size: unpacked,
            chunks: &[],
        };
        (archive, manifest)
    }

    #[test]
    fn chunks_assemble_into_the_archive_they_came_from() {
        let dir = tempfile::tempdir().unwrap();
        let whole: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
        let mut paths = Vec::new();
        for (at, part) in whole.chunks(40_000).enumerate() {
            let path = dir.path().join(format!("chunk{at}"));
            fs::write(&path, part).unwrap();
            paths.push(path);
        }
        let manifest = Manifest {
            archive_name: "wpe-device-bundle.tar.gz",
            archive_size: whole.len() as u64,
            archive_sha256: Box::leak(hex::encode(sha2::Sha256::digest(&whole)).into_boxed_str()),
            unpacked_size: 1,
            chunks: &[],
        };
        let archive = dir.path().join("wpe-device-bundle.tar.gz");
        let stop = AtomicBool::new(false);
        let mut seen = Vec::new();
        assemble(&paths, &archive, &manifest, &stop, &mut |done, total| {
            seen.push((done, total));
        })
        .unwrap();
        assert_eq!(fs::read(&archive).unwrap(), whole);
        assert_eq!(seen.last(), Some(&(100_000, 100_000)));

        // A chunk with the wrong bytes does not assemble, and no
        // archive is left under the archive's name.
        fs::write(&paths[1], vec![0u8; 40_000]).unwrap();
        fs::remove_file(&archive).unwrap();
        assert!(assemble(&paths, &archive, &manifest, &stop, &mut |_, _| {}).is_err());
        assert!(!archive.exists());
    }

    #[test]
    fn a_bundle_unpacks_installs_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let (archive, manifest) = bundle_archive(
            dir.path(),
            &[
                ("wpe/out/wpe-launcher", b"launcher", 0o755),
                ("wpe/out/wpe-helper", b"helper", 0o755),
                ("wpe/run_device.sh", b"#!/system/bin/sh\n", 0o644),
                ("wpe/modern-proof.html", b"<title>proof</title>", 0o644),
                ("wpe/lib/libicudata.so.70.1", b"icu", 0o644),
            ],
            Some(("wpe/lib/libicudata.so", "libicudata.so.70.1")),
        );
        let tmp = dir.path().join("extract.tmp");
        fs::create_dir_all(&tmp).unwrap();
        let stop = AtomicBool::new(false);
        let mut seen = Vec::new();
        extract(&archive, &tmp, &manifest, &stop, &mut |done, total| {
            seen.push((done, total));
        })
        .unwrap();
        assert_eq!(seen.last().map(|(done, _)| *done), Some(manifest.unpacked_size));
        assert_eq!(fs::read_link(tmp.join("wpe/lib/libicudata.so")).unwrap(), Path::new("libicudata.so.70.1"));

        let root = dir.path().join("wpe");
        // An unverified bundle standing there is replaced, not
        // merged with.
        fs::create_dir_all(root.join("stale")).unwrap();
        fs::write(root.join("stale/old"), b"old").unwrap();
        assert!(!verified(&root, &manifest), "no marker, not verified");
        install_bundle(&tmp.join("wpe"), &root, &dir.path().join("old.tmp"), &manifest).unwrap();
        assert!(verified(&root, &manifest));
        assert!(!root.join("stale").exists(), "the old tree is gone whole");
        assert!(runnable(&root.join("run_device.sh")), "the run script is made runnable");
        // A marker naming another archive un-verifies it.
        fs::write(root.join(MARKER), marker_contents(sha(0xaa))).unwrap();
        assert!(!verified(&root, &manifest));
    }

    #[test]
    fn an_xz_bundle_unpacks_installs_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let (archive, manifest) = bundle_archive_as(
            dir.path(),
            &[
                ("wpe/out/wpe-launcher", b"launcher", 0o755),
                ("wpe/out/wpe-helper", b"helper", 0o755),
                ("wpe/modern-proof.html", b"<title>proof</title>", 0o644),
                // Larger than one decoder piece, so the hand-off
                // is exercised whole.
                ("wpe/lib/big.so", &vec![7u8; 300_000], 0o644),
            ],
            Some(("wpe/lib/libicudata.so", "libicudata.so.70.1")),
            true,
        );
        let tmp = dir.path().join("extract.tmp");
        fs::create_dir_all(&tmp).unwrap();
        let stop = AtomicBool::new(false);
        extract(&archive, &tmp, &manifest, &stop, &mut |_, _| {}).unwrap();
        assert_eq!(fs::metadata(tmp.join("wpe/lib/big.so")).unwrap().len(), 300_000);
        let root = dir.path().join("wpe");
        install_bundle(&tmp.join("wpe"), &root, &dir.path().join("old.tmp"), &manifest).unwrap();
        assert!(verified(&root, &manifest));
    }

    #[test]
    fn a_cut_or_corrupt_archive_does_not_unpack() {
        let dir = tempfile::tempdir().unwrap();
        let entries: &[(&str, &[u8], u32)] = &[
            ("wpe/out/wpe-launcher", b"launcher", 0o755),
            ("wpe/out/wpe-helper", b"helper", 0o755),
            ("wpe/modern-proof.html", &vec![3u8; 100_000], 0o644),
        ];
        for xz in [true, false] {
            let (archive, manifest) = bundle_archive_as(dir.path(), entries, None, xz);
            let whole = fs::read(&archive).unwrap();
            for (what, bytes) in [
                ("cut in half", whole[..whole.len() / 2].to_vec()),
                ("cut at the end", whole[..whole.len() - 8].to_vec()),
                ("not an archive at all", vec![0x5au8; 4096]),
                ("empty", Vec::new()),
            ] {
                fs::write(&archive, &bytes).unwrap();
                let tmp = dir.path().join("extract.tmp");
                let _ = fs::remove_dir_all(&tmp);
                fs::create_dir_all(&tmp).unwrap();
                let stop = AtomicBool::new(false);
                assert!(extract(&archive, &tmp, &manifest, &stop, &mut |_, _| {}).is_err(), "xz={xz} {what} must not unpack");
            }
            // And the whole archive still unpacks, so the
            // refusals above are the damage's, not the format's.
            fs::write(&archive, &whole).unwrap();
            let tmp = dir.path().join("extract.tmp");
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let stop = AtomicBool::new(false);
            extract(&archive, &tmp, &manifest, &stop, &mut |_, _| {}).unwrap();
        }
    }

    #[test]
    fn an_archive_reaching_outside_wpe_does_not_unpack() {
        let dir = tempfile::tempdir().unwrap();
        for (entries, link) in [
            (vec![("wpe/../../escape", &b"x"[..], 0o644)], None),
            (vec![("elsewhere/file", &b"x"[..], 0o644)], None),
            (vec![("wpe/modern-proof.html", &b"x"[..], 0o644)], Some(("wpe/lib/escape", "../../../etc/passwd"))),
        ] {
            let (archive, manifest) = bundle_archive(dir.path(), &entries, link);
            let tmp = dir.path().join("extract.tmp");
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let stop = AtomicBool::new(false);
            assert!(extract(&archive, &tmp, &manifest, &stop, &mut |_, _| {}).is_err(), "{entries:?} {link:?}");
            assert!(!dir.path().join("escape").exists());
        }
    }

    #[test]
    fn chunks_download_several_at_once_but_never_more() {
        use std::sync::atomic::AtomicUsize;
        assert_eq!(worker_count(0), 0);
        assert_eq!(worker_count(2), 2);
        assert_eq!(worker_count(5), 5.min(DOWNLOAD_WORKERS));
        assert_eq!(worker_count(50), DOWNLOAD_WORKERS);

        let missing: Vec<usize> = (0..12).collect();
        let running = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let done = Mutex::new(Vec::new());
        let stop = AtomicBool::new(false);
        parallel_chunks(&missing, 4, &stop, &|at, _abort| {
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(20));
            running.fetch_sub(1, Ordering::SeqCst);
            done.lock().unwrap().push(at);
            Ok(())
        })
        .unwrap();
        let mut done = done.into_inner().unwrap();
        done.sort_unstable();
        assert_eq!(done, missing, "every chunk once");
        assert!(most.load(Ordering::SeqCst) <= 4, "never more than the workers");
        assert!(most.load(Ordering::SeqCst) > 1, "and really in parallel");
    }

    #[test]
    fn a_failed_chunk_stops_the_rest_and_a_cancel_stops_all() {
        // One worker, so the order is the missing order: the
        // failure at the second chunk keeps the rest unfetched.
        let ran = Mutex::new(Vec::new());
        let stop = AtomicBool::new(false);
        let failed = parallel_chunks(&[0, 1, 2, 3], 1, &stop, &|at, _abort| {
            ran.lock().unwrap().push(at);
            if at == 1 {
                bail!("the CDN said no");
            }
            Ok(())
        });
        assert_eq!(format!("{:#}", failed.unwrap_err()), "the CDN said no");
        assert_eq!(*ran.lock().unwrap(), vec![0, 1], "nothing after the failure starts");

        // A cancel under way reaches the work through the flag
        // it is given, and no further chunk starts.
        let ran = Mutex::new(Vec::new());
        let stop = Arc::new(AtomicBool::new(false));
        let cancelling = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            cancelling.store(true, Ordering::Relaxed);
        });
        let cancelled = parallel_chunks(&[0, 1, 2], 1, &stop, &|at, abort| {
            ran.lock().unwrap().push(at);
            while !abort.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            bail!("cancelled");
        });
        assert!(cancelled.is_err());
        assert_eq!(*ran.lock().unwrap(), vec![0], "the cancel ends the download whole");
    }

    #[test]
    fn gathered_progress_never_goes_backwards_or_past_the_archive() {
        let manifest = synthetic(); // chunks of 20 and 10, archive 30
        // Chunk 0 already verified: 20 down, 1 of 2 done.
        let mut gathered = DownloadProgress::new(&manifest, &[1], 20);
        assert_eq!(gathered.snapshot(), (20, 1));
        assert_eq!(gathered.update(1, 4), (24, 1));
        // A fetch restarting from the beginning does not
        // un-download what the prompt showed.
        assert_eq!(gathered.update(1, 1), (24, 1));
        // A server sending past the chunk's size counts no more
        // than the chunk.
        assert_eq!(gathered.update(1, 999), (30, 1));
        assert_eq!(gathered.finish(1), (30, 2));
        // Nothing missing: the whole archive stands done.
        let mut gathered = DownloadProgress::new(&manifest, &[], 30);
        assert_eq!(gathered.snapshot(), (30, 2));
    }

    #[test]
    fn a_new_bundle_stages_apart_from_the_old() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe-download");
        let old = synthetic();
        let mut new = synthetic();
        new.archive_sha256 = sha(0xdd);
        // Same archive name, new hash: another folder whole, so
        // no chunk or partial of the old can be resumed into the
        // new, while the same bundle stages in the same place
        // and resumes its own.
        assert_ne!(stage_dir(&root, &old), stage_dir(&root, &new));
        assert_eq!(stage_dir(&root, &new), stage_dir(&root, &new));
        assert_ne!(chunk_path(&stage_dir(&root, &old), &old, 0), chunk_path(&stage_dir(&root, &new), &new, 0));

        // The old staging and an older build's flat chunks are
        // pruned; the new bundle's folder stands.
        let old_stage = stage_dir(&root, &old);
        let new_stage = stage_dir(&root, &new);
        fs::create_dir_all(&old_stage).unwrap();
        fs::write(old_stage.join("wpe-device-bundle.tar.gz.part00"), b"old").unwrap();
        fs::create_dir_all(&new_stage).unwrap();
        fs::write(new_stage.join("wpe-device-bundle.tar.gz.part00"), b"new").unwrap();
        fs::write(root.join("wpe-device-bundle.tar.gz.part01"), b"flat").unwrap();
        prune_stage(&root, &new_stage);
        assert!(!old_stage.exists(), "the old bundle's staging goes");
        assert!(!root.join("wpe-device-bundle.tar.gz.part01").exists(), "the flat chunks go");
        assert_eq!(fs::read(new_stage.join("wpe-device-bundle.tar.gz.part00")).unwrap(), b"new", "the new bundle's staging stands");
    }

    #[test]
    fn a_bundle_verified_for_another_archive_is_not_reused() {
        // The phone's case on retest: /data/wpe verified whole
        // for the bundle before, a manifest naming a new archive.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fake_bundle(&root, "#!/bin/sh\ntrue\n");
        let old = synthetic();
        fs::write(root.join(MARKER), marker_contents(old.archive_sha256)).unwrap();
        assert!(verified(&root, &old), "verified for its own archive");
        let mut new = synthetic();
        new.archive_sha256 = sha(0xdd);
        assert!(!verified(&root, &new), "a new archive hash downloads again, never reuses the stale bundle");
    }



    /// A bundle at `root` whose launcher is a shell script saying
    /// `script`, for the run itself to be tried on this computer.
    fn fake_bundle(root: &Path, script: &str) {
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("out/wpe-launcher"), script).unwrap();
        fs::write(root.join("out/wpe-helper"), b"helper").unwrap();
        fs::write(root.join("modern-proof.html"), b"proof").unwrap();
        make_runnable(root).unwrap();
    }

    /// Attempts that run on this computer: no Mali library
    /// stands here for the vendor matrix, so the run tests
    /// walk stub attempts with the matrix's knobs instead.
    fn stub_attempt(name: &'static str, features_off: Option<&'static str>) -> FrameAttempt {
        FrameAttempt { name, egl_mode: "stub", features_off, formats: "mapping", cpu_rendering: true, headless: false, debug: false, snapshot_repeat: 3, extra_env: &[] }
    }

    #[test]
    fn the_test_runs_and_its_result_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fake_bundle(
            &root,
            "#!/bin/sh\n\
             echo '[wpe-launcher] FIRST FRAME buffer type=WPEBufferSHM size=1080x2246' >&2\n\
             echo '[wpe-launcher] title: WPE-PROOF-PASS' >&2\n\
             echo 'RESULT frames=3 first_buffer=WPEBufferSHM exit=0'\n",
        );
        let stop = AtomicBool::new(false);
        let attempts = [stub_attempt("stub-baseline", None)];
        let result = run_frame_test_attempts(&root, &stop, Duration::from_secs(10), &attempts, &mut |_, _| {}).unwrap().expect("not cancelled");
        assert_eq!(result.proof, Some(true));
        assert_eq!(result.first_frame.as_deref(), Some("WPEBufferSHM"));
        assert_eq!(result.frames, Some(3));
        assert_eq!(result.exit_code, Some(0));
        assert!(!result.timed_out);
        assert_eq!(result.winning_attempt.as_deref(), Some("stub-baseline"));
        assert_eq!(result.attempts.len(), 1);
        assert_eq!(result.attempts[0].frames, Some(3));
        assert!(result.log_path.is_file(), "the log is kept");
        for dir in ["home", "cache", "config", "data", "tmp"] {
            assert!(root.join(dir).is_dir(), "{dir} is made");
        }
    }

    #[test]
    fn attempts_walk_until_a_frame_comes() {
        // The walk stops at the first attempt that delivers a
        // frame, and every attempt it walked is summarised.
        // Stub attempts stand in for the vendor matrix here:
        // this computer has no Mali library for those to run
        // against (they are skipped, as the next test checks).
        // The fake launcher delivers only with accelerated
        // compositing off, so the second attempt wins and the
        // third never runs.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fake_bundle(
            &root,
            "#!/bin/sh\n\
             echo \"attempt egl=$WPE_EGL_MODE features=${WPE_FEATURES_OFF:-none} formats=$WPE_FORMATS snapshot=${WPE_SNAPSHOT_REPEAT:-none}\" >&2\n\
             echo '[wpe-launcher] title: WPE-PROOF-PASS' >&2\n\
             case \"$WPE_FEATURES_OFF\" in\n\
               *AcceleratedCompositing*)\n\
                 echo '[wpe-launcher] FIRST FRAME buffer type=WPEBufferSHM size=1080x2246' >&2\n\
                 echo 'RESULT frames=2 first_buffer=WPEBufferSHM exit=0' ;;\n\
               *) echo 'RESULT frames=0 first_buffer= exit=0' ;;\n\
             esac\n",
        );
        let attempts = [
            stub_attempt("stub-baseline", None),
            stub_attempt("stub-no-accel", NO_ACCEL),
            stub_attempt("stub-never-reached", None),
        ];
        let stop = AtomicBool::new(false);
        let result = run_frame_test_attempts(&root, &stop, Duration::from_secs(10), &attempts, &mut |_, _| {}).unwrap().expect("not cancelled");
        assert_eq!(result.proof, Some(true));
        assert_eq!(result.first_frame.as_deref(), Some("WPEBufferSHM"));
        assert_eq!(result.frames, Some(2));
        assert_eq!(result.winning_attempt.as_deref(), Some("stub-no-accel"));
        assert_eq!(result.attempts.len(), 2, "the walk stopped at the delivering attempt");
        assert_eq!(result.attempts[0].frames, Some(0));
        assert_eq!(result.attempts[1].frames, Some(2));
        let log = fs::read_to_string(&result.log_path).unwrap();
        assert!(log.contains("=== system graphics diagnostics ==="), "{log}");
        let first_at = log.find("wpe attempt 1/3 stub-baseline").unwrap_or_else(|| panic!("{log}"));
        let second_at = log.find("wpe attempt 2/3 stub-no-accel").unwrap_or_else(|| panic!("{log}"));
        assert!(first_at < second_at, "{log}");
        assert!(!log.contains("stub-never-reached"), "{log}");
        assert!(log.contains("attempt egl=stub features=AcceleratedCompositing;CanvasUsesAcceleratedDrawing formats=mapping snapshot=3"), "{log}");
        assert!(log.contains("winning_attempt=stub-no-accel"), "{log}");
    }

    #[test]
    fn the_vendor_matrix_is_skipped_where_no_mali_stands() {
        // On this computer every vendor attempt is skipped for
        // the missing Mali library, each naming the path, and
        // the summaries say so; on the phone the same matrix
        // runs. (Where a Mali library somehow stands at the
        // vendor path, this test's premise is gone and it
        // passes vacuously rather than launching anything.)
        if Path::new("/vendor/lib64/egl/libGLES_mali.so").exists() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fake_bundle(&root, "#!/bin/sh\necho 'RESULT frames=9 first_buffer=WPEBufferSHM exit=0'\n");
        let stop = AtomicBool::new(false);
        let result = run_frame_test(&root, &stop, Duration::from_secs(10), &mut |_, _| {}).unwrap().expect("not cancelled");
        assert_eq!(result.frames, None);
        assert_eq!(result.winning_attempt, None);
        assert_eq!(result.attempts.len(), FRAME_ATTEMPTS.len());
        assert!(result.attempts.iter().all(|a| a.skipped.as_deref().is_some_and(|why| why.contains("/vendor/lib64/egl/libGLES_mali.so"))));
        let log = fs::read_to_string(&result.log_path).unwrap();
        assert!(log.contains("wpe attempt 1/10 vendor-no-accel skipped: /vendor/lib64/egl/libGLES_mali.so is not there"), "{log}");
        assert!(log.contains("wpe attempt 10/10 vendor-baseline-debug skipped"), "{log}");
        assert!(log.contains("winning_attempt=none"), "{log}");
    }

    #[test]
    fn a_launcher_that_never_ends_is_ended_at_the_bound() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fake_bundle(&root, "#!/bin/sh\nPATH=/usr/bin:/bin sleep 30\n");
        let stop = AtomicBool::new(false);
        let began = Instant::now();
        let attempts = [stub_attempt("stub-baseline", None)];
        let result = run_frame_test_attempts(&root, &stop, Duration::from_millis(300), &attempts, &mut |_, _| {}).unwrap().expect("not cancelled");
        assert!(result.timed_out);
        assert_eq!(result.proof, None);
        assert_eq!(result.first_frame, None);
        assert!(began.elapsed() < Duration::from_secs(10), "the bound held");
    }

    #[test]
    fn a_cancel_ends_the_launcher() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wpe");
        fake_bundle(&root, "#!/bin/sh\nPATH=/usr/bin:/bin sleep 30\n");
        let stop = Arc::new(AtomicBool::new(false));
        let cancelling = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            cancelling.store(true, Ordering::Relaxed);
        });
        let began = Instant::now();
        let attempts = [stub_attempt("stub-baseline", None)];
        let result = run_frame_test_attempts(&root, &stop, Duration::from_secs(60), &attempts, &mut |_, _| {}).unwrap();
        assert!(result.is_none(), "cancelled");
        assert!(began.elapsed() < Duration::from_secs(10), "the cancel held");
    }
}
