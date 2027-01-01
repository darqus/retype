//! Cross-platform system clipboard used by the shared desktop UI and history.

use retype_platform::{Clipboard, PlatformError, Result};

/// `arboard`-backed clipboard.
pub struct SystemClipboard(arboard::Clipboard);

impl SystemClipboard {
    /// Connect to the system clipboard.
    pub fn open() -> Result<Self> {
        arboard::Clipboard::new()
            .map(Self)
            .map_err(|error| PlatformError::new(format!("clipboard: {error}")))
    }
}

impl Clipboard for SystemClipboard {
    fn get_text(&mut self) -> Result<Option<String>> {
        match self.0.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(PlatformError::new(format!("clipboard: {error}"))),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<()> {
        self.0
            .set_text(text.to_string())
            .map_err(|error| PlatformError::new(format!("clipboard: {error}")))
    }

    fn clear(&mut self) -> Result<()> {
        self.0
            .clear()
            .map_err(|error| PlatformError::new(format!("clipboard: {error}")))
    }
}
