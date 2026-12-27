//! The user manual, built into the program: opened in a tab (F1, Help, the command palette),
//! searched from its own window or from Ctrl+K, and saved as a PDF anywhere.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::sync::OnceLock;

use crate::state::GlyphbindApp;

/// docs/USER_MANUAL.pdf, built in at compile time.
pub const BYTES: &[u8] = include_bytes!("../../../docs/USER_MANUAL.pdf");
const FILE_NAME: &str = "Glyphbind User Manual.pdf";

/// A heading of the manual and the page it starts on.
#[derive(Debug, Clone)]
pub struct Section {
    pub title: String,
    pub level: usize,
    pub page: u32,
}

/// One search result: the page, the section it is in, and the text around the match.
#[derive(Debug, Clone)]
pub struct Hit {
    pub page: u32,
    pub section: String,
    pub snippet: String,
    /// The match is in a heading (shown first).
    pub heading: bool,
}

struct Index {
    sections: Vec<Section>,
    pages: Vec<String>,
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let Ok(doc) = lopdf::Document::load_mem(BYTES) else { return Index { sections: vec![], pages: vec![] } };
        let sections = glyphbind_core::outline::list_bookmarks(&doc)
            .into_iter()
            .filter_map(|b| Some(Section { title: b.title.trim().to_string(), level: b.level, page: b.page? }))
            .filter(|s| !s.title.is_empty())
            .collect();
        let n = doc.get_pages().len() as u32;
        let pages = (1..=n).map(|p| glyphbind_core::text::page_text(&doc, p).split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        Index { sections, pages }
    })
}

/// The manual's headings in order.
pub fn sections() -> &'static [Section] {
    &index().sections
}

/// The innermost section that `page` is in.
fn section_of(page: u32) -> String {
    let list: Vec<glyphbind_core::outline::BookmarkEntry> = sections().iter().map(|s| glyphbind_core::outline::BookmarkEntry { title: s.title.clone(), level: s.level, page: Some(s.page), top: None }).collect();
    glyphbind_core::outline::breadcrumb(&list, page).last().map(|e| e.title.clone()).unwrap_or_default()
}

/// Headings that contain every word of `query`, then pages whose text does, with the text
/// around the first match. Case and accents of the query are matched loosely (lower case).
pub fn search(query: &str, limit: usize) -> Vec<Hit> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    if words.is_empty() {
        return vec![];
    }
    let has_all = |text: &str| {
        let t = text.to_lowercase();
        words.iter().all(|w| t.contains(w.as_str()))
    };
    let mut hits: Vec<Hit> = sections().iter().filter(|s| has_all(&s.title)).map(|s| Hit { page: s.page, section: s.title.clone(), snippet: String::new(), heading: true }).collect();
    for (i, text) in index().pages.iter().enumerate() {
        if hits.len() >= limit {
            break;
        }
        if !has_all(text) {
            continue;
        }
        let page = i as u32 + 1;
        let lower = text.to_lowercase();
        let at = lower.find(words[0].as_str()).unwrap_or(0);
        // Lower-casing can change byte lengths (a few letters): then cut from the lower-case text.
        let src: &str = if lower.len() == text.len() && text.is_char_boundary(at) { text } else { &lower };
        // About 60 characters either side, cut at character boundaries.
        let start = src[..at].char_indices().rev().nth(60).map(|(i, _)| i).unwrap_or(0);
        let end = src[at..].char_indices().nth(90).map(|(i, _)| at + i).unwrap_or(src.len());
        let snippet = format!("{}{}{}", if start > 0 { "…" } else { "" }, &src[start..end], if end < src.len() { "…" } else { "" });
        hits.push(Hit { page, section: section_of(page), snippet, heading: false });
    }
    hits.truncate(limit);
    hits
}

/// Opens the manual (as a tab) at `page`; with a query, the document search runs too so the
/// matches are highlighted.
pub fn open_at(app: &mut GlyphbindApp, ctx: &egui::Context, page: u32, query: Option<&str>) {
    open(app);
    if app.session.as_ref().and_then(|s| s.path.as_ref()).is_some_and(|p| p.file_name().is_some_and(|n| n == FILE_NAME)) {
        if page >= 1 && page <= app.page_count() {
            app.select_page(page);
        }
        if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
            app.search_query = q.to_string();
            app.start_search(ctx);
        }
    }
}

/// Opens the manual in a tab (a copy in the temporary folder, so it opens like any PDF).
pub fn open(app: &mut GlyphbindApp) {
    let path = std::env::temp_dir().join(FILE_NAME);
    let fresh = std::fs::read(&path).is_ok_and(|b| b == BYTES);
    if !fresh {
        if let Err(e) = std::fs::write(&path, BYTES) {
            app.status_message = format!("⚠ Could not open the manual: {e}");
            return;
        }
    }
    app.open_path(path);
}

/// Saves a copy of the manual where the user chooses.
pub fn save_copy(app: &mut GlyphbindApp) {
    let Some(path) = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]).set_title("Save the user manual as").set_file_name(FILE_NAME).save_file() else { return };
    app.status_message = match std::fs::write(&path, BYTES) {
        Ok(()) => format!("Saved the user manual to {}", path.display()),
        Err(e) => format!("⚠ Could not save the manual: {e}"),
    };
}

/// Help → Search the manual: type, see matching sections and pages, click one to read it.
pub fn search_window(ctx: &egui::Context, app: &mut GlyphbindApp) {
    let Some(mut query) = app.manual_search.take() else { return };
    let mut open_win = true;
    let mut go: Option<(u32, String)> = None;
    let mut save = false;
    egui::Window::new("📖 Search the user manual").open(&mut open_win).default_width(560.0).default_height(460.0).collapsible(false).show(ctx, |ui| {
        let edit = ui.add(egui::TextEdit::singleline(&mut query).hint_text("What do you want to do? e.g. redact, bates, sign, OCR").desired_width(f32::INFINITY));
        if !ui.ctx().memory(|m| m.has_focus(edit.id)) && query.is_empty() {
            edit.request_focus();
        }
        ui.horizontal(|ui| {
            if ui.button("Open the whole manual").clicked() {
                go = Some((1, String::new()));
            }
            if ui.button("💾 Save as PDF…").clicked() {
                save = true;
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if query.trim().is_empty() {
                ui.weak("Contents");
                for s in sections().iter().filter(|s| s.level <= 1) {
                    let indent = if s.level == 0 { "" } else { "      " };
                    if ui.link(format!("{indent}{}", s.title)).clicked() {
                        go = Some((s.page, String::new()));
                    }
                }
                return;
            }
            let hits = search(&query, 60);
            if hits.is_empty() {
                ui.weak("Nothing in the manual matches. Try fewer or other words.");
            }
            for h in hits {
                ui.horizontal_wrapped(|ui| {
                    let title = if h.heading { format!("§ {}", h.section) } else { format!("Page {} · {}", h.page, h.section) };
                    if ui.link(egui::RichText::new(title).strong()).clicked() {
                        go = Some((h.page, if h.heading { String::new() } else { query.clone() }));
                    }
                });
                if !h.snippet.is_empty() {
                    ui.label(egui::RichText::new(&h.snippet).small().color(crate::theme::muted(app.dark)));
                }
                ui.add_space(4.0);
            }
        });
    });
    if save {
        save_copy(app);
    }
    if let Some((page, q)) = go {
        open_at(app, ctx, page, Some(&q));
        return;
    }
    if open_win {
        app.manual_search = Some(query);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manual_is_indexed_and_searchable() {
        assert!(sections().len() > 20, "the manual's bookmarks");
        assert!(sections().iter().any(|s| s.title.contains("Installing Glyphbind")));
        let hits = search("redaction", 50);
        assert!(!hits.is_empty() && hits.iter().all(|h| h.page >= 1));
        let page_hit = search("Bates", 50).into_iter().find(|h| !h.heading).expect("Bates is in the text");
        assert!(page_hit.snippet.to_lowercase().contains("bates") && !page_hit.section.is_empty(), "{page_hit:?}");
        assert!(search("zzqx-not-in-the-manual", 10).is_empty());
        assert!(search("   ", 10).is_empty());
    }
}
