use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha512};
use std::fs;
use std::path::Path;

/// A hash is personalised by a fixed prefix padded out to one SHA-512 block,
/// so the same bytes hashed for two purposes never agree.
const PREFIX_BYTES: usize = 128;

const SECDISCARDABLE_PREFIX: &[u8] = b"Android secdiscardable SHA512";
const KEYGEN_PREFIX: &[u8] = b"Android key wrapping key generation SHA512";

const NONCE_BYTES: usize = 12;
const TAG_BYTES: usize = 16;
const KEY_BYTES: usize = 32;

/// The only layout Android writes these directories in.
const VERSION: &str = "1";

const FN_VERSION: &str = "version";
const FN_ENCRYPTED_KEY: &str = "encrypted_key";
const FN_KEY_BLOB: &str = "keymaster_key_blob";
const FN_SECDISCARDABLE: &str = "secdiscardable";
const FN_STRETCHING: &str = "stretching";

/// SHA-512 of `data` behind a fixed prefix.
pub fn hash_with_prefix(prefix: &[u8], data: &[u8]) -> Vec<u8> {
    let mut padded = prefix.to_vec();
    padded.resize(PREFIX_BYTES, 0);
    let mut h = Sha512::new();
    h.update(&padded);
    h.update(data);
    h.finalize().to_vec()
}

/// Where a wrapped key's wrapping comes from.
pub enum Unwrap<'a, K: Decryptor + ?Sized> {
    /// The phone's key service holds the wrapping key in hardware. Nothing
    /// the user knows is needed, so this is how the metadata key and the
    /// keys for data that is readable before anyone signs in are kept.
    Hardware(&'a K),
    /// A secret only the user's credential leads to wraps the key, in
    /// software. This is how each user's own data is kept.
    Secret(&'a [u8]),
}

/// What a key service says it is: its name, the version of the interface
/// it serves, how far into hardware its keys go, and who made it.
pub struct Hardware {
    pub name: String,
    pub version: u32,
    pub security_level: u32,
    pub author: String,
}

/// What can undo an AES-GCM encryption bound to an application id. The key
/// service on the phone is the one that can; naming it this way keeps the
/// key handling testable away from a phone. The newer kind and the older
/// kind answer the same ideas, so one name covers both.
pub trait Decryptor {
    /// What the key service says it is.
    fn hardware(&self) -> Result<Hardware>;
    /// Whether the key service will use the key `key_blob` names, bound as
    /// `app_id` says.
    fn usable(&self, key_blob: &[u8], app_id: &[u8]) -> Result<()>;
    /// Undo an AES-GCM encryption, with the note the secure world wrote for
    /// a credential that guards it. `None` where no credential guards it.
    fn gcm_decrypt_with_note(
        &self,
        key_blob: &[u8],
        app_id: &[u8],
        nonce: &[u8],
        body: &[u8],
        note: Option<&crate::token::Token>,
    ) -> Result<Vec<u8>>;
    /// Undo an AES-GCM encryption where no credential guards it.
    fn gcm_decrypt(
        &self,
        key_blob: &[u8],
        app_id: &[u8],
        nonce: &[u8],
        body: &[u8],
    ) -> Result<Vec<u8>> {
        self.gcm_decrypt_with_note(key_blob, app_id, nonce, body, None)
    }
    /// What the key service says a key may be used for.
    fn authorizations(&self, key_blob: &[u8], app_id: &[u8]) -> Result<Vec<(i32, i64)>>;
    /// Turn a key only the storage hardware can use into the form it takes
    /// for this start. Only a service with a storage-key operation has this;
    /// the older kind has none, and refuses where a wrapped key needs one.
    fn ephemeral_storage_key(&self, _key: &[u8]) -> Result<Vec<u8>> {
        bail!("this key service cannot make a wrapped key usable now")
    }
}

/// One wrapped key as Android leaves it on disk.
pub struct StoredKey {
    encrypted: Vec<u8>,
    key_blob: Option<Vec<u8>>,
    /// The hash of the blob whose erasure makes the key unrecoverable.
    /// Directories written without one hash nothing.
    secdiscardable_hash: Vec<u8>,
    /// What the key was stretched with, where the directory says. A phone
    /// with no lockscreen keeps the literal default password here; it is
    /// read by nothing that unwraps a key, and is kept only so a probe can
    /// say which path the key takes.
    stretching: Option<Vec<u8>>,
}

impl StoredKey {
    pub fn load(dir: &Path) -> Result<StoredKey> {
        let read = |name: &str| {
            fs::read(dir.join(name)).with_context(|| format!("read {}", dir.join(name).display()))
        };
        let version = fs::read_to_string(dir.join(FN_VERSION))
            .with_context(|| format!("read {}", dir.join(FN_VERSION).display()))?;
        if version.trim() != VERSION {
            bail!(
                "{} is written in layout {}, Skyward reads layout {VERSION}",
                dir.display(),
                version.trim()
            );
        }
        // A `stretching` file marks a key directory written by an older
        // Android, and nothing that unwraps a key reads it. The directory
        // is read as usual, and what it says is kept for a probe to report.
        // On this phone it holds the literal default password, which is
        // what says the key needs no lockscreen credential.
        let stretching = match dir.join(FN_STRETCHING).exists() {
            true => Some(read(FN_STRETCHING)?),
            false => None,
        };
        let secdiscardable_hash = match dir.join(FN_SECDISCARDABLE).exists() {
            true => hash_with_prefix(SECDISCARDABLE_PREFIX, &read(FN_SECDISCARDABLE)?),
            false => Vec::new(),
        };
        let key_blob = match dir.join(FN_KEY_BLOB).exists() {
            true => Some(read(FN_KEY_BLOB)?),
            false => None,
        };
        Ok(StoredKey {
            encrypted: read(FN_ENCRYPTED_KEY)?,
            key_blob,
            secdiscardable_hash,
            stretching,
        })
    }

    /// What the key was stretched with, where the directory says. `None`
    /// where the directory has no `stretching` file.
    pub fn stretching(&self) -> Option<&[u8]> {
        self.stretching.as_deref()
    }

    /// Shape of the stored key for the log: lengths and presence only,
    /// never key material. Whether a keymaster blob is there is what
    /// tells a hardware-wrapped key (empty authentication) from a
    /// software-wrapped one.
    pub fn shape(&self) -> String {
        format!(
            "encrypted {}B keymaster_blob {} secdiscardable {} stretching {}",
            self.encrypted.len(),
            match &self.key_blob {
                Some(blob) => format!("{}B", blob.len()),
                None => "none".to_string(),
            },
            match self.secdiscardable_hash.is_empty() {
                true => "none",
                false => "present",
            },
            match &self.stretching {
                // The stretching file holds a method name ("nopassword"
                // or a scrypt line), not a secret.
                Some(s) => String::from_utf8_lossy(s).trim().to_string(),
                None => "none".to_string(),
            },
        )
    }

    pub fn has_key_blob(&self) -> bool {
        self.key_blob.is_some()
    }

    /// What the wrapping is bound to: the directory's own hash and whatever
    /// secret guards it. A wrong secret gives a wrong binding, and the
    /// unwrapping fails rather than producing a key that looks usable.
    fn app_id(&self, secret: &[u8]) -> Vec<u8> {
        let mut id = self.secdiscardable_hash.clone();
        id.extend_from_slice(secret);
        id
    }

    /// What the phone's key service says the wrapping key may be used for.
    /// Either kind of key service answers this the same way.
    #[cfg(target_os = "android")]
    pub fn authorizations<K: Decryptor + ?Sized>(&self, service: &K) -> Result<Vec<(i32, i64)>> {
        let blob = self
            .key_blob
            .as_ref()
            .context("this key is wrapped by a secret, not by the key service")?;
        service.authorizations(blob, &self.app_id(&[]))
    }

    /// The key itself.
    pub fn unwrap<K: Decryptor + ?Sized>(&self, how: Unwrap<K>) -> Result<Vec<u8>> {
        if self.encrypted.len() < NONCE_BYTES + TAG_BYTES {
            bail!(
                "the wrapped key is {} bytes, too few to hold anything",
                self.encrypted.len()
            );
        }
        let (nonce, body) = self.encrypted.split_at(NONCE_BYTES);
        match how {
            Unwrap::Hardware(service) => {
                let blob = self
                    .key_blob
                    .as_ref()
                    .context("this key is wrapped by a secret, and none was given")?;
                service.gcm_decrypt(blob, &self.app_id(&[]), nonce, body)
            }
            Unwrap::Secret(secret) => decrypt_with_secret(&self.app_id(secret), nonce, body),
        }
    }
}

/// Undo the software wrapping, whose key is `pre_key` hashed for that
/// purpose.
fn decrypt_with_secret(pre_key: &[u8], nonce: &[u8], body: &[u8]) -> Result<Vec<u8>> {
    let mut key = hash_with_prefix(KEYGEN_PREFIX, pre_key);
    key.truncate(KEY_BYTES);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
    cipher.decrypt(Nonce::from_slice(nonce), body).map_err(|_| {
        anyhow::anyhow!(
            "the wrapped key did not come apart; the secret is not the one it was wrapped with"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both hashes are checked against SHA-512 taken outside this code, so a
    /// change to the padding or the prefix shows up here.
    #[test]
    fn a_prefixed_hash_is_the_block_of_prefix_then_the_bytes() {
        let secdiscardable = hash_with_prefix(SECDISCARDABLE_PREFIX, b"test");
        assert_eq!(
            hex::encode(secdiscardable),
            "d29166a7b1dc78f68cdcb0e473a2d53421c932ee938167a2f41784e7f52adde2\
             02256f9eb3dcba42f08eef5be27bc87090e56c5b9099996f502939ab8961abcf"
        );
        let keygen = hash_with_prefix(KEYGEN_PREFIX, b"secret");
        assert_eq!(
            hex::encode(keygen),
            "1f0f944ae6b818481d8026af59a336cd84d6847475fa28196fc424a23794f21b\
             bae4f35a8be077f2c3fed1e4e5adbb58f1f97d522f5131b8cedcf4102478049d"
        );
    }

    /// Wrap a key the way Android does, to read it back.
    fn wrap(pre_key: &[u8], nonce: &[u8; NONCE_BYTES], key: &[u8]) -> Vec<u8> {
        let mut aes = hash_with_prefix(KEYGEN_PREFIX, pre_key);
        aes.truncate(KEY_BYTES);
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&aes));
        let mut out = nonce.to_vec();
        out.extend_from_slice(&cipher.encrypt(Nonce::from_slice(nonce), key).expect("wrap"));
        out
    }

    struct NoService;

    impl Decryptor for NoService {
        fn hardware(&self) -> Result<Hardware> {
            bail!("no key service here")
        }

        fn usable(&self, _: &[u8], _: &[u8]) -> Result<()> {
            bail!("no key service here")
        }

        fn gcm_decrypt_with_note(
            &self,
            _: &[u8],
            _: &[u8],
            _: &[u8],
            _: &[u8],
            _: Option<&crate::token::Token>,
        ) -> Result<Vec<u8>> {
            bail!("no key service here")
        }

        fn authorizations(&self, _: &[u8], _: &[u8]) -> Result<Vec<(i32, i64)>> {
            bail!("no key service here")
        }
    }

    fn stored(secdiscardable: &[u8], encrypted: Vec<u8>) -> StoredKey {
        StoredKey {
            encrypted,
            key_blob: None,
            secdiscardable_hash: hash_with_prefix(SECDISCARDABLE_PREFIX, secdiscardable),
            stretching: None,
        }
    }

    #[test]
    fn a_key_wrapped_by_a_secret_comes_back_whole() {
        let key = [0xABu8; 64];
        let blob = [7u8; 256];
        let hash = hash_with_prefix(SECDISCARDABLE_PREFIX, &blob);
        let mut pre_key = hash.clone();
        pre_key.extend_from_slice(b"the user's secret");
        let s = stored(&blob, wrap(&pre_key, &[1; NONCE_BYTES], &key));
        assert_eq!(
            s.unwrap(Unwrap::<NoService>::Secret(b"the user's secret"))
                .unwrap(),
            key.to_vec()
        );
    }

    /// Removing the screen lock makes vold clear the CE key's
    /// authentication: the key is rewrapped bound to its directory
    /// alone, with an empty secret, while a synthetic password still
    /// exists behind the default credential. That key opens with the
    /// empty secret and not with the synthetic password's.
    #[test]
    fn a_key_whose_authentication_was_cleared_opens_with_no_secret() {
        let key = [0x5Au8; 64];
        let blob = [9u8; 256];
        let hash = hash_with_prefix(SECDISCARDABLE_PREFIX, &blob);
        let s = stored(&blob, wrap(&hash, &[5; NONCE_BYTES], &key));
        assert!(
            s.unwrap(Unwrap::<NoService>::Secret(b"the synthetic password's secret"))
                .is_err(),
            "the derived secret no longer opens it"
        );
        assert_eq!(
            s.unwrap(Unwrap::<NoService>::Secret(&[])).unwrap(),
            key.to_vec(),
            "the empty secret does"
        );
    }

    /// A key service that opens only what was bound to the directory
    /// alone (empty authentication), as keymaster does for a key whose
    /// authentication was cleared.
    struct EmptyAuthService {
        app_id: Vec<u8>,
        key: Vec<u8>,
    }

    impl Decryptor for EmptyAuthService {
        fn hardware(&self) -> Result<Hardware> {
            bail!("not asked")
        }
        fn usable(&self, _: &[u8], _: &[u8]) -> Result<()> {
            Ok(())
        }
        fn gcm_decrypt_with_note(
            &self,
            blob: &[u8],
            app_id: &[u8],
            _: &[u8],
            _: &[u8],
            note: Option<&crate::token::Token>,
        ) -> Result<Vec<u8>> {
            if blob.is_empty() || app_id != self.app_id || note.is_some() {
                bail!("the key service refuses this binding");
            }
            Ok(self.key.clone())
        }
        fn authorizations(&self, _: &[u8], _: &[u8]) -> Result<Vec<(i32, i64)>> {
            bail!("not asked")
        }
    }

    /// Clearing authentication rewraps the CE key under keymaster with
    /// empty authentication (AOSP KeyAuthentication::usesKeymaster is
    /// true when the secret is empty): the directory gains a keymaster
    /// blob and the software empty secret does NOT open it — the
    /// hardware path with app_id = secdiscardable hash alone does.
    /// This is the media17 miss: it tried only the software empty
    /// secret.
    #[test]
    fn a_key_with_cleared_authentication_opens_through_the_key_service() {
        let key = [0xA5u8; 64];
        let blob = [9u8; 256];
        let hash = hash_with_prefix(SECDISCARDABLE_PREFIX, &blob);
        let mut s = stored(&blob, vec![7u8; NONCE_BYTES + TAG_BYTES + 64]);
        s.key_blob = Some(vec![1u8; 512]);
        assert!(s.has_key_blob());
        assert!(
            s.unwrap(Unwrap::<NoService>::Secret(&[])).is_err(),
            "software empty secret must not open a hardware-wrapped key"
        );
        let service = EmptyAuthService {
            app_id: hash,
            key: key.to_vec(),
        };
        assert_eq!(s.unwrap(Unwrap::Hardware(&service)).unwrap(), key.to_vec());
    }

    #[test]
    fn a_wrong_secret_is_refused_rather_than_giving_a_key() {
        let blob = [7u8; 256];
        let mut pre_key = hash_with_prefix(SECDISCARDABLE_PREFIX, &blob);
        pre_key.extend_from_slice(b"right");
        let s = stored(&blob, wrap(&pre_key, &[1; NONCE_BYTES], &[0xCDu8; 64]));
        let said = format!(
            "{:#}",
            s.unwrap(Unwrap::<NoService>::Secret(b"wrong")).unwrap_err()
        );
        assert!(said.contains("not the one it was wrapped with"), "{said}");
    }

    #[test]
    fn the_directory_it_came_from_is_bound_in() {
        let key = [0x11u8; 32];
        let mut pre_key = hash_with_prefix(SECDISCARDABLE_PREFIX, b"this directory");
        pre_key.extend_from_slice(b"s");
        let wrapped = wrap(&pre_key, &[2; NONCE_BYTES], &key);
        assert_eq!(
            stored(b"this directory", wrapped.clone())
                .unwrap(Unwrap::<NoService>::Secret(b"s"))
                .unwrap(),
            key.to_vec()
        );
        assert!(
            stored(b"another directory", wrapped)
                .unwrap(Unwrap::<NoService>::Secret(b"s"))
                .is_err()
        );
    }

    #[test]
    fn a_key_the_hardware_holds_cannot_be_unwrapped_by_a_secret_alone() {
        let s = stored(b"x", vec![0; NONCE_BYTES + TAG_BYTES + 32]);
        let said = format!("{:#}", s.unwrap(Unwrap::Hardware(&NoService)).unwrap_err());
        assert!(said.contains("wrapped by a secret"), "{said}");
    }

    #[test]
    fn a_wrapped_key_too_short_to_hold_anything_is_refused() {
        let s = stored(b"x", vec![0; 20]);
        assert!(s.unwrap(Unwrap::<NoService>::Secret(b"s")).is_err());
    }

    #[test]
    fn a_directory_in_an_older_layout_is_refused() {
        let dir = tempdir("older-layout");
        fs::write(dir.join(FN_VERSION), "1").unwrap();
        fs::write(dir.join(FN_ENCRYPTED_KEY), [0u8; 64]).unwrap();
        // A `stretching` file is vestigial: nothing that unwraps a key
        // reads it, so its presence does not refuse the directory.
        fs::write(dir.join(FN_STRETCHING), "scrypt 15 8 1").unwrap();
        let s = StoredKey::load(&dir).unwrap();
        assert_eq!(s.stretching(), Some(b"scrypt 15 8 1".as_slice()));
        fs::remove_file(dir.join(FN_STRETCHING)).unwrap();
        fs::write(dir.join(FN_VERSION), "2").unwrap();
        assert!(refusal(&dir).contains("layout 2"), "{}", refusal(&dir));
    }

    #[test]
    fn a_directory_without_a_secdiscardable_blob_binds_to_nothing_extra() {
        let dir = tempdir("no-secdiscardable");
        let key = [0x22u8; 32];
        fs::write(dir.join(FN_VERSION), "1").unwrap();
        fs::write(
            dir.join(FN_ENCRYPTED_KEY),
            wrap(b"only the secret", &[3; NONCE_BYTES], &key),
        )
        .unwrap();
        let s = StoredKey::load(&dir).unwrap();
        assert!(s.secdiscardable_hash.is_empty());
        assert_eq!(
            s.unwrap(Unwrap::<NoService>::Secret(b"only the secret"))
                .unwrap(),
            key.to_vec()
        );
    }

    #[test]
    fn a_directory_with_a_stretching_file_reads_and_reports_what_it_says() {
        let dir = tempdir("with-stretching");
        let key = [0x33u8; 32];
        fs::write(dir.join(FN_VERSION), "1").unwrap();
        fs::write(
            dir.join(FN_ENCRYPTED_KEY),
            wrap(b"only the secret", &[4; NONCE_BYTES], &key),
        )
        .unwrap();
        fs::write(dir.join(FN_STRETCHING), b"nopassword").unwrap();
        let s = StoredKey::load(&dir).unwrap();
        assert_eq!(s.stretching(), Some(b"nopassword".as_slice()));
        assert_eq!(
            s.unwrap(Unwrap::<NoService>::Secret(b"only the secret"))
                .unwrap(),
            key.to_vec()
        );
    }

    /// Why loading the directory was turned down.
    fn refusal(dir: &Path) -> String {
        match StoredKey::load(dir) {
            Err(e) => format!("{e:#}"),
            Ok(_) => panic!(
                "{} was read where it should have been refused",
                dir.display()
            ),
        }
    }

    fn tempdir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("skyward-keystore-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
