//! Settings kept between sessions: theme, author, OCR language, last folder,
//! recent files and where each file was left (page and zoom).
//! Stored as JSON in %APPDATA%\Glyphbind\settings.json.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const MAX_RECENT: usize = 30;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dark: Option<bool>,
    pub author: Option<String>,
    /// The user has said which name their comments carry (perhaps none). Up to version 0.5.1 the
    /// program's own author was filled in and saved for everyone: such a name is only offered.
    pub author_asked: bool,
    pub ocr_lang: Option<String>,
    pub last_dir: Option<PathBuf>,
    /// Folder indexed by the Library tool.
    pub library_root: Option<PathBuf>,
    /// Night reading (inverted page colours).
    pub night: bool,
    /// One page at a time instead of continuous scrolling (the default), as last chosen.
    pub single_page: bool,
    /// Page colour scheme (index into render_worker::SCHEMES; 0 = the document's own).
    #[serde(default)]
    pub page_colours: u8,
    /// Floating toolbar over selected text (None = default, shown).
    pub selection_toolbar: Option<bool>,
    /// Offline mode: no network connections at all (see glyphbind_core::net).
    pub offline: bool,
    /// Ask GitHub for a newer version at start (off unless the user turns it on).
    pub update_check: bool,
    /// Reading notes: each saved PDF's highlights and notes are also written to
    /// <folder>/<file name>.md (e.g. an Obsidian vault); None = off.
    pub notes_folder: Option<PathBuf>,
    /// Interface size (1.0 = 100 %); None = 100 %. Larger text is also sharper on
    /// displays at 100 % Windows scaling.
    pub ui_scale: Option<f32>,
    /// Reload the open file when it changes on disk (e.g. recompiled LaTeX); None = on.
    pub auto_reload: Option<bool>,
    /// Workspace preset: which tools the left rail shows (None = all).
    pub workspace: Option<String>,
    /// Keyboard preset: None = Acrobat-style, Some("vim") = j/k, gg/G, /, n/N, Ctrl+D/U.
    pub keymap: Option<String>,
    /// Saved reading sessions: a name and its tabs (where each was left), the active one last.
    pub sessions: Vec<(String, Vec<Recent>)>,
    /// Optional local AI: model server on this computer and model name (None = off).
    pub ai_endpoint: Option<String>,
    pub ai_model: Option<String>,
    /// Compare papers: the columns, separated by ";" (None = the default set).
    pub compare_columns: Option<String>,
    /// Inverse search: the editor command, %f = file, %l = line (None = VS Code).
    pub synctex_editor: Option<String>,
    /// Commands pinned to the toolbar, in order (see ui::commands).
    pub toolbar: Vec<String>,
    pub recent: Vec<Recent>,
}

/// A recently opened file and where it was left.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    pub page: u32,
    pub zoom: f32,
    pub fit_width: bool,
    pub fit_page: bool,
    /// How far down the page the top of the view was (fraction of the page's height).
    #[serde(default)]
    pub spot: f32,
}

fn file() -> PathBuf {
    crate::actions::settings_dir().join("settings.json")
}

/// Folder that PDF open dialogs start in.
static LAST_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn last_dir() -> Option<PathBuf> {
    LAST_DIR.lock().ok()?.clone()
}

pub fn set_last_dir(dir: Option<&Path>) {
    if let (Ok(mut d), Some(dir)) = (LAST_DIR.lock(), dir) {
        *d = Some(dir.to_path_buf());
    }
}

impl Settings {
    pub fn load() -> Self {
        Self::load_from(&file())
    }

    fn load_from(path: &Path) -> Self {
        let s: Settings = match std::fs::read(path).map(|b| serde_json::from_slice(&b)) {
            Ok(Ok(s)) => s,
            Ok(Err(_)) => {
                // Damaged: start with the defaults, but keep the file (the next save replaces it).
                let _ = std::fs::copy(path, path.with_extension("json.damaged"));
                Settings::default()
            }
            Err(_) => Settings::default(),
        };
        let mut s = s;
        if cfg!(target_os = "ios") {
            if let Some(home) = std::env::var_os("HOME") {
                s.recent.iter_mut().for_each(|r| r.path = at_home(&r.path, Path::new(&home)));
            }
        }
        set_last_dir(s.last_dir.as_deref());
        s
    }

    pub fn save(&self) {
        let _ = self.save_to(&file());
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Write then rename, so a crash never leaves a half-written file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }

    /// Moves `entry` to the top of the recent list (replacing an older entry for the same file).
    pub fn remember(&mut self, entry: Recent) {
        self.recent.retain(|r| !same_file(&r.path, &entry.path));
        self.recent.insert(0, entry);
        self.recent.truncate(MAX_RECENT);
    }

    pub fn find(&self, path: &Path) -> Option<&Recent> {
        self.recent.iter().find(|r| same_file(&r.path, path))
    }

    pub fn forget(&mut self, path: &Path) {
        self.recent.retain(|r| !same_file(&r.path, path));
    }
}

/// iOS moves an app's folder at each update: a file that was in it is looked for in `home`, the
/// folder's place now.
fn at_home(path: &Path, home: &Path) -> PathBuf {
    let own = home.file_name().unwrap_or_default();
    let mut parts = path.components();
    if path.is_absolute() && parts.by_ref().any(|p| p.as_os_str() == own) { home.join(parts.as_path()) } else { path.into() }
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_move_with_the_app_folder() {
        let root = if cfg!(windows) { "C:/" } else { "/" };
        let p = |s: &str| PathBuf::from(format!("{root}{s}"));
        let home = p("new/Library/Glyphbind");
        assert_eq!(at_home(&p("old/Library/Glyphbind/opened/1/a.pdf"), &home), p("new/Library/Glyphbind/opened/1/a.pdf"));
        assert_eq!(at_home(&p("old/a.pdf"), &home), p("old/a.pdf"));
    }

    #[test]
    fn settings_round_trip_and_recent_order() {
        let path = std::env::temp_dir().join(format!("glyphbind-settings-{}.json", std::process::id()));
        let r = |p: &str, page| Recent { path: PathBuf::from(p), page, zoom: 1.0, fit_width: true, fit_page: false, spot: 0.0 };
        let mut s = Settings { dark: Some(true), author: Some("Kishan Tiwari".into()), ..Default::default() };
        for i in 0..MAX_RECENT + 3 {
            s.remember(r(&format!("C:\\papers\\p{i}.pdf"), 1));
        }
        assert_eq!(s.recent.len(), MAX_RECENT);
        s.remember(r("c:\\PAPERS\\p10.pdf", 7)); // same file, other case: moves to the top
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert_eq!(s.recent[0].page, 7);
        s.save_to(&path).unwrap();
        let back = Settings::load_from(&path);
        assert_eq!((back.dark, back.author.as_deref()), (Some(true), Some("Kishan Tiwari")));
        assert_eq!(back.find(Path::new("C:\\papers\\p10.pdf")).map(|r| r.page), Some(7));
        // Older or damaged files still load.
        std::fs::write(&path, b"{\"dark\": false}").unwrap();
        assert!(Settings::load_from(&path).recent.is_empty());
        std::fs::write(&path, b"not json").unwrap();
        assert!(Settings::load_from(&path).dark.is_none());
        // ... and a damaged one is kept beside the new one.
        let kept = path.with_extension("json.damaged");
        assert_eq!(std::fs::read(&kept).unwrap(), b"not json");
        std::fs::remove_file(&kept).ok();
        std::fs::remove_file(&path).ok();
    }
}
