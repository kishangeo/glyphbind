//! Autosave and crash recovery: unsaved edits are copied to
//! %APPDATA%\Glyphbind\recovery every two minutes; a clean save, close or quit
//! removes the copy, so whatever is left at start-up survived a crash.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How often unsaved edits are copied.
pub const INTERVAL: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recovery {
    /// The recovered copy.
    #[serde(skip)]
    pub pdf: PathBuf,
    /// The file it belongs to (None for a new, never-saved document).
    pub original: Option<PathBuf>,
    /// Seconds since 1970 when it was written.
    pub saved_at: u64,
    /// The Glyphbind process that wrote it: while that one runs, the copy is not a leftover.
    #[serde(default)]
    pub pid: u32,
}

fn dir() -> PathBuf {
    crate::actions::settings_dir().join("recovery")
}

/// One slot per file (FNV-1a of its path), so a file has at most one recovery copy.
fn slot(original: Option<&Path>) -> PathBuf {
    let key = original.map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_else(|| "untitled".into());
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3));
    dir().join(format!("{hash:016x}.pdf"))
}

/// Writes a recovery copy in the background (the caller passes its own clone).
pub fn write(mut doc: lopdf::Document, original: Option<PathBuf>) {
    std::thread::spawn(move || {
        let pdf = slot(original.as_deref());
        let Ok(bytes) = glyphbind_core::save_bytes(&mut doc, true) else { return };
        if std::fs::create_dir_all(dir()).is_err() {
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let meta = Recovery { pdf: pdf.clone(), original, saved_at: now, pid: std::process::id() };
        let tmp = pdf.with_extension("tmp");
        if std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &pdf)).is_ok() {
            let _ = std::fs::write(pdf.with_extension("json"), serde_json::to_vec(&meta).unwrap_or_default());
        }
    });
}

/// Removes the recovery copy of `original` (after it was saved, closed or discarded).
pub fn clear(original: Option<&Path>) {
    let pdf = slot(original);
    let _ = std::fs::remove_file(&pdf);
    let _ = std::fs::remove_file(pdf.with_extension("json"));
}

/// Whether process `pid` is running (another Glyphbind window owns the copy).
fn running(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let mut cmd = std::process::Command::new("tasklist");
    cmd.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
}

/// Recovery copies left behind by a crash, newest first (copies of Glyphbind windows
/// that are still open are not offered).
pub fn pending() -> Vec<Recovery> {
    let mut out: Vec<Recovery> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|meta| {
            let pdf = meta.with_extension("pdf");
            let mut r: Recovery = serde_json::from_slice(&std::fs::read(&meta).ok()?).ok()?;
            (pdf.is_file() && !running(r.pid)).then(|| {
                r.pdf = pdf;
                r
            })
        })
        .collect();
    out.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
    out
}

/// Deletes a recovery copy the user chose not to recover.
pub fn discard(r: &Recovery) {
    let _ = std::fs::remove_file(&r.pdf);
    let _ = std::fs::remove_file(r.pdf.with_extension("json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_found_after_a_crash_and_cleared_after_save() {
        let original = PathBuf::from(format!("Z:/no-such-folder/glyphbind-recovery-test-{}.pdf", std::process::id()));
        clear(Some(&original));
        write(glyphbind_core::pages::blank_document(200.0, 200.0), Some(original.clone()));
        // Written in the background: wait for it.
        let found = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            pending().into_iter().find(|r| r.original.as_deref() == Some(original.as_path()))
        });
        let r = found.expect("recovery copy not written");
        assert!(lopdf::Document::load(&r.pdf).is_ok_and(|d| d.get_pages().len() == 1));
        clear(Some(&original));
        assert!(!pending().iter().any(|r| r.original.as_deref() == Some(original.as_path())));
    }
}
