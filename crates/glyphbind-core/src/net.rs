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

pub fn is_offline() -> bool {
    OFFLINE.load(Ordering::Relaxed)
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
