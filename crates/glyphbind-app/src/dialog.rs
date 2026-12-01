//! File dialogs. On Windows, macOS and Linux these are the system's own dialogs (rfd). Android
//! has no blocking file dialog, so there the same calls behave like this:
//! - choosing files to *open* (pick_file / pick_files) returns nothing and opens Glyphbind's own
//!   file browser instead (see `filebrowser.rs`), which then opens the file it is given;
//! - choosing where to *save* (save_file) returns a path in `Documents/Glyphbind`, under the
//!   name the dialog suggested, without asking (a number is added if the name is taken);
//! - choosing a folder returns `Documents/Glyphbind`.
//!
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(not(target_os = "android"))]
pub use rfd::FileDialog;

#[cfg(target_os = "android")]
pub use android::FileDialog;

/// Where Glyphbind saves on Android (and what its file browser shows first).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn android_documents() -> std::path::PathBuf {
    std::path::PathBuf::from("/storage/emulated/0/Documents/Glyphbind")
}

/// A free file name in `dir` for `name`: "name.pdf", else "name (2).pdf", "name (3).pdf"…
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn free_name(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = std::path::Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..10_000).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|c| !c.exists()).unwrap_or(first)
}

#[cfg(target_os = "android")]
mod android {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Set when some command asked to pick a file: the app then shows its file browser.
    pub static BROWSE_REQUESTED: AtomicBool = AtomicBool::new(false);

    #[derive(Default, Clone)]
    pub struct FileDialog {
        file_name: Option<String>,
    }

    impl FileDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn add_filter(self, _name: impl Into<String>, _ext: &[impl ToString]) -> Self {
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
        pub fn pick_file(self) -> Option<PathBuf> {
            BROWSE_REQUESTED.store(true, Ordering::Relaxed);
            None
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            BROWSE_REQUESTED.store(true, Ordering::Relaxed);
            None
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            let dir = super::android_documents();
            std::fs::create_dir_all(&dir).ok()?;
            Some(dir)
        }
        pub fn save_file(self) -> Option<PathBuf> {
            let dir = super::android_documents();
            std::fs::create_dir_all(&dir).ok()?;
            Some(super::free_name(&dir, self.file_name.as_deref().unwrap_or("Glyphbind.pdf")))
        }
    }
}

/// True once after a command asked to pick a file on Android (the file browser should open).
pub fn take_browse_request() -> bool {
    #[cfg(target_os = "android")]
    {
        android::BROWSE_REQUESTED.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn free_names_do_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("gb-freename-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(super::free_name(&dir, "a.pdf"), dir.join("a.pdf"));
        std::fs::write(dir.join("a.pdf"), b"x").unwrap();
        assert_eq!(super::free_name(&dir, "a.pdf"), dir.join("a (2).pdf"));
        std::fs::write(dir.join("a (2).pdf"), b"x").unwrap();
        assert_eq!(super::free_name(&dir, "a.pdf"), dir.join("a (3).pdf"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
