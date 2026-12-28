//! Phones and tablets (Android, iOS): documents come and go through the system's own screens,
//! never through file paths in shared storage, so Glyphbind needs no storage permission.
//! - Opening: the system picker (or "Open with" / "Share" from another app) hands over an address;
//!   the document is copied into the app's storage (opened/<address hash>/<its name>) and opened
//!   there. A "<file>.uri" note next to the copy remembers the address (on iOS: a bookmark, which
//!   carries the permission to write the document).
//! - Saving: whenever such a copy changes on disk (Save), it is written back to its address.
//! - Saving something new (a Save As or export dialog): the dialog returns a path in out/; once
//!   the file is written, the system's "save to" screen asks where it goes. A folder dialog works
//!   the same way with the system's folder chooser.
//!
//! What only the system can do is in mobile/android.rs (with MainActivity.java) and
//! mobile/ios.rs (with ios/Glue.m); both offer the same functions.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(target_os = "android")]
#[path = "mobile/android.rs"]
mod system;
#[cfg(target_os = "ios")]
#[path = "mobile/ios.rs"]
mod system;

#[cfg(target_os = "android")]
pub use system::install_apk;
#[cfg(target_os = "ios")]
pub use system::{covered, share, start};
pub use system::{leave, open_url, print_file};

use crate::state::GlyphbindApp;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub type Then = Box<dyn FnOnce(&mut GlyphbindApp, Vec<PathBuf>)>;

/// A file or folder written by a command, waiting to be saved where the user says.
struct Export {
    path: PathBuf,
    folder: bool,
    /// Size and time last seen: the export starts once they stop changing.
    seen: Option<(u64, SystemTime)>,
    /// Given up after a while (the command failed and never wrote it).
    since: Instant,
}

#[derive(Default)]
struct State {
    /// What to do with the files the picker returns.
    then: Option<Then>,
    /// A system screen is open (picker, save to, folder): one at a time.
    busy: bool,
    exports: Vec<Export>,
    /// The export the open "save to" / folder screen is for.
    exporting: Option<PathBuf>,
    /// Copies with an address: modification time seen last, and when written back.
    seen: HashMap<PathBuf, SystemTime>,
    synced: HashMap<PathBuf, SystemTime>,
    last_scan: Option<Instant>,
    /// Typed on the on-screen keyboard since the last frame.
    typed: Vec<egui::Event>,
    keyboard: bool,
    /// When the keyboard was last asked to come or go.
    resizing: Option<Instant>,
    /// The voice has started (it takes a moment).
    voice_on: bool,
    /// Another app is in front (iOS; on Android the window loses the focus).
    away: bool,
    /// The theme the system's own screens were told last.
    #[cfg(target_os = "ios")]
    dark: Option<bool>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// The window, to be drawn again when the system has something to say.
static WINDOW: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// Called by the system's half, from any thread, when `poll` has something new.
fn wake() {
    if let Some(ctx) = WINDOW.get() {
        ctx.request_repaint();
    }
}

/// Shows the system picker; `then` gets the chosen files (copied into the app's storage).
pub fn pick(app: &mut GlyphbindApp, extensions: &[String], multiple: bool, then: Then) {
    if STATE.with_borrow(|s| s.busy) {
        app.status_message = "Finish choosing in the open window first.".into();
        return;
    }
    if system::pick(extensions, multiple) {
        STATE.with_borrow_mut(|s| {
            s.then = Some(then);
            s.busy = true;
        });
    } else {
        app.status_message = format!("⚠ Could not open the file picker ({}).", system::last_error());
    }
}

/// Where a command saves a new file called `name`; the user is asked where it goes once it is
/// written.
pub fn save_target(name: &str, folder: bool) -> Option<PathBuf> {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = home().join("out").join(stamp.to_string());
    std::fs::create_dir_all(&dir).ok()?;
    let path = if folder { dir } else { dir.join(safe_name(name)) };
    STATE.with_borrow_mut(|s| s.exports.push(Export { path: path.clone(), folder, seen: None, since: Instant::now() }));
    Some(path)
}

fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\', ':']).next().unwrap_or(name);
    let s: String = base.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    if s.trim().is_empty() { "Glyphbind.pdf".into() } else { s.trim().into() }
}

pub fn mime_of(path: &Path) -> &'static str {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("tif" | "tiff") => "image/tiff",
        Some("svg") => "image/svg+xml",
        Some("txt" | "md" | "bib" | "tex" | "ris") => "text/plain",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("xml" | "xfdf") => "text/xml",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

/// Copies the document at `uri` into the app's storage; its path there.
fn copy_in(uri: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // (iOS puts the document's path last; the rest differs each time it is chosen.)
    uri.rsplit(' ').next().hash(&mut h);
    let dir = home().join("opened").join(format!("{:016x}", h.finish()));
    std::fs::create_dir_all(&dir).ok()?;
    let path = system::copy_in(uri, &dir)?;
    remember(&path, uri);
    Some(path)
}

/// Notes that `path` is a copy of `uri`, and that the two are the same now.
fn remember(path: &Path, uri: &str) {
    let _ = std::fs::write(note(path), uri);
    if let Some(t) = modified(path) {
        STATE.with_borrow_mut(|s| {
            s.seen.insert(path.to_path_buf(), t);
            s.synced.insert(path.to_path_buf(), t);
        });
    }
}

fn note(path: &Path) -> PathBuf {
    let mut n = path.as_os_str().to_owned();
    n.push(".uri");
    PathBuf::from(n)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn speak(text: &str) -> bool {
    STATE.with_borrow_mut(|s| s.voice_on = false);
    system::speak(text)
}

pub fn stop_speaking() {
    system::stop_speaking();
}

/// Whether another app is in front: what is unsaved is kept safe then.
pub fn away() -> bool {
    STATE.with_borrow(|s| s.away)
}

/// Reading aloud has ended (not: is still starting).
pub fn speech_done() -> bool {
    STATE.with_borrow(|s| s.voice_on) && !system::speaking()
}

/// What the keyboard typed, for the coming frame.
pub fn typed() -> Vec<egui::Event> {
    STATE.with_borrow_mut(|s| std::mem::take(&mut s.typed))
}

/// Shows the keyboard while a text field is edited.
fn keyboard(ctx: &egui::Context) {
    let was = STATE.with_borrow(|s| s.keyboard);
    let (want, tapped) = crate::ui::keyboard_wanted(ctx, was);
    if want != was || tapped {
        STATE.with_borrow_mut(|s| s.keyboard = want);
        system::keyboard(want);
        // The window changes its size a moment later: draw it then.
        STATE.with_borrow_mut(|s| s.resizing = Some(Instant::now()));
    }
    if STATE.with_borrow(|s| s.resizing.is_some_and(|t| t.elapsed() < Duration::from_secs(1))) {
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

fn key(key: egui::Key) -> [egui::Event; 2] {
    [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
}

/// Every frame: handles what the system screens returned, starts waiting exports, and writes
/// saved copies back to where they came from.
pub fn tick(ctx: &egui::Context, app: &mut GlyphbindApp) {
    let _ = WINDOW.get_or_init(|| ctx.clone());
    // Text copied in this frame goes to the system's clipboard (egui has none of its own here).
    let copied: String = ctx.output(|o| o.commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join("\n"));
    if !copied.is_empty() {
        system::copy_text(&copied);
    }
    #[cfg(target_os = "ios")]
    if STATE.with_borrow_mut(|s| s.dark.replace(app.dark)) != Some(app.dark) {
        system::dark(app.dark);
    }
    keyboard(ctx);
    while let Some(event) = system::poll() {
        // Typing, in the order it was typed.
        let (what, rest) = event.split_once('\n').unwrap_or((&event, ""));
        let typed = match what {
            "text" => vec![egui::Event::Text(rest.replace('\n', " "))],
            "erase" => (0..rest.parse().unwrap_or(1).min(200)).flat_map(|_| key(egui::Key::Backspace)).collect(),
            "enter" => key(egui::Key::Enter).to_vec(),
            "paste" => vec![egui::Event::Paste(rest.to_string())],
            #[cfg(target_os = "ios")]
            "key" => crate::usb_keys::events(rest),
            // Another app comes to the front, or this one is back.
            "away" | "back" => {
                STATE.with_borrow_mut(|s| s.away = what == "away");
                ctx.request_repaint();
                continue;
            }
            // The keyboard's own Done button.
            "done" => {
                ctx.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
                ctx.request_repaint();
                continue;
            }
            "speaking" => {
                STATE.with_borrow_mut(|s| s.voice_on = true);
                continue;
            }
            "novoice" => {
                app.speech = None;
                app.status_message = "⚠ This device has no voice for reading aloud (see its settings, Text-to-speech).".into();
                continue;
            }
            _ => vec![],
        };
        if !typed.is_empty() {
            STATE.with_borrow_mut(|s| s.typed.extend(typed));
            ctx.request_repaint();
            continue;
        }
        let mut lines = event.lines();
        let kind = lines.next().unwrap_or_default();
        let uris: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
        match kind {
            "open" => {
                for u in uris {
                    match copy_in(u) {
                        Some(p) => app.open_path(p),
                        None => app.status_message = "⚠ Could not read the document.".into(),
                    }
                }
            }
            "pick" => {
                let paths: Vec<PathBuf> = uris.iter().filter_map(|u| copy_in(u)).collect();
                let then = STATE.with_borrow_mut(|s| {
                    s.busy = false;
                    s.then.take()
                });
                if paths.len() < uris.len() {
                    app.status_message = "⚠ Could not read the chosen file.".into();
                }
                if let (Some(then), false) = (then, paths.is_empty()) {
                    then(app, paths);
                }
            }
            // iOS writes the files itself: only a single one's address is worth keeping.
            #[cfg(target_os = "ios")]
            "saved" => {
                let path = STATE.with_borrow_mut(|s| {
                    s.busy = false;
                    s.exporting.take()
                });
                if let Some(path) = path {
                    if let ([uri], true) = (uris.as_slice(), path.is_file()) {
                        remember(&path, uri);
                    }
                    app.status_message = if path.is_file() { format!("Saved {} to your files.", name_of(&path)) } else { format!("Saved {} file(s) to the folder.", uris.len()) };
                }
            }
            "create" | "tree" => {
                let path = STATE.with_borrow_mut(|s| {
                    s.busy = false;
                    s.exporting.take()
                });
                if let (Some(path), Some(uri)) = (path, uris.first()) {
                    app.status_message = if kind == "create" { save_to(&path, uri) } else { save_folder_to(&path, uri) };
                }
            }
            _ => {
                let exporting = STATE.with_borrow_mut(|s| {
                    s.busy = false;
                    s.then = None;
                    s.exporting.take()
                });
                if let Some(p) = exporting {
                    app.status_message = format!("Not saved to your files: {} stays in Glyphbind only.", name_of(&p));
                }
            }
        }
    }

    // Once a second at most: the file system checks below.
    let now = Instant::now();
    let due = STATE.with_borrow(|s| s.last_scan.map_or(Duration::MAX, |t| now - t));
    if due < Duration::from_secs(1) {
        ctx.request_repaint_after(Duration::from_secs(1) - due);
        return;
    }
    STATE.with_borrow_mut(|s| s.last_scan = Some(now));

    // An export whose file has stopped changing: ask where it goes.
    let start = STATE.with_borrow_mut(|s| {
        s.exports.retain(|e| e.since.elapsed() < Duration::from_secs(600));
        let mut ready = None;
        for (i, e) in s.exports.iter_mut().enumerate() {
            let now_seen = size_and_time(&e.path, e.folder);
            if now_seen.is_some_and(|(n, _)| n > 0) && now_seen == e.seen && ready.is_none() && !s.busy {
                ready = Some(i);
            }
            e.seen = now_seen;
        }
        ready.map(|i| s.exports.remove(i))
    });
    if let Some(e) = start {
        if system::export(&e.path, e.folder) {
            STATE.with_borrow_mut(|s| {
                s.busy = true;
                s.exporting = Some(e.path);
            });
        }
    }

    // Copies saved since they were last written back.
    let mut changed = false;
    for (path, uri) in copies() {
        let Some(t) = modified(&path) else { continue };
        let (before, synced) = STATE.with_borrow_mut(|s| (s.seen.insert(path.clone(), t), s.synced.get(&path).copied()));
        match synced {
            None => {
                STATE.with_borrow_mut(|s| s.synced.insert(path.clone(), t));
            }
            Some(old) if old != t => {
                // Written back once it has stopped changing (a save in progress is left alone).
                if before == Some(t) {
                    app.status_message = if system::copy_out(&path, &uri) {
                        format!("Saved {} to your files.", name_of(&path))
                    } else {
                        format!("⚠ Could not save {} back to where it came from: use Save As.", name_of(&path))
                    };
                    STATE.with_borrow_mut(|s| s.synced.insert(path.clone(), t));
                } else {
                    changed = true;
                }
            }
            _ => {}
        }
    }
    if changed || STATE.with_borrow(|s| !s.exports.is_empty()) {
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

/// Total size and latest change of a file, or of the files in a folder.
fn size_and_time(path: &Path, folder: bool) -> Option<(u64, SystemTime)> {
    if !folder {
        let m = std::fs::metadata(path).ok()?;
        return Some((m.len(), m.modified().ok()?));
    }
    let mut total = (0, SystemTime::UNIX_EPOCH);
    for e in std::fs::read_dir(path).ok()?.flatten() {
        let m = e.metadata().ok()?;
        total.0 += m.len();
        total.1 = total.1.max(m.modified().ok()?);
    }
    Some(total)
}

/// The app's copies that have an address: (copy, address).
fn copies() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for top in ["opened", "out"] {
        for dir in std::fs::read_dir(home().join(top)).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                let p = f.path();
                if p.extension().is_some_and(|e| e == "uri") {
                    if let Ok(uri) = std::fs::read_to_string(&p) {
                        out.push((p.with_extension(""), uri.trim().to_string()));
                    }
                }
            }
        }
    }
    out
}

fn save_to(path: &Path, uri: &str) -> String {
    if system::copy_out(path, uri) {
        // Later saves of this file (if it is open) go to the same place.
        remember(path, uri);
        format!("Saved {} to your files.", name_of(path))
    } else {
        format!("⚠ Could not save {} there.", name_of(path))
    }
}

fn save_folder_to(dir: &Path, tree: &str) -> String {
    let mut saved = 0;
    let mut failed = 0;
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = f.path();
        let name = name_of(&p);
        let made = system::create_in(tree, &name, mime_of(&p));
        match made {
            Some(uri) if system::copy_out(&p, &uri) => saved += 1,
            _ => failed += 1,
        }
    }
    if failed == 0 { format!("Saved {saved} file(s) to the folder.") } else { format!("⚠ Saved {saved} file(s); {failed} could not be saved.") }
}
