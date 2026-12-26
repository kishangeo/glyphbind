//! Android: documents come and go through the system (Storage Access Framework), never through
//! file paths in shared storage, so Glyphbind needs no storage permission.
//! - Opening: the system picker (or "Open with" / "Share" from another app) hands over an address;
//!   the document is copied into the app's storage (opened/<address hash>/<its name>) and opened
//!   there. A "<file>.uri" note next to the copy remembers the address.
//! - Saving: whenever such a copy changes on disk (Save), it is written back to its address.
//! - Saving something new (a Save As or export dialog): the dialog returns a path in out/; once
//!   the file is written, the system's "save to" screen asks where it goes. A folder dialog works
//!   the same way with the system's folder chooser.
//!
//! The Java half is crates/glyphbind-android/java/…/MainActivity.java.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use crate::state::GlyphbindApp;
use jni::objects::{JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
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
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// Calls into MainActivity (its static methods) on this thread. On failure the reason is kept
/// for the status bar (`last_error`).
fn java<T>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Option<T> {
    // The tests run on Android as a plain program, without the activity.
    if cfg!(test) {
        return failed("no activity".into());
    }
    let ctx = ndk_context::android_context();
    // SAFETY: both pointers come from android-activity and live as long as the activity.
    let vm = match unsafe { JavaVM::from_raw(ctx.vm().cast()) } {
        Ok(vm) => vm,
        Err(e) => return failed(format!("Java VM: {e}")),
    };
    let mut env = match vm.attach_current_thread_permanently() {
        Ok(env) => env,
        Err(e) => return failed(format!("attach: {e}")),
    };
    let r = env.with_local_frame(16, |env| {
        let global = main_activity(env, ctx.context())?;
        let class = JClass::from(env.new_local_ref(global)?);
        f(env, &class)
    });
    let mut why = r.as_ref().err().map(|e| e.to_string());
    if env.exception_check().unwrap_or(false) {
        if let Ok(ex) = env.exception_occurred() {
            let _ = env.exception_clear();
            let text = env.call_method(&ex, "toString", "()Ljava/lang/String;", &[]).and_then(|v| v.l()).ok().and_then(|o| string(&mut env, o).ok().flatten());
            why = text.or(why);
        }
        let _ = env.exception_clear();
    }
    match r {
        Ok(v) => Some(v),
        Err(_) => failed(why.unwrap_or_default()),
    }
}

/// The MainActivity class, loaded once with the app's class loader (the context android-activity
/// gives is the Application, and native threads cannot find app classes by name).
fn main_activity(env: &mut JNIEnv, context: *mut std::ffi::c_void) -> jni::errors::Result<&'static jni::objects::GlobalRef> {
    static CLASS: std::sync::OnceLock<jni::objects::GlobalRef> = std::sync::OnceLock::new();
    if let Some(c) = CLASS.get() {
        return Ok(c);
    }
    let app = unsafe { JObject::from_raw(context.cast()) };
    let loader = env.call_method(&app, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
    let name = env.new_string("in.kishantiwari.glyphbind.MainActivity")?;
    let class = env.call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?.l()?;
    let global = env.new_global_ref(class)?;
    Ok(CLASS.get_or_init(|| global))
}

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn failed<T>(why: String) -> Option<T> {
    LAST_ERROR.with_borrow_mut(|e| *e = why);
    None
}

fn last_error() -> String {
    LAST_ERROR.with_borrow(|e| e.clone())
}

fn string(env: &mut JNIEnv, o: JObject) -> jni::errors::Result<Option<String>> {
    if o.is_null() {
        return Ok(None);
    }
    Ok(Some(env.get_string(&JString::from(o))?.into()))
}

fn call_str(name: &str, sig: &str, args: &[&str]) -> Option<String> {
    java(|env, class| {
        let strings = args.iter().map(|a| env.new_string(a).map(JObject::from)).collect::<Result<Vec<_>, _>>()?;
        let values: Vec<JValue> = strings.iter().map(JValue::Object).collect();
        let o = env.call_static_method(class, name, sig, &values)?.l()?;
        string(env, o)
    })
    .flatten()
}

/// Shows the system picker; `then` gets the chosen files (copied into the app's storage).
pub fn pick(app: &mut GlyphbindApp, mimes: &[&str], multiple: bool, then: Then) {
    if STATE.with_borrow(|s| s.busy) {
        app.status_message = "Finish choosing in the open window first.".into();
        return;
    }
    let mimes = mimes.join("\n");
    let ok = java(|env, class| {
        let m = env.new_string(&mimes)?;
        env.call_static_method(class, "pick", "(Ljava/lang/String;Z)V", &[JValue::Object(&m), JValue::Bool(multiple.into())])?;
        Ok(())
    });
    if ok.is_some() {
        STATE.with_borrow_mut(|s| {
            s.then = Some(then);
            s.busy = true;
        });
    } else {
        app.status_message = format!("⚠ Could not open the file picker ({}).", last_error());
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
    uri.hash(&mut h);
    let dir = home().join("opened").join(format!("{:016x}", h.finish()));
    std::fs::create_dir_all(&dir).ok()?;
    let path = PathBuf::from(call_str("copyIn", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[uri, &dir.to_string_lossy()])?);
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

fn copy_out(path: &Path, uri: &str) -> bool {
    java(|env, class| {
        let p = env.new_string(path.to_string_lossy())?;
        let u = env.new_string(uri)?;
        env.call_static_method(class, "copyOut", "(Ljava/lang/String;Ljava/lang/String;)Z", &[JValue::Object(&p), JValue::Object(&u)])?.z()
    })
    .unwrap_or(false)
}

/// Opens a web, DOI or e-mail address in another app.
pub fn open_url(url: &str) -> bool {
    java(|env, class| {
        let u = env.new_string(url)?;
        env.call_static_method(class, "openUrl", "(Ljava/lang/String;)Z", &[JValue::Object(&u)])?.z()
    })
    .unwrap_or(false)
}

/// Shows the system's print screen for the PDF at `path`.
pub fn print_file(path: &Path, title: &str) -> bool {
    java(|env, class| {
        let p = env.new_string(path.to_string_lossy())?;
        let t = env.new_string(title)?;
        env.call_static_method(class, "print", "(Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(&p), JValue::Object(&t)]).map(|_| ())
    })
    .is_some()
}

/// Hands a downloaded APK to Android's installer (it asks the user to confirm, and the first
/// time to allow installing from Glyphbind).
pub fn install_apk(path: &Path) -> Result<(), String> {
    java(|env, class| {
        let p = env.new_string(path.to_string_lossy())?;
        env.call_static_method(class, "install", "(Ljava/lang/String;)Z", &[JValue::Object(&p)])?.z()
    })
    .ok_or_else(last_error)
    .and_then(|ok| if ok { Ok(()) } else { Err("Android could not start the installation".into()) })
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn call(name: &str) -> bool {
    java(|env, class| env.call_static_method(class, name, "()V", &[]).map(|_| ())).is_some()
}

/// Puts the app in the background.
pub fn leave() {
    call("leave");
}

pub fn speak(text: &str) -> bool {
    STATE.with_borrow_mut(|s| s.voice_on = false);
    java(|env, class| {
        let t = env.new_string(text)?;
        env.call_static_method(class, "speak", "(Ljava/lang/String;)V", &[JValue::Object(&t)]).map(|_| ())
    })
    .is_some()
}

pub fn stop_speaking() {
    call("stopSpeaking");
}

/// Reading aloud has ended (not: is still starting).
pub fn speech_done() -> bool {
    STATE.with_borrow(|s| s.voice_on) && java(|env, class| env.call_static_method(class, "speaking", "()Z", &[])?.z()) != Some(true)
}

/// What the on-screen keyboard typed, for the coming frame.
pub fn typed() -> Vec<egui::Event> {
    STATE.with_borrow_mut(|s| std::mem::take(&mut s.typed))
}

/// Shows the keyboard while a text field is edited. While it is up, its input is fetched
/// 30 times a second. (ponytail: polling; Java could wake the window instead.)
fn keyboard(ctx: &egui::Context) {
    let was = STATE.with_borrow(|s| s.keyboard);
    let (want, tapped) = crate::ui::keyboard_wanted(ctx, was);
    if want != was || tapped {
        STATE.with_borrow_mut(|s| s.keyboard = want);
        java(|env, class| env.call_static_method(class, "keyboard", "(Z)V", &[JValue::Bool(want.into())]).map(|_| ()));
        // The window changes its size a moment later: draw it then.
        STATE.with_borrow_mut(|s| s.resizing = Some(Instant::now()));
    }
    if want || STATE.with_borrow(|s| s.resizing.is_some_and(|t| t.elapsed() < Duration::from_secs(1))) {
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

fn key(key: egui::Key) -> [egui::Event; 2] {
    [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
}

/// Every frame: handles what the system screens returned, starts waiting exports, and writes
/// saved copies back to where they came from.
pub fn tick(ctx: &egui::Context, app: &mut GlyphbindApp) {
    // Text copied in this frame goes to Android's clipboard (egui has none of its own there).
    let copied: String = ctx.output(|o| o.commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join("\n"));
    if !copied.is_empty() {
        java(|env, class| {
            let t = env.new_string(&copied)?;
            env.call_static_method(class, "copyText", "(Ljava/lang/String;)V", &[JValue::Object(&t)]).map(|_| ())
        });
    }
    keyboard(ctx);
    while let Some(event) = call_str("poll", "()Ljava/lang/String;", &[]) {
        // Typing, in the order it was typed.
        let (what, rest) = event.split_once('\n').unwrap_or((&event, ""));
        let typed = match what {
            "text" => vec![egui::Event::Text(rest.replace('\n', " "))],
            "erase" => (0..rest.parse().unwrap_or(1).min(200)).flat_map(|_| key(egui::Key::Backspace)).collect(),
            "enter" => key(egui::Key::Enter).to_vec(),
            "speaking" => {
                STATE.with_borrow_mut(|s| s.voice_on = true);
                continue;
            }
            "novoice" => {
                app.speech = None;
                app.status_message = "⚠ This phone has no voice for reading aloud (Android settings, Text-to-speech).".into();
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
        let ok = if e.folder {
            java(|env, class| env.call_static_method(class, "tree", "()V", &[]).map(|_| ()))
        } else {
            let name = name_of(&e.path);
            java(|env, class| {
                let n = env.new_string(&name)?;
                let m = env.new_string(mime_of(&e.path))?;
                env.call_static_method(class, "create", "(Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(&n), JValue::Object(&m)]).map(|_| ())
            })
        };
        if ok.is_some() {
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
                    app.status_message = if copy_out(&path, &uri) {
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
    if copy_out(path, uri) {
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
        let made = call_str("createIn", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[tree, &name, mime_of(&p)]);
        match made {
            Some(uri) if copy_out(&p, &uri) => saved += 1,
            _ => failed += 1,
        }
    }
    if failed == 0 { format!("Saved {saved} file(s) to the folder.") } else { format!("⚠ Saved {saved} file(s); {failed} could not be saved.") }
}
