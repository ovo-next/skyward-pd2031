//! Letting a key into a filesystem, so the files it was used on can be
//! read. The kernel keeps the key for the filesystem, not for any one
//! file, and names it by a hash it works out itself.

// The policy readers and the keyring payload serve the phone's own
// kernel and the host tests.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha512};
use std::path::Path;

/// How long the name the kernel gives a key is.
pub const NAME_BYTES: usize = 16;

/// How long the name the kernel gives a key for a policy of the first
/// kind is, and how long such a key is.
pub const DESCRIPTOR_BYTES: usize = 8;
pub const KEY_BYTES: usize = 64;

/// A policy as the kernel gives it for a directory: which version it is,
/// how it encrypts, and the name of the key it was encrypted under.
pub enum Policy {
    /// The first kind: the key is named by eight bytes the phone chose.
    V1 {
        contents_mode: u8,
        filenames_mode: u8,
        flags: u8,
        descriptor: [u8; DESCRIPTOR_BYTES],
    },
    /// The second kind: the key is named by sixteen bytes the kernel
    /// worked out from the key itself.
    V2 {
        contents_mode: u8,
        filenames_mode: u8,
        flags: u8,
        identifier: [u8; NAME_BYTES],
    },
}

impl Policy {
    /// Which kind of policy this is, as a version number.
    pub fn version(&self) -> u8 {
        match self {
            Policy::V1 { .. } => 1,
            Policy::V2 { .. } => 2,
        }
    }

    /// The name the kernel gives the key this policy was encrypted under.
    pub fn key_name(&self) -> &[u8] {
        match self {
            Policy::V1 { descriptor, .. } => descriptor,
            Policy::V2 { identifier, .. } => identifier,
        }
    }
}

/// The second kind of policy is the largest: its version, three bytes
/// of how it encrypts, four reserved, and the key's name.
const POLICY_BYTES: usize = 24;

/// Read how `dir` is encrypted, where it is encrypted at all. A kernel
/// too old to answer in the newer way is asked in the older one, which is
/// the only way a 4.14 kernel answers.
#[cfg(target_os = "android")]
pub fn policy(dir: &Path) -> Result<Option<Policy>> {
    use std::os::fd::AsRawFd;
    /// How a policy is asked for, in the newer way and in the older one.
    const GET_POLICY_EX: u32 = 0xc009_6616;
    const GET_POLICY: u32 = 0x400c_6615;

    let folder = std::fs::File::open(dir).with_context(|| format!("open {}", dir.display()))?;
    let mut policy = [0u8; 8 + POLICY_BYTES];
    policy[..8].copy_from_slice(&(POLICY_BYTES as u64).to_ne_bytes());
    let asked = unsafe {
        libc::ioctl(
            folder.as_raw_fd(),
            GET_POLICY_EX as libc::Ioctl,
            policy.as_mut_ptr(),
        )
    };
    if asked != 0 {
        let e = std::io::Error::last_os_error();
        if matches!(e.raw_os_error(), Some(libc::ENODATA | libc::EOPNOTSUPP)) {
            return Ok(None);
        }
        // The kernel does not know the newer way of asking: ask in the
        // older one, which only ever answers for the first kind.
        if e.raw_os_error() != Some(libc::ENOTTY) {
            return Err(e).with_context(|| format!("read how {} is encrypted", dir.display()));
        }
        let mut old = [0u8; 12];
        if unsafe {
            libc::ioctl(
                folder.as_raw_fd(),
                GET_POLICY as libc::Ioctl,
                old.as_mut_ptr(),
            )
        } != 0
        {
            let e = std::io::Error::last_os_error();
            if matches!(e.raw_os_error(), Some(libc::ENODATA | libc::EOPNOTSUPP)) {
                return Ok(None);
            }
            return Err(e).with_context(|| format!("read how {} is encrypted", dir.display()));
        }
        return Ok(Some(policy_v1(&old).with_context(|| {
            format!("read how {} is encrypted", dir.display())
        })?));
    }
    Ok(Some(policy_ex(&policy[8..]).with_context(|| {
        format!("read how {} is encrypted", dir.display())
    })?))
}

/// A policy as the kernel's older way of asking gives it: twelve bytes,
/// the version, three bytes of how it encrypts, and the key's name.
fn policy_v1(bytes: &[u8]) -> Result<Policy> {
    if bytes.len() < 12 {
        bail!(
            "a policy of the first kind is twelve bytes, and {} were read",
            bytes.len()
        );
    }
    if bytes[0] != 0 {
        bail!("a policy of version {} is not known here", bytes[0]);
    }
    let mut descriptor = [0u8; DESCRIPTOR_BYTES];
    descriptor.copy_from_slice(&bytes[4..12]);
    Ok(Policy::V1 {
        contents_mode: bytes[1],
        filenames_mode: bytes[2],
        flags: bytes[3],
        descriptor,
    })
}

/// A policy as the kernel's newer way of asking gives it: the version,
/// three bytes of how it encrypts, four reserved, and the key's name.
fn policy_ex(bytes: &[u8]) -> Result<Policy> {
    if bytes.len() < POLICY_BYTES {
        bail!(
            "a policy is {POLICY_BYTES} bytes, and {} were read",
            bytes.len()
        );
    }
    match bytes[0] {
        0 => {
            let mut descriptor = [0u8; DESCRIPTOR_BYTES];
            descriptor.copy_from_slice(&bytes[4..12]);
            Ok(Policy::V1 {
                contents_mode: bytes[1],
                filenames_mode: bytes[2],
                flags: bytes[3],
                descriptor,
            })
        }
        2 => {
            let mut identifier = [0u8; NAME_BYTES];
            identifier.copy_from_slice(&bytes[8..8 + NAME_BYTES]);
            Ok(Policy::V2 {
                contents_mode: bytes[1],
                filenames_mode: bytes[2],
                flags: bytes[3],
                identifier,
            })
        }
        other => bail!("a policy of version {other} is not known here"),
    }
}

/// The name the kernel gives a key for a policy of the first kind: the
/// first eight bytes of the SHA-512 of the SHA-512 of the key, written as
/// sixteen hexadecimal characters. A key the storage hardware holds only
/// keeps its first half the same from one start to the next, so the name
/// is worked out from that half where the key is one of those.
pub fn key_ref(key: &[u8], wrapped: bool) -> [u8; DESCRIPTOR_BYTES] {
    let part = match wrapped {
        true => &key[..key.len() / 2],
        false => key,
    };
    let first = Sha512::digest(part);
    let second = Sha512::digest(first);
    let mut out = [0u8; DESCRIPTOR_BYTES];
    out.copy_from_slice(&second[..DESCRIPTOR_BYTES]);
    out
}

/// The key as the kernel's keyring takes it: a mode the kernel does not
/// use, the key itself, and how long the key is.
fn key_payload(key: &[u8]) -> [u8; 72] {
    let mut payload = [0u8; 72];
    payload[4..4 + KEY_BYTES].copy_from_slice(&key[..KEY_BYTES]);
    payload[68..72].copy_from_slice(&(KEY_BYTES as u32).to_ne_bytes());
    payload
}

/// The keyring calls, as the kernel gives them: the phone's C library
/// carries no add_key or keyctl at all (bionic has neither symbol), so
/// they go through the syscall itself, with the numbers the kernel's
/// own header gives them.
#[cfg(target_os = "android")]
mod keyutils {
    use std::ffi::c_void;
    use std::os::raw::{c_char, c_int, c_long};

    /// The number of a key, as the kernel hands it out.
    pub type KeySerial = i32;
    /// Look for a key by its kind and name.
    pub const KEYCTL_SEARCH: c_int = 10;
    /// The keyring of this program's own session.
    pub const KEY_SPEC_SESSION_KEYRING: KeySerial = -3;

    pub fn add_key(
        type_: *const c_char,
        description: *const c_char,
        payload: *const c_void,
        plen: usize,
        keyring: KeySerial,
    ) -> KeySerial {
        unsafe {
            libc::syscall(
                libc::SYS_add_key,
                type_,
                description,
                payload,
                plen,
                keyring,
            ) as KeySerial
        }
    }

    /// Search `ring` for a key of `kind` named `description`, putting the
    /// number it finds in `dest` (0 to look and not keep).
    pub fn keyctl_search(
        ring: KeySerial,
        kind: *const c_char,
        description: *const c_char,
        dest: KeySerial,
    ) -> c_long {
        unsafe {
            libc::syscall(
                libc::SYS_keyctl,
                KEYCTL_SEARCH,
                ring,
                kind,
                description,
                dest,
            )
        }
    }
}

/// Whether the key a policy of the first kind names is in the keyring
/// the kernel looks in: the kernel itself looks there for such a key, so
/// this is the check for it on a kernel of any age. A search that fails
/// for any other reason reads as the key not being in.
#[cfg(target_os = "android")]
pub fn key_present(descriptor: &[u8; DESCRIPTOR_BYTES]) -> bool {
    let hex = hex::encode(descriptor);
    let kind = std::ffi::CString::new("logon").expect("a word with no terminator in it");
    ["fscrypt", "ext4", "f2fs"].iter().any(|prefix| {
        let Ok(description) = std::ffi::CString::new(format!("{prefix}:{hex}")) else {
            return false;
        };
        let found = keyutils::keyctl_search(
            keyutils::KEY_SPEC_SESSION_KEYRING,
            kind.as_ptr(),
            description.as_ptr(),
            0 as keyutils::KeySerial,
        );
        found >= 0
    })
}

/// The keyring the kernel looks in for a key for a policy of the first
/// kind: the one named `fscrypt` in this program's own session, made
/// where there is none.
#[cfg(target_os = "android")]
fn keyring() -> Result<keyutils::KeySerial> {
    let kind = std::ffi::CString::new("keyring").expect("a word with no terminator in it");
    let name = std::ffi::CString::new("fscrypt").expect("a word with no terminator in it");
    let found = keyutils::keyctl_search(
        keyutils::KEY_SPEC_SESSION_KEYRING,
        kind.as_ptr(),
        name.as_ptr(),
        0 as keyutils::KeySerial,
    );
    if found >= 0 {
        // What the search gives back is a key's number, which is a
        // thirty-two bit value by the kernel's own reckoning.
        return Ok(found as keyutils::KeySerial);
    }
    let made = keyutils::add_key(
        kind.as_ptr(),
        name.as_ptr(),
        std::ptr::null(),
        0,
        keyutils::KEY_SPEC_SESSION_KEYRING,
    );
    if made < 0 {
        return Err(std::io::Error::last_os_error())
            .context("make the keyring the kernel looks in for a key");
    }
    Ok(made)
}

/// Let a key for a policy of the first kind into the filesystem, the way
/// a kernel too old for the newer way takes it: the key is put in the
/// keyring the kernel looks in, under each of the names the kernel may
/// look for, and the name it is known by is given back. The key has to be
/// the whole sixty-four bytes the kernel's own key is.
#[cfg(target_os = "android")]
pub fn add_key_v1(raw: &[u8], wrapped: bool) -> Result<[u8; DESCRIPTOR_BYTES]> {
    if raw.len() != KEY_BYTES {
        bail!(
            "a key for a policy of the first kind is {KEY_BYTES} bytes, and this one is {}",
            raw.len()
        );
    }
    let descriptor = key_ref(raw, wrapped);
    let ring = keyring().context("find the keyring the kernel looks in for a key")?;
    let payload = key_payload(raw);
    let kind = std::ffi::CString::new("logon").expect("a word with no terminator in it");
    for prefix in ["ext4", "f2fs", "fscrypt"] {
        let description =
            std::ffi::CString::new(format!("{prefix}:{}", hex::encode(descriptor)))
                .with_context(|| "name the key for a policy of the first kind".to_string())?;
        let made = keyutils::add_key(
            kind.as_ptr(),
            description.as_ptr(),
            payload.as_ptr() as *const std::ffi::c_void,
            payload.len(),
            ring,
        );
        if made < 0 {
            return Err(std::io::Error::last_os_error()).with_context(|| {
                format!(
                    "let a key into the keyring as {prefix}:{}",
                    hex::encode(descriptor)
                )
            });
        }
    }
    Ok(descriptor)
}

/// Let `raw` into the filesystem mounted at `mount`, for a policy of
/// `version`: the newer way for the second kind, the keyring for the
/// first. The name the kernel knows the key by is given back.
#[cfg(target_os = "android")]
pub fn add_key_for(mount: &Path, raw: &[u8], wrapped: bool, version: u8) -> Result<Vec<u8>> {
    match version {
        // The first kind is reported as version 0 by the older way of
        // asking, and as 1 where the policy itself is read.
        0 | 1 => Ok(add_key_v1(raw, wrapped)?.to_vec()),
        2 => Ok(add_key(mount, raw, wrapped)?.to_vec()),
        other => bail!("a policy of version {other} is not known here"),
    }
}

/// Let `raw` into the filesystem mounted at `mount`, and give the name the
/// kernel knows it by. Every file whose directory names that key can be
/// read from then on.
#[cfg(target_os = "android")]
pub fn add_key(mount: &Path, raw: &[u8], wrapped: bool) -> Result<[u8; NAME_BYTES]> {
    use std::os::fd::AsRawFd;
    /// The request's fixed part, before the key itself.
    const HEADER_BYTES: usize = 80;
    /// The key is named by what the kernel makes of it rather than by
    /// anything this side chooses.
    const BY_IDENTIFIER: u32 = 2;
    /// The key is one only the storage hardware can unwrap.
    const HARDWARE_WRAPPED: u32 = 1;
    const ADD_KEY: u32 = 0xc050_6617;

    let mut arg = vec![0u8; HEADER_BYTES + raw.len()];
    arg[0..4].copy_from_slice(&BY_IDENTIFIER.to_ne_bytes());
    arg[40..44].copy_from_slice(&(raw.len() as u32).to_ne_bytes());
    if wrapped {
        arg[76..80].copy_from_slice(&HARDWARE_WRAPPED.to_ne_bytes());
    }
    arg[HEADER_BYTES..].copy_from_slice(raw);
    let dir = std::fs::File::open(mount).with_context(|| format!("open {}", mount.display()))?;
    if unsafe { libc::ioctl(dir.as_raw_fd(), ADD_KEY as libc::Ioctl, arg.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("let a key into {}", mount.display()));
    }
    let mut name = [0u8; NAME_BYTES];
    name.copy_from_slice(&arg[8..8 + NAME_BYTES]);
    Ok(name)
}

/// Whether the names and contents under `dir` read as they are: it is not
/// encrypted, or the key it is encrypted with is in the kernel. A user's
/// own files read only once that user's key is let in.
#[cfg(target_os = "android")]
pub fn unlocked(dir: &Path) -> Result<bool> {
    use std::os::fd::AsRawFd;
    const GET_KEY_STATUS: u32 = 0xc080_661a;
    /// How the second kind of policy names its key.
    const BY_IDENTIFIER: u32 = 2;
    const PRESENT: u32 = 2;

    let Some(policy) = policy(dir)? else {
        // The folder is not encrypted, or its filesystem was made without
        // the means to encrypt any, as one that holds a partition the
        // phone keeps plain may be.
        return Ok(true);
    };
    match policy {
        Policy::V1 { descriptor, .. } => Ok(key_present(&descriptor)),
        Policy::V2 { identifier, .. } => {
            let folder =
                std::fs::File::open(dir).with_context(|| format!("open {}", dir.display()))?;
            let mut status = [0u8; 128];
            status[..4].copy_from_slice(&BY_IDENTIFIER.to_ne_bytes());
            status[8..8 + NAME_BYTES].copy_from_slice(&identifier);
            if unsafe {
                libc::ioctl(
                    folder.as_raw_fd(),
                    GET_KEY_STATUS as libc::Ioctl,
                    status.as_mut_ptr(),
                )
            } != 0
            {
                return Err(std::io::Error::last_os_error())
                    .with_context(|| format!("ask whether the key for {} is in", dir.display()));
            }
            Ok(u32::from_ne_bytes(status[64..68].try_into().expect("four bytes")) == PRESENT)
        }
    }
}

/// Whether what a phone says about how it encrypts its files means the
/// keys are ones only the storage hardware can unwrap.
pub fn hardware_wrapped(mode: &str) -> bool {
    mode.split(['+', ':']).any(|part| part == "wrappedkey_v0")
}

/// Read the name the phone recorded for a key it let in, to check against
/// the name the kernel works out now.
pub fn recorded_name(path: &Path) -> Result<[u8; NAME_BYTES]> {
    let raw = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    match <[u8; NAME_BYTES]>::try_from(&raw[..]) {
        Ok(name) => Ok(name),
        Err(_) => bail!(
            "{} holds {} bytes, and a key's name is {NAME_BYTES}",
            path.display(),
            raw.len()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_says_whether_the_hardware_holds_the_keys() {
        assert!(hardware_wrapped(
            "aes-256-xts:aes-256-cts:v2+inlinecrypt_optimized+wrappedkey_v0"
        ));
        assert!(!hardware_wrapped("aes-256-xts:aes-256-cts:v2"));
        assert!(!hardware_wrapped(
            "aes-256-xts:aes-256-cts:v2+wrappedkey_v1"
        ));
    }

    #[test]
    fn a_name_is_read_back_only_at_its_own_length() {
        let dir = std::env::temp_dir().join(format!("skyward-fscrypt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("ref");
        std::fs::write(&good, [7u8; NAME_BYTES]).unwrap();
        assert_eq!(recorded_name(&good).unwrap(), [7u8; NAME_BYTES]);
        let short = dir.join("short");
        std::fs::write(&short, [7u8; 8]).unwrap();
        assert!(recorded_name(&short).is_err());
    }

    #[test]
    fn a_policy_of_the_first_kind_is_read_from_the_old_twelve_bytes() {
        let bytes = [0u8, 1, 4, 0, 0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44];
        let Policy::V1 {
            contents_mode,
            filenames_mode,
            flags,
            descriptor,
        } = policy_v1(&bytes).unwrap()
        else {
            panic!("the twelve bytes name a policy of the first kind");
        };
        assert_eq!(
            contents_mode, 1,
            "AES-256-XTS is the contents mode the phone's own patches hardcode"
        );
        assert_eq!(
            filenames_mode, 4,
            "AES-256-CTS is the filenames mode the phone's own patches hardcode"
        );
        assert_eq!(flags, 0);
        assert_eq!(descriptor, [0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44]);
    }

    #[test]
    fn a_policy_of_the_first_kind_is_also_read_from_the_newer_asking() {
        let mut bytes = [0u8; POLICY_BYTES];
        bytes[0] = 0;
        bytes[1] = 1;
        bytes[2] = 4;
        bytes[4..12].copy_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44]);
        let Policy::V1 { descriptor, .. } = policy_ex(&bytes).unwrap() else {
            panic!("the newer asking also names a policy of the first kind");
        };
        assert_eq!(descriptor, [0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44]);
    }

    #[test]
    fn a_policy_of_the_second_kind_is_read_from_the_newer_asking() {
        let mut bytes = [0u8; POLICY_BYTES];
        bytes[0] = 2;
        bytes[1] = 1;
        bytes[2] = 4;
        bytes[8..24].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        let Policy::V2 { identifier, .. } = policy_ex(&bytes).unwrap() else {
            panic!("the newer asking names a policy of the second kind");
        };
        assert_eq!(
            identifier,
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );
    }

    #[test]
    fn a_policy_of_an_unknown_version_is_refused() {
        let mut bytes = [0u8; POLICY_BYTES];
        bytes[0] = 3;
        assert!(policy_ex(&bytes).is_err(), "version 3 is not known here");
        let mut old = [0u8; 12];
        old[0] = 1;
        assert!(
            policy_v1(&old).is_err(),
            "the older asking never answers for version 1"
        );
    }

    #[test]
    fn the_name_of_a_key_is_the_double_hash_of_the_key() {
        // The expected names were worked out with the system's own
        // sha512sum, not with the code under test, so the test checks
        // the code against the system rather than against itself.
        let key: Vec<u8> = (0..64).collect();
        assert_eq!(
            key_ref(&key, false),
            [0x04, 0x33, 0x4e, 0x23, 0x05, 0x7a, 0x6e, 0x2d]
        );
        assert_eq!(
            key_ref(&key, true),
            [0x57, 0x2b, 0x24, 0x8e, 0x70, 0x04, 0x50, 0x51]
        );
    }

    #[test]
    fn the_key_as_the_keyring_takes_it_carries_the_key_whole() {
        let key: Vec<u8> = (0..64).collect();
        let payload = key_payload(&key);
        assert_eq!(payload.len(), 72);
        assert_eq!(
            &payload[0..4],
            &[0, 0, 0, 0],
            "the mode is unused by the kernel"
        );
        assert_eq!(&payload[4..68], key.as_slice());
        assert_eq!(&payload[68..72], &64u32.to_ne_bytes());
    }
}
