//! LaTeX / Typst workflow: reload the PDF when the compiler rewrites it (keeping the page and
//! zoom), SyncTeX inverse search (Ctrl+click → the source line in your editor) and forward
//! search (the editor runs `glyphbind-app paper.pdf --forward paper.tex:LINE`; a window that
//! is already open picks the request up).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::state::GlyphbindApp;

/// Where a forward-search request waits for a running window.
fn request_file() -> PathBuf {
    std::env::temp_dir().join("glyphbind-forward-request.txt")
}

/// `--forward FILE:LINE` (or `--forward FILE LINE`) from the command line.
pub fn parse_forward(args: &[std::ffi::OsString]) -> Option<(PathBuf, u32)> {
    let i = args.iter().position(|a| a == "--forward")?;
    let a = args.get(i + 1)?.to_string_lossy().into_owned();
    if let Some((f, l)) = a.rsplit_once(':').filter(|(f, l)| !f.is_empty() && l.chars().all(|c| c.is_ascii_digit()) && !l.is_empty()) {
        return Some((PathBuf::from(f), l.parse().ok()?));
    }
    Some((PathBuf::from(a), args.get(i + 2)?.to_string_lossy().parse().ok()?))
}

/// Held (locked) while a Glyphbind window is open, so a second `glyphbind-app file.pdf` (a
/// double-click in Explorer) knows at once to hand the file to that window as a tab instead of
/// opening a window of its own.
fn window_lock() -> PathBuf {
    std::env::temp_dir().join("glyphbind-window.lock")
}

/// True when another Glyphbind window is open (it holds the lock).
pub fn window_open() -> bool {
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(window_lock()).is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Marks this window as the one that takes files from later launches, and wakes it when a
/// request arrives (an idle window draws no frames, so it would not look otherwise).
pub fn claim_window(ctx: egui::Context) {
    static LOCK: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
    let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(window_lock()) else { return };
    if f.try_lock().is_err() {
        return; // another window has it
    }
    let _ = LOCK.set(f);
    let _ = std::thread::Builder::new().name("hand-over".into()).spawn(move || loop {
        std::thread::sleep(Duration::from_millis(250));
        if request_file().exists() {
            ctx.request_repaint();
        }
    });
}

/// Hands files from this launch to the open window (each opens there as a tab, or shows its
/// tab if it is already open); true when the window took them all.
pub fn hand_over_files(files: &[PathBuf]) -> bool {
    if files.is_empty() {
        return hand_over(Path::new(""), Path::new(PAGE_REQUEST), 0);
    }
    files.iter().all(|f| hand_over(f, Path::new(PAGE_REQUEST), 0))
}

/// In a hand-over request, in place of the .tex file: "just go to this page" (deep links).
pub const PAGE_REQUEST: &str = "#page";

/// Hands a forward search to a Glyphbind window that is already open: true if one took it
/// within two seconds (then this process can exit). With `tex` = [`PAGE_REQUEST`], `line`
/// is a page to show.
pub fn hand_over(pdf: &Path, tex: &Path, line: u32) -> bool {
    let f = request_file();
    let abs = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let tex = if tex == Path::new(PAGE_REQUEST) { tex.to_path_buf() } else { abs(tex) };
    if std::fs::write(&f, format!("{}\n{}\n{line}\n", abs(pdf).display(), tex.display())).is_err() {
        return false;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        if !f.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&f);
    false
}

/// Once a second (sooner when [`claim_window`] wakes it): a waiting request from another launch, and whether the open file changed on
/// disk (reloaded once it has stopped changing, if there are no unsaved edits).
pub fn poll(app: &mut GlyphbindApp) {
    if app.tex_poll.elapsed() < Duration::from_millis(900) {
        return;
    }
    app.tex_poll = Instant::now();
    if let Ok(text) = std::fs::read_to_string(request_file()) {
        let _ = std::fs::remove_file(request_file());
        let mut l = text.lines();
        if let (Some(pdf), Some(tex), Some(line)) = (l.next(), l.next(), l.next().and_then(|n| n.trim().parse().ok())) {
            if !pdf.is_empty() {
                app.open_path(PathBuf::from(pdf));
            }
            // Bring this window to the front, where the file is now shown.
            app.raise_window = true;
            if tex == PAGE_REQUEST {
                if app.session.is_some() && line >= 1 && line <= app.page_count() {
                    app.select_page(line);
                }
            } else {
                forward_search(app, Path::new(tex), line);
            }
        }
    }
    if !app.settings.auto_reload.unwrap_or(true) || app.is_dirty() {
        return;
    }
    let Some(path) = app.session.as_ref().and_then(|s| s.path.clone()) else { return };
    let Ok(meta) = std::fs::metadata(&path) else { return };
    let stamp = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
    match app.file_stamp.clone() {
        Some((p, known, pending)) if p == path => {
            if stamp == known {
                app.file_stamp = Some((p, known, None));
            } else if pending == Some(stamp) {
                // Unchanged for a second: the compiler has finished writing.
                reload(app, &path);
                app.file_stamp = Some((path, stamp, None));
            } else {
                app.file_stamp = Some((p, known, Some(stamp)));
            }
        }
        _ => app.file_stamp = Some((path, stamp, None)),
    }
}

fn reload(app: &mut GlyphbindApp, path: &Path) {
    let (page, zoom, fw, fp) = (app.selected_page, app.zoom, app.fit_width, app.fit_page);
    match glyphbind_core::DocumentSession::open(path) {
        Ok(s) => {
            app.replace_session(s);
            let n = app.page_count().max(1);
            app.zoom = zoom;
            app.fit_width = fw;
            app.fit_page = fp;
            app.select_page(page.min(n));
            app.synctex = None;
            app.status_message = format!("Reloaded {} (changed on disk)", crate::actions::display_name(path));
        }
        // Half-written files fail to open: the next change tries again.
        Err(_) => {}
    }
}

fn synctex(app: &mut GlyphbindApp) -> Option<&glyphbind_core::synctex::SyncTex> {
    let pdf = app.session.as_ref()?.path.clone()?;
    if app.synctex.as_ref().is_none_or(|(p, _)| *p != pdf) {
        let st = glyphbind_core::synctex::SyncTex::for_pdf(&pdf).ok()?;
        app.synctex = Some((pdf, st));
    }
    app.synctex.as_ref().map(|(_, s)| s)
}

/// Shows where `line` of `tex` is in the PDF, with a short flash.
pub fn forward_search(app: &mut GlyphbindApp, tex: &Path, line: u32) {
    let Some(st) = synctex(app) else {
        app.status_message = "No SyncTeX data beside this PDF (compile with -synctex=1)".into();
        return;
    };
    let Some((page, r)) = st.forward(tex, line) else {
        app.status_message = format!("Line {line} of {} is not in this PDF", tex.display());
        return;
    };
    let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
    let Ok((w, h)) = glyphbind_core::stamp::page_display_size(doc, page) else { return };
    let a = glyphbind_core::stamp::page_frac_to_user(doc, page, r[0] / w, r[1] / h).unwrap_or((0.0, 0.0));
    let b = glyphbind_core::stamp::page_frac_to_user(doc, page, r[2] / w, r[3] / h).unwrap_or((0.0, 0.0));
    let bbox = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
    app.select_page(page);
    app.cite_flash = Some((page, bbox, Instant::now()));
    app.status_message = format!("{}:{line} → page {page}", tex.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
}

/// Ctrl+click at (fx, fy) of `page`: opens the source line in the editor.
pub fn inverse_search(app: &mut GlyphbindApp, page: u32, fx: f64, fy: f64) -> bool {
    let Some(doc) = app.session.as_ref().map(|s| s.document.clone()) else { return false };
    let Ok((w, h)) = glyphbind_core::stamp::page_display_size(&doc, page) else { return false };
    let template = app.settings.synctex_editor.clone().unwrap_or_else(|| DEFAULT_EDITOR.into());
    let Some(st) = synctex(app) else { return false };
    let Some((file, line)) = st.inverse(page, fx * w, fy * h) else {
        app.status_message = "No source line found there".into();
        return true;
    };
    match glyphbind_core::synctex::editor_command(&template, &file, line) {
        Some((prog, args)) => {
            // Through cmd so that editors installed as .cmd scripts (VS Code's `code`) start.
            let mut cmd = std::process::Command::new("cmd");
            cmd.arg("/C").arg(&prog).args(&args);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            app.status_message = match cmd.spawn() {
                Ok(_) => format!("{}:{line}", file.display()),
                Err(e) => format!("⚠ Could not start the editor ({prog}): {e}"),
            };
        }
        None => app.status_message = "⚠ Set the editor command (View menu) first".into(),
    }
    true
}

/// VS Code; others: `nvim --server \\.\pipe\nvim --remote-send ":%l<CR>"`, `emacsclient +%l "%f"`,
/// `"C:\Program Files\Notepad++\notepad++.exe" -n%l "%f"`.
pub const DEFAULT_EDITOR: &str = "code -g \"%f:%l\"";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_argument_forms() {
        let a: Vec<std::ffi::OsString> = ["paper.pdf", "--forward", "C:\\thesis\\ch2.tex:118"].iter().map(Into::into).collect();
        assert_eq!(parse_forward(&a), Some((PathBuf::from("C:\\thesis\\ch2.tex"), 118)));
        let b: Vec<std::ffi::OsString> = ["--forward", "ch2.tex", "7"].iter().map(Into::into).collect();
        assert_eq!(parse_forward(&b), Some((PathBuf::from("ch2.tex"), 7)));
        assert_eq!(parse_forward(&["x.pdf".into()]), None);
    }
}
