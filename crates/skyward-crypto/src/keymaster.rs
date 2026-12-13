//! The phone's key service as the older kind speaks it: the hardware
//! keymaster, reached over the driver for hardware services. The newer
//! kind's key service speaks the same ideas over the other driver; this
//! one speaks them in the older layout, where a run of bytes is handed
//! over as an address and a structure is laid out the way its header
//! lays it out.
//!
//! The service is the one the phone's own key store talks to where the
//! phone keeps its keys in a Trustonic secure world: it is registered
//! under its maker's name, and under the name every phone gives it where
//! it has no maker of its own. The wire format here is taken from the
//! keymaster 4.0 headers the phone's own build generated, not from the
//! newer kind's: a parameter is thirty-two bytes, a note fifty-six, and
//! the methods are numbered in the order the interface declares them.
//!
//! Every run of bytes the far side is handed, empty or not, is written
//! as an address of its own: the layout's own writer writes the data of
//! a run even where there is none of it, so leaving one out would put
//! everything after it out of step. The driver rewrites the pointer a
//! run's frame carries to where it copied the run, so the pointer written
//! here is a placeholder and the address is what matters.

// The calls and answers serve the phone's own driver and the host tests.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use crate::token::Token;
use anyhow::{Context, Result, bail};
use skyward_binder::hidl::{Answer, Message};
/// The module itself is only named where the service is talked to, or
/// where a test checks that a refusal carries the service's own number.
#[cfg(any(target_os = "android", test))]
use skyward_binder::status;
use skyward_binder::status::Fault;

/// The hardware key service, by the name it registers under and the name
/// of the interface it serves.
pub const INTERFACE: &str = "android.hardware.keymaster@4.0::IKeymasterDevice";
/// The instance the phone's own key store reaches for, and the one every
/// phone gives it where it has no maker of its own.
pub const INSTANCE_TRUSTONIC: &str = "trustonic";
pub const INSTANCE_DEFAULT: &str = "default";

/// The methods, numbered in the order the interface declares them.
const GET_HARDWARE_INFO: u32 = 1;
const GET_HMAC_SHARING_PARAMETERS: u32 = 2;
const COMPUTE_SHARED_HMAC: u32 = 3;
#[allow(dead_code)]
const VERIFY_AUTHORIZATION: u32 = 4;
#[allow(dead_code)]
const ADD_RNG_ENTROPY: u32 = 5;
#[allow(dead_code)]
const GENERATE_KEY: u32 = 6;
#[allow(dead_code)]
const IMPORT_KEY: u32 = 7;
#[allow(dead_code)]
const IMPORT_WRAPPED_KEY: u32 = 8;
const GET_KEY_CHARACTERISTICS: u32 = 9;
#[allow(dead_code)]
const EXPORT_KEY: u32 = 10;
#[allow(dead_code)]
const ATTEST_KEY: u32 = 11;
const UPGRADE_KEY: u32 = 12;
const DELETE_KEY: u32 = 13;
#[allow(dead_code)]
const DELETE_ALL_KEYS: u32 = 14;
#[allow(dead_code)]
const DESTROY_ATTESTATION_IDS: u32 = 15;
const BEGIN: u32 = 16;
const UPDATE: u32 = 17;
const FINISH: u32 = 18;
const ABORT: u32 = 19;

/// The key service's way of saying the key was made under an older build
/// of the phone's own firmware and has to be renewed before it will be
/// used. The number is the same in the newer kind's numbering.
pub const KEY_REQUIRES_UPGRADE: i32 = -62;

/// What a key parameter is tagged with. The high bits say which kind of
/// value follows, which is why the numbers look arbitrary; the numbering
/// is the same as the newer kind's.
pub const TAG_PURPOSE: u32 = 0x2000_0001;
pub const TAG_ALGORITHM: u32 = 0x1000_0002;
pub const TAG_KEY_SIZE: u32 = 0x3000_0003;
pub const TAG_BLOCK_MODE: u32 = 0x2000_0004;
pub const TAG_DIGEST: u32 = 0x2000_0005;
pub const TAG_PADDING: u32 = 0x2000_0006;
pub const TAG_MAC_LENGTH: u32 = 0x3000_03eb;
pub const TAG_NONCE: u32 = 0x9000_03e9;
pub const TAG_APPLICATION_ID: u32 = 0x9000_0259;
pub const TAG_USER_SECURE_ID: u32 = 0xa000_01f6;
pub const TAG_NO_AUTH_REQUIRED: u32 = 0x7000_01f7;

/// What a key may be used for.
pub const PURPOSE_ENCRYPT: u32 = 0;
pub const PURPOSE_DECRYPT: u32 = 1;
/// The algorithms, block modes and paddings the decrypt flow names.
pub const ALGORITHM_AES: u32 = 32;
pub const BLOCK_MODE_GCM: u32 = 32;
pub const PADDING_NONE: u32 = 1;

/// How long the nonce of an AES-GCM key is here, and how long its check.
pub const NONCE_BYTES: usize = 12;
pub const MAC_BYTES: usize = 16;

/// The size of a key parameter as the far side lays it out: a tag, four
/// bytes of room before the union, the union itself, and the frame of the
/// run of bytes it may carry.
const PARAM_BYTES: usize = 32;
/// Where the run of bytes' frame sits in a parameter, and where the
/// signature's frame sits in a note and in the note a second service
/// writes for the first.
const PARAM_BLOB: u64 = 16;
const TOKEN_MAC: u64 = 40;
/// Where the frame of the parameters a second service verified sits in
/// the note it writes.
const VERIFICATION_PARAMS: u64 = 16;
/// The size of a note, and of the note a second service writes.
const TOKEN_BYTES: usize = 56;

/// What a key parameter's value is.
pub enum Value<'a> {
    /// An enumeration: a purpose, an algorithm, a block mode, a padding,
    /// a digest, and the like.
    Enum(u32),
    /// A 32-bit number.
    Integer(u32),
    /// A 64-bit number, or a date.
    Long(u64),
    /// A run of bytes: a nonce, an application id, and the like.
    Blob(&'a [u8]),
}

/// A key parameter as the key service is given it.
pub struct Param<'a> {
    pub tag: u32,
    pub value: Value<'a>,
}

/// A key parameter as the key service gave it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    Enum(u32),
    Integer(u32),
    Long(u64),
    Bool(bool),
    Blob(Vec<u8>),
}

/// What the phone says about its key hardware.
pub struct Hardware {
    pub version: u32,
    pub security_level: u32,
    pub name: String,
    pub author: String,
}

/// One line saying what the key service answered when it was reached:
/// which instance it is, what it says it is, and whether the services
/// agreed a key between them. Pure, so the host tests can check it.
fn opened(instance: &str, hardware: &Result<Hardware>, hmac: bool) -> String {
    let agreed = if hmac { "agreed" } else { "did not agree" };
    match hardware {
        Ok(h) => format!(
            "the key service answers as keymaster 4.0 ({}): version {}, security level {}, name {}, author {}; the services {} a key",
            instance, h.version, h.security_level, h.name, h.author, agreed
        ),
        Err(e) => format!(
            "the key service (keymaster 4.0, {}) does not answer: {e:#}; the services {} a key",
            instance, agreed
        ),
    }
}

/// What the key service says a key may be used for: what it holds, and
/// what holds it in hardware rather than in software.
pub struct Characteristics {
    pub software: Vec<(u32, Read)>,
    pub hardware: Vec<(u32, Read)>,
}

/// What the key service says a key may be used for, as the newer kind's
/// reading of it does: each entry is a tag and the number or length that
/// came with it.
pub fn authorizations(of: &Characteristics) -> Vec<(i32, i64)> {
    let mut out = Vec::new();
    for (tag, value) in of.software.iter().chain(of.hardware.iter()) {
        let value = match value {
            Read::Enum(v) | Read::Integer(v) => *v as i64,
            Read::Long(v) => *v as i64,
            Read::Bool(v) => *v as i64,
            Read::Blob(v) => v.len() as i64,
        };
        out.push((*tag as i32, value));
    }
    out
}

/// The key service's refusal of a call, by the number it gives it. The
/// name is what the number means, where it is one this program knows.
fn refused(error: i32) -> Result<()> {
    match error {
        0 => Ok(()),
        code => Err(Fault::Service {
            code,
            said: error_name(code).to_string(),
        }
        .into()),
    }
}

/// What a refusal's number means, where it is one of the numbers the
/// interface gives. A number not here is still a refusal, under its own
/// number alone.
fn error_name(code: i32) -> &'static str {
    match code {
        -2 => "a purpose the key service does not support",
        -3 => "a purpose the key may not be used for",
        -4 => "an algorithm the key service does not support",
        -5 => "an algorithm the key may not be used with",
        -6 => "a key size the key service does not support",
        -7 => "a block mode the key service does not support",
        -8 => "a block mode the key may not be used with",
        -9 => "a check length the key service does not support",
        -10 => "a padding the key service does not support",
        -11 => "a padding the key may not be used with",
        -12 => "a digest the key service does not support",
        -13 => "a digest the key may not be used with",
        -21 => "an input of the wrong length",
        -26 => "a key whose user has not answered their screen lock",
        -28 => "an operation the key service does not hold",
        -30 => "a check that did not come out",
        -33 => "a key the key service cannot read",
        -38 => "an argument the key service would not take",
        -39 => "a tag the key service does not support",
        -40 => "a tag the key service would not take",
        -45 => "secure hardware the key service may not reach",
        -46 => "an operation that was dropped",
        -48 => "secure hardware that is busy",
        -49 => "secure hardware that did not answer",
        -51 => "a nonce that was not given",
        -52 => "a nonce the key service would not take",
        -53 => "a check length that was not given",
        -55 => "a nonce the caller may not give",
        -57 => "a check length the key service would not take",
        -62 => "a key made under an older build of the phone's firmware",
        -64 => "a key service that is not set up",
        -72 => "a phone that is locked",
        -100 => "something the key service does not do",
        -101 => "a key service of the wrong version",
        -1000 => "an error the key service does not name",
        _ => "an error the key service numbers but this program does not name",
    }
}

/// A run of key parameters, as the key service is given them: a frame
/// saying where they are and how many there are, the parameters
/// themselves, and the run of bytes of each one that carries one, inside
/// the parameters at the place its frame sits.
fn write_params(call: &mut Message, params: &[Param]) {
    let mut array = Vec::with_capacity(params.len() * PARAM_BYTES);
    for param in params.iter() {
        array.extend_from_slice(&param.tag.to_le_bytes());
        array.extend_from_slice(&[0; 4]);
        match &param.value {
            Value::Enum(v) | Value::Integer(v) => {
                array.extend_from_slice(&v.to_le_bytes());
                array.extend_from_slice(&[0; 4]);
            }
            Value::Long(v) => array.extend_from_slice(&v.to_le_bytes()),
            Value::Blob(_) => array.extend_from_slice(&[0; 8]),
        }
        // The run of bytes' frame: where it is, how long it is, and
        // whether whoever holds it frees it. Where it is is a
        // placeholder; the driver rewrites it to where it copied the run.
        match &param.value {
            Value::Blob(b) => {
                array.extend_from_slice(&0u64.to_le_bytes());
                array.extend_from_slice(&(b.len() as u32).to_le_bytes());
                array.extend_from_slice(&0u32.to_le_bytes());
            }
            _ => {
                array.extend_from_slice(&0u64.to_le_bytes());
                array.extend_from_slice(&0u32.to_le_bytes());
                array.extend_from_slice(&0u32.to_le_bytes());
            }
        }
    }
    let mut frame = Vec::with_capacity(16);
    frame.extend_from_slice(&0u64.to_le_bytes());
    frame.extend_from_slice(&(params.len() as u32).to_le_bytes());
    frame.extend_from_slice(&0u32.to_le_bytes());
    let frame_at = call.buffer(&frame);
    let array_at = call.inside(&array, frame_at, 0);
    // A run of bytes for every parameter, in the order they sit, even
    // where a parameter carries none of it: the far side's reader reads
    // one run per parameter — its `readEmbeddedFromParcel` runs for
    // every parameter, scalar or not, and reads the run's frame even
    // where the run is empty — so leaving one out puts everything
    // after it out of step, and the reader takes the next run it finds
    // (the application id, sixty-four bytes) for an empty one. That is
    // the `"Buffer length 64 does not match expected size 0"` the
    // key service logged, and the `-22` the driver answered BEGIN with.
    for (index, param) in params.iter().enumerate() {
        match &param.value {
            Value::Blob(b) => {
                call.inside(b, array_at, index as u64 * PARAM_BYTES as u64 + PARAM_BLOB);
            }
            _ => {
                call.inside(
                    &[],
                    array_at,
                    index as u64 * PARAM_BYTES as u64 + PARAM_BLOB,
                );
            }
        }
    }
}

/// A run of bytes as the key service gave it back: its frame, then the
/// bytes themselves.
fn read_bytes(read: &mut Answer) -> Result<Vec<u8>> {
    let frame = read
        .pointed()
        .context("read the frame of a run of bytes the key service gave")?;
    read_inline_bytes(read, frame)
}

/// A run of bytes as the key service gave it back, from the frame the
/// reply already carries: the bytes themselves, which sit in the address
/// after the frame.
fn read_inline_bytes(read: &mut Answer, frame: &[u8]) -> Result<Vec<u8>> {
    if frame.len() < 16 {
        bail!(
            "the key service gave a frame of {} bytes for a run of bytes",
            frame.len()
        );
    }
    let size = u32::from_le_bytes(frame[8..12].try_into().expect("four bytes")) as usize;
    if size == 0 {
        let _ = read
            .pointed()
            .context("read the run of bytes the key service gave")?;
        return Ok(Vec::new());
    }
    Ok(read
        .pointed()
        .context("read a run of bytes the key service gave")?
        .to_vec())
}

/// A run of key parameters as the key service gave them back, from the
/// frame the reply carries: the parameters themselves, then a run of
/// bytes for each one — even where a parameter carries none of it, the
/// far side wrote one for it, so one is read for it, or everything
/// after it is out of step.
fn read_params(read: &mut Answer, frame: &[u8]) -> Result<Vec<(u32, Read)>> {
    if frame.len() < 16 {
        bail!(
            "the key service gave a frame of {} bytes for its parameters",
            frame.len()
        );
    }
    let count = u32::from_le_bytes(frame[8..12].try_into().expect("four bytes")) as usize;
    let array = read
        .pointed()
        .context("read the parameters the key service gave")?;
    if array.len() < count * PARAM_BYTES {
        bail!(
            "the key service gave {} parameters in {} bytes",
            count,
            array.len()
        );
    }
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let at = index * PARAM_BYTES;
        let element = &array[at..at + PARAM_BYTES];
        let tag = u32::from_le_bytes(element[0..4].try_into().expect("four bytes"));
        let value = match tag & 0xf000_0000 {
            0x1000_0000 | 0x2000_0000 => {
                let v = Read::Enum(u32::from_le_bytes(
                    element[8..12].try_into().expect("four bytes"),
                ));
                let _ = read
                    .pointed()
                    .context("read a run of bytes the key service gave")?;
                v
            }
            0x3000_0000 | 0x4000_0000 => {
                let v = Read::Integer(u32::from_le_bytes(
                    element[8..12].try_into().expect("four bytes"),
                ));
                let _ = read
                    .pointed()
                    .context("read a run of bytes the key service gave")?;
                v
            }
            0x5000_0000 | 0x6000_0000 | 0xa000_0000 => {
                let v = Read::Long(u64::from_le_bytes(
                    element[8..16].try_into().expect("eight bytes"),
                ));
                let _ = read
                    .pointed()
                    .context("read a run of bytes the key service gave")?;
                v
            }
            0x7000_0000 => {
                let v = Read::Bool(element[8] != 0);
                let _ = read
                    .pointed()
                    .context("read a run of bytes the key service gave")?;
                v
            }
            0x8000_0000 | 0x9000_0000 => {
                let size =
                    u32::from_le_bytes(element[24..28].try_into().expect("four bytes")) as usize;
                if size == 0 {
                    let _ = read
                        .pointed()
                        .context("read a run of bytes the key service gave")?;
                    Read::Blob(Vec::new())
                } else {
                    Read::Blob(
                        read.pointed()
                            .context("read a run of bytes the key service gave")?
                            .to_vec(),
                    )
                }
            }
            _ => bail!(
                "the key service gave a parameter tagged {tag:#x}, whose kind is not known here"
            ),
        };
        out.push((tag, value));
    }
    Ok(out)
}

/// A name as the key service gave it back: its frame, then the name
/// itself, without the terminator the count leaves in.
fn read_string(read: &mut Answer) -> Result<String> {
    let raw = read_bytes(read).context("read a name the key service gave")?;
    Ok(String::from_utf8_lossy(&raw[..raw.len().saturating_sub(1)]).into_owned())
}

/// The note the secure world wrote when the user answered their screen
/// lock, as the key service is given it: the fields in the order its
/// header lays them out, and the signature as a run of bytes after them.
fn token(call: &mut Message, note: &Token) {
    let mut at = Vec::with_capacity(TOKEN_BYTES);
    at.extend_from_slice(&(note.challenge as u64).to_le_bytes());
    at.extend_from_slice(&(note.user as u64).to_le_bytes());
    at.extend_from_slice(&(note.authenticator as u64).to_le_bytes());
    at.extend_from_slice(&(note.kind as u32).to_le_bytes());
    at.extend_from_slice(&[0; 4]);
    at.extend_from_slice(&(note.when as u64).to_le_bytes());
    at.extend_from_slice(&0u64.to_le_bytes());
    at.extend_from_slice(&(note.mac.len() as u32).to_le_bytes());
    at.extend_from_slice(&0u32.to_le_bytes());
    let token_at = call.buffer(&at);
    call.inside(&note.mac, token_at, TOKEN_MAC);
}

/// No note: a note of nothing, which a key that is not guarded by a
/// screen lock takes.
fn no_token(call: &mut Message) {
    let token_at = call.buffer(&[0; TOKEN_BYTES]);
    call.inside(&[], token_at, TOKEN_MAC);
}

/// The note a second service writes for the first, which this program
/// never gives one of: a note of nothing.
fn no_verification(call: &mut Message) {
    let token_at = call.buffer(&[0; TOKEN_BYTES]);
    call.inside(&[], token_at, VERIFICATION_PARAMS);
    call.inside(&[], token_at, TOKEN_MAC);
}

/// What the key service says a key may be used for, and the key the
/// hardware holds it under, from the reply the service gave.
fn characteristics_of(read: &mut Answer) -> Result<Characteristics> {
    let frame = read
        .pointed()
        .context("read the frame of what the key service said about the key")?;
    if frame.len() < 32 {
        bail!(
            "the key service said about the key in {} bytes",
            frame.len()
        );
    }
    let software =
        read_params(read, &frame[0..16]).context("read what the phone holds about the key")?;
    let hardware =
        read_params(read, &frame[16..32]).context("read what the hardware holds about the key")?;
    Ok(Characteristics { software, hardware })
}

/// The phone's key service, as this program talks to it.
#[cfg(target_os = "android")]
pub struct Keymaster<'a> {
    device: skyward_binder::driver::Handle<'a>,
    /// Whether the key services have agreed a key between them, which
    /// the phone's own key store does once when it first reaches the
    /// service. A failure there is not fatal to unwrapping a key, so it
    /// is recorded here rather than refused.
    hmac: bool,
}

#[cfg(target_os = "android")]
impl<'a> Keymaster<'a> {
    /// Reach the running key service, or say that none is. The maker's
    /// own instance is taken first, and the one every phone gives it
    /// where it has no maker of its own.
    pub fn open(hardware: &'a skyward_binder::driver::Binder) -> Result<Keymaster<'a>> {
        use skyward_binder::hidl;
        let not_running = |name: &str| {
            format!("{name} is not running; the phone's key service has to be started first")
        };
        let mut device = None;
        let mut instance = INSTANCE_DEFAULT;
        for found in [INSTANCE_TRUSTONIC, INSTANCE_DEFAULT] {
            if let Ok(Some(handle)) = hidl::find(hardware, INTERFACE, found) {
                device = Some(handle);
                instance = found;
                break;
            }
        }
        let device = device.with_context(|| not_running(INTERFACE))?;
        let mut service = Keymaster {
            device,
            hmac: false,
        };
        // Whether the services agreed their key, and where not, why:
        // a note from the credential service is checked against that
        // key, so a silent failure here would surface only as a right
        // credential refused further on.
        service.hmac = match service.agree_hmac() {
            Ok(()) => true,
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!(
                    "the key services did not agree a key: {e:#}"
                ));
                false
            }
        };
        // Say what the key service answers, so the log names whether it
        // answers at all: a service that is registered but answers none
        // of its calls fails every decryption with the driver refusing
        // the call, and only this line tells that apart from a key it
        // will not unwrap. Best-effort: a log that cannot be written
        // must not keep the key service from being reached.
        let _ = skyward_sys::kmsg(&opened(instance, &service.hardware(), service.hmac));
        Ok(service)
    }

    /// Whether the key services agreed a key between them when the
    /// service was reached.
    pub fn hmac_agreed(&self) -> bool {
        self.hmac
    }

    /// What the service says it serves. This changes nothing and takes
    /// no key, so it is what to call to see that the service answers.
    pub fn serves(&self) -> Result<String> {
        skyward_binder::hidl::describes(&self.device)
    }

    pub fn hardware(&self) -> Result<Hardware> {
        let reply = self
            .device
            .transact(GET_HARDWARE_INFO, &Message::call(INTERFACE))
            .context("ask the key service about itself")?;
        let mut read = Answer::new(reply.bytes());
        read.status().context("ask the key service about itself")?;
        // Keymaster 4.0's getHardwareInfo answers (securityLevel, name,
        // author) — no error code and no version. Reading an error and
        // a version first took the security level (1, trusted
        // environment) for "error 1" and reported a service that was
        // answering fine as not answering at all.
        let version = 4;
        let security_level = read
            .u32()
            .context("read which level of hardware the key service runs on")?;
        let name = read_string(&mut read).context("read the name of the key service")?;
        let author = read_string(&mut read).context("read who made the key service")?;
        Ok(Hardware {
            version,
            security_level,
            name,
            author,
        })
    }

    /// The key the services agree between them, from the sharing
    /// parameters of this one alone, as the phone's own key store does
    /// once. The key is not kept here: it is only used between the
    /// services themselves, and nothing the decrypt flow does needs it.
    fn agree_hmac(&self) -> Result<()> {
        let reply = self
            .device
            .transact(GET_HMAC_SHARING_PARAMETERS, &Message::call(INTERFACE))
            .context("ask the key service for its sharing parameters")?;
        let mut read = Answer::new(reply.bytes());
        read.status()
            .context("ask the key service for its sharing parameters")?;
        refused(
            read.i32()
                .context("read whether the key service gave its sharing parameters")?,
        )
        .context("ask the key service for its sharing parameters")?;
        let sharing = read
            .pointed()
            .context("read the sharing parameters the key service gave")?;
        if sharing.len() < 48 {
            bail!(
                "the key service gave sharing parameters of {} bytes",
                sharing.len()
            );
        }
        let seed = read_inline_bytes(&mut read, &sharing[0..16])
            .context("read the seed the key service gave")?;
        let mut nonce = [0u8; 32];
        nonce.copy_from_slice(&sharing[16..48]);
        let mut call = Message::call(INTERFACE);
        let mut array = Vec::with_capacity(48);
        array.extend_from_slice(&0u64.to_le_bytes());
        array.extend_from_slice(&(seed.len() as u32).to_le_bytes());
        array.extend_from_slice(&0u32.to_le_bytes());
        array.extend_from_slice(&nonce);
        let mut frame = Vec::with_capacity(16);
        frame.extend_from_slice(&0u64.to_le_bytes());
        frame.extend_from_slice(&1u32.to_le_bytes());
        frame.extend_from_slice(&0u32.to_le_bytes());
        let frame_at = call.buffer(&frame);
        let array_at = call.inside(&array, frame_at, 0);
        call.inside(&seed, array_at, 0);
        let reply = self
            .device
            .transact(COMPUTE_SHARED_HMAC, &call)
            .context("have the key service agree a key with itself")?;
        let mut read = Answer::new(reply.bytes());
        read.status()
            .context("have the key service agree a key with itself")?;
        refused(
            read.i32()
                .context("read whether the key service agreed a key")?,
        )
        .context("have the key service agree a key with itself")?;
        let shared = read_bytes(&mut read).context("read the key the services agreed")?;
        if shared.len() != 32 {
            bail!("the services agreed a key of {} bytes", shared.len());
        }
        Ok(())
    }

    /// What the key service says a key may be used for: each entry is a
    /// tag and the number or length that came with it.
    pub fn authorizations(&self, key_blob: &[u8], app_id: &[u8]) -> Result<Vec<(i32, i64)>> {
        Ok(authorizations(&self.characteristics(key_blob, app_id)?))
    }

    /// What the key service says a key may be used for, whole.
    pub fn characteristics(&self, key_blob: &[u8], app_id: &[u8]) -> Result<Characteristics> {
        let mut call = Message::call(INTERFACE);
        call.bytes(key_blob);
        call.bytes(app_id);
        call.bytes(&[]);
        let reply = self
            .device
            .transact(GET_KEY_CHARACTERISTICS, &call)
            .context("ask what the key may be used for")?;
        let mut read = Answer::new(reply.bytes());
        read.status().context("ask what the key may be used for")?;
        refused(
            read.i32()
                .context("read whether the key service answered what the key may be used for")?,
        )
        .context("ask what the key may be used for")?;
        characteristics_of(&mut read).context("read what the key may be used for")
    }

    /// Undo an AES-GCM encryption the key service did with `key_blob`.
    /// The service only hands back the plaintext when `app_id` is the
    /// one the key was made for, so a wrong secret fails here rather than
    /// yielding something that looks like a key. A key guarded by a
    /// screen lock takes the note the secure world wrote when it was
    /// answered.
    pub fn gcm_decrypt(
        &self,
        key_blob: &[u8],
        app_id: &[u8],
        nonce: &[u8],
        body: &[u8],
        note: Option<&Token>,
    ) -> Result<Vec<u8>> {
        let operation = match self.begin(PURPOSE_DECRYPT, key_blob, app_id, nonce, note) {
            Ok(operation) => operation,
            Err(e) if status::refused_with(&e) == Some(KEY_REQUIRES_UPGRADE) => {
                // The phone's firmware has moved on since this key was
                // made. Renewing it gives a key for the firmware running
                // now; the one on disk is left as it is, so nothing of the
                // phone's own is changed by reading it here. The renewal
                // is asked for with no parameters: the service fills in
                // the version of the firmware running now itself, as the
                // phone's own key store asks it to.
                let renewed = self
                    .upgrade(key_blob, |call| write_params(call, &[]))
                    .context("renew the key for the firmware running now")?;
                self.begin(PURPOSE_DECRYPT, &renewed, app_id, nonce, note)?
            }
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        let mut rest = body;
        while !rest.is_empty() {
            let (piece, consumed) = self.update(operation, rest)?;
            out.extend_from_slice(&piece);
            if consumed == 0 {
                bail!(
                    "the key service took none of the {} bytes it was fed",
                    rest.len()
                );
            }
            if consumed as usize > rest.len() {
                bail!(
                    "the key service says it took {} of the {} bytes it was fed",
                    consumed,
                    rest.len()
                );
            }
            rest = &rest[consumed as usize..];
        }
        out.extend_from_slice(&self.finish(operation)?);
        Ok(out)
    }

    /// What the key service has to be told to use an AES-GCM key: how it
    /// is used, how long its tag is, what it is bound to, and the nonce it
    /// was encrypted under.
    ///
    /// What a key is bound to is named only where there is something: the
    /// secure world folds the binding into the key it unwraps the key blob
    /// with, and a binding to nothing named is not the same to it as none
    /// named at all, so naming an empty one leaves it unable to unwrap a
    /// key that was made bound to nothing.
    fn gcm_params(call: &mut Message, app_id: &[u8], nonce: &[u8]) {
        let mut params = vec![
            Param {
                tag: TAG_BLOCK_MODE,
                value: Value::Enum(BLOCK_MODE_GCM),
            },
            Param {
                tag: TAG_PADDING,
                value: Value::Enum(PADDING_NONE),
            },
            Param {
                tag: TAG_MAC_LENGTH,
                value: Value::Integer(128),
            },
        ];
        if !app_id.is_empty() {
            params.push(Param {
                tag: TAG_APPLICATION_ID,
                value: Value::Blob(app_id),
            });
        }
        params.push(Param {
            tag: TAG_NONCE,
            value: Value::Blob(nonce),
        });
        params.push(Param {
            tag: TAG_PURPOSE,
            value: Value::Enum(PURPOSE_DECRYPT),
        });
        write_params(call, &params);
    }

    /// Open a decryption with the key service and keep hold of its
    /// number.
    fn begin(
        &self,
        purpose: u32,
        key_blob: &[u8],
        app_id: &[u8],
        nonce: &[u8],
        note: Option<&Token>,
    ) -> Result<u64> {
        let mut call = Message::call(INTERFACE);
        call.u32(purpose);
        call.bytes(key_blob);
        Self::gcm_params(&mut call, app_id, nonce);
        match note {
            Some(note) => token(&mut call, note),
            None => no_token(&mut call),
        }
        let reply = self
            .device
            .transact(BEGIN, &call)
            .context("start a decryption")?;
        let mut read = Answer::new(reply.bytes());
        read.status().context("start a decryption")?;
        refused(
            read.i32()
                .context("read whether the key service started the decryption")?,
        )
        .context("start a decryption")?;
        let frame = read
            .pointed()
            .context("read the frame of the parameters the decryption came back with")?;
        let _ = read_params(&mut read, frame)
            .context("read the parameters the decryption came back with")?;
        read.u64()
            .context("read the decryption the key service opened")
    }

    /// A key for the firmware running now, from one made under an older
    /// build. What it is bound to has to be given again, as `params`
    /// write it, or the service cannot tell it is the right key.
    fn upgrade(&self, key_blob: &[u8], params: impl FnOnce(&mut Message)) -> Result<Vec<u8>> {
        let mut call = Message::call(INTERFACE);
        call.bytes(key_blob);
        params(&mut call);
        let reply = self
            .device
            .transact(UPGRADE_KEY, &call)
            .context("renew the key")?;
        let mut read = Answer::new(reply.bytes());
        read.status().context("renew the key")?;
        refused(
            read.i32()
                .context("read whether the key service renewed the key")?,
        )
        .context("renew the key")?;
        read_bytes(&mut read).context("read the renewed key")
    }

    fn update(&self, operation: u64, input: &[u8]) -> Result<(Vec<u8>, u32)> {
        let mut call = Message::call(INTERFACE);
        call.u64(operation);
        write_params(&mut call, &[]);
        call.bytes(input);
        no_token(&mut call);
        no_verification(&mut call);
        let reply = self
            .device
            .transact(UPDATE, &call)
            .context("feed the decryption")?;
        let mut read = Answer::new(reply.bytes());
        read.status().context("feed the decryption")?;
        refused(
            read.i32()
                .context("read whether the key service took the decryption's input")?,
        )
        .context("feed the decryption")?;
        // What the service gives back for an update, in the order its
        // interface lays them out: how much of the input it took, the
        // parameters it came back with, and what it gave back. How much
        // it took is a plain number, not a run of bytes, so it sits
        // before the parameters' frame; reading the output first would
        // take that number for an address.
        let consumed = read
            .u32()
            .context("read how much of the decryption's input the key service took")?;
        let frame = read
            .pointed()
            .context("read the frame of the parameters the decryption came back with")?;
        let _ = read_params(&mut read, frame)
            .context("read the parameters the decryption came back with")?;
        let out = read_bytes(&mut read).context("read what the decryption gave back")?;
        Ok((out, consumed))
    }

    fn finish(&self, operation: u64) -> Result<Vec<u8>> {
        let mut call = Message::call(INTERFACE);
        call.u64(operation);
        write_params(&mut call, &[]);
        call.bytes(&[]);
        call.bytes(&[]);
        no_token(&mut call);
        no_verification(&mut call);
        let reply = self
            .device
            .transact(FINISH, &call)
            .context("close the decryption")?;
        let mut read = Answer::new(reply.bytes());
        read.status().context("close the decryption")?;
        refused(
            read.i32()
                .context("read whether the key service closed the decryption")?,
        )
        .context("close the decryption, which is where a wrong key is refused")?;
        // What the service gives back for a finish, in the order its
        // interface lays them out: the parameters it ended with, then
        // what it ended with. The parameters come first even where there
        // are none of them — their frame and array are still written —
        // so reading the output first would take their frame for its own.
        let frame = read
            .pointed()
            .context("read the frame of the parameters the decryption ended with")?;
        let _ = read_params(&mut read, frame)
            .context("read the parameters the decryption ended with")?;
        read_bytes(&mut read).context("read what the decryption ended with")
    }

    fn abort(&self, operation: u64) -> Result<()> {
        let mut call = Message::call(INTERFACE);
        call.u64(operation);
        let reply = self
            .device
            .transact(ABORT, &call)
            .context("drop the decryption")?;
        let mut read = Answer::new(reply.bytes());
        read.status().context("drop the decryption")?;
        refused(
            read.i32()
                .context("read whether the key service dropped the decryption")?,
        )
        .context("drop the decryption")
    }

    /// Whether the secure world will unwrap the key at all: a decryption
    /// is opened on it under a nonce of nothing and dropped again, which
    /// reads nothing and changes nothing. It tells a key the secure world
    /// cannot unwrap, as one made under another build or bound to
    /// something not given back to it is, apart from one that merely
    /// decrypts to nothing.
    pub fn usable(&self, key_blob: &[u8], app_id: &[u8]) -> Result<()> {
        let operation = self.begin(PURPOSE_DECRYPT, key_blob, app_id, &[0; NONCE_BYTES], None)?;
        self.abort(operation)
    }

    /// Take the key out of the secure world's keeping.
    pub fn delete_key(&self, key_blob: &[u8]) -> Result<()> {
        let mut call = Message::call(INTERFACE);
        call.bytes(key_blob);
        let reply = self
            .device
            .transact(DELETE_KEY, &call)
            .context("take the key out of the secure world's keeping")?;
        let mut read = Answer::new(reply.bytes());
        read.status()
            .context("take the key out of the secure world's keeping")?;
        refused(
            read.i32()
                .context("read whether the key service took the key out")?,
        )
        .context("take the key out of the secure world's keeping")
    }

    /// The operations the decrypt flow does not need, which are refused
    /// here rather than answered with nothing: making a key, bringing one
    /// in, taking one out, and proving one, which belong to the phone's
    /// own key store and not to a recovery opening what it already holds.
    pub fn generate_key(&self) -> Result<()> {
        bail!("making a key is not part of opening the data partition")
    }

    pub fn import_key(&self) -> Result<()> {
        bail!("bringing a key in is not part of opening the data partition")
    }

    pub fn export_key(&self) -> Result<()> {
        bail!("taking a key out is not part of opening the data partition")
    }

    pub fn attest_key(&self) -> Result<()> {
        bail!("proving a key is not part of opening the data partition")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skyward_binder::parcel::Payload;

    /// The mark the driver carries an address by, as the binder's own
    /// layout gives it: the same mark the calls are written with.
    const ADDRESS: u32 = u32::from_be_bytes([b'p', b't', b'*', 0x85]);

    /// A reply as the driver delivers one: the values, and each address
    /// among them pointing at bytes kept here.
    struct Reply {
        data: Vec<u8>,
        #[allow(dead_code)]
        held: Vec<Box<[u8]>>,
    }

    impl Reply {
        fn new() -> Reply {
            Reply {
                data: Vec::new(),
                held: Vec::new(),
            }
        }

        fn i32(&mut self, v: i32) {
            self.data.extend_from_slice(&v.to_le_bytes());
        }

        fn u32(&mut self, v: u32) {
            self.data.extend_from_slice(&v.to_le_bytes());
        }

        fn u64(&mut self, v: u64) {
            self.data.extend_from_slice(&v.to_le_bytes());
        }

        /// An address among the values, pointing at `bytes`, which are
        /// kept here until the reply is read.
        fn pointed(&mut self, bytes: &[u8]) {
            let kept = bytes.to_vec().into_boxed_slice();
            let at = kept.as_ptr() as u64;
            let length = kept.len() as u64;
            self.held.push(kept);
            self.data.extend_from_slice(&ADDRESS.to_le_bytes());
            self.data.extend_from_slice(&0u32.to_le_bytes());
            self.data.extend_from_slice(&at.to_le_bytes());
            self.data.extend_from_slice(&length.to_le_bytes());
            self.data.extend_from_slice(&0u64.to_le_bytes());
            self.data.extend_from_slice(&0u64.to_le_bytes());
        }

        /// A run of bytes as the service gives one back: its frame, then
        /// the bytes themselves.
        fn bytes(&mut self, value: &[u8]) {
            let mut frame = Vec::with_capacity(16);
            frame.extend_from_slice(&0u64.to_le_bytes());
            frame.extend_from_slice(&(value.len() as u32).to_le_bytes());
            frame.extend_from_slice(&0u32.to_le_bytes());
            self.pointed(&frame);
            self.pointed(value);
        }
    }

    /// The addresses a written call carries, in the order they sit: the
    /// flags, the parent they sit inside, the parent's place they point
    /// at, and the bytes they point at.
    fn written(m: &Message) -> Vec<(u32, u64, u64, Vec<u8>)> {
        m.addresses()
            .iter()
            .map(|at| {
                let raw = &m.values()[*at as usize..*at as usize + 40];
                let flags = u32::from_le_bytes(raw[4..8].try_into().unwrap());
                let parent = u64::from_le_bytes(raw[24..32].try_into().unwrap());
                let offset = u64::from_le_bytes(raw[32..40].try_into().unwrap());
                let points = u64::from_le_bytes(raw[8..16].try_into().unwrap());
                let length = u64::from_le_bytes(raw[16..24].try_into().unwrap()) as usize;
                let bytes =
                    unsafe { std::slice::from_raw_parts(points as *const u8, length) }.to_vec();
                (flags, parent, offset, bytes)
            })
            .collect()
    }

    /// A note as the secure world writes one.
    fn note() -> Token {
        Token {
            challenge: 7,
            user: 0x253c_22c3_acbb_a741,
            authenticator: 9,
            kind: 1,
            when: 1_700_000_000,
            mac: vec![0xAB; 32],
        }
    }

    #[test]
    fn a_decryption_is_opened_with_the_purpose_the_key_and_its_binding() {
        let mut call = Message::call(INTERFACE);
        call.u32(PURPOSE_DECRYPT);
        call.bytes(&[7; 64]);
        let params = [
            Param {
                tag: TAG_BLOCK_MODE,
                value: Value::Enum(BLOCK_MODE_GCM),
            },
            Param {
                tag: TAG_PADDING,
                value: Value::Enum(PADDING_NONE),
            },
            Param {
                tag: TAG_MAC_LENGTH,
                value: Value::Integer(128),
            },
            Param {
                tag: TAG_APPLICATION_ID,
                value: Value::Blob(&[1; 64]),
            },
            Param {
                tag: TAG_NONCE,
                value: Value::Blob(&[2; NONCE_BYTES]),
            },
            Param {
                tag: TAG_PURPOSE,
                value: Value::Enum(PURPOSE_DECRYPT),
            },
        ];
        write_params(&mut call, &params);
        no_token(&mut call);
        let parts = written(&call);
        // The key blob, the parameters, and the note: a frame and its
        // bytes for the blob, a frame and an array for the parameters with
        // a run inside it for EVERY parameter — even one that carries
        // none of it, because the far side reads one per parameter — and
        // a buffer for the note with a run for its empty signature.
        assert_eq!(
            parts.len(),
            2 + 2 + 6 + 2,
            "blob, parameters, note, and their runs"
        );
        let array = &parts[3].3;
        assert_eq!(
            array.len(),
            6 * PARAM_BYTES,
            "six parameters of thirty-two bytes"
        );
        for (index, param) in params.iter().enumerate() {
            let at = index * PARAM_BYTES;
            assert_eq!(
                u32::from_le_bytes(array[at..at + 4].try_into().unwrap()),
                param.tag,
                "parameter {index} is tagged"
            );
            match &param.value {
                Value::Enum(v) => assert_eq!(
                    u32::from_le_bytes(array[at + 8..at + 12].try_into().unwrap()),
                    *v
                ),
                Value::Integer(v) => assert_eq!(
                    u32::from_le_bytes(array[at + 8..at + 12].try_into().unwrap()),
                    *v
                ),
                Value::Blob(b) => assert_eq!(
                    u32::from_le_bytes(array[at + 24..at + 28].try_into().unwrap()),
                    b.len() as u32
                ),
                Value::Long(_) => unreachable!(),
            }
        }
        // The runs inside the parameters sit at the place their frame
        // sits in the parameter: sixteen bytes into it. Every parameter
        // has one, in the order they sit — the ones that carry nothing
        // are empty runs, and leaving one out would put the rest out
        // of step.
        assert_eq!(parts[4].1, 3, "the block mode sits inside the parameters");
        assert_eq!(
            parts[4].2,
            0 * PARAM_BYTES as u64 + PARAM_BLOB,
            "at its frame"
        );
        assert!(
            parts[4].3.is_empty(),
            "a parameter that carries nothing has an empty run"
        );
        assert_eq!(parts[5].1, 3, "the padding sits inside the parameters too");
        assert_eq!(
            parts[5].2,
            1 * PARAM_BYTES as u64 + PARAM_BLOB,
            "at its frame"
        );
        assert!(
            parts[5].3.is_empty(),
            "a parameter that carries nothing has an empty run"
        );
        assert_eq!(
            parts[6].1, 3,
            "the mac length sits inside the parameters too"
        );
        assert_eq!(
            parts[6].2,
            2 * PARAM_BYTES as u64 + PARAM_BLOB,
            "at its frame"
        );
        assert!(
            parts[6].3.is_empty(),
            "a parameter that carries nothing has an empty run"
        );
        assert_eq!(
            parts[7].1, 3,
            "the application id sits inside the parameters"
        );
        assert_eq!(
            parts[7].2,
            3 * PARAM_BYTES as u64 + PARAM_BLOB,
            "at its frame"
        );
        assert_eq!(parts[7].3, vec![1; 64]);
        assert_eq!(parts[8].1, 3, "the nonce sits inside the parameters too");
        assert_eq!(
            parts[8].2,
            4 * PARAM_BYTES as u64 + PARAM_BLOB,
            "at its frame"
        );
        assert_eq!(parts[8].3, vec![2; NONCE_BYTES]);
        assert_eq!(parts[9].1, 3, "the purpose sits inside the parameters too");
        assert_eq!(
            parts[9].2,
            5 * PARAM_BYTES as u64 + PARAM_BLOB,
            "at its frame"
        );
        assert!(
            parts[9].3.is_empty(),
            "a parameter that carries nothing has an empty run"
        );
        // The note is a buffer of its own, with its signature inside it
        // at forty bytes in, even where the signature is empty.
        assert_eq!(parts[10].1, 0, "the note points inside nothing");
        assert_eq!(parts[10].3.len(), TOKEN_BYTES);
        assert_eq!(parts[11].1, 10, "the signature sits inside the note");
        assert_eq!(parts[11].2, TOKEN_MAC, "at its frame");
        assert!(
            parts[11].3.is_empty(),
            "a note of nothing carries no signature"
        );
    }

    #[test]
    fn a_note_is_written_field_by_field() {
        let mut call = Message::call(INTERFACE);
        token(&mut call, &note());
        let parts = written(&call);
        assert_eq!(parts.len(), 2, "the note and its signature");
        let at = &parts[0].3;
        assert_eq!(
            u64::from_le_bytes(at[0..8].try_into().unwrap()),
            7,
            "the challenge"
        );
        assert_eq!(
            u64::from_le_bytes(at[8..16].try_into().unwrap()),
            0x253c_22c3_acbb_a741,
            "the user"
        );
        assert_eq!(
            u64::from_le_bytes(at[16..24].try_into().unwrap()),
            9,
            "the enrolment"
        );
        assert_eq!(
            u32::from_le_bytes(at[24..28].try_into().unwrap()),
            1,
            "what was answered with"
        );
        assert_eq!(
            u64::from_le_bytes(at[32..40].try_into().unwrap()),
            1_700_000_000,
            "when it was written"
        );
        assert_eq!(
            u32::from_le_bytes(at[48..52].try_into().unwrap()),
            32,
            "how long the signature is"
        );
        assert_eq!(parts[1].2, TOKEN_MAC);
        assert_eq!(parts[1].3, vec![0xAB; 32]);
    }

    #[test]
    fn a_reply_that_refused_is_an_error_under_its_own_number() {
        let mut reply = Reply::new();
        reply.i32(0);
        reply.i32(-62);
        let mut read = Answer::new(&reply.data);
        assert!(read.status().is_ok());
        let said = format!("{:#}", refused(read.i32().unwrap()).unwrap_err());
        assert!(said.contains("-62"), "{said}");
        assert_eq!(status::refused_with(&refused(-62).unwrap_err()), Some(-62));
        assert!(refused(0).is_ok());
    }

    #[test]
    fn a_decryption_the_service_opened_is_read_back_with_its_number() {
        let mut reply = Reply::new();
        reply.i32(0);
        reply.i32(0);
        reply.bytes(&[]);
        reply.u64(0x1234_5678_9abc_def0);
        let mut read = Answer::new(&reply.data);
        assert!(read.status().is_ok());
        refused(read.i32().unwrap()).unwrap();
        let frame = read.pointed().unwrap();
        let params = read_params(&mut read, frame).unwrap();
        assert!(
            params.is_empty(),
            "no parameters came back with the decryption"
        );
        assert_eq!(
            read.u64().unwrap(),
            0x1234_5678_9abc_def0,
            "the decryption's number"
        );
    }

    #[test]
    fn an_update_is_read_back_with_how_much_it_took_and_what_it_gave() {
        // What the service gives back for an update, in the order its
        // interface lays them out: how much of the input it took (a
        // plain number, here the whole input), the parameters it came
        // back with (none here), and what it gave back. The number sits
        // before the parameters' frame; reading the output first would
        // take the number for an address.
        let mut reply = Reply::new();
        reply.i32(0);
        reply.i32(0);
        reply.u32(80);
        reply.bytes(&[]);
        reply.bytes(&[9; 16]);
        let mut read = Answer::new(&reply.data);
        assert!(read.status().is_ok());
        refused(read.i32().unwrap()).unwrap();
        assert_eq!(read.u32().unwrap(), 80, "how much of the input it took");
        let frame = read.pointed().unwrap();
        let params = read_params(&mut read, frame).unwrap();
        assert!(params.is_empty(), "no parameters came back with the update");
        assert_eq!(
            read_bytes(&mut read).unwrap(),
            vec![9; 16],
            "what the update gave back"
        );
    }

    #[test]
    fn a_finish_is_read_back_with_what_it_ended_with() {
        // What the service gives back for a finish, in the order its
        // interface lays them out: the parameters it ended with (none
        // here), then what it ended with. The parameters come first even
        // where there are none of them.
        let mut reply = Reply::new();
        reply.i32(0);
        reply.i32(0);
        reply.bytes(&[]);
        reply.bytes(&[5; 32]);
        let mut read = Answer::new(&reply.data);
        assert!(read.status().is_ok());
        refused(read.i32().unwrap()).unwrap();
        let frame = read.pointed().unwrap();
        let params = read_params(&mut read, frame).unwrap();
        assert!(params.is_empty(), "no parameters came back with the finish");
        assert_eq!(
            read_bytes(&mut read).unwrap(),
            vec![5; 32],
            "what the finish ended with"
        );
    }

    #[test]
    fn what_a_key_may_be_used_for_is_read_back_parameter_by_parameter() {
        // Two parameters held in software: a purpose, and a nonce whose
        // run of bytes follows the parameters.
        let mut array = Vec::new();
        array.extend_from_slice(&TAG_PURPOSE.to_le_bytes());
        array.extend_from_slice(&[0; 4]);
        array.extend_from_slice(&PURPOSE_DECRYPT.to_le_bytes());
        array.extend_from_slice(&[0; 4]);
        array.extend_from_slice(&0u64.to_le_bytes());
        array.extend_from_slice(&0u32.to_le_bytes());
        array.extend_from_slice(&0u32.to_le_bytes());
        array.extend_from_slice(&TAG_NONCE.to_le_bytes());
        array.extend_from_slice(&[0; 4]);
        array.extend_from_slice(&[0; 8]);
        array.extend_from_slice(&0u64.to_le_bytes());
        array.extend_from_slice(&12u32.to_le_bytes());
        array.extend_from_slice(&0u32.to_le_bytes());
        // What the service said, whole: the two runs' frames, then the
        // parameters, then a run for each parameter — the purpose
        // carries none of it, so its run is empty — then the nonce's
        // run, then the empty run of the parameters nothing holds in
        // hardware.
        let mut software = Vec::with_capacity(16);
        software.extend_from_slice(&0u64.to_le_bytes());
        software.extend_from_slice(&2u32.to_le_bytes());
        software.extend_from_slice(&0u32.to_le_bytes());
        let mut hardware = Vec::with_capacity(16);
        hardware.extend_from_slice(&0u64.to_le_bytes());
        hardware.extend_from_slice(&0u32.to_le_bytes());
        hardware.extend_from_slice(&0u32.to_le_bytes());
        let mut whole = Vec::with_capacity(32);
        whole.extend_from_slice(&software);
        whole.extend_from_slice(&hardware);
        let mut reply = Reply::new();
        reply.i32(0);
        reply.i32(0);
        reply.pointed(&whole);
        reply.pointed(&array);
        reply.pointed(&[]);
        reply.pointed(&[3; 12]);
        reply.pointed(&[]);
        let mut read = Answer::new(&reply.data);
        assert!(read.status().is_ok());
        refused(read.i32().unwrap()).unwrap();
        let of = characteristics_of(&mut read).unwrap();
        assert_eq!(
            of.software,
            vec![
                (TAG_PURPOSE, Read::Enum(PURPOSE_DECRYPT)),
                (TAG_NONCE, Read::Blob(vec![3; 12]))
            ]
        );
        assert!(of.hardware.is_empty(), "nothing is held in hardware here");
    }

    /// A key service that answers is named with what it is.
    #[test]
    fn a_key_service_that_answers_is_named_with_what_it_is() {
        let hardware = Hardware {
            version: 4,
            security_level: 1,
            name: "Trustonic".to_string(),
            author: "Trustonic".to_string(),
        };
        let said = opened("trustonic", &Ok(hardware), true);
        assert!(
            said.contains("answers as keymaster 4.0 (trustonic)"),
            "{said}"
        );
        assert!(said.contains("version 4"), "{said}");
        assert!(said.contains("security level 1"), "{said}");
        assert!(said.contains("Trustonic"), "{said}");
        assert!(said.contains("agreed a key"), "{said}");
    }

    /// A key service that does not answer is named with the refusal.
    #[test]
    fn a_key_service_that_does_not_answer_is_named_with_the_refusal() {
        let refused = anyhow::anyhow!("the call failed in the driver with error -22");
        let said = opened("default", &Err(refused), false);
        assert!(said.contains("does not answer"), "{said}");
        assert!(said.contains("(keymaster 4.0, default)"), "{said}");
        assert!(said.contains("error -22"), "{said}");
        assert!(said.contains("did not agree a key"), "{said}");
    }
}
