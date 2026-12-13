//! The Magisk modules page and the vivo anti-su patch page: what the
//! runtime tells them, and what they ask of it.

use super::App;
use crate::magisk::{MagiskError, MagiskModule};

impl App {
    /// What was found where Magisk keeps its modules, or why it could not
    /// be read: the page shows the modules, or the reason.
    pub fn set_magisk_modules(&mut self, result: Result<Vec<MagiskModule>, MagiskError>) {
        self.state.magisk_modules = Some(result);
        self.refresh();
    }

    /// How flashing the vivo anti-su patch went, to show on its page.
    pub fn set_vivo_result(&mut self, result: String) {
        self.state.vivo_result = Some(result);
        self.refresh();
    }
}
