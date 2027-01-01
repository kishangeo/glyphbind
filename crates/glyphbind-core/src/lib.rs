pub mod acccheck;
pub mod accessibility;
pub(crate) mod afm;
pub mod ai;
pub(crate) mod content;
mod carry;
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
pub mod hidden;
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
pub mod officeaddin;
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
pub mod reader;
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
pub mod tables;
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
    /// The file was damaged and has been repaired in memory; saving asks for a new name.
    pub repaired: bool,
    /// Different for every document opened in this process (a new one has no path to tell it apart by).
    pub id: u64,
}

fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Writes `bytes` beside `path`, then swaps the file in, so a failed write (full disk, lost
/// network drive) never destroys the file being overwritten.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("glyphbind-tmp");
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    let result = written.and_then(|_| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// A copy of `doc`, its objects copied on several threads: about 2.5× faster than `clone()` for
/// big files (a 750 MB binder: 0.27 s instead of 0.7 s), which matters on the interface thread.
/// Takes `&mut` only to lend the objects out while the rest is copied; `doc` is unchanged after.
pub fn fast_clone(doc: &mut Document) -> Document {
    let objects = std::mem::take(&mut doc.objects);
    let mut copy = doc.clone();
    let items: Vec<_> = objects.iter().collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let parts: Vec<Vec<(lopdf::ObjectId, lopdf::Object)>> = std::thread::scope(|s| {
        let handles: Vec<_> = items.chunks(items.len().div_ceil(threads).max(1)).map(|c| s.spawn(move || c.iter().map(|(k, v)| (**k, (*v).clone())).collect())).collect();
        handles.into_iter().map(|h| h.join().expect("copy thread")).collect()
    });
    copy.objects = parts.into_iter().flatten().collect();
    doc.objects = objects;
    copy
}

/// Serializes a document the way [`DocumentSession`] saves it.
// Fast Web View (linearized) output is written by `linearize::linearize`, not here.
pub fn save_bytes(doc: &mut Document, compact: bool) -> Result<Vec<u8>> {
    let opts = lopdf::SaveOptions::builder().use_object_streams(compact).use_xref_streams(compact).compression_level(6).build();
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
        let mend = || edittools::repair(&std::fs::read(&pb).ok()?).ok();
        let (document, repaired) = match Document::load_with_password(&pb, password) {
            Ok(d) if d.is_encrypted() => return Err(error::GlyphbindError::PasswordRequired),
            // Opened, but only by guessing at a damaged index, or without a page in it.
            Ok(d) if d.xref_recovery == Some(lopdf::xref::XrefRecovery::Reconstructed) || d.get_pages().is_empty() => mend().unwrap_or((d, false)),
            Ok(d) => (d, false),
            Err(e) => {
                // A wrong (or missing) password: tell the caller to ask for one.
                if Document::load(&pb).is_ok_and(|d| d.is_encrypted()) {
                    if std::fs::read(&pb).is_ok_and(|b| certsec::is_certificate_encrypted(&b)) {
                        return Err(error::GlyphbindError::CertificateRequired);
                    }
                    return Err(error::GlyphbindError::PasswordRequired);
                }
                // Say what is wrong with the file by name, not in the engine's words.
                use std::io::Read;
                let mut head = Vec::new();
                std::fs::File::open(&pb)?.take(1024).read_to_end(&mut head)?;
                let is_pdf = head.windows(4).any(|w| w == b"%PDF");
                let name = pb.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if !is_pdf {
                    return Err(error::GlyphbindError::InvalidArgument(format!("{name} is not a PDF file.")));
                }
                mend().ok_or_else(|| error::GlyphbindError::InvalidArgument(format!("{name} is damaged or incomplete and cannot be opened ({e}).")))?
            }
        };
        Ok(Self { path: Some(pb), document, dirty: false, protection: None, compact: true, fast_web_view: false, repaired, id: next_id() })
    }

    /// Opens a certificate-encrypted file with a digital ID it was encrypted for.
    pub fn open_with_id<P: AsRef<Path>>(path: P, id: &sign::DigitalId) -> Result<Self> {
        let pb = path.as_ref().to_path_buf();
        let (document, _) = certsec::open_with_id(&std::fs::read(&pb)?, id)?;
        Ok(Self { path: Some(pb), document, dirty: false, protection: None, compact: true, fast_web_view: false, repaired: false, id: next_id() })
    }

    pub fn from_document(document: Document) -> Self {
        Self { path: None, document, dirty: true, protection: None, compact: true, fast_web_view: false, repaired: false, id: next_id() }
    }

    pub fn save_as<P: AsRef<Path>>(&mut self, path: P) -> Result<()> {
        let pb = path.as_ref().to_path_buf();
        let bytes = match &self.protection {
            Some(p) => {
                let mut copy = self.document.clone();
                security::encrypt_document(&mut copy, p)?;
                save_bytes(&mut copy, self.compact)?
            }
            None if self.fast_web_view => linearize::linearize(&self.document)?,
            None => save_bytes(&mut self.document, self.compact)?,
        };
        write_file(&pb, &bytes)?;
        self.path = Some(pb);
        self.dirty = false;
        self.repaired = false;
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

#[cfg(test)]
mod tests {
    #[test]
    fn failed_write_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("glyphbind-write-test-{}", std::process::id()));
        let target = dir.join("paper.pdf");
        std::fs::create_dir_all(target.join("in the way")).unwrap(); // a folder cannot be replaced by a file
        assert!(super::write_file(&target, b"new").is_err());
        assert!(target.is_dir() && std::fs::read_dir(&dir).unwrap().count() == 1, "temporary file left");
        let file = dir.join("other.pdf");
        super::write_file(&file, b"old").unwrap();
        super::write_file(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn fast_clone_is_an_exact_copy() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        for i in 0..50 {
            doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), vec![i as u8; 100 + i]));
        }
        let copy = super::fast_clone(&mut doc);
        assert_eq!(copy.objects, doc.objects);
        assert_eq!(copy.trailer, doc.trailer);
        assert_eq!(copy.max_id, doc.max_id);
        assert_eq!(doc.objects.len(), 50 + crate::pages::blank_document(300.0, 300.0).objects.len());
    }
}
