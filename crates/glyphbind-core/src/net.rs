//! Offline mode: one switch that every feature using the internet checks first
//! (Crossref lookups, OCR language downloads, timestamps, OCSP / CRL revocation
//! checks, printing web pages). When it is on, Glyphbind opens no network connections.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{GlyphbindError, Result};

static OFFLINE: AtomicBool = AtomicBool::new(false);

pub fn set_offline(on: bool) {
    OFFLINE.store(on, Ordering::Relaxed);
}

/// Always true in an `offline-only` build.
pub fn is_offline() -> bool {
    cfg!(feature = "offline-only") || OFFLINE.load(Ordering::Relaxed)
}

/// `Ok` when the internet may be used for `what` (e.g. "looking up the DOI"),
/// otherwise an error saying offline mode is on.
pub fn allowed(what: &str) -> Result<()> {
    if is_offline() {
        Err(GlyphbindError::InvalidArgument(format!("Offline mode is on: {what} needs the internet, so it was not done")))
    } else {
        Ok(())
    }
}

#[cfg(all(test, feature = "offline-only"))]
mod tests {
    #[test]
    fn offline_only_build_cannot_go_online() {
        super::set_offline(false);
        assert!(super::is_offline());
        assert!(crate::reference::lookup("10.1000/1").is_err());
    }
}
