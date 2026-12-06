pub mod acccheck;
pub mod accessibility;
pub mod ai;
pub mod convert;
pub mod convertin;
pub mod create;
pub mod acrotools;
pub mod annotations;
pub mod articles;
pub mod barcode;
pub mod bench;
pub mod batch;
pub mod certsec;
pub mod citations;
pub mod colour;
pub mod compare;
pub mod edittools;
pub mod error;
pub mod function;
pub mod fieldrec;
pub mod figures;
pub mod fonts;
pub mod geo;
pub mod grains;
pub mod formcalc;
pub mod forms;
pub mod doctor;
pub mod impose;
pub mod inspect;
pub mod jbig2;
pub mod js;
pub mod layers;
pub mod library;
pub mod linearize;
pub mod measure;
pub mod media;
pub mod multimedia;
pub mod net;
pub mod update;
pub mod zotero;
pub mod ocr;
pub mod office;
pub mod outline;
pub mod pages;
pub mod pagetools;
pub mod peerreview;
pub mod perspective;
pub mod patterns;
pub mod pixels;
pub mod plotdata;
pub mod plugins;
pub mod policy;
pub mod preflight;
pub mod production;
pub mod rasterfile;
pub mod reference;
pub mod render;
pub mod response;
pub mod review;
pub mod scalebar;
pub mod security;
pub mod sign;
pub mod spell;
pub mod stamp;
pub mod standards;
pub mod synctex;
pub mod text;
pub mod winstore;
pub mod xps;

use std::path::{Path, PathBuf};
use lopdf::Document;

use crate::error::Result;
use crate::inspect::{inspect_document, DocumentOverview};

/// Stateful PDF document wrapper shared by the desktop GUI and CLI.
pub struct DocumentSession {
    pub path: Option<PathBuf>,
    pub document: Document,
    pub dirty: bool,
    /// Password protection applied when saving (the in-memory copy stays readable).
    pub protection: Option<security::Protection>,
    /// Write object and cross-reference streams (smaller files, PDF 1.5+).
    pub compact: bool,
    /// Save linearized ("Fast Web View"): the first page shows while the rest loads.
    /// Ignored for password-protected saves (linearization is written unencrypted).
    pub fast_web_view: bool,
}

/// Serializes a document the way [`DocumentSession`] saves it.
// Fast Web View (linearized) output is written by `linearize::linearize`, not here.
pub fn save_bytes(doc: &mut Document, compact: bool) -> Result<Vec<u8>> {
    let opts = lopdf::SaveOptions::builder().use_object_streams(compact).use_xref_streams(compact).build();
    let mut buf = Vec::new();
    doc.save_with_options(&mut buf, opts)?;
    Ok(buf)
}

impl DocumentSession {
    /// Opens a PDF. Encrypted files that open without a password are decrypted;
    /// others fail with [`GlyphbindError::PasswordRequired`].
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::open_with_password(path, "")
    }

    pub fn open_with_password<P: AsRef<Path>>(path: P, password: &str) -> Result<Self> {
        let pb = path.as_ref().to_path_buf();
        let document = match Document::load_with_password(&pb, password) {
            Ok(d) if !d.is_encrypted() => d,
            Ok(_) => return Err(error::GlyphbindError::PasswordRequired),
            Err(e) => {
                // A wrong (or missing) password: tell the caller to ask for one.
                if Document::load(&pb).is_ok_and(|d| d.is_encrypted()) {
                    if std::fs::read(&pb).is_ok_and(|b| certsec::is_certificate_encrypted(&b)) {
                        return Err(error::GlyphbindError::CertificateRequired);
                    }
                    return Err(error::GlyphbindError::PasswordRequired);
                }
                return Err(e.into());
            }
        };
        Ok(Self { path: Some(pb), document, dirty: false, protection: None, compact: true, fast_web_view: false })
    }

    /// Opens a certificate-encrypted file with a digital ID it was encrypted for.
    pub fn open_with_id<P: AsRef<Path>>(path: P, id: &sign::DigitalId) -> Result<Self> {
        let pb = path.as_ref().to_path_buf();
        let (document, _) = certsec::open_with_id(&std::fs::read(&pb)?, id)?;
        Ok(Self { path: Some(pb), document, dirty: false, protection: None, compact: true, fast_web_view: false })
    }

    pub fn from_document(document: Document) -> Self {
        Self { path: None, document, dirty: true, protection: None, compact: true, fast_web_view: false }
    }

    pub fn save_as<P: AsRef<Path>>(&mut self, path: P) -> Result<()> {
        let pb = path.as_ref().to_path_buf();
        // Write beside the target, then swap it in, so a failed save never
        // destroys the file being overwritten.
        let tmp = pb.with_extension("glyphbind-tmp");
        let bytes = match &self.protection {
            Some(p) => {
                let mut copy = self.document.clone();
                security::encrypt_document(&mut copy, p)?;
                save_bytes(&mut copy, self.compact)?
            }
            None if self.fast_web_view => linearize::linearize(&self.document)?,
            None => save_bytes(&mut self.document, self.compact)?,
        };
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &pb)?;
        self.path = Some(pb);
        self.dirty = false;
        Ok(())
    }

    pub fn overview(&self) -> DocumentOverview {
        inspect_document(&self.document)
    }
}

/// Glyphbind's own folder for settings, plugins, profiles and downloaded languages:
/// `%APPDATA%\Glyphbind` on Windows, `~/Library/Application Support/Glyphbind` on macOS,
/// `$XDG_CONFIG_HOME/Glyphbind` (or `~/.config/Glyphbind`) on Linux.
pub fn data_dir() -> std::path::PathBuf {
    use std::path::PathBuf;
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| home().map(|h| h.join(".config")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("Glyphbind")
}
