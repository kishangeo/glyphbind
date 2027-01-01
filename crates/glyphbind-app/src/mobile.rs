//! Phones and tablets (Android, iOS): documents come and go through the system's own screens,
//! never through file paths in shared storage, so Glyphbind needs no storage permission.
//! - Opening: the system picker (or "Open with" / "Share" from another app) hands over an address;
//!   the document is copied into the app's storage (opened/<address hash>/<its name>) and opened
//!   there. A "<file>.uri" note next to the copy remembers the address (on iOS: a bookmark, which
//!   carries the permission to write the document). Fetching runs beside the app, which stays
//!   usable while a document comes from a cloud. A file from the recent list is fetched again
//!   first: it may have been changed elsewhere, and a save must not undo that.
//! - Saving: whenever such a copy changes on disk (Save), it is written back to its address, beside
//!   the app and again later when that fails. Until it has arrived a "<file>.unsent" note stays
//!   next to the copy, which is then never replaced by a fetched one or tidied away.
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
pub use system::{buzz, leave, open_url, print_file};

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

type Fetched = Box<dyn FnOnce(&mut GlyphbindApp, Vec<PathBuf>)>;

/// Documents being fetched from their addresses.
struct Fetch {
    uris: Vec<String>,
    copies: std::sync::mpsc::Receiver<Vec<Option<PathBuf>>>,
    /// Gets the documents that could be read.
    then: Fetched,
    /// The copy the app has, opened when the document does not come.
    own: Option<PathBuf>,
    since: Instant,
}

/// How long a document with an own copy is waited for.
const PATIENCE: Duration = Duration::from_secs(12);
/// Copies of documents that are no longer in the recent list go after this time.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);

/// A saved copy on its way back to its address.
struct Sending {
    path: PathBuf,
    uri: String,
    /// When the copy was changed: it may be saved again meanwhile.
    changed: SystemTime,
    done: std::sync::mpsc::Receiver<bool>,
}

#[derive(Default)]
struct State {
    sending: Option<Sending>,
    /// Copies that could not be written back: how often, and when it is tried again.
    failed: HashMap<PathBuf, (u32, Instant)>,
    fetches: Vec<Fetch>,
    /// The app's copies and their addresses (as in the notes on disk, read once).
    notes: Option<HashMap<PathBuf, String>>,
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
    ask(app, || system::pick(extensions, multiple), "the file picker", then);
}

/// Photographs pages with the camera; `then` gets the pictures.
pub fn photo(app: &mut GlyphbindApp, then: Then) {
    ask(app, system::photo, "the camera", then);
}

/// Opens one of the system's own screens; `then` gets the files it returns.
fn ask(app: &mut GlyphbindApp, open: impl FnOnce() -> bool, what: &str, then: Then) {
    if STATE.with_borrow(|s| s.busy) {
        app.status_message = "Finish choosing in the open window first.".into();
        return;
    }
    if open() {
        STATE.with_borrow_mut(|s| {
            s.then = Some(then);
            s.busy = true;
        });
    } else {
        app.status_message = format!("⚠ Could not open {what} ({}).", system::last_error());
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

/// Where the copy of the document at `uri` is kept.
fn folder_of(uri: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // (iOS puts the document's path last; the rest differs each time it is chosen.)
    uri.rsplit(' ').next().hash(&mut h);
    home().join("opened").join(format!("{:016x}", h.finish()))
}

/// Fetches the documents at `uris` beside the app; `then` gets the app's copies of them.
fn fetch(app: &mut GlyphbindApp, uris: Vec<String>, own: Option<PathBuf>, then: Fetched) {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let (send, copies) = std::sync::mpsc::channel();
    let list = uris.clone();
    std::thread::spawn(move || {
        // Each into a folder of its own: the copy the app has stays whole until the new one is there.
        let copy = |uri: &String| {
            let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("fetch-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).ok()?;
            let got = system::copy_in(uri, &dir);
            if got.is_none() {
                let _ = std::fs::remove_dir_all(&dir);
            }
            got
        };
        let _ = send.send(list.iter().map(copy).collect());
        wake();
    });
    app.status_message = "Fetching the document…".into();
    STATE.with_borrow_mut(|s| s.fetches.push(Fetch { uris, copies, then, own, since: Instant::now() }));
}

/// Takes a fetched document into its place in the app's storage; its path there.
fn settle(got: &Path, uri: &str) -> Option<PathBuf> {
    let dir = folder_of(uri);
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(got.file_name()?);
    if unsent(&path).exists() {
        // What was saved here has not arrived there: it is not thrown away.
        return Some(path);
    }
    std::fs::rename(got, &path).or_else(|_| std::fs::copy(got, &path).map(|_| ())).ok()?;
    if let Some(d) = got.parent() {
        let _ = std::fs::remove_dir_all(d);
    }
    remember(&path, uri);
    Some(path)
}

/// Hands over what has been fetched since the last frame.
fn fetched(ctx: &egui::Context, app: &mut GlyphbindApp) {
    let mut i = 0;
    while let Some((done, late)) = STATE.with_borrow(|s| s.fetches.get(i).map(|f| (f.copies.try_recv().ok(), f.own.is_some() && f.since.elapsed() > PATIENCE))) {
        if done.is_none() && !late {
            i += 1;
            continue;
        }
        let f = STATE.with_borrow_mut(|s| s.fetches.remove(i));
        let paths: Vec<PathBuf> = done.unwrap_or_default().iter().zip(&f.uris).filter_map(|(got, uri)| settle(got.as_deref()?, uri)).collect();
        app.status_message.clear();
        match (paths.is_empty(), f.own) {
            (true, Some(own)) => {
                app.open_path(own);
                app.status_message = "⚠ Opened the copy on this device: the original could not be read just now, and may have changed.".into();
            }
            (none, _) => {
                let missing = f.uris.len() - paths.len();
                if !none {
                    let waiting = paths.iter().any(|p| unsent(p).exists());
                    (f.then)(app, paths);
                    if waiting {
                        app.status_message = NOT_SENT.into();
                    }
                }
                if missing > 0 {
                    app.status_message = "⚠ Could not read the chosen file.".into();
                }
            }
        }
    }
    if i > 0 {
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

/// Opens documents at these addresses; one that is open already is only shown.
fn open_all(app: &mut GlyphbindApp, uris: Vec<String>) {
    let mut wanted = Vec::new();
    for uri in uris {
        let open = notes(|n| n.iter().filter(|(_, u)| folder_of(u) == folder_of(&uri)).map(|(p, _)| p.clone()).collect::<Vec<_>>()).into_iter().find(|p| app.tab_with(p).is_some());
        match open {
            Some(p) => app.open_path(p),
            None => wanted.push(uri),
        }
    }
    if !wanted.is_empty() {
        fetch(app, wanted, None, Box::new(|app, paths| paths.into_iter().for_each(|p| app.open_path(p))));
    }
}

/// Opens a file of the recent list: as it is now at its address, unless this copy has changes
/// that are not there.
pub fn reopen(app: &mut GlyphbindApp, path: PathBuf) {
    let uri = notes(|n| n.get(&path).cloned());
    match uri {
        Some(uri) if app.tab_with(&path).is_none() && !unsent(&path).exists() => {
            fetch(app, vec![uri], path.is_file().then_some(path), Box::new(|app, paths| paths.into_iter().for_each(|p| app.open_path(p))));
        }
        _ => {
            let waiting = unsent(&path).exists();
            app.open_path(path);
            if waiting {
                app.status_message = NOT_SENT.into();
            }
        }
    }
}

const NOT_SENT: &str = "⚠ This copy has changes that have not reached the original yet: Save sends them.";

/// The app has written `path`: when it is a copy, its document must get the changes, whatever
/// happens to the app before that.
pub fn saved(path: &Path) {
    if notes(|n| n.contains_key(path)) {
        let _ = std::fs::write(unsent(path), "");
        STATE.with_borrow_mut(|s| s.failed.remove(path));
    }
}

/// The note next to a copy whose changes have not reached its document.
fn unsent(path: &Path) -> PathBuf {
    let mut n = path.as_os_str().to_owned();
    n.push(".unsent");
    PathBuf::from(n)
}

/// Notes that `path` is a copy of `uri`, and that the two are the same now.
fn remember(path: &Path, uri: &str) {
    let _ = std::fs::write(note(path), uri);
    notes(|n| n.insert(path.to_path_buf(), uri.to_string()));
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
                // The system may end the app from here on without a word: keep the page reached.
                if what == "away" {
                    app.remember_position();
                }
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
            "open" => open_all(app, uris.iter().map(|u| u.to_string()).collect()),
            "pick" => {
                let then = STATE.with_borrow_mut(|s| {
                    s.busy = false;
                    s.then.take()
                });
                if let (Some(then), false) = (then, uris.is_empty()) {
                    fetch(app, uris.iter().map(|u| u.to_string()).collect(), None, then);
                }
            }
            // Pages photographed: files of the app's own.
            "photo" => {
                let then = STATE.with_borrow_mut(|s| {
                    s.busy = false;
                    s.then.take()
                });
                if let (Some(then), false) = (then, uris.is_empty()) {
                    then(app, uris.iter().map(PathBuf::from).collect());
                }
            }
            "nocamera" => {
                STATE.with_borrow_mut(|s| {
                    s.busy = false;
                    s.then = None;
                });
                app.status_message = "⚠ The camera could not be opened from here. Photograph the page with the camera app, then use File → Create PDF from images.".into();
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

    fetched(ctx, app);

    // Once a second at most: the file system checks below.
    let now = Instant::now();
    let due = STATE.with_borrow(|s| s.last_scan.map_or(Duration::MAX, |t| now - t));
    if due < Duration::from_secs(1) {
        ctx.request_repaint_after(Duration::from_secs(1) - due);
        return;
    }
    if STATE.with_borrow_mut(|s| s.last_scan.replace(now)).is_none() {
        let mut keep: Vec<PathBuf> = app.settings.recent.iter().map(|r| r.path.clone()).collect();
        keep.extend(app.session_snapshot().into_iter().map(|r| r.path));
        std::thread::spawn(move || tidy(&home(), &keep, KEEP));
    }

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
    let mut changed = sent(app);
    for (path, uri) in notes(|n| n.iter().map(|(p, u)| (p.clone(), u.clone())).collect::<Vec<_>>()) {
        let Some(t) = modified(&path) else { continue };
        let (before, synced) = STATE.with_borrow_mut(|s| (s.seen.insert(path.clone(), t), s.synced.get(&path).copied()));
        match synced {
            None => {
                // The app ended before a save had arrived: it goes now. After a longer time the
                // document may have been changed elsewhere, and that is for the user to decide.
                let late = modified(&unsent(&path)).and_then(|m| m.elapsed().ok()).is_some_and(|m| m < Duration::from_secs(3600));
                STATE.with_borrow_mut(|s| s.synced.insert(path.clone(), if late { SystemTime::UNIX_EPOCH } else { t }));
                changed |= late;
            }
            Some(old) if old != t => {
                // Written back once it has stopped changing (a save in progress is left alone).
                changed = true;
                let free = STATE.with_borrow(|s| s.sending.is_none() && s.failed.get(&path).is_none_or(|(_, at)| *at <= now));
                if before == Some(t) && free {
                    let _ = std::fs::write(unsent(&path), "");
                    let (tell, done) = std::sync::mpsc::channel();
                    let (p, u) = (path.clone(), uri.clone());
                    std::thread::spawn(move || {
                        let _ = tell.send(system::copy_out(&p, &u));
                        wake();
                    });
                    STATE.with_borrow_mut(|s| s.sending = Some(Sending { path, uri, changed: t, done }));
                }
            }
            _ => {}
        }
    }
    if changed || STATE.with_borrow(|s| !s.exports.is_empty()) {
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

/// Whether a copy is on its way back; says so when it has arrived, or has not.
fn sent(app: &mut GlyphbindApp) -> bool {
    use std::sync::mpsc::TryRecvError::Empty;
    let Some(answer) = STATE.with_borrow(|s| s.sending.as_ref().map(|f| f.done.try_recv())) else { return false };
    if answer == Err(Empty) {
        return true;
    }
    let Some(f) = STATE.with_borrow_mut(|s| s.sending.take()) else { return false };
    let name = name_of(&f.path);
    if answer == Ok(true) {
        STATE.with_borrow_mut(|s| {
            s.failed.remove(&f.path);
            s.synced.insert(f.path.clone(), f.changed);
        });
        if modified(&f.path) == Some(f.changed) {
            let _ = std::fs::remove_file(unsent(&f.path));
        }
        remember(&f.path, &f.uri);
        app.status_message = format!("Saved {name} to your files.");
    } else {
        let times = STATE.with_borrow_mut(|s| {
            let e = s.failed.entry(f.path.clone()).or_insert((0, Instant::now()));
            e.0 += 1;
            e.1 = Instant::now() + Duration::from_secs(15 << e.0.min(5));
            e.0
        });
        if times == 1 {
            app.status_message = format!("⚠ {name} is saved on this device but could not be written back to where it came from. Trying again; Save As puts it elsewhere.");
        }
    }
    false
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

/// Removes copies that nothing leads to any more: not in `recent`, untouched for `old`, and
/// without changes that never reached their document.
fn tidy(home: &Path, recent: &[PathBuf], old: Duration) {
    let aged = |p: &Path| modified(p).and_then(|t| t.elapsed().ok()).is_some_and(|t| t > old);
    for top in ["opened", "out"] {
        for dir in std::fs::read_dir(home.join(top)).into_iter().flatten().flatten().map(|d| d.path()) {
            let files: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()).collect();
            let done = |f: &PathBuf| aged(f) && !recent.contains(f) && f.extension().is_none_or(|e| e != "unsent");
            if aged(&dir) && files.iter().all(done) {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
}

/// The app's copies that have an address, by path.
fn notes<T>(f: impl FnOnce(&mut HashMap<PathBuf, String>) -> T) -> T {
    STATE.with_borrow_mut(|s| f(s.notes.get_or_insert_with(|| read_notes().into_iter().collect())))
}

/// (copy, address), from the notes on disk.
fn read_notes() -> Vec<(PathBuf, String)> {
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

#[test]
fn copies_nothing_leads_to_are_removed() {
    let home = std::env::temp_dir().join(format!("tidy-{}", std::process::id()));
    let put = |dir: &str, changed: bool| {
        let d = home.join("opened").join(dir);
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("a.pdf");
        std::fs::write(&file, "x").unwrap();
        std::fs::write(note(&file), "content://a").unwrap();
        if changed {
            std::fs::write(unsent(&file), "").unwrap();
        }
        file
    };
    let (gone, recent, unsaved) = (put("1", false), put("2", false), put("3", true));
    tidy(&home, &[recent.clone()], KEEP);
    assert!(gone.exists(), "too young");
    std::thread::sleep(Duration::from_millis(30));
    tidy(&home, &[recent.clone()], Duration::ZERO);
    assert_eq!([&gone, &recent, &unsaved].map(|p| p.exists()), [false, true, true]);
    let _ = std::fs::remove_dir_all(home);
}
