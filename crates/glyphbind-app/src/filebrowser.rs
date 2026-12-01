//! Glyphbind's own file browser, used on Android (which has no blocking file dialog): folders
//! and PDF / XPS files of the phone's shared storage, big enough to tap. Opens the file tapped.
//! Shared storage needs "All files access" (Settings → Apps → Glyphbind → Permissions → Files
//! and media → Allow management of all files); without it, the browser says so.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use egui::{Context, Id, RichText};

use crate::state::GlyphbindApp;

const OPEN_ID: &str = "file_browser_open";
const DIR_ID: &str = "file_browser_dir";

/// Shows the browser (from the Open command, or any command that picks a file).
pub fn open(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(Id::new(OPEN_ID), true));
}

fn places() -> Vec<(&'static str, PathBuf)> {
    let root = PathBuf::from("/storage/emulated/0");
    vec![
        ("Glyphbind", crate::dialog::android_documents()),
        ("Download", root.join("Download")),
        ("Documents", root.join("Documents")),
        ("Phone", root),
    ]
}

/// Folders first, then PDF and XPS files, by name; hidden entries left out.
fn list(dir: &Path) -> std::io::Result<Vec<(PathBuf, bool)>> {
    let mut v: Vec<(PathBuf, bool)> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let p = e.path();
            let is_dir = e.file_type().ok()?.is_dir();
            let wanted = is_dir || p.extension().is_some_and(|x| ["pdf", "xps", "oxps"].iter().any(|w| x.eq_ignore_ascii_case(w)));
            wanted.then_some((p, is_dir))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.file_name().map(|n| n.to_ascii_lowercase()).cmp(&b.0.file_name().map(|n| n.to_ascii_lowercase()))));
    Ok(v)
}

pub fn show(ctx: &Context, app: &mut GlyphbindApp) {
    if crate::dialog::take_browse_request() {
        open(ctx);
    }
    let mut is_open: bool = ctx.data(|d| d.get_temp(Id::new(OPEN_ID))).unwrap_or(false);
    if !is_open {
        return;
    }
    let mut dir: PathBuf = ctx.data(|d| d.get_temp(Id::new(DIR_ID))).unwrap_or_else(|| {
        let docs = crate::dialog::android_documents();
        let _ = std::fs::create_dir_all(&docs);
        if docs.is_dir() { docs } else { PathBuf::from("/storage/emulated/0/Download") }
    });
    let mut chosen: Option<PathBuf> = None;
    let screen = ctx.screen_rect();
    egui::Window::new("Open a PDF")
        .open(&mut is_open)
        .collapsible(false)
        .resizable(false)
        .fixed_size([(screen.width() - 24.0).min(696.0), screen.height() * 0.8])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.spacing_mut().interact_size.y = 40.0;
            ui.horizontal_wrapped(|ui| {
                for (name, p) in places() {
                    if ui.selectable_label(dir == p, name).clicked() {
                        dir = p;
                    }
                }
            });
            ui.horizontal(|ui| {
                if let Some(parent) = dir.parent().filter(|p| p.starts_with("/storage")) {
                    if ui.button("⬆ Up").clicked() {
                        dir = parent.to_path_buf();
                    }
                }
                ui.add(egui::Label::new(RichText::new(dir.display().to_string()).small().color(crate::theme::muted(app.dark))).truncate());
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match list(&dir) {
                Ok(entries) if entries.is_empty() => {
                    ui.label("No folders or PDF files here.");
                }
                Ok(entries) => {
                    // Full-width rows, text on the left, folders first.
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 12.0);
                        for (p, is_dir) in entries {
                            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            let text = if is_dir { RichText::new(format!("🗀  {name}")).size(16.0).strong() } else { RichText::new(format!("🗋  {name}")).size(16.0) };
                            if ui.add(egui::Button::new(text).frame(false).truncate()).clicked() {
                                if is_dir {
                                    dir = p;
                                } else {
                                    chosen = Some(p);
                                }
                            }
                        }
                    });
                }
                Err(e) => {
                    ui.label(RichText::new(format!("This folder cannot be read ({e}).")).strong());
                    ui.label("Glyphbind needs permission to read your files: Settings → Apps → Glyphbind → Permissions → Files and media → \"Allow management of all files\". Files saved by Glyphbind are in Documents/Glyphbind.");
                }
            });
        });
    ctx.data_mut(|d| d.insert_temp(Id::new(DIR_ID), dir));
    if let Some(p) = chosen {
        is_open = false;
        app.open_path(p);
    }
    ctx.data_mut(|d| d.insert_temp(Id::new(OPEN_ID), is_open));
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_folders_then_pdfs_only() {
        let dir = std::env::temp_dir().join(format!("gb-browser-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("zeta folder")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        for f in ["b.PDF", "a.pdf", "notes.txt", "c.xps"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let names: Vec<String> = super::list(&dir).unwrap().into_iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["zeta folder", "a.pdf", "b.PDF", "c.xps"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
