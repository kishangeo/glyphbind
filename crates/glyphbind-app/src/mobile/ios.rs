//! The iPhone and iPad half of `mobile.rs`: calls into UIKit (crates/glyphbind-app/ios/Glue.m).
//! Everything here runs on the main thread, where iOS runs the whole app.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};

extern "C" {
    fn gb_start();
    fn gb_free(s: *mut c_char);
    fn gb_poll() -> *mut c_char;
    fn gb_insets(out: *mut f64) -> bool;
    fn gb_pick(extensions: *const c_char, multiple: bool) -> bool;
    fn gb_export(paths: *const c_char) -> bool;
    fn gb_copy_in(address: *const c_char, dir: *const c_char) -> *mut c_char;
    fn gb_copy_out(path: *const c_char, address: *const c_char) -> bool;
    fn gb_open_url(address: *const c_char) -> bool;
    fn gb_print(path: *const c_char, title: *const c_char) -> bool;
    fn gb_share(path: *const c_char) -> bool;
    fn gb_copy_text(text: *const c_char);
    fn gb_keyboard(show: bool);
    fn gb_dark(dark: bool);
    fn gb_speak(text: *const c_char) -> bool;
    fn gb_stop_speaking();
    fn gb_speaking() -> bool;
    fn gb_photo() -> bool;
    fn gb_buzz();
}

/// Called by Glue.m when it has an event.
#[no_mangle]
extern "C" fn glyphbind_wake() {
    super::wake();
}

/// The text for Objective-C (a zero byte inside would end it early: left out).
fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// The text of a string made by Glue.m, which is freed.
fn take(s: *mut c_char) -> Option<String> {
    if s.is_null() {
        return None;
    }
    // SAFETY: not null; Glue.m returns zero-ended strings from strdup and forgets them.
    unsafe {
        let text = CStr::from_ptr(s).to_string_lossy().into_owned();
        gb_free(s);
        Some(text)
    }
}

// SAFETY (all calls below): the strings live until the call returns, and Glue.m keeps none.

/// Before the app starts.
pub fn start() {
    unsafe { gb_start() }
}

/// What the notch, the home indicator and the keyboard cover, in pixels (left, top, right, bottom).
pub fn covered() -> Option<[f32; 4]> {
    let mut v = [0f64; 4];
    unsafe { gb_insets(v.as_mut_ptr()) }.then(|| v.map(|x| x as f32))
}

pub fn last_error() -> String {
    "no window to show it in".into()
}

pub fn poll() -> Option<String> {
    take(unsafe { gb_poll() })
}

pub fn pick(extensions: &[String], multiple: bool) -> bool {
    unsafe { gb_pick(c(&extensions.join(" ")).as_ptr(), multiple) }
}

/// Asks where a finished file (or the files of a folder) goes; the answer comes as "saved".
pub fn export(path: &Path, folder: bool) -> bool {
    let files = if folder { std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect() } else { vec![path.to_path_buf()] };
    let list: Vec<String> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    unsafe { gb_export(c(&list.join("\n")).as_ptr()) }
}

pub fn copy_in(address: &str, dir: &Path) -> Option<PathBuf> {
    take(unsafe { gb_copy_in(c(address).as_ptr(), c(&dir.to_string_lossy()).as_ptr()) }).map(PathBuf::from)
}

pub fn copy_out(path: &Path, address: &str) -> bool {
    unsafe { gb_copy_out(c(&path.to_string_lossy()).as_ptr(), c(address).as_ptr()) }
}

pub fn open_url(url: &str) -> bool {
    unsafe { gb_open_url(c(url).as_ptr()) }
}

pub fn print_file(path: &Path, title: &str) -> bool {
    unsafe { gb_print(c(&path.to_string_lossy()).as_ptr(), c(title).as_ptr()) }
}

/// The share sheet for the file at `path`.
pub fn share(path: &Path) -> bool {
    unsafe { gb_share(c(&path.to_string_lossy()).as_ptr()) }
}

pub fn copy_text(text: &str) {
    unsafe { gb_copy_text(c(text).as_ptr()) }
}

pub fn keyboard(show: bool) {
    unsafe { gb_keyboard(show) }
}

/// The system's own screens follow the app's theme.
pub fn dark(dark: bool) {
    unsafe { gb_dark(dark) }
}

pub fn speak(text: &str) -> bool {
    unsafe { gb_speak(c(text).as_ptr()) }
}

pub fn stop_speaking() {
    unsafe { gb_stop_speaking() }
}

pub fn speaking() -> bool {
    unsafe { gb_speaking() }
}

/// The system's document scanner; its pages come back as a "photo" event.
pub fn photo() -> bool {
    unsafe { gb_photo() }
}

/// A short tap to the hand: the finger held down has selected something.
pub fn buzz() {
    unsafe { gb_buzz() }
}

/// An app on iOS never closes itself.
pub fn leave() {}

/// Only Android asks for a folder and fills it file by file: here `export` hands over all files.
pub fn create_in(_folder: &str, _name: &str, _mime: &str) -> Option<String> {
    None
}
