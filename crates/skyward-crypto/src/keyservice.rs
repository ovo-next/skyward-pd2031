//! The phone's key service, whichever kind it is. A phone describes only
//! the kind it has, so the newer kind is tried first and the older kind
//! where that is not running; both answer the same ideas, and the rest of
//! the recovery talks to whichever answered through one name.

use crate::keymaster::Keymaster;
use crate::keymint::KeyMint;
use crate::keystore::Decryptor;
use anyhow::{Context, Result};
use skyward_binder::driver::Binder;

/// Reach the phone's key service, whichever kind it is. The newer kind
/// is tried first, since a phone that has it answers it; the older kind
/// is tried where the newer one is not running. Both failures are kept
/// where neither answers, so the refusal says which was looked for.
pub fn open<'a>(binder: &'a Binder, hardware: &'a Binder) -> Result<Box<dyn Decryptor + 'a>> {
    match KeyMint::open(binder) {
        Ok(service) => {
            // The log is the phone's kernel log, so this is only said
            // where there is one; on the host the line is dropped.
            #[cfg(target_os = "android")]
            let _ = skyward_sys::kmsg("the phone's key service is the newer kind (keymint)");
            Ok(Box::new(service))
        }
        Err(keymint) => match Keymaster::open(hardware) {
            Ok(service) => {
                #[cfg(target_os = "android")]
                let _ =
                    skyward_sys::kmsg("the phone's key service is the older kind (keymaster 4.0)");
                Ok(Box::new(service))
            }
            Err(keymaster) => {
                let said = format!(
                    "the phone's key service was not reached: the newer kind said {keymint:#}, and the older kind said {keymaster:#}"
                );
                Err(keymaster).context(said)
            }
        },
    }
}
