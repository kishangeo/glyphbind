//! File dialogs. On Windows, macOS and Linux these are the system's own dialogs (rfd). On Android
//! they are the system's document screens (see `android.rs`), which answer later, not at once:
//! - choosing files goes through `pick_file` / `pick_files` below, which run what comes next once
//!   the user has chosen (at once on the desktop);
//! - choosing where to *save* (save_file) returns a path in the app's storage at once; when the
//!   command has written the file there, the system asks where it goes;
//! - choosing a folder to save in works the same way, with the system's folder chooser.
//!
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use crate::state::GlyphbindApp;
use std::path::PathBuf;

#[cfg(not(any(target_os = "android", target_os = "linux", feature = "demo")))]
pub use rfd::FileDialog;

#[cfg(all(feature = "demo", not(any(target_os = "android", target_os = "linux"))))]
pub use demo::FileDialog;

/// Scripted sessions (see `demo.rs`) show no windows of the system: files are saved in the folder
/// `GLYPHBIND_SAVE`, and choosing one to open is cancelled.
#[cfg(all(feature = "demo", not(any(target_os = "android", target_os = "linux"))))]
mod demo {
    use std::path::{Path, PathBuf};

    #[derive(Default)]
    pub struct FileDialog(String);

    impl FileDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn add_filter(self, _: impl Into<String>, _: &[impl ToString]) -> Self {
            self
        }
        pub fn set_title(self, _: impl Into<String>) -> Self {
            self
        }
        pub fn set_directory(self, _: impl AsRef<Path>) -> Self {
            self
        }
        pub fn set_file_name(self, name: impl Into<String>) -> Self {
            FileDialog(name.into())
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            None
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            None
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            std::env::var_os("GLYPHBIND_SAVE").map(PathBuf::from)
        }
        pub fn save_file(self) -> Option<PathBuf> {
            Some(self.0).and_then(|n| Some(PathBuf::from(std::env::var_os("GLYPHBIND_SAVE")?).join(n)))
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::FileDialog;

/// Linux: the desktop shows the file windows (xdg-desktop-portal, or zenity). Without either,
/// Open and Save as did nothing and said nothing; now the status bar says what to install.
#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};

    static MISSING: AtomicBool = AtomicBool::new(false);

    /// Whether a file window could not be shown since the last call.
    pub fn missing() -> bool {
        MISSING.swap(false, Ordering::Relaxed)
    }

    pub struct FileDialog(rfd::FileDialog);

    impl FileDialog {
        pub fn new() -> Self {
            FileDialog(rfd::FileDialog::new())
        }
        pub fn add_filter(self, name: impl Into<String>, extensions: &[impl ToString]) -> Self {
            FileDialog(self.0.add_filter(name, extensions))
        }
        pub fn set_title(self, title: impl Into<String>) -> Self {
            FileDialog(self.0.set_title(title))
        }
        pub fn set_file_name(self, name: impl Into<String>) -> Self {
            FileDialog(self.0.set_file_name(name))
        }
        pub fn set_directory(self, dir: impl AsRef<Path>) -> Self {
            FileDialog(self.0.set_directory(dir))
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            ask(|| self.0.pick_file())
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            ask(|| self.0.pick_files())
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            ask(|| self.0.pick_folder())
        }
        pub fn save_file(self) -> Option<PathBuf> {
            ask(|| self.0.save_file())
        }
    }

    /// No answer at once means no window was shown: nobody cancels within a fifth of a second.
    fn ask<T>(show: impl FnOnce() -> Option<T>) -> Option<T> {
        let started = std::time::Instant::now();
        let answer = show();
        if answer.is_none() && started.elapsed().as_millis() < 200 {
            MISSING.store(true, Ordering::Relaxed);
        }
        answer
    }
}

#[cfg(target_os = "linux")]
pub use linux::missing;

#[cfg(target_os = "android")]
pub use android::FileDialog;

/// Lets the user choose a file, then runs `then` with it (not at all when they cancel).
pub fn pick_file(app: &mut GlyphbindApp, dialog: FileDialog, then: impl FnOnce(&mut GlyphbindApp, PathBuf) + 'static) {
    pick(app, dialog, false, Box::new(move |app, mut paths| then(app, paths.remove(0))));
}

/// Lets the user choose one or more files, then runs `then` with them.
pub fn pick_files(app: &mut GlyphbindApp, dialog: FileDialog, then: impl FnOnce(&mut GlyphbindApp, Vec<PathBuf>) + 'static) {
    pick(app, dialog, true, Box::new(then));
}

type Then = Box<dyn FnOnce(&mut GlyphbindApp, Vec<PathBuf>)>;

#[cfg(not(target_os = "android"))]
fn pick(app: &mut GlyphbindApp, dialog: FileDialog, multiple: bool, then: Then) {
    let paths = if multiple { dialog.pick_files() } else { dialog.pick_file().map(|p| vec![p]) };
    if let Some(paths) = paths.filter(|p| !p.is_empty()) {
        then(app, paths);
    }
}

#[cfg(target_os = "android")]
fn pick(app: &mut GlyphbindApp, dialog: FileDialog, multiple: bool, then: Then) {
    let mimes = mimes_for(&dialog.extensions);
    crate::android::pick(app, &mimes, multiple, then);
}

/// The picker's document types for a dialog's file extensions; any type when one is unusual
/// (Android often labels certificates, recipes and the like as plain binary files).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn mimes_for(exts: &[String]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for e in exts {
        let m = match e.to_lowercase().as_str() {
            "pdf" => "application/pdf",
            "xps" => "application/vnd.ms-xpsdocument",
            "oxps" => "application/oxps",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "mp4" | "m4v" | "mov" | "avi" | "wmv" | "webm" => "video/*",
            "mp3" | "m4a" | "wav" => "audio/*",
            _ => return vec!["*/*"],
        };
        if !out.contains(&m) {
            out.push(m);
        }
    }
    if out.is_empty() {
        out.push("*/*");
    }
    out
}

#[cfg(target_os = "android")]
mod android {
    use std::path::{Path, PathBuf};

    #[derive(Default, Clone)]
    pub struct FileDialog {
        file_name: Option<String>,
        pub(super) extensions: Vec<String>,
    }

    impl FileDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn add_filter(mut self, _name: impl Into<String>, ext: &[impl ToString]) -> Self {
            self.extensions.extend(ext.iter().map(|e| e.to_string()));
            self
        }
        pub fn set_title(self, _title: impl Into<String>) -> Self {
            self
        }
        pub fn set_directory<P: AsRef<Path>>(self, _dir: P) -> Self {
            self
        }
        pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
            self.file_name = Some(name.into());
            self
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            crate::android::save_target("", true)
        }
        pub fn save_file(self) -> Option<PathBuf> {
            crate::android::save_target(self.file_name.as_deref().unwrap_or("Glyphbind.pdf"), false)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn picker_types() {
        let s = |v: &[&str]| v.iter().map(|e| e.to_string()).collect::<Vec<_>>();
        assert_eq!(super::mimes_for(&s(&["pdf"])), vec!["application/pdf"]);
        assert_eq!(super::mimes_for(&s(&["png", "jpg", "jpeg"])), vec!["image/png", "image/jpeg"]);
        assert_eq!(super::mimes_for(&s(&["pdf", "xps"])), vec!["application/pdf", "application/vnd.ms-xpsdocument"]);
        assert_eq!(super::mimes_for(&s(&["pdf", "fdf"])), vec!["*/*"]);
        assert_eq!(super::mimes_for(&[]), vec!["*/*"]);
    }
}
