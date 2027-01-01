//! File actions, guarded against losing unsaved changes.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::PathBuf;

use glyphbind_core::pages::{blank_document, merge_documents};
use glyphbind_core::DocumentSession;

use crate::state::{GlyphbindApp, JobResult, Pending, PAPER};

fn pdf_dialog() -> crate::dialog::FileDialog {
    let d = crate::dialog::FileDialog::new().add_filter("PDF documents", &["pdf"]);
    match crate::settings::last_dir() {
        Some(dir) if dir.is_dir() => d.set_directory(dir),
        _ => d,
    }
}

/// Runs `action` now, or asks to save first when the document has unsaved changes.
pub fn request(app: &mut GlyphbindApp, ctx: &egui::Context, action: Pending) {
    // Opening something adds a tab, so only closing and quitting can lose changes.
    if app.is_dirty() && matches!(action, Pending::Close | Pending::Quit) {
        app.pending = Some(action);
    } else {
        run(app, ctx, action);
    }
}

/// Performs `action` unconditionally (unsaved changes already dealt with).
pub fn run(app: &mut GlyphbindApp, ctx: &egui::Context, action: Pending) {
    match action {
        Pending::Open => {
            crate::dialog::pick_file(app, pdf_dialog().add_filter("XPS documents", &["xps", "oxps"]), |app, path| app.open_path(path));
        }
        #[cfg(mobile)]
        Pending::OpenPath(path) => crate::mobile::reopen(app, path),
        #[cfg(not(mobile))]
        Pending::OpenPath(path) => app.open_path(path),
        Pending::Merge => combine(app),
        Pending::New => {
            let (name, w, h) = PAPER[app.blank_size];
            app.open_session(DocumentSession::from_document(blank_document(w, h)));
            app.status_message = format!("New blank {name} document.");
        }
        Pending::Close => app.close_tab(),
        Pending::Quit => {
            // Other tabs with unsaved changes are asked about one by one.
            if app.dirty_background_tab().is_some() {
                app.close_tab();
                if !app.is_dirty() {
                    if let Some(i) = app.dirty_background_tab() {
                        app.switch_tab(i);
                    }
                }
                app.pending = app.is_dirty().then_some(Pending::Quit);
                if app.pending.is_none() {
                    app.allow_quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else {
                app.allow_quit = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

/// Opens a file from the recent list; one that has gone is removed from the list.
pub fn open_recent(app: &mut GlyphbindApp, ctx: &egui::Context, path: PathBuf) {
    if path.is_file() {
        request(app, ctx, Pending::OpenPath(path));
    } else {
        app.status_message = format!("{} no longer exists; removed it from the recent files.", display_name(&path));
        app.settings.forget(&path);
        app.settings.save();
    }
}

/// File name for lists, e.g. "Ballaran_2012_EPSL.pdf".
pub fn display_name(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// Renames the open (saved, unchanged) file in its folder, e.g. to "Author_Year_Journal_Title.pdf".
pub fn rename_current(app: &mut GlyphbindApp, new_name: &str) {
    let Some(old) = app.session.as_ref().and_then(|s| s.path.clone()) else { return };
    if app.is_dirty() {
        app.status_message = "Save the changes first, then rename.".into();
        return;
    }
    let target = old.with_file_name(new_name);
    if target == old {
        app.status_message = "The file already has this name.".into();
        return;
    }
    // On Windows and macOS a new name that differs only in letter case finds the file itself.
    if target.exists() && std::fs::canonicalize(&target).ok() != std::fs::canonicalize(&old).ok() {
        app.status_message = format!("⚠ {} already exists in that folder.", new_name);
        return;
    }
    match std::fs::rename(&old, &target) {
        Ok(()) => {
            app.settings.forget(&old);
            if let Some(s) = &mut app.session {
                s.path = Some(target.clone());
            }
            app.remember_position();
            app.status_message = format!("Renamed to {new_name}");
        }
        Err(e) => app.status_message = format!("⚠ Could not rename: {e}"),
    }
}

/// The user manual (docs/USER_MANUAL.pdf, built in), opened as a tab.
pub fn open_manual(app: &mut GlyphbindApp) {
    crate::manual::open(app);
}

pub fn combine(app: &mut GlyphbindApp) {
    crate::dialog::pick_files(app, pdf_dialog().set_title("Choose the PDFs to combine, in order"), |app, paths| {
        if paths.len() < 2 {
            app.status_message = "Pick at least two PDFs to combine.".into();
            return;
        }
        match merge_documents(&paths) {
            Ok(doc) => {
                app.open_session(DocumentSession::from_document(doc));
                app.status_message = format!("Combined {} files into a new document.", paths.len());
            }
            Err(e) => app.status_message = format!("⚠ Combine failed: {e}"),
        }
    });
}

/// Saves to the current path, or asks for one. Returns true when saved.
pub fn save(app: &mut GlyphbindApp) -> bool {
    app.finish_type_box();
    match app.session.as_ref().and_then(|s| s.path.clone()) {
        // Saving edits over a signed file breaks its signatures: ask first.
        Some(_) if !app.sig_status.is_empty() && app.is_dirty() && !app.sig_save_confirmed => {
            app.confirm_sig_save = true;
            false
        }
        // The damaged file may hold more than could be read: never write over it unasked.
        Some(path) if app.session.as_ref().is_some_and(|s| !s.repaired) => save_to(app, path),
        _ => save_as(app),
    }
}

pub fn save_as(app: &mut GlyphbindApp) -> bool {
    if app.session.is_none() {
        return false;
    }
    let name = app.file_name();
    match pdf_dialog().set_file_name(&name).save_file() {
        Some(path) => save_to(app, path),
        None => false,
    }
}

fn save_to(app: &mut GlyphbindApp, path: PathBuf) -> bool {
    let Some(session) = &mut app.session else { return false };
    let (before, id) = (session.path.clone(), session.id);
    match session.save_as(&path) {
        Ok(()) => {
            // Saved: the recovery copy (under the old or new name) is no longer needed.
            crate::recovery::clear(before.as_deref(), id);
            crate::recovery::clear(Some(&path), id);
            let lock = if session.protection.is_some() { " (password protected)" } else { "" };
            app.status_message = format!("Saved {}{lock}", display_name(&path));
            // Our own save, not a change by another program: the watcher starts afresh. (It read
            // the file in again a second later, and the undo steps were gone.)
            app.file_stamp = None;
            #[cfg(mobile)]
            crate::mobile::saved(&path);
            sync_notes(app, &path);
            true
        }
        Err(e) => {
            app.status_message = format!("⚠ Save failed: {e}");
            false
        }
    }
}

/// Writes the saved document's highlights and notes to the notes folder, when one is set.
fn sync_notes(app: &mut GlyphbindApp, saved: &std::path::Path) {
    let (Some(dir), Some(s)) = (app.settings.notes_folder.clone(), &app.session) else { return };
    let notes = glyphbind_core::annotations::review_notes(&s.document);
    if notes.is_empty() {
        return;
    }
    let title = saved.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let md = format!("{}\nSource: [{}](<{}>)\n", glyphbind_core::annotations::notes_markdown(&notes, &title), title, saved.display());
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("{title}.md")), md)) {
        app.status_message = format!("⚠ Saved, but the notes could not be written: {e}");
    }
}

/// Saves a document produced by an export (extract / split part) to a chosen path.
pub fn save_new_document(app: &mut GlyphbindApp, mut doc: lopdf::Document, suggested: &str) {
    if let Some(path) = pdf_dialog().set_file_name(suggested).save_file() {
        match glyphbind_core::save_bytes(&mut doc, true).map_err(|e| e.to_string()).and_then(|b| glyphbind_core::write_file(&path, &b).map_err(|e| e.to_string())) {
            Ok(()) => app.status_message = format!("Saved {}", display_name(&path)),
            Err(e) => app.status_message = format!("⚠ Save failed: {e}"),
        }
    }
}

/// The open file's name without extension, for naming exports.
pub fn stem(app: &GlyphbindApp) -> String {
    let name = app.file_name();
    name.strip_suffix(".pdf").or_else(|| name.strip_suffix(".PDF")).unwrap_or(&name).to_string()
}

/// Builds a PDF from image files (one page each) and opens it.
pub fn images_to_pdf(app: &mut GlyphbindApp) {
    let dialog = crate::dialog::FileDialog::new().add_filter("Images", &["jpg", "jpeg", "png"]).set_title("Choose images, in order");
    crate::dialog::pick_files(app, dialog, |app, paths| {
        let images: Result<Vec<Vec<u8>>, _> = paths.iter().map(std::fs::read).collect();
        let result = images.map_err(|e| e.to_string()).and_then(|imgs| glyphbind_core::media::images_to_pdf(&imgs).map_err(|e| e.to_string()));
        match result {
            Ok(doc) => {
                app.open_session(DocumentSession::from_document(doc));
                app.status_message = format!("Created a PDF from {} image(s).", paths.len());
            }
            Err(e) => app.status_message = format!("⚠ {e}"),
        }
    });
}

/// Prints a given document (odd / even pages, grayscale, an area) through the print dialog.
pub fn print_document(app: &mut GlyphbindApp, doc: lopdf::Document, what: &str) {
    let pages = doc.get_pages().len() as u32;
    let title = format!("{} ({what})", app.file_name());
    // ponytail: synchronous here (the dialog is modal anyway); a job like `print` if big scans make it slow.
    let _ = pages;
    app.status_message = match crate::print::print(&doc, 1, &title) {
        Ok(m) => m,
        Err(e) => format!("⚠ Print failed: {e}"),
    };
}

/// Prints the current document (as edited): the system print dialog chooses printer,
/// pages and copies; Glyphbind renders the pages itself, so no other PDF program is needed.
pub fn print(app: &mut GlyphbindApp, ctx: &egui::Context) {
    let Some(session) = &app.session else { return };
    let doc = session.document.clone();
    let current = app.selected_page;
    let title = session.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Glyphbind document".into());
    app.spawn_job(ctx, "Printing", move || {
        let result = crate::print::print(&doc, current, &title);
        JobResult::Status(match result {
            Ok(msg) => msg,
            Err(e) => format!("⚠ Print failed: {e}"),
        })
    });
}

/// File → Create PDF Portfolio: pick files (any type), save the portfolio, open it.
pub fn create_portfolio(app: &mut GlyphbindApp) {
    crate::dialog::pick_files(app, crate::dialog::FileDialog::new().set_title("Files for the portfolio"), |app, files| {
        let title = files.first().and_then(|f| f.parent()).and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Portfolio".into());
        let Some(out) = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{title} portfolio.pdf")).save_file() else { return };
        let mut items = Vec::new();
        for f in &files {
            match std::fs::read(f) {
                Ok(b) => items.push((f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), b)),
                Err(e) => {
                    app.status_message = format!("⚠ {}: {e}", f.display());
                    return;
                }
            }
        }
        match glyphbind_core::create::create_portfolio(&title, &items).and_then(|mut d| glyphbind_core::save_bytes(&mut d, true)).and_then(|b| std::fs::write(&out, b).map_err(Into::into)) {
            Ok(()) => {
                app.open_path(out);
                app.left_tab = crate::state::LeftTab::Attachments;
                app.show_left = true;
            }
            Err(e) => app.status_message = format!("⚠ {e}"),
        }
    });
}

/// Opens a new message in the default mail program with the document attached (as it
/// is now, unsaved edits included), like Acrobat's "Send file by e-mail".
pub fn send_by_email(app: &mut GlyphbindApp, ctx: &egui::Context) {
    let Some(session) = &app.session else { return };
    let name = session.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
    // The document as it is now, protected as it would be saved.
    let mut copy = glyphbind_core::DocumentSession::from_document(session.document.clone());
    copy.protection = session.protection.clone();
    app.spawn_job(ctx, "Opening your mail program", move || {
        let dir = std::env::temp_dir().join(format!("glyphbind-mail-{}", std::process::id()));
        let path = dir.join(&name);
        let result = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| copy.save_as(&path).map_err(|e| e.to_string())).and_then(|_| mapi_send(&path, &name));
        JobResult::Status(match result {
            Ok(true) => format!("Mail program opened with {name} attached"),
            Ok(false) => "E-mail cancelled".into(),
            Err(e) => format!("⚠ {e}"),
        })
    });
}

/// File → Share (iPhone, iPad): the document as it is now goes to the system's share sheet.
#[cfg(target_os = "ios")]
pub fn share(app: &mut GlyphbindApp) {
    let Some(session) = &app.session else { return };
    let name = session.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
    let mut copy = glyphbind_core::DocumentSession::from_document(session.document.clone());
    copy.protection = session.protection.clone();
    let dir = std::env::temp_dir().join("share");
    let path = dir.join(name);
    let saved = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| copy.save_as(&path).map_err(|e| e.to_string()));
    app.status_message = match saved {
        Ok(()) if crate::mobile::share(&path) => "Choose where to send it.".into(),
        Ok(()) => "⚠ Could not open the share sheet.".into(),
        Err(e) => format!("⚠ {e}"),
    };
}

/// Simple MAPI: a message with `path` attached, shown in the mail program's own window.
/// Ok(false) when the user cancelled.
#[cfg(windows)]
fn mapi_send(path: &std::path::Path, name: &str) -> Result<bool, String> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    #[repr(C)]
    struct FileDesc {
        reserved: u32,
        flags: u32,
        position: u32,
        path: *const u16,
        name: *const u16,
        file_type: *const c_void,
    }
    #[repr(C)]
    struct Message {
        reserved: u32,
        subject: *const u16,
        note: *const u16,
        message_type: *const u16,
        date: *const u16,
        conversation: *const u16,
        flags: u32,
        originator: *const c_void,
        recip_count: u32,
        recips: *const c_void,
        file_count: u32,
        files: *const FileDesc,
    }
    type SendMail = unsafe extern "system" fn(usize, usize, *const Message, u32, u32) -> u32;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (wpath, wname, subject) = (wide(&path.to_string_lossy()), wide(name), wide(name));
    let file = FileDesc { reserved: 0, flags: 0, position: u32::MAX, path: wpath.as_ptr(), name: wname.as_ptr(), file_type: std::ptr::null() };
    let msg = Message {
        reserved: 0,
        subject: subject.as_ptr(),
        note: std::ptr::null(),
        message_type: std::ptr::null(),
        date: std::ptr::null(),
        conversation: std::ptr::null(),
        flags: 0,
        originator: std::ptr::null(),
        recip_count: 0,
        recips: std::ptr::null(),
        file_count: 1,
        files: &file,
    };
    let lib = unsafe { LoadLibraryW(wide("mapi32.dll").as_ptr()) };
    if lib.is_null() {
        return Err("No mail program is set up in Windows (Settings → Apps → Default apps → Mail)".into());
    }
    let Some(f) = (unsafe { GetProcAddress(lib, c"MAPISendMailW".as_ptr().cast()) }) else {
        return Err("The mail program does not support sending files from other programs".into());
    };
    let send: SendMail = unsafe { std::mem::transmute(f) };
    const MAPI_LOGON_UI: u32 = 0x1;
    const MAPI_DIALOG: u32 = 0x8;
    match unsafe { send(0, 0, &msg, MAPI_LOGON_UI | MAPI_DIALOG, 0) } {
        0 => Ok(true),
        1 => Ok(false),
        code => Err(format!("The mail program could not open a message (MAPI error {code}); is a desktop mail program such as Outlook or Thunderbird the default?")),
    }
}

/// macOS: Mail opens with the file attached. Linux: xdg-email (Thunderbird, Evolution…).
#[cfg(not(windows))]
fn mapi_send(path: &std::path::Path, _: &str) -> Result<bool, String> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.args(["-a", "Mail"]).arg(path);
        c
    } else {
        let mut c = std::process::Command::new("xdg-email");
        c.arg("--attach").arg(path);
        c
    };
    match cmd.status() {
        Ok(s) if s.success() => Ok(true),
        Ok(_) => Err("The mail program could not open a message with the file attached".into()),
        Err(_) if cfg!(target_os = "linux") => Err("Sending needs xdg-email: install xdg-utils with your package manager".into()),
        Err(e) => Err(format!("No mail program found: {e}")),
    }
}

/// Starts a helper program without a console window (the app is a GUI program).
#[cfg_attr(mobile, allow(dead_code))]
fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = cmd;
}

/// Reading aloud in progress: a speech program, or Android's voice.
pub struct Speech(#[cfg(not(mobile))] std::process::Child);

impl Speech {
    pub fn stop(&mut self) {
        #[cfg(mobile)]
        crate::mobile::stop_speaking();
        #[cfg(not(mobile))]
        let _ = self.0.kill();
    }

    pub fn done(&mut self) -> bool {
        #[cfg(mobile)]
        return crate::mobile::speech_done();
        #[cfg(not(mobile))]
        !matches!(self.0.try_wait(), Ok(None))
    }
}

/// Reads the current page aloud with the system voice; calling again stops.
pub fn toggle_read_aloud(app: &mut GlyphbindApp) {
    if let Some(mut child) = app.speech.take() {
        child.stop();
        app.status_message = "Stopped reading.".into();
        return;
    }
    let text = app.session.as_ref().map(|s| glyphbind_core::inspect::extract_page_text(&s.document, app.selected_page)).unwrap_or_default();
    if text.trim().is_empty() {
        app.status_message = "This page has no text to read (run OCR on scans first).".into();
        return;
    }
    let what = format!("Reading page {} aloud…", app.selected_page);
    speak(app, text, what);
}

/// Reads the selected text aloud, or stops reading.
pub fn read_selection(app: &mut GlyphbindApp) {
    if app.speech.is_some() {
        return toggle_read_aloud(app);
    }
    let text = app.text_selection.as_ref().map(|s| s.text()).unwrap_or_default();
    speak(app, text, "Reading the selected text aloud…".into());
}

/// Reads from the current page to the end of the document (Acrobat's "Read to End").
pub fn read_to_end(app: &mut GlyphbindApp) {
    if let Some(mut child) = app.speech.take() {
        child.stop();
    }
    let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
    let from = app.selected_page;
    let text: String = (from..=app.page_count()).map(|p| glyphbind_core::text::page_text(doc, p)).collect::<Vec<_>>().join("
");
    if text.trim().is_empty() {
        app.status_message = "No text to read from here on (run OCR on scans first).".into();
        return;
    }
    speak(app, text, format!("Reading aloud from page {from} to the end…"));
}

/// Pauses or resumes reading aloud (the speech process is suspended).
pub fn pause_speech(app: &mut GlyphbindApp) {
    #[cfg(mobile)]
    let _ = app; // Android's voices cannot be paused
    #[cfg(all(unix, not(mobile)))]
    {
        let Some(child) = &app.speech else { return };
        let sig = if app.speech_paused { "-CONT" } else { "-STOP" };
        if std::process::Command::new("kill").args([sig, &child.0.id().to_string()]).status().is_ok_and(|s| s.success()) {
            app.speech_paused = !app.speech_paused;
            app.status_message = if app.speech_paused { "Reading paused.".into() } else { "Reading resumed.".into() };
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let Some(child) = &app.speech else { return };
        let name = if app.speech_paused { c"NtResumeProcess" } else { c"NtSuspendProcess" };
        let name16: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        let ntdll = unsafe { LoadLibraryW(name16.as_ptr()) };
        if ntdll.is_null() {
            return;
        }
        if let Some(f) = unsafe { GetProcAddress(ntdll, name.as_ptr().cast()) } {
            type Nt = unsafe extern "system" fn(*mut std::ffi::c_void) -> i32;
            let f: Nt = unsafe { std::mem::transmute(f) };
            if unsafe { f(child.0.as_raw_handle()) } >= 0 {
                app.speech_paused = !app.speech_paused;
                app.status_message = if app.speech_paused { "Reading paused.".into() } else { "Reading resumed.".into() };
            }
        }
    }
}

#[cfg(mobile)]
fn speak(app: &mut GlyphbindApp, text: String, what: String) {
    if crate::mobile::speak(&text) {
        app.speech = Some(Speech());
        app.status_message = what;
    } else {
        app.status_message = "⚠ Could not start reading aloud.".into();
    }
}

#[cfg(not(mobile))]
fn speak(app: &mut GlyphbindApp, text: String, what: String) {
    app.speech_paused = false;
    use std::io::Write;
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak([Console]::In.ReadToEnd())",
        ]);
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("say")
    } else {
        // espeak-ng is the usual package now; plain espeak on older systems.
        let ng = std::process::Command::new("espeak-ng").arg("--version").output().is_ok();
        let mut c = std::process::Command::new(if ng { "espeak-ng" } else { "espeak" });
        c.arg("--stdin");
        c
    };
    hide_console(&mut cmd);
    match cmd.stdin(std::process::Stdio::piped()).spawn() {
        Ok(mut child) => {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            app.speech = Some(Speech(child));
            app.status_message = what;
        }
        Err(e) => app.status_message = if cfg!(target_os = "linux") { "⚠ Reading aloud needs a voice: install espeak-ng with your package manager.".to_string() } else { format!("⚠ No speech engine available: {e}") },
    }
}

/// Signs the current document with the loaded digital ID, saves the signed copy
/// under a new name and opens it (so what is shown is exactly what was signed).
pub fn sign_digitally(app: &mut GlyphbindApp, page: u32, rect: Option<[f64; 4]>) {
    let Some(id) = app.digital_id.clone() else {
        app.status_message = "Create or load a digital ID in the Certificates tool first.".into();
        return;
    };
    let Some(session) = &app.session else { return };
    let name = format!("{}_signed.pdf", stem(app));
    let Some(path) = pdf_dialog().set_title("Save the signed PDF as").set_file_name(&name).save_file() else { return };
    let opts = glyphbind_core::sign::SignOptions { field: app.sig_field.take(), page, rect, reason: app.sig_reason.clone(), location: app.sig_location.clone(), certify: app.certify };
    let tsa = app.use_tsa.then(|| app.tsa_url.clone());
    // An unchanged file is signed by appending an update, which keeps earlier signatures valid.
    let original = session.path.as_ref().filter(|_| !session.dirty).and_then(|p| std::fs::read(p).ok());
    let signed = match original {
        Some(bytes) => glyphbind_core::sign::sign_incremental(&bytes, &id, &opts, tsa.as_deref()),
        None => glyphbind_core::sign::sign_document(&session.document, &id, &opts, tsa.as_deref()),
    }
    .map_err(|e| e.to_string());
    match signed.and_then(|bytes| glyphbind_core::write_file(&path, &bytes).map_err(|e| e.to_string())) {
        Ok(()) => {
            app.open_path(path.clone());
            app.status_message = format!("Signed and saved {} — further changes will invalidate the signature", display_name(&path));
        }
        Err(e) => app.status_message = format!("⚠ Signing failed: {e}"),
    }
}

/// Saves a copy of the (saved, signed) file with long-term validation data added, then opens it.
pub fn add_validation_data(app: &mut GlyphbindApp, ctx: &egui::Context) {
    let Some(src) = app.session.as_ref().filter(|s| !s.dirty).and_then(|s| s.path.clone()) else { return };
    let name = format!("{}_LTV.pdf", stem(app));
    let Some(dest) = pdf_dialog().set_title("Save the copy with validation data as").set_file_name(&name).save_file() else { return };
    let trusted = app.trust_anchors();
    app.spawn_job(ctx, "Fetching validation data", move || {
        let result = std::fs::read(&src)
            .map_err(|e| e.to_string())
            .and_then(|file| glyphbind_core::sign::add_validation_data(&file, &trusted).map_err(|e| e.to_string()))
            .and_then(|(bytes, report)| {
                glyphbind_core::write_file(&dest, &bytes).map_err(|e| e.to_string())?;
                Ok(report)
            });
        JobResult::Validation(result.map(|r| (dest, r)))
    });
}

/// Phones: pages photographed with the camera, straightened and made searchable.
#[cfg(mobile)]
pub fn scan(app: &mut GlyphbindApp, ctx: &egui::Context, insert: bool) {
    let ctx = ctx.clone();
    crate::mobile::photo(
        app,
        Box::new(move |app, photos| {
            let lang = app.ocr_lang.clone();
            app.spawn_job(&ctx, "Reading the scanned page", move || {
                let pictures: Vec<Vec<u8>> = photos.iter().filter_map(|p| std::fs::read(p).ok()).collect();
                for p in &photos {
                    let _ = std::fs::remove_file(p);
                }
                // (The iPhone's own scanner has cut the sheets out already.)
                JobResult::Scanned(glyphbind_core::ocr::scan_to_pdf(&pictures, !cfg!(target_os = "ios"), &lang).map_err(|e| e.to_string()), insert)
            });
        }),
    );
}

/// Acquires one page from a scanner (Windows Image Acquisition).
#[cfg(not(mobile))]
pub fn scan(app: &mut GlyphbindApp, ctx: &egui::Context, insert: bool) {
    if !cfg!(windows) {
        app.status_message = "Scanning is available on Windows (WIA).".into();
        return;
    }
    let path = std::env::temp_dir().join(format!("glyphbind-scan-{}.jpg", std::process::id()));
    let _ = std::fs::remove_file(&path);
    app.spawn_job(ctx, "Waiting for the scanner", move || {
        // WIA scanner dialog; JPEG format id. Runs until the user finishes or cancels.
        let script = "$d = New-Object -ComObject WIA.CommonDialog; $i = $d.ShowAcquireImage(1, 0, 131072, '{B96B3CAE-0728-11D3-9D7B-0000F81EF32E}', $false, $true, $false); if ($i) { $i.SaveFile($env:GB_SCAN) }";
        let mut cmd = std::process::Command::new("powershell");
        cmd.args(["-NoProfile", "-STA", "-Command", script]).env("GB_SCAN", &path);
        hide_console(&mut cmd); // the scanner dialog itself still shows
        let out = cmd.output();
        let result = match out {
            Ok(_) if path.is_file() => std::fs::read(&path).map_err(|e| e.to_string()).and_then(|img| glyphbind_core::media::images_to_pdf(&[img]).map_err(|e| e.to_string())),
            Ok(o) => Err({
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if err.is_empty() { "Scan cancelled".into() } else { err.lines().next().unwrap_or_default().to_string() }
            }),
            Err(e) => Err(e.to_string()),
        };
        let _ = std::fs::remove_file(&path);
        crate::state::JobResult::Scanned(result.map(|d| (d, 0)), insert)
    });
}

/// Folder for Glyphbind's own settings (settings.json, trusted certificates).
pub(crate) fn settings_dir() -> PathBuf {
    // Tests never touch the user's real settings, library or recovery copies.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("glyphbind-test-settings-{}", std::process::id()));
    }
    glyphbind_core::data_dir()
}

fn trusted_dir() -> PathBuf {
    settings_dir().join("trusted")
}

/// Trusted certificates (DER), one .cer file each.
pub fn load_trusted() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(trusted_dir()) {
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e == "cer")).collect();
        paths.sort();
        out.extend(paths.into_iter().filter_map(|p| std::fs::read(p).ok()));
    }
    out
}

fn cert_file(der: &[u8]) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    der.hash(&mut h);
    trusted_dir().join(format!("{:016x}.cer", h.finish()))
}

/// Adds a certificate to the trusted list and re-checks the open file's signatures.
pub fn trust(app: &mut GlyphbindApp, der: Vec<u8>) {
    let saved = std::fs::create_dir_all(trusted_dir()).and_then(|_| std::fs::write(cert_file(&der), &der));
    match saved {
        Ok(()) => {
            app.trusted = load_trusted();
            recheck_signatures(app);
            app.status_message = "Added to your trusted certificates.".into();
        }
        Err(e) => app.status_message = format!("⚠ {e}"),
    }
}

pub fn untrust(app: &mut GlyphbindApp, der: &[u8]) {
    let _ = std::fs::remove_file(cert_file(der));
    app.trusted = load_trusted();
    recheck_signatures(app);
}

pub fn recheck_signatures(app: &mut GlyphbindApp) {
    if let Some(p) = app.session.as_ref().and_then(|s| s.path.clone()) {
        if let Ok(bytes) = std::fs::read(p) {
            let anchors = app.trust_anchors();
            app.sig_status = glyphbind_core::sign::verify_signatures_trusted(&bytes, &anchors);
            app.revocation.clear();
        }
    }
}

/// Converts an XPS / OpenXPS document to PDF, then opens it.
pub fn create_from_xps(app: &mut GlyphbindApp, ctx: &egui::Context) {
    let ctx = ctx.clone();
    crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("XPS documents", &["xps", "oxps"]), move |app, input| {
        let suggested = input.with_extension("pdf").file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
        let Some(output) = pdf_dialog().set_title("Save the PDF as").set_file_name(&suggested).save_file() else { return };
        app.spawn_job(&ctx, "Converting the XPS file", move || {
            let r = std::fs::read(&input).map_err(|e| e.to_string()).and_then(|d| glyphbind_core::xps::xps_to_pdf(&d).map_err(|e| e.to_string())).and_then(|mut doc| doc.save(&output).map(|_| ()).map_err(|e| e.to_string()));
            crate::state::JobResult::Created(r.map(|_| output))
        });
    });
}

/// Loupe: renders a 300 × 300-pixel window around the spot at `mag` × the current zoom.
pub fn loupe(app: &mut GlyphbindApp, ctx: &egui::Context, (page, (fx, fy)): (u32, (f64, f64))) {
    let Some(s) = &app.session else { return };
    let doc = s.document.clone();
    let scale = (app.zoom * app.loupe_mag * ctx.pixels_per_point()).clamp(1.0, 20.0);
    app.spawn_job(ctx, "Magnifying", move || {
        let r = glyphbind_core::stamp::page_display_size(&doc, page)
            .and_then(|(w, h)| glyphbind_core::render::RenderSnapshot::from_document(&doc).and_then(|snap| snap.render_page(page, scale)).map(|img| (w, h, img)))
            .map_err(|e| e.to_string())
            .and_then(|(_, _, img)| {
                // 150 pixels each way, as fractions of the rendered page.
                let (hw, hh) = (150.0 / img.width as f64, 150.0 / img.height as f64);
                img.crop((fx - hw, fy - hh), (fx + hw, fy + hh)).ok_or_else(|| "That spot is off the page".to_string())
            });
        crate::state::JobResult::Loupe(r)
    });
}

/// Snapshot tool: renders the area at 300 dpi and puts it on the clipboard as a picture.
pub fn snapshot(app: &mut GlyphbindApp, ctx: &egui::Context, (page, from, to): (u32, (f64, f64), (f64, f64))) {
    let Some(s) = &app.session else { return };
    let doc = s.document.clone();
    app.spawn_job(ctx, "Copying the area", move || {
        let r = glyphbind_core::render::RenderSnapshot::from_document(&doc)
            .and_then(|snap| snap.render_page(page, 300.0 / 72.0))
            .map_err(|e| e.to_string())
            .and_then(|img| img.crop(from, to).ok_or_else(|| "Drag over a larger area".to_string()))
            .and_then(|(w, h, rgb)| {
                let mut bmp = Vec::new();
                image::RgbImage::from_raw(w, h, rgb).ok_or("Bad image")?.write_to(&mut std::io::Cursor::new(&mut bmp), image::ImageFormat::Bmp).map_err(|e| e.to_string())?;
                #[cfg(windows)]
                clipboard_win::set_clipboard(clipboard_win::formats::Bitmap, &bmp).map_err(|e| format!("Clipboard: {e}"))?;
                #[cfg(not(windows))]
                unix_clip::put_png(&bmp)?;
                Ok((w, h))
            });
        crate::state::JobResult::Status(match r {
            Ok((w, h)) => format!("Copied a {w} × {h} picture of the area (300 dpi); paste it anywhere"),
            Err(e) => format!("⚠ {e}"),
        })
    });
}

/// Reads the axes of a plot whose numbers are shapes or a picture, from its look (about a second).
pub fn read_plot_axes(app: &mut GlyphbindApp, ctx: &egui::Context, plot: (u32, [f64; 4])) {
    let Some(s) = &app.session else { return };
    let (doc, snapshot, serial) = (s.document.clone(), app.render.clone(), app.doc_serial);
    app.plot_reading = Some(plot);
    app.spawn_job(ctx, "Reading the axis numbers", move || {
        let snapshot = snapshot.or_else(|| glyphbind_core::render::RenderSnapshot::from_document(&doc).map(std::sync::Arc::new).ok());
        let axes = snapshot.and_then(|s| glyphbind_core::plotdata::read_axes(&doc, &s, plot.0, plot.1, &glyphbind_core::ocr::label_reader()));
        JobResult::PlotAxes(serial, plot, axes)
    });
}

/// The equation in the dragged area as LaTeX, from the local AI (a model that reads pictures).
pub fn equation_latex(app: &mut GlyphbindApp, ctx: &egui::Context, (page, from, to): (u32, (f64, f64), (f64, f64))) {
    let Some(ai) = crate::ui::more::local_ai(app) else {
        app.status_message = "Equation to LaTeX needs a local model: turn it on in Library → Local AI".into();
        return;
    };
    let Some(s) = &app.session else { return };
    let doc = s.document.clone();
    app.spawn_job(ctx, "Reading the equation (local AI)", move || {
        crate::state::JobResult::Latex(ai.equation_latex_in(&doc, page, from, to).map_err(|e| e.to_string()))
    });
}

/// Makes a PDF of what is on the clipboard (a picture, else text), saves it and opens it.
pub fn create_from_clipboard(app: &mut GlyphbindApp) {
    #[cfg(windows)]
    let made = {
        let mut bmp = Vec::new();
        let picture = clipboard_win::with_clipboard(|| {
            let _ = clipboard_win::raw::get_bitmap(&mut bmp);
        });
        if picture.is_ok() && !bmp.is_empty() {
            image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp)
                .map_err(|e| e.to_string())
                .and_then(|img| {
                    let mut png = Vec::new();
                    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
                    glyphbind_core::media::images_to_pdf(&[png]).map_err(|e| e.to_string())
                })
        } else {
            match clipboard_win::get_clipboard_string() {
                Ok(t) => glyphbind_core::stamp::text_to_pdf(&t).map_err(|e| e.to_string()),
                Err(_) => Err("The clipboard holds no picture or text".to_string()),
            }
        }
    };
    #[cfg(not(windows))]
    let made: Result<lopdf::Document, String> = match unix_clip::get_png() {
        Some(png) => glyphbind_core::media::images_to_pdf(&[png]).map_err(|e| e.to_string()),
        None => match unix_clip::get_text() {
            Some(t) if !t.trim().is_empty() => glyphbind_core::stamp::text_to_pdf(&t).map_err(|e| e.to_string()),
            _ => Err("The clipboard holds no picture or text".to_string()),
        },
    };
    match made {
        Ok(mut doc) => {
            if let Some(path) = pdf_dialog().set_title("Save the PDF as").set_file_name("clipboard.pdf").save_file() {
                match doc.save(&path) {
                    Ok(_) => app.open_path(path),
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            }
        }
        Err(e) => app.status_message = format!("⚠ {e}"),
    }
}

/// Converts an Office document to PDF with the installed Microsoft Office, then opens it.
pub fn create_from_office(app: &mut GlyphbindApp, ctx: &egui::Context) {
    let dialog = crate::dialog::FileDialog::new().add_filter("Office documents", &["doc", "docx", "rtf", "odt", "txt", "xls", "xlsx", "csv", "ods", "ppt", "pptx", "odp"]);
    let ctx = ctx.clone();
    crate::dialog::pick_file(app, dialog, move |app, input| {
        let suggested = input.with_extension("pdf").file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
        let Some(output) = pdf_dialog().set_title("Save the PDF as").set_file_name(&suggested).save_file() else { return };
        app.spawn_job(&ctx, "Converting the Office file", move || {
            crate::state::JobResult::Created(glyphbind_core::create::office_to_pdf(&input, &output).map(|_| output).map_err(|e| e.to_string()))
        });
    });
}

/// Prints a web page or HTML file to PDF with Edge/Chrome, then opens it.
pub fn create_from_web(app: &mut GlyphbindApp, ctx: &egui::Context, url: String) {
    let Some(output) = pdf_dialog().set_title("Save the PDF as").set_file_name("web-page.pdf").save_file() else { return };
    let (levels, same) = (app.web_levels, app.web_same_site);
    app.spawn_job(ctx, if levels > 0 { "Capturing web pages" } else { "Converting the web page" }, move || {
        let r = if levels > 0 { glyphbind_core::create::web_capture(&url, levels, same, 50, &output).map(|_| ()) } else { glyphbind_core::create::web_to_pdf(&url, &output) };
        crate::state::JobResult::Created(r.map(|_| output).map_err(|e| e.to_string()))
    });
}

/// The clipboard on macOS (osascript / pbpaste) and Linux (wl-clipboard on Wayland, else
/// xclip): pictures as PNG, and text.
#[cfg(not(windows))]
mod unix_clip {
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn wayland() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some()
    }

    fn read(cmd: &str, args: &[&str]) -> Option<Vec<u8>> {
        let out = Command::new(cmd).args(args).stderr(Stdio::null()).output().ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }

    /// Any picture format (the copy is a BMP) is put on the clipboard as PNG.
    pub fn put_png(img: &[u8]) -> Result<(), String> {
        let mut png = Vec::new();
        image::load_from_memory(img).map_err(|e| e.to_string())?.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
        if cfg!(target_os = "macos") {
            let path = std::env::temp_dir().join(format!("glyphbind-clip-{}.png", std::process::id()));
            std::fs::write(&path, &png).map_err(|e| e.to_string())?;
            let script = format!("set the clipboard to (read (POSIX file \"{}\") as «class PNGf»)", path.display());
            let ok = Command::new("osascript").args(["-e", &script]).status().is_ok_and(|s| s.success());
            return if ok { Ok(()) } else { Err("Could not put the picture on the clipboard".into()) };
        }
        let (cmd, args): (&str, &[&str]) = if wayland() { ("wl-copy", &["--type", "image/png"]) } else { ("xclip", &["-selection", "clipboard", "-t", "image/png", "-i"]) };
        let mut child = Command::new(cmd).args(args).stdin(Stdio::piped()).spawn().map_err(|e| format!("Clipboard: {cmd} is needed ({e})"))?;
        child.stdin.take().ok_or("Clipboard")?.write_all(&png).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_png() -> Option<Vec<u8>> {
        if cfg!(target_os = "macos") {
            let path = std::env::temp_dir().join(format!("glyphbind-paste-{}.png", std::process::id()));
            let script = format!("set f to open for access (POSIX file \"{}\") with write permission\nset eof f to 0\nwrite (the clipboard as «class PNGf») to f\nclose access f", path.display());
            let ok = Command::new("osascript").args(["-e", &script]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
            return if ok { std::fs::read(&path).ok().filter(|b| !b.is_empty()) } else { None };
        }
        if wayland() {
            read("wl-paste", &["--no-newline", "--type", "image/png"])
        } else {
            read("xclip", &["-selection", "clipboard", "-t", "image/png", "-o"])
        }
    }

    pub fn get_text() -> Option<String> {
        let b = if cfg!(target_os = "macos") {
            read("pbpaste", &[])
        } else if wayland() {
            read("wl-paste", &["--no-newline"])
        } else {
            read("xclip", &["-selection", "clipboard", "-o"])
        }?;
        String::from_utf8(b).ok()
    }
}

/// Opens a file, folder or web address with the system's own program for it: Explorer on
/// Windows, `open` on macOS, `xdg-open` on Linux. (Phones: web addresses only.)
pub fn open_external(target: impl AsRef<std::ffi::OsStr>) -> std::io::Result<()> {
    let cmd = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(mobile) {
        // Addresses open in the app the system chooses; files cannot be handed to other apps.
        #[cfg(mobile)]
        {
            let t = target.as_ref().to_string_lossy();
            if t.contains("://") || t.starts_with("mailto:") {
                return if crate::mobile::open_url(&t) { Ok(()) } else { Err(std::io::Error::other("No app can open this address")) };
            }
        }
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "Opening files in other apps is not available on phones"));
    } else {
        "xdg-open"
    };
    std::process::Command::new(cmd).arg(target).spawn().map(|_| ())
}

/// Shows a file in its folder (selected, on Windows; the folder itself elsewhere).
pub fn show_in_folder(file: &std::path::Path) -> std::io::Result<()> {
    if cfg!(windows) {
        return std::process::Command::new("explorer").arg(format!("/select,{}", file.display())).spawn().map(|_| ());
    }
    open_external(file.parent().unwrap_or(file))
}

/// CSV text as a file: with the UTF-8 mark Excel needs to show "µm" or "é" correctly, when the
/// text has such characters.
pub fn csv_bytes(csv: &str) -> Vec<u8> {
    let mark = if csv.is_ascii() { "" } else { "\u{feff}" };
    [mark.as_bytes(), csv.as_bytes()].concat()
}

/// Asks where to save a table and writes it as CSV.
pub fn save_csv(app: &mut GlyphbindApp, name: &str, csv: &str) {
    if let Some(path) = crate::dialog::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(name).save_file() {
        app.status_message = match std::fs::write(&path, csv_bytes(csv)) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("⚠ {} was not saved (if it is open in Excel, close it first): {e}", display_name(&path)),
        };
    }
}
