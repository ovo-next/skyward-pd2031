pub(crate) mod database;
pub mod encryption;
pub mod fscrypt;
pub mod gatekeeper;
pub mod keymaster;
pub mod keystore;
pub mod keystore1;
pub mod keystore2;
pub mod locksettings;
pub mod patchlevel;
pub mod refused;
pub mod sharedsecret;
pub mod token;
pub mod user;
pub mod weaver;

#[cfg(target_os = "android")]
pub mod data;
#[cfg(target_os = "android")]
pub mod keymint;
#[cfg(target_os = "android")]
pub mod keyservice;

#[cfg(target_os = "android")]
impl keystore::Decryptor for keymint::KeyMint<'_> {
    fn hardware(&self) -> anyhow::Result<keystore::Hardware> {
        let hw = keymint::KeyMint::hardware(self)?;
        Ok(keystore::Hardware {
            name: hw.name,
            version: hw.version as u32,
            security_level: hw.security_level as u32,
            author: hw.author,
        })
    }

    fn usable(&self, key_blob: &[u8], app_id: &[u8]) -> anyhow::Result<()> {
        keymint::KeyMint::usable(self, key_blob, app_id)
    }

    fn gcm_decrypt_with_note(
        &self,
        key_blob: &[u8],
        app_id: &[u8],
        nonce: &[u8],
        body: &[u8],
        note: Option<&token::Token>,
    ) -> anyhow::Result<Vec<u8>> {
        keymint::KeyMint::gcm_decrypt(self, key_blob, app_id, nonce, body, note)
    }

    fn authorizations(&self, key_blob: &[u8], app_id: &[u8]) -> anyhow::Result<Vec<(i32, i64)>> {
        keymint::KeyMint::authorizations(self, key_blob, app_id)
    }

    fn ephemeral_storage_key(&self, key: &[u8]) -> anyhow::Result<Vec<u8>> {
        keymint::KeyMint::ephemeral_storage_key(self, key)
    }
}

#[cfg(target_os = "android")]
impl keystore::Decryptor for keymaster::Keymaster<'_> {
    fn hardware(&self) -> anyhow::Result<keystore::Hardware> {
        let hw = keymaster::Keymaster::hardware(self)?;
        Ok(keystore::Hardware {
            name: hw.name,
            version: hw.version,
            security_level: hw.security_level,
            author: hw.author,
        })
    }

    fn usable(&self, key_blob: &[u8], app_id: &[u8]) -> anyhow::Result<()> {
        keymaster::Keymaster::usable(self, key_blob, app_id)
    }

    fn gcm_decrypt_with_note(
        &self,
        key_blob: &[u8],
        app_id: &[u8],
        nonce: &[u8],
        body: &[u8],
        note: Option<&token::Token>,
    ) -> anyhow::Result<Vec<u8>> {
        keymaster::Keymaster::gcm_decrypt(self, key_blob, app_id, nonce, body, note)
    }

    fn authorizations(&self, key_blob: &[u8], app_id: &[u8]) -> anyhow::Result<Vec<(i32, i64)>> {
        keymaster::Keymaster::authorizations(self, key_blob, app_id)
    }
    // The older kind has no storage-key operation, so a wrapped key is
    // refused by the trait's own default.
}
