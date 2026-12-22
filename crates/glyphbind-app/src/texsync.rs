//! LaTeX / Typst workflow: reload the PDF when the compiler rewrites it (keeping the page and
//! zoom), SyncTeX inverse search (Ctrl+click → the source line in your editor) and forward
//! search (the editor runs `glyphbind-app paper.pdf --forward paper.tex:LINE`; a window that
//! is already open picks the request up).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::state::GlyphbindApp;

/// Where later launches leave requests (files to open, forward searches, deep links) for the
/// open window, one file each, and where the window's lock lives.
fn handover_dir() -> PathBuf {
    std::env::temp_dir().join("glyphbind-handover")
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

// One window. The first launch takes a lock file at once (before its window is even up) and
// answers later launches from a background thread, so a request is taken even while the window
// is busy, minimized or still starting. Every later launch (Explorer starts one per file when
// several are opened together) leaves its own request file and exits when it is taken.

/// Requests taken by the hand-over thread, for the window to act on (next frame).
static QUEUE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// The window, to wake when a request comes (an idle window draws no frames).
static CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// First thing at start: true if this launch is to be the window (no other Glyphbind window
/// holds the lock); it then takes requests from later launches from now on. False: another
/// window is open, hand the files to it ([`hand_over_files`]).
pub fn claim() -> bool {
    claim_in(&handover_dir(), &QUEUE)
}

fn claim_in(dir: &Path, queue: &'static std::sync::Mutex<Vec<String>>) -> bool {
    let _ = std::fs::create_dir_all(dir);
    let Ok(lock) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("window.lock")) else { return true };
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return false,
        Err(_) => return true, // no locking here: just be a window
    }
    // For later launches: who to let come to the front (Windows only lets the launch that
    // the user started bring a window forward, unless it passes that right on).
    let _ = std::fs::write(dir.join("window.pid"), std::process::id().to_string());
    let dir = dir.to_path_buf();
    let _ = std::thread::Builder::new().name("hand-over".into()).spawn(move || {
        let _lock = lock; // held while this process runs
        loop {
            if take_requests(&dir, queue) {
                if let Some(ctx) = CTX.get() {
                    ctx.request_repaint();
                }
                raise_own_window();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    true
}

/// Moves waiting requests into [`QUEUE`], oldest first, removing each file (which tells its
/// launch it was taken). True if there were any.
fn take_requests(dir: &Path, queue: &std::sync::Mutex<Vec<String>>) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "req")).collect();
    files.sort();
    let mut any = false;
    for f in files {
        // Left behind by a launch that gave up (or crashed) long ago: not wanted any more.
        if std::fs::metadata(&f).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(60)) {
            let _ = std::fs::remove_file(&f);
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&f) {
            if std::fs::remove_file(&f).is_ok() {
                queue.lock().unwrap_or_else(|e| e.into_inner()).push(text);
                any = true;
            }
        }
    }
    any
}

/// The window, once it is up: requests that came while it was starting are acted on at once.
pub fn attach(ctx: egui::Context) {
    if !QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        ctx.request_repaint();
    }
    let _ = CTX.set(ctx);
}

/// Opens `pdf` in this window's next frame, at `page` (0 = where it was left).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn enqueue(pdf: &Path, page: u32) {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push(format!("{}\n{PAGE_REQUEST}\n{page}\n", pdf.display()));
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

/// Brings this process's window forward (also from minimized), from any thread.
fn raise_own_window() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindowAsync, SW_RESTORE};
        unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> BOOL {
            let mut pid = 0u32;
            // SAFETY: hwnd comes from EnumWindows; pid is a valid out pointer.
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
                // The window has a title; winit's own message window (also "visible") has none.
                if pid == std::process::id() && IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
                    if IsIconic(hwnd) != 0 {
                        ShowWindowAsync(hwnd, SW_RESTORE);
                    }
                    SetForegroundWindow(hwnd);
                    return 0; // found it
                }
            }
            1
        }
        // SAFETY: the callback only reads the window handles it is given.
        unsafe {
            EnumWindows(Some(each), 0);
        }
    }
}

/// Lets the open window come to the front (see [`claim_in`]).
fn allow_window_forward(dir: &Path) {
    #[cfg(windows)]
    if let Some(pid) = std::fs::read_to_string(dir.join("window.pid")).ok().and_then(|s| s.trim().parse::<u32>().ok()) {
        // SAFETY: plain call with a process id.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
        }
    }
    #[cfg(not(windows))]
    let _ = dir;
}

/// Hands files from this launch to the open window (each opens there as a tab, or shows its
/// tab if it is already open; none just brings the window forward); true when it took them all.
pub fn hand_over_files(files: &[PathBuf]) -> bool {
    if files.is_empty() {
        return hand_over(Path::new(""), Path::new(PAGE_REQUEST), 0);
    }
    files.iter().all(|f| hand_over(f, Path::new(PAGE_REQUEST), 0))
}

/// In a hand-over request, in place of the .tex file: "just go to this page" (deep links).
pub const PAGE_REQUEST: &str = "#page";

/// Hands a request to the open window: true once it has taken it (then this launch can exit).
/// `tex` is a forward search's source file, or [`PAGE_REQUEST`] with `line` a page to show.
pub fn hand_over(pdf: &Path, tex: &Path, line: u32) -> bool {
    hand_over_in(&handover_dir(), pdf, tex, line)
}

fn hand_over_in(dir: &Path, pdf: &Path, tex: &Path, line: u32) -> bool {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let abs = |p: &Path| if p.as_os_str().is_empty() { PathBuf::new() } else { std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()) };
    let tex = if tex == Path::new(PAGE_REQUEST) { tex.to_path_buf() } else { abs(tex) };
    // Named by time, so the window opens files in the order they came; written under another
    // name first, so the window never reads half a request.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let name = format!("{nanos:024}-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let (tmp, req) = (dir.join(format!("{name}.tmp")), dir.join(format!("{name}.req")));
    let _ = std::fs::create_dir_all(dir);
    if std::fs::write(&tmp, format!("{}\n{}\n{line}\n", abs(pdf).display(), tex.display())).is_err() || std::fs::rename(&tmp, &req).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    allow_window_forward(dir);
    // The window's thread answers within a few hundredths of a second; ten seconds covers a
    // window that is itself still starting.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if !req.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(&req);
    false
}

/// Every frame: requests from other launches (taken by the hand-over thread); once a second,
/// whether the open file changed on disk (reloaded once it has stopped changing, if there are no
/// unsaved edits).
pub fn poll(app: &mut GlyphbindApp) {
    let requests = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()));
    for text in requests {
        act_on(app, &text);
    }
    if app.tex_poll.elapsed() < Duration::from_millis(900) {
        return;
    }
    app.tex_poll = Instant::now();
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

/// One request from another launch: "PDF\nTEX-or-#page\nLINE-or-PAGE\n".
fn act_on(app: &mut GlyphbindApp, text: &str) {
    let mut l = text.lines();
    let (Some(pdf), Some(tex), Some(line)) = (l.next(), l.next(), l.next().and_then(|n| n.trim().parse::<u32>().ok())) else { return };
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

    /// Explorer starts one launch per file when several are opened together: one window takes
    /// the lock, and every other launch's file is taken (none opens a window of its own).
    #[test]
    fn many_launches_at_once_reach_one_window() {
        let dir = std::env::temp_dir().join(format!("glyphbind-handover-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        static TAKEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        assert!(claim_in(&dir, &TAKEN), "the first launch is the window");
        assert!(!claim_in(&dir, &TAKEN), "a second launch finds the window");
        let launches: Vec<_> = (0..8)
            .map(|i| {
                let dir = dir.clone();
                std::thread::spawn(move || hand_over_in(&dir, Path::new(&format!("handover-test-{i}.pdf")), Path::new(PAGE_REQUEST), 0))
            })
            .collect();
        assert!(launches.into_iter().all(|t| t.join().unwrap()), "every launch was answered");
        let left = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "req" || x == "tmp")).count();
        assert_eq!(left, 0, "no request left behind");
        let mut taken: Vec<String> = TAKEN.lock().unwrap().iter().filter_map(|r| r.lines().next().map(|l| l.rsplit(['\\', '/']).next().unwrap_or(l).to_string())).collect();
        taken.sort();
        assert_eq!(taken, (0..8).map(|i| format!("handover-test-{i}.pdf")).collect::<Vec<_>>());
        // ponytail: the window thread keeps this lock for the rest of the test run, so the folder stays.
    }
}
