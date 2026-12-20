//! Autosave and crash recovery: unsaved edits are copied to
//! %APPDATA%\Glyphbind\recovery every two minutes; a clean save, close or quit
//! removes the copy, so whatever is left at start-up survived a crash.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use glyphbind_core::DocumentSession;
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
    /// The document was going to be saved with a password, which the copy does not keep.
    #[serde(default)]
    pub protected: bool,
}

fn dir() -> PathBuf {
    crate::actions::settings_dir().join("recovery")
}

/// The latest write or removal of each slot: a copy still being written when its document is
/// saved or closed must not turn up afterwards.
static TICKETS: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());

fn tickets() -> MutexGuard<'static, BTreeMap<PathBuf, u64>> {
    TICKETS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One slot per file (FNV-1a of its path), so a file has at most one recovery copy; a document
/// that was never saved has one of its own (`id` is `DocumentSession::id`).
pub(crate) fn slot(original: Option<&Path>, id: u64) -> PathBuf {
    let key = original.map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_else(|| format!("untitled-{}-{id}", std::process::id()));
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3));
    dir().join(format!("{hash:016x}.pdf"))
}

/// Writes a recovery copy of `session` in the background (`doc` is the caller's clone of it).
pub fn write(mut doc: lopdf::Document, session: &DocumentSession) {
    let (original, protected) = (session.path.clone(), session.protection.is_some());
    let pdf = slot(original.as_deref(), session.id);
    let ticket = {
        let mut t = tickets();
        let n = t.entry(pdf.clone()).or_default();
        *n += 1;
        *n
    };
    std::thread::spawn(move || {
        let Ok(bytes) = glyphbind_core::save_bytes(&mut doc, true) else { return };
        if std::fs::create_dir_all(dir()).is_err() {
            return;
        }
        let tickets = tickets();
        if tickets.get(&pdf) != Some(&ticket) {
            return; // saved, closed or copied again meanwhile
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let meta = Recovery { pdf: pdf.clone(), original, saved_at: now, pid: std::process::id(), protected };
        let tmp = pdf.with_extension("tmp");
        if std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &pdf)).is_ok() {
            let _ = std::fs::write(pdf.with_extension("json"), serde_json::to_vec(&meta).unwrap_or_default());
        }
    });
}

/// Removes the recovery copy of a document (after it was saved, closed or discarded).
pub fn clear(original: Option<&Path>, id: u64) {
    let pdf = slot(original, id);
    let mut tickets = tickets();
    *tickets.entry(pdf.clone()).or_default() += 1;
    let _ = std::fs::remove_file(&pdf);
    let _ = std::fs::remove_file(pdf.with_extension("json"));
}

/// Whether process `pid` is running (another Glyphbind window owns the copy).
fn running(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    if !cfg!(windows) {
        return std::process::Command::new("ps").args(["-p", &pid.to_string()]).output().is_ok_and(|o| o.status.success());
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

/// Makes the copy of a recovered document that of its new session, so it is still there if
/// Glyphbind stops again before the document is saved.
pub fn adopt(r: &Recovery, id: u64) {
    let pdf = slot(r.original.as_deref(), id);
    if pdf != r.pdf && std::fs::rename(&r.pdf, &pdf).is_err() {
        return; // the old copy stays, and is offered again
    }
    let meta = Recovery { pid: std::process::id(), ..r.clone() };
    if std::fs::write(pdf.with_extension("json"), serde_json::to_vec(&meta).unwrap_or_default()).is_ok() && pdf != r.pdf {
        let _ = std::fs::remove_file(r.pdf.with_extension("json"));
    }
}

/// Deletes a recovery copy the user chose not to recover.
pub fn discard(r: &Recovery) {
    let _ = std::fs::remove_file(&r.pdf);
    let _ = std::fs::remove_file(r.pdf.with_extension("json"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(pdf: &Path) {
        assert!((0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(25));
            pdf.with_extension("json").is_file()
        }), "recovery copy not written");
    }

    fn blank() -> DocumentSession {
        DocumentSession::from_document(glyphbind_core::pages::blank_document(200.0, 200.0))
    }

    #[test]
    fn copy_is_found_after_a_crash_and_cleared_after_save() {
        let original = PathBuf::from(format!("Z:/no-such-folder/glyphbind-recovery-test-{}.pdf", std::process::id()));
        let mut s = blank();
        s.path = Some(original.clone());
        write(s.document.clone(), &s);
        wait_for(&slot(Some(&original), s.id));
        let find = || pending().into_iter().find(|r| r.original.as_deref() == Some(original.as_path()));
        let r = find().expect("not offered");
        assert!(lopdf::Document::load(&r.pdf).is_ok_and(|d| d.get_pages().len() == 1));
        clear(Some(&original), s.id);
        assert!(find().is_none());
    }

    #[test]
    fn new_documents_keep_separate_copies() {
        let (a, b) = (blank(), blank());
        let (pa, pb) = (slot(None, a.id), slot(None, b.id));
        write(a.document.clone(), &a);
        write(b.document.clone(), &b);
        wait_for(&pa);
        wait_for(&pb);
        clear(None, a.id);
        assert!(!pa.exists() && pb.exists(), "closing one new document removed the other's copy");
        // Recovered: the copy now belongs to the new session, and goes when that is saved.
        let r = pending().into_iter().find(|r| r.pdf == pb).unwrap();
        let c = blank();
        adopt(&r, c.id);
        assert!(!pb.exists() && !pb.with_extension("json").exists());
        assert!(pending().iter().any(|r| r.pdf == slot(None, c.id)));
        clear(None, c.id);
        assert!(!slot(None, c.id).exists());
    }

    #[test]
    fn a_copy_being_written_does_not_outlive_a_save() {
        let s = blank();
        write(s.document.clone(), &s);
        clear(None, s.id);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!slot(None, s.id).exists());
    }
}
