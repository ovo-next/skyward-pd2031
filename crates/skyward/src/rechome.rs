//! The home page's arrangement, kept on /metadata beside the settings.

use anyhow::Result;
use skyward_ui::rechome::Rechome;

const FILE: &str = "/metadata/skyward/rechome.json";

/// What the file holds. A file that does not read as an arrangement, or one
/// written in a shape this version does not know, leaves the page as it
/// starts, and is left where it is rather than written over.
pub fn read() -> Result<Option<Rechome>> {
    match crate::stored::read(FILE) {
        Ok(Some(text)) => match Rechome::read(&text) {
            Ok(page) if page.known() => Ok(Some(page)),
            Ok(_) => {
                skyward_sys::kmsg(&format!(
                    "{FILE} is in a shape this version does not know, and is left alone"
                ))?;
                Ok(None)
            }
            Err(e) => {
                skyward_sys::kmsg(&format!(
                    "{FILE} does not read as an arrangement, and is left alone: {e:#}"
                ))?;
                Ok(None)
            }
        },
        Ok(None) => Ok(None),
        Err(e) => {
            skyward_sys::kmsg(&format!("the home page's arrangement was not read: {e:#}"))?;
            Ok(None)
        }
    }
}

/// Write `page` whole, as [`Rechome::text`] makes it.
pub fn write(page: &Rechome) -> Result<()> {
    crate::stored::write(FILE, &page.text())
}

/// Take the file away: the page starts afresh from what the code lists.
pub fn remove() -> Result<()> {
    crate::stored::remove(FILE)
}
