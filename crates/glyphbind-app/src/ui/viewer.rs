//! The page viewer: single page with click/drag tools and overlays, and a
//! continuous-scroll reading mode. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Id, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui};
use glyphbind_core::annotations::{self as ann, LinkTarget, Markup, Shape, TextMarkup, STAMPS};
use glyphbind_core::outline::LinkTo;
use glyphbind_core::stamp::{page_frac_rect, page_user_to_frac};
use glyphbind_core::text::text_in_rect;

use super::{zoom_by, ZOOM_MAX, ZOOM_MIN};
use crate::state::{ClickTool, GlyphbindApp, TextSelection};
use crate::theme;

type Frac = (f64, f64);

pub fn frac(rect: Rect, p: Pos2) -> Frac {
    (((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64, ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0) as f64)
}

fn screen(rect: Rect, f: Frac) -> Pos2 {
    pos2(rect.left() + f.0 as f32 * rect.width(), rect.top() + f.1 as f32 * rect.height())
}

fn rgb(c: [f32; 3]) -> Color32 {
    Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8)
}

/// A user-space box on `page` as a screen rectangle over the page image.
pub fn user_rect(app: &GlyphbindApp, page: u32, r: [f64; 4], img: Rect) -> Option<Rect> {
    let doc = &app.session.as_ref()?.document;
    let a = page_user_to_frac(doc, page, r[0], r[1]).ok()?;
    let b = page_user_to_frac(doc, page, r[2], r[3]).ok()?;
    Some(Rect::from_two_pos(screen(img, a), screen(img, b)))
}

fn zoom_with_wheel(ui: &Ui, app: &mut GlyphbindApp) {
    let zoom_delta = ui.input(|i| i.zoom_delta());
    if zoom_delta != 1.0 && ui.rect_contains_pointer(ui.max_rect()) {
        zoom_by(app, zoom_delta);
        app.zoom_focus = ui.ctx().pointer_hover_pos();
    }
    // Two fingers move the page under a tool that draws with one; what the first of them had
    // begun to draw is taken back.
    let fingers = ui.ctx().multi_touch().filter(|_| page_sense(app).senses_drag());
    let was = app.two_fingers;
    app.two_fingers = fingers.is_some() || was && ui.input(|i| i.any_touches() || i.pointer.any_released());
    if let Some(f) = fingers {
        if !was {
            app.drag_from = None;
            if ui.ctx().dragged_id().is_some() {
                app.ink_strokes.pop();
            }
        }
        app.hand_pan += f.translation_delta;
        app.zoom_focus = app.zoom_focus.map(|_| f.center_pos - f.translation_delta);
    }
    // Pressing anywhere in the view forgets the last spot; a click on a page sets it again.
    if ui.input(|i| i.pointer.primary_pressed()) && ui.rect_contains_pointer(ui.max_rect()) {
        app.zoom_click = None;
    }
}

/// The screen point a zoom change keeps still (see `GlyphbindApp::zoom_focus`); `None` means
/// the middle of the view. Fit width / fit page always use the middle.
fn zoom_focus(app: &mut GlyphbindApp) -> Option<Pos2> {
    let wheel = app.zoom_focus.take();
    let seen = app.zoom_click_seen.take();
    if app.fit_width || app.fit_page {
        return None;
    }
    wheel.or(seen)
}

/// Displayed (after /Rotate) page size in points.
fn shown_size(app: &GlyphbindApp, page: u32) -> (f32, f32) {
    app.overview
        .as_ref()
        .and_then(|o| o.pages.get(page as usize - 1))
        .map(|p| if p.rotation % 180 == 90 { (p.height_pt as f32, p.width_pt as f32) } else { (p.width_pt as f32, p.height_pt as f32) })
        .unwrap_or((612.0, 792.0))
}

fn banner(ui: &mut Ui, app: &mut GlyphbindApp) {
    if app.click_tool == ClickTool::None {
        return;
    }
    egui::Frame::NONE.fill(theme::accent(app.dark)).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            // Buttons first, from the right; the prompt gets the room left, cut short with "…"
            // (it ran into the buttons in a narrow window).
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let white = |t: &str| egui::Button::new(RichText::new(t).color(Color32::WHITE)).frame(false);
                if ui.add(white(if super::touch() { "Done" } else { "Done (Esc)" })).on_hover_text("Stop using this tool").clicked() {
                    app.click_tool = ClickTool::None;
                    app.ink_strokes.clear();
                    app.poly_points.clear();
                }
                if matches!(app.click_tool, ClickTool::Polygon | ClickTool::PolyLine | ClickTool::Cloud | ClickTool::MeasureArea) && !app.poly_points.is_empty() {
                    if ui.add(white("Clear")).on_hover_text("Clear the points or strokes drawn so far").clicked() {
                        app.poly_points.clear();
                    }
                    if ui.add(white("✔ Finish")).on_hover_text("Finish and add it to the page").clicked() {
                        finish_polygon(app);
                    }
                }
                if app.click_tool == ClickTool::Article && !app.article_boxes.is_empty() {
                    if ui.add(white("Clear")).on_hover_text("Clear the boxes drawn so far").clicked() {
                        app.article_boxes.clear();
                    }
                    if ui.add(white("✔ Finish")).on_hover_text("Make the article from these boxes").clicked() {
                        let boxes = std::mem::take(&mut app.article_boxes);
                        let title = std::mem::take(&mut app.article_title);
                        app.edit(|d| glyphbind_core::articles::add_article(d, &title, &boxes).map(|_| format!("Added an article of {} box(es)", boxes.len())));
                        app.click_tool = ClickTool::None;
                    }
                }
                if matches!(app.click_tool, ClickTool::Ink | ClickTool::Sign) && !app.ink_strokes.is_empty() {
                    if ui.add(white("Clear")).on_hover_text("Clear the points or strokes drawn so far").clicked() {
                        app.ink_strokes.clear();
                    }
                    if ui.add(white("✔ Finish")).on_hover_text("Finish and add it to the page").clicked() {
                        finish_ink(app);
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if super::touch() && super::touch::mark_choice(ui, app) {
                        return;
                    }
                    let prompt = format!("✚  {}", super::instruction(app.click_tool.prompt()));
                    ui.add(egui::Label::new(RichText::new(prompt).color(Color32::WHITE).strong()).truncate());
                });
            });
        });
    });
}

pub(crate) fn finish_polygon(app: &mut GlyphbindApp) {
    let (page, closed) = (app.poly_page, app.click_tool == ClickTool::Polygon);
    if app.click_tool == ClickTool::MeasureArea {
        let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
        let user: Vec<(f64, f64)> = app.poly_points.iter().filter_map(|p| glyphbind_core::stamp::page_frac_to_user(doc, page, p.0, p.1).ok()).collect();
        if user.len() < 3 {
            app.status_message = "Click at least three points around the outline.".into();
            return; // keep the points so far
        }
        let pts = std::mem::take(&mut app.poly_points);
        use glyphbind_core::measure as ms;
        let m = crate::state::Measurement { page, points: pts, area: true, size_pt: ms::polygon_area(&user), perimeter_pt: ms::path_length(&user, true) };
        let (v, unit, _) = app.measured(&m);
        app.status_message = format!("Area #{}: {} {unit}", app.measurements.len() + 1, ms::fmt(v));
        if app.calibrations.contains_key(&page) && app.scale_for(&m).is_none() {
            app.status_message += " ⚠ Outside the picture the scale was read from: in millimetres of the page. Use this picture's own bar first.";
        }
        app.measurements.push(m);
        return;
    }
    let pts = std::mem::take(&mut app.poly_points);
    let (color, width, author, text) = (app.markup_color, app.ink_width, app.author.clone(), app.note_text.clone());
    if app.click_tool == ClickTool::Cloud {
        app.edit(|d| ann::add_cloud(d, page, &pts, color, width, &text, &author).map(|_| format!("Added a cloud on page {page}")));
        return;
    }
    app.edit(|d| ann::add_polygon(d, page, &pts, closed, color, width, &text, &author).map(|_| format!("Added a {} on page {page}", if closed { "polygon" } else { "polyline" })));
}

/// Digital-signature status for the open file, above the page.
pub fn signature_bar(ui: &mut Ui, app: &GlyphbindApp) {
    if app.sig_status.is_empty() {
        return;
    }
    let all_ok = app.sig_status.iter().all(|s| s.ok());
    let (fill, text) = if all_ok {
        let trust = if app.sig_status.iter().all(|s| s.trusted) { " — signer trusted" } else { " (signer identity not verified: not in your trusted certificates)" };
        (Color32::from_rgb(21, 128, 61), format!("✔ Signed by {} — the document has not been changed since it was signed{trust}", app.sig_status.iter().map(|s| s.signer.as_str()).collect::<Vec<_>>().join(", ")))
    } else {
        let why = app.sig_status.iter().filter(|s| !s.ok()).filter_map(|s| s.problem.clone().or_else(|| Some("changes were made after signing".to_string()))).next().unwrap_or_default();
        (Color32::from_rgb(185, 28, 28), format!("⚠ Signature problem: {why}"))
    };
    egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(12, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text).color(Color32::WHITE).strong());
    });
}

/// The image under a page-fraction point (the selected one wins).
fn image_at(app: &GlyphbindApp, page: u32, f: Frac) -> Option<(usize, [f64; 4])> {
    let doc = &app.session.as_ref()?.document;
    let (x, y) = glyphbind_core::stamp::page_frac_to_user(doc, page, f.0, f.1).ok()?;
    let imgs = glyphbind_core::media::page_images(doc, page).ok()?;
    let inside = |b: &[f64; 4]| x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3];
    if let Some((p, op, b)) = app.image_sel {
        if p == page && inside(&b) {
            return Some((op, b));
        }
    }
    imgs.iter().rev().filter(|i| i.op_index.is_some() && inside(&i.shown)).map(|i| (i.op_index.unwrap(), i.bbox)).next()
}

/// Selected image as a screen rect, and whether `p` grabs its resize handle.
fn image_handle(app: &GlyphbindApp, page: u32, img: Rect) -> Option<Rect> {
    let (p, _, b) = app.image_sel?;
    if p != page {
        return None;
    }
    user_rect(app, page, b, img)
}

/// Keeps a line horizontal or vertical, whichever is closer (Shift while dragging).
fn straighten(a: Pos2, b: Pos2) -> Pos2 {
    if (b.x - a.x).abs() >= (b.y - a.y).abs() { pos2(b.x, a.y) } else { pos2(a.x, b.y) }
}

fn finish_ink(app: &mut GlyphbindApp) {
    let strokes = std::mem::take(&mut app.ink_strokes);
    let page = app.ink_page;
    let sign = app.click_tool == ClickTool::Sign;
    let (color, width) = if sign { ([0.05, 0.1, 0.45], 1.8) } else { (app.markup_color, app.ink_width) };
    let author = app.author.clone();
    app.edit(|d| {
        ann::add_ink(d, page, &strokes, color, width, if sign { "Signature" } else { "" }, &author)
            .map(|_| if sign { format!("Signed page {page}") } else { format!("Added a drawing on page {page}") })
    });
}

/// What can be done with selected text (floating toolbar and right-click menu).
#[derive(Clone, Copy, PartialEq)]
pub enum SelAction {
    Copy,
    Highlight,
    Underline,
    StrikeOut,
    Redact,
    Search,
    Note,
    Replace,
    ReplaceParagraph,
    Clear,
    LookUp,
    CopyMarkdown,
    Cite,
    SearchLibrary,
    ReadAloud,
}

/// "(Tiwari et al. 2025, p. 4)" from the paper's looked-up reference or its properties.
fn short_cite(app: &GlyphbindApp, page: u32) -> String {
    let label = app.page_label(page);
    if let Some(w) = &app.ref_work {
        let fam = |i: usize| w.authors.get(i).map(|a| a.0.clone()).unwrap_or_default();
        let who = match w.authors.len() {
            0 => w.title.split_whitespace().take(3).collect::<Vec<_>>().join(" "),
            1 => fam(0),
            2 => format!("{} & {}", fam(0), fam(1)),
            _ => format!("{} et al.", fam(0)),
        };
        return format!("({who} {}, p. {label})", w.year_text());
    }
    let meta = app.session.as_ref().map(|s| glyphbind_core::inspect::extract_metadata(&s.document)).unwrap_or_default();
    let who = meta.author.split([',', ';']).next().unwrap_or("").split_whitespace().last().unwrap_or("").to_string();
    let who = if who.is_empty() { crate::actions::stem(app) } else { who };
    format!("({who}, p. {label})")
}

/// Carries out `action` on the current text selection.
pub fn apply_selection(ctx: &egui::Context, app: &mut GlyphbindApp, action: SelAction) {
    // (On a phone a plain mark is one tap: the name, and the keyboard with it, comes with the first note.)
    let plain = !super::touch() && matches!(action, SelAction::Highlight | SelAction::Underline | SelAction::StrikeOut);
    if (plain || matches!(action, SelAction::Note)) && !app.settings.author_asked {
        let ctx = ctx.clone();
        return app.named(move |app| apply_selection(&ctx, app, action));
    }
    let Some(sel) = &app.text_selection else { return };
    let text = sel.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let boxes: Vec<[f64; 4]> = sel.lines.iter().map(|l| l.bbox).collect();
    let page = sel.page;
    let rect = boxes.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
    let (color, author) = (app.markup_color, app.author.clone());
    match action {
        SelAction::Copy => {
            ctx.copy_text(text);
            app.status_message = "Copied to the clipboard.".into();
        }
        SelAction::Highlight | SelAction::Underline | SelAction::StrikeOut => {
            let kind = match action {
                SelAction::Highlight => TextMarkup::Highlight,
                SelAction::Underline => TextMarkup::Underline,
                _ => TextMarkup::StrikeOut,
            };
            app.edit(|d| ann::add_text_markup(d, page, &boxes, kind, color, "", &author).map(|_| format!("Marked up text on page {page}")));
        }
        SelAction::Note => {
            // The card quotes the marked words itself: the note starts empty and opens for typing.
            app.edit(|d| ann::add_text_markup(d, page, &boxes, TextMarkup::Highlight, color, "", &author).map(|_| format!("Highlighted on page {page}: type the note in the comment list")));
            let newest = app.annotations.iter().filter(|a| a.page == page && a.subtype == "Highlight").map(|a| a.index).max();
            if newest.is_some() {
                app.start_comment_edit(page, newest);
            }
        }
        SelAction::Redact => {
            app.redaction_marks.extend(boxes.iter().map(|b| (page, [b[0] - 0.5, b[1] - 0.5, b[2] + 0.5, b[3] + 0.5])));
            app.status_message = format!("{} area(s) marked. Apply them in the Redact tool.", app.redaction_marks.len());
            app.text_selection = None;
        }
        SelAction::Search => {
            app.search_query = text.split_whitespace().collect::<Vec<_>>().join(" ");
            app.start_search(ctx);
        }
        SelAction::Replace => {
            let new = app.replacement.clone();
            app.edit(|d| glyphbind_core::text::replace_text(d, page, rect, &new).map(|n| format!("Replaced {n} character(s) on page {page}")));
        }
        SelAction::ReplaceParagraph => {
            let new = app.replacement.clone();
            app.edit(|d| glyphbind_core::text::replace_paragraph(d, page, rect, &new).map(|(n, scale)| if scale < 0.999 { format!("Rewrote the paragraph on page {page} ({n} line(s), set at {:.0} % size to fit its space)", scale * 100.0) } else { format!("Rewrote the paragraph on page {page} ({n} line(s))") }));
        }
        SelAction::Clear => app.text_selection = None,
        SelAction::ReadAloud => crate::actions::read_selection(app),
        SelAction::CopyMarkdown | SelAction::Cite => {
            // Lines joined, words broken by a hyphen at a line end mended.
            let mut joined = String::new();
            for l in text.lines() {
                glyphbind_core::text::join_line(&mut joined, l.trim());
            }
            let cite = short_cite(app, page);
            let out = if action == SelAction::Cite { format!("“{joined}” {cite}") } else { format!("> {joined}
>
> — {}
", cite.trim_matches(['(', ')'])) };
            ctx.copy_text(out);
            app.status_message = if action == SelAction::Cite { "Copied the quote with its citation".into() } else { "Copied as Markdown".into() };
        }
        SelAction::SearchLibrary => {
            let q: String = text.split_whitespace().take(8).collect::<Vec<_>>().join(" ");
            app.lib_query = format!("\"{q}\"");
            app.tool = crate::state::Tool::Library;
            if let Some(lib) = &app.library {
                app.lib_hits = lib.search(&app.lib_query, 300);
                app.status_message = format!("{} PDF(s) in your library contain it", app.lib_hits.len());
            } else {
                app.status_message = "Set up the Library (its folder) to search your PDFs".into();
            }
        }
        SelAction::LookUp => {
            // The first word, in Wiktionary, in the default browser.
            let word: String = text.split_whitespace().next().unwrap_or("").chars().filter(|c| c.is_alphanumeric() || *c == '-').collect();
            if glyphbind_core::net::is_offline() {
                app.status_message = "Offline mode is on: looking up a word needs the internet".into();
            } else if !word.is_empty() {
                ctx.open_url(egui::OpenUrl::new_tab(format!("https://en.wiktionary.org/wiki/{word}")));
            }
        }
    }
    if action != SelAction::Copy && action != SelAction::Search {
        app.replace_open = false;
    }
}

/// A small toolbar floating over the top of the page while text is selected; it does
/// not move the page. It can be turned off (right-click menu), leaving the right-click menu.
fn selection_bar(ui: &mut Ui, app: &mut GlyphbindApp) {
    if super::touch() {
        return super::touch::card(ui, app);
    }
    let Some(sel) = &app.text_selection else { return };
    if !app.settings.selection_toolbar.unwrap_or(true) {
        return;
    }
    let words = sel.counts().words;
    let anchor = ui.max_rect().center_top() + vec2(0.0, 10.0);
    let mut action = None;
    egui::Area::new(Id::unique("selection_toolbar")).order(egui::Order::Foreground).fixed_pos(anchor).pivot(Align2::CENTER_TOP).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{words} word{}", if words == 1 { "" } else { "s" })).small().color(theme::muted(app.dark)));
                ui.separator();
                for (icon, a, tip) in [
                    ("📋", SelAction::Copy, "Copy (Ctrl+C)"),
                    ("🖊", SelAction::Highlight, "Highlight"),
                    ("U", SelAction::Underline, "Underline"),
                    ("S", SelAction::StrikeOut, "Strike out"),
                    ("💬", SelAction::Note, "Highlight with a note"),
                    ("🔍", SelAction::Search, "Find this text in the document"),
                    ("📖", SelAction::LookUp, "Look up the word (Wiktionary, in your browser)"),
                    ("M↓", SelAction::CopyMarkdown, "Copy as Markdown (a quote with its source)"),
                    ("“", SelAction::Cite, "Copy the quote with a citation (author, year, page)"),
                    ("📚", SelAction::SearchLibrary, "Find this text in your Library of PDFs"),
                    ("🔊", SelAction::ReadAloud, "Read the selected text aloud (again: stop)"),
                    ("⬛", SelAction::Redact, "Mark for redaction"),
                ] {
                    let mut t = RichText::new(icon).size(15.0);
                    if a == SelAction::Underline {
                        t = t.underline();
                    } else if a == SelAction::StrikeOut {
                        t = t.strikethrough();
                    }
                    if ui.add(egui::Button::new(t).frame(false)).on_hover_text(crate::ui::keys(tip)).clicked() {
                        action = Some(a);
                    }
                }
                ui.separator();
                if ui.selectable_label(app.replace_open, "✏ Replace…").on_hover_text("Replace the selected text").clicked() {
                    app.replace_open = !app.replace_open;
                }
                if ui.add(egui::Button::new("×").frame(false)).on_hover_text("Clear the selection (Esc)").clicked() {
                    action = Some(SelAction::Clear);
                }
            });
            if app.replace_open {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut app.replacement).hint_text("New text").desired_width(200.0));
                    if ui.button("Replace").on_hover_text("Sets the new text in place of the selection, in the document's own font when it has every letter").clicked() {
                        action = Some(SelAction::Replace);
                    }
                    if ui.button("¶ Paragraph").on_hover_text("Replaces the whole paragraph and rewraps it to its width and line spacing").clicked() {
                        action = Some(SelAction::ReplaceParagraph);
                    }
                });
            }
        });
    });
    if let Some(a) = action {
        apply_selection(ui.ctx(), app, a);
    }
}

fn all_text(ui: &mut Ui, app: &mut GlyphbindApp, page: u32) {
    if ui.button("🔡  Select all text on this page").clicked() {
        app.select_all_text(page);
        ui.close();
    }
    if ui.button("📄  Copy all text on this page").clicked() {
        if let Some(s) = &app.session {
            ui.ctx().copy_text(glyphbind_core::text::page_text(&s.document, page));
            app.status_message = format!("Copied the text of page {page}.");
        }
        ui.close();
    }
}

/// Right-click menu on a page: actions for the selected text, then page and view actions.
fn page_menu(ui: &mut Ui, app: &mut GlyphbindApp, page: u32, at: (f64, f64)) {
    let has_sel = app.text_selection.as_ref().is_some_and(|s| s.page == page);
    let scanned = app.glyphs(page).iter().all(|g| g.text.trim().is_empty());
    let mut sel_action = None;
    if has_sel {
        for (label, a) in [
            ("📋  Copy", SelAction::Copy),
            ("🖊  Highlight", SelAction::Highlight),
            ("U  Underline", SelAction::Underline),
            ("S  Strike out", SelAction::StrikeOut),
            ("💬  Highlight with a note", SelAction::Note),
            ("🔍  Find in document", SelAction::Search),
            ("⬛  Mark for redaction", SelAction::Redact),
        ] {
            if ui.button(label).clicked() {
                sel_action = Some(a);
                ui.close();
            }
        }
        if ui.button("M↓  Copy with formatting (Markdown)").clicked() {
            sel_action = Some(SelAction::CopyMarkdown);
            ui.close();
        }
        if ui.button("✏  Edit text…").clicked() {
            app.replace_open = true;
            app.settings.selection_toolbar = Some(true);
            ui.close();
        }
        if ui.button("📤  Export selection as…").clicked() {
            let text = app.text_selection.as_ref().map(|s| s.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("
")).unwrap_or_default();
            if let Some(path) = crate::dialog::FileDialog::new().add_filter("Text", &["txt"]).add_filter("Markdown", &["md"]).set_file_name("selection.txt").save_file() {
                app.status_message = match std::fs::write(&path, text) {
                    Ok(()) => format!("Saved the selection to {}", path.display()),
                    Err(e) => format!("⚠ {e}"),
                };
            }
            ui.close();
        }
        if ui.button("🔖  Add bookmark").clicked() {
            let title: String = app.text_selection.as_ref().map(|s| s.lines.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ")).unwrap_or_default().chars().take(80).collect();
            app.edit(|d| glyphbind_core::outline::add_bookmark(d, &title, page).map(|_| format!("Added bookmark \"{title}\"")));
            ui.close();
        }
        if ui.button("🔗  Create link…").on_hover_text("Then drag over the area the link covers").clicked() {
            app.click_tool = ClickTool::Link;
            ui.close();
        }
        let word: String = app.text_selection.as_ref().and_then(|s| s.lines.first()).and_then(|l| l.text.split_whitespace().next()).unwrap_or("").chars().filter(|c| c.is_alphanumeric() || *c == '-').take(30).collect();
        if !word.is_empty() && ui.button(format!("📖  Look up \"{word}\"")).clicked() {
            sel_action = Some(SelAction::LookUp);
            ui.close();
        }
        ui.separator();
    } else {
        if super::touch() && !scanned {
            all_text(ui, app, page);
        }
        if scanned && ui.button("🔤  Recognize the text (OCR)").on_hover_text("This page is a picture: its text can be selected, copied and searched once it is recognized").clicked() {
            super::tools::start_ocr(ui.ctx(), app, vec![page]);
            ui.close();
        }
        if ui.button("🔖  Add bookmark").clicked() {
            let title = format!("Page {}", app.page_label(page));
            app.edit(|d| glyphbind_core::outline::add_bookmark(d, &title, page).map(|_| format!("Added bookmark \"{title}\"")));
            ui.close();
        }
        for (label, t) in [("🔤  Add text", ClickTool::AddText), ("🖼  Add image…", ClickTool::Image)] {
            if ui.button(label).clicked() {
                app.click_tool = t;
                ui.close();
            }
        }
        ui.separator();
    }
    if !scanned && (has_sel || !super::touch()) {
        all_text(ui, app, page);
    }
    if ui.button("📝  Add a sticky note here").clicked() {
        app.named(move |app| {
            let author = app.author.clone();
            app.edit(|d| ann::add_note(d, page, at.0, at.1, "", &author).map(|_| format!("Added a note on page {page} — type it in the Comment panel")));
            app.start_comment_edit(page, None);
        });
        ui.close();
    }
    ui.separator();
    if ui.button("➕  Zoom in").clicked() {
        zoom_by(app, super::ZOOM_STEP);
        ui.close();
    }
    if ui.button("➖  Zoom out").clicked() {
        zoom_by(app, 1.0 / super::ZOOM_STEP);
        ui.close();
    }
    if ui.button("↔  Fit width").clicked() {
        app.fit_width = true;
        app.fit_page = false;
        ui.close();
    }
    if ui.button("↻  Rotate this page").clicked() {
        app.edit(|d| glyphbind_core::pages::rotate_page(d, page, 90).map(|_| format!("Rotated page {page}")));
        ui.close();
    }
    if ui.button("📏  Measure").clicked() {
        app.tool = crate::state::Tool::Measure;
        app.click_tool = ClickTool::Measure;
        ui.close();
    }
    let night = crate::render_worker::NIGHT.load(std::sync::atomic::Ordering::Relaxed);
    if ui.button(if night { "🌙  Night reading ✔" } else { "🌙  Night reading" }).clicked() {
        crate::render_worker::NIGHT.store(!night, std::sync::atomic::Ordering::Relaxed);
        app.page_view.clear();
        app.strip.reset();
        app.settings.night = !night;
        app.settings.save();
        ui.close();
    }
    ui.separator();
    if ui.button("🖶  Print…").clicked() {
        crate::actions::print(app, ui.ctx());
        ui.close();
    }
    if ui.button("🔍  Find").clicked() {
        super::commands::run(ui.ctx(), app, "find");
        ui.close();
    }
    if ui.button("🔬  Document properties…").clicked() {
        app.tool = crate::state::Tool::Inspect;
        ui.close();
    }
    ui.separator();
    let mut floating = app.settings.selection_toolbar.unwrap_or(true);
    if !super::touch() && ui.checkbox(&mut floating, "Show the floating toolbar for selected text").changed() {
        app.settings.selection_toolbar = Some(floating);
        app.settings.save();
    }
    if let Some(a) = sel_action {
        apply_selection(ui.ctx(), app, a);
    }
}

/// Night reading / page colours: note where `page`'s pictures are (once), so they keep their
/// own colours.
fn picture_areas(app: &GlyphbindApp, page: u32) {
    use std::sync::atomic::Ordering::Relaxed;
    let recoloured = crate::render_worker::NIGHT.load(Relaxed) || crate::render_worker::SCHEME.load(Relaxed) > 0;
    if !recoloured || !crate::render_worker::KEEP_PICTURES.load(Relaxed) {
        return;
    }
    let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
    let Ok(mut map) = crate::render_worker::PICTURE_AREAS.lock() else { return };
    if map.contains_key(&page) {
        return;
    }
    let areas = glyphbind_core::media::page_images(doc, page)
        .unwrap_or_default()
        .into_iter()
        .map(|i| i.shown)
        .filter(|s| s[0] < s[2] && s[1] < s[3])
        .filter_map(|s| {
            let a = page_user_to_frac(doc, page, s[0], s[1]).ok()?;
            let b = page_user_to_frac(doc, page, s[2], s[3]).ok()?;
            Some([a.0.min(b.0) as f32, a.1.min(b.1) as f32, a.0.max(b.0) as f32, a.1.max(b.1) as f32])
        })
        .collect();
    map.insert(page, areas);
}

/// Ticks along the scrollbar: search hits (amber), comments (blue) and redaction marks (red),
/// where they are in the document; click one to go there.
fn scroll_markers(ui: &Ui, app: &mut GlyphbindApp, area: Rect, tops: &[f32], total: f32) {
    if total <= 0.0 || tops.is_empty() {
        return;
    }
    let mut ticks: Vec<(u32, f64, Color32)> = Vec::new();
    ticks.extend(app.search_hits.iter().map(|h| (h.page, 0.5, Color32::from_rgb(245, 158, 11))));
    ticks.extend(app.annotations.iter().filter(|a| a.subtype != "Link" && a.subtype != "Popup").map(|a| (a.page, 0.5, Color32::from_rgb(37, 99, 235))));
    if let Some(doc) = app.session.as_ref().map(|s| &s.document) {
        ticks.extend(app.redaction_marks.iter().map(|(p, r)| (*p, page_user_to_frac(doc, *p, r[0], r[3]).map(|f| f.1).unwrap_or(0.5), Color32::from_rgb(220, 38, 38))));
    }
    if ticks.is_empty() {
        return;
    }
    let painter = ui.painter_at(area);
    let x = area.right() - 5.0;
    let mut go = None;
    let hover = ui.ctx().pointer_hover_pos();
    for (p, f, c) in ticks {
        let Some(top) = tops.get(p as usize - 1) else { continue };
        let h = shown_size(app, p).1 * app.zoom;
        let y = area.top() + (top + h * f as f32) / total * area.height();
        let r = Rect::from_center_size(pos2(x, y), vec2(8.0, 3.0));
        painter.rect_filled(r, 1.0, c);
        if hover.is_some_and(|h| r.expand2(vec2(2.0, 3.0)).contains(h)) && ui.input(|i| i.pointer.primary_clicked()) {
            go = Some(p);
        }
    }
    if let Some(p) = go {
        app.select_page(p);
    }
}

/// How bright the paper is when no rendered page is known yet: night reading and colour
/// schemes change it.
fn paper_brightness() -> f32 {
    use std::sync::atomic::Ordering::Relaxed;
    if crate::render_worker::NIGHT.load(Relaxed) {
        return 30.0;
    }
    let s = crate::render_worker::SCHEME.load(Relaxed) as usize;
    let bg = crate::render_worker::SCHEMES.get(s).map(|x| x.2).unwrap_or([255, 255, 255]);
    (bg[0] as f32 * 0.299 + bg[1] as f32 * 0.587 + bg[2] as f32 * 0.114).round()
}

/// True where the shown page is light (so marks should be dark), around (fx, fy).
fn light_at(page: u32, f: Frac) -> bool {
    crate::render_worker::brightness_at(page, f.0 as f32, f.1 as f32, 0.012).unwrap_or_else(paper_brightness) >= 128.0
}

/// Selection / drag-box fill that stands out on the page under it: a deep blue on light
/// paper, a bright sky blue on dark.
pub fn mark_fill(light: bool) -> Color32 {
    if light { Color32::from_rgba_unmultiplied(37, 99, 235, 90) } else { Color32::from_rgba_unmultiplied(125, 211, 252, 115) }
}

pub fn mark_stroke(light: bool) -> Color32 {
    if light { Color32::from_rgb(29, 78, 216) } else { Color32::from_rgb(186, 230, 253) }
}

/// The pointer over the page, drawn by Glyphbind: black on light paper, white on dark (with a
/// thin outline of the other colour so it shows on mixed areas too). An I-beam for selecting
/// text, a crosshair for the other tools.
fn draw_pointer(ctx: &egui::Context, page: u32, img: Rect, at: Pos2, ibeam: bool) {
    let light = light_at(page, frac(img, at));
    let (ink, halo) = if light { (Color32::from_rgb(10, 10, 10), Color32::from_rgba_unmultiplied(255, 255, 255, 210)) } else { (Color32::WHITE, Color32::from_rgba_unmultiplied(0, 0, 0, 210)) };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("glyphbind_pointer")));
    let segs: Vec<[Pos2; 2]> = if ibeam {
        let (h, s) = (9.0, 3.5);
        vec![
            [at + vec2(0.0, -h), at + vec2(0.0, h)],
            [at + vec2(-s, -h), at + vec2(s, -h)],
            [at + vec2(-s, h), at + vec2(s, h)],
        ]
    } else {
        let (r, gap) = (10.0, 2.5);
        vec![
            [at + vec2(-r, 0.0), at + vec2(-gap, 0.0)],
            [at + vec2(gap, 0.0), at + vec2(r, 0.0)],
            [at + vec2(0.0, -r), at + vec2(0.0, -gap)],
            [at + vec2(0.0, gap), at + vec2(0.0, r)],
        ]
    };
    for s in &segs {
        painter.line_segment(*s, Stroke::new(3.2_f32, halo));
    }
    for s in &segs {
        painter.line_segment(*s, Stroke::new(1.4_f32, ink));
    }
}

/// Things drawn over the page image.
fn overlays(ui: &Ui, app: &mut GlyphbindApp, page: u32, img: Rect) {
    // A text box being typed: on the page, where it will be, at the size it will have.
    if app.type_box.as_ref().is_some_and(|t| t.0 == page) {
        let size = app.free_text_size;
        let px = user_rect(app, page, [0.0, 0.0, size, size], img).map_or(size as f32, |r| r.height().max(r.width())).max(9.0);
        let at = screen(img, app.type_box.as_ref().unwrap().1);
        let mut done = false;
        egui::Area::new(Id::unique("type_box")).order(egui::Order::Foreground).fixed_pos(at).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(2.0).show(ui, |ui| {
                let (_, _, _, text, asked) = app.type_box.as_mut().unwrap();
                let r = ui.add(egui::TextEdit::multiline(text).font(egui::FontId::proportional(px)).desired_rows(1).desired_width(px * 14.0).hint_text("Type here"));
                let how = if crate::ui::touch() { "Tap the page to place it".into() } else { crate::ui::keys("Click the page or Ctrl+Enter to place · Esc to cancel") };
                ui.label(RichText::new(how).small().weak());
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    text.clear();
                    done = true;
                } else if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
                    done = true;
                } else if !std::mem::replace(asked, true) {
                    r.request_focus();
                }
            });
        });
        // Another tool picked: what was typed is placed, not lost.
        if done || !matches!(app.click_tool, ClickTool::FreeText | ClickTool::Callout) {
            app.finish_type_box();
        }
    }
    // Print production → flattener preview: transparent pictures, or the page, in red.
    if app.show_transparency {
        let found = app.session.as_ref().and_then(|s| glyphbind_core::acrotools::transparency_areas(&s.document, page).ok());
        if let Some((boxes, other)) = found {
            let red = Stroke::new(2.0_f32, Color32::from_rgb(220, 38, 38));
            for b in boxes {
                if let Some(sr) = user_rect(app, page, b, img) {
                    ui.painter().rect_filled(sr, 0.0, Color32::from_rgba_unmultiplied(220, 38, 38, 50));
                    ui.painter().rect_stroke(sr, 0.0, red, egui::StrokeKind::Middle);
                }
            }
            if other {
                ui.painter().rect_stroke(img.shrink(2.0), 0.0, red, egui::StrokeKind::Middle);
            }
        }
    }
    // Boxes of the article being drawn, numbered in reading order.
    for (i, (p, r)) in app.article_boxes.clone().into_iter().enumerate() {
        if p == page {
            if let Some(sr) = user_rect(app, page, r, img) {
                let c = Color32::from_rgb(124, 58, 237);
                ui.painter().rect_stroke(sr, 0.0, Stroke::new(1.5_f32, c), egui::StrokeKind::Middle);
                ui.painter().text(sr.left_top() + vec2(4.0, 2.0), egui::Align2::LEFT_TOP, format!("{}", i + 1), FontId::proportional(14.0), c);
            }
        }
    }
    // View → Grid: lines from the page's top-left, and where the pointer is.
    if app.show_grid {
        let size = app.session.as_ref().and_then(|s| glyphbind_core::stamp::page_display_size(&s.document, page).ok());
        if let Some((pw, ph)) = size {
            let step = app.grid_mm.max(1.0) * 72.0 / 25.4;
            let painter = ui.painter_at(img);
            let line = Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(0, 150, 200, 110));
            let (sx, sy) = (img.width() as f64 / pw, img.height() as f64 / ph);
            let mut x = step;
            while x < pw {
                let px = img.left() + (x * sx) as f32;
                painter.line_segment([egui::pos2(px, img.top()), egui::pos2(px, img.bottom())], line);
                x += step;
            }
            let mut y = step;
            while y < ph {
                let py = img.top() + (y * sy) as f32;
                painter.line_segment([egui::pos2(img.left(), py), egui::pos2(img.right(), py)], line);
                y += step;
            }
            if let Some(pos) = ui.ctx().pointer_hover_pos().filter(|p| img.contains(*p)) {
                let f = frac(img, pos);
                let text = format!("{:.1} × {:.1} mm", f.0 * pw * 25.4 / 72.0, f.1 * ph * 25.4 / 72.0);
                let galley = ui.painter().layout_no_wrap(text, FontId::proportional(11.0), Color32::WHITE);
                let r = Rect::from_min_size(pos + vec2(14.0, -22.0), galley.size() + vec2(8.0, 4.0));
                ui.painter().rect_filled(r, 3.0, Color32::from_rgb(0, 110, 150));
                ui.painter().galley(r.min + vec2(4.0, 2.0), galley, Color32::WHITE);
            }
        }
    }
    // Latitude / longitude under the pointer on a geo-registered map.
    if let (Some(doc), Some(pos)) = (app.session.as_ref().map(|s| &s.document), ui.ctx().pointer_hover_pos().filter(|p| img.contains(*p))) {
        let f = frac(img, pos);
        if let Some((m, x, y)) = glyphbind_core::stamp::page_frac_to_user(doc, page, f.0, f.1).ok().and_then(|(x, y)| glyphbind_core::geo::map_at(doc, page, x, y).map(|m| (m, x, y))) {
            let (lat, lon) = m.to_geo(x, y);
            let painter = ui.painter();
            let galley = painter.layout_no_wrap(glyphbind_core::geo::format_lat_lon(lat, lon), FontId::proportional(12.0), Color32::WHITE);
            let r = Rect::from_min_size(pos + vec2(14.0, 14.0), galley.size() + vec2(8.0, 4.0));
            painter.rect_filled(r, 3.0, Color32::from_rgb(21, 94, 117));
            painter.galley(r.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        }
    }
    if let Some((p, b, at)) = app.cite_flash {
        if p == page && at.elapsed().as_secs_f32() < 3.0 {
            if let Some(r) = user_rect(app, page, [b[0] - 3.0, b[1] - 3.0, b[2] + 3.0, b[3] + 3.0], img) {
                ui.painter().rect_stroke(r, 3.0, Stroke::new(2.5_f32, theme::accent(app.dark)), egui::StrokeKind::Middle);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
    }
    let painter = ui.painter_at(img);
    // Search hits on this page.
    if app.search_done && app.search_hits.iter().any(|h| h.page == page) {
        let glyphs = app.glyphs(page);
        for r in glyphbind_core::text::find_matches(&glyphs, &app.searched.0, app.searched.1) {
            if let Some(sr) = user_rect(app, page, r, img) {
                painter.rect_filled(sr.expand(1.0), 2.0, Color32::from_rgba_unmultiplied(255, 200, 0, 90));
            }
        }
    }
    // The one gone to.
    if let Some((_, r)) = app.search_spot.filter(|s| app.search_done && app.search_at.is_some() && s.0 == page) {
        if let Some(sr) = user_rect(app, page, r, img) {
            painter.rect_stroke(sr.expand(2.0), 2.0, Stroke::new(1.5_f32, theme::accent(app.dark)), egui::StrokeKind::Middle);
        }
    }
    let mut on_screen: Option<Rect> = None;
    if let Some(sel) = &app.text_selection {
        if sel.page == page {
            for l in &sel.lines {
                if let Some(sr) = user_rect(app, page, l.bbox, img) {
                    on_screen = Some(on_screen.map_or(sr, |s| s.union(sr)));
                    // Coloured from the paper under the line, not the app theme.
                    let (a, b) = (frac(img, sr.min), frac(img, sr.max));
                    let light = crate::render_worker::brightness_in(page, [a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32]).unwrap_or_else(paper_brightness) >= 128.0;
                    painter.rect_filled(sr, 1.0, mark_fill(light));
                }
            }
        }
    }
    app.sel_rect = on_screen.or(app.sel_rect);
    for (p, r) in &app.redaction_marks {
        if *p == page {
            if let Some(sr) = user_rect(app, page, *r, img) {
                painter.rect(sr, 0.0, Color32::from_rgba_unmultiplied(220, 38, 38, 50), Stroke::new(1.5_f32, theme::DANGER), egui::StrokeKind::Middle);
            }
        }
    }
    // Form fields tinted blue (required ones outlined red), as Acrobat's field highlighting.
    if app.highlight_fields && !app.fields.is_empty() {
        let rects = app.session.as_ref().map(|s| glyphbind_core::forms::widget_rects(&s.document, page, &app.fields)).unwrap_or_default();
        for (_, required, r) in rects {
            if let Some(sr) = user_rect(app, page, r, img) {
                painter.rect_filled(sr, 0.0, Color32::from_rgba_unmultiplied(80, 130, 255, 45));
                if required {
                    painter.rect_stroke(sr, 0.0, Stroke::new(1.5_f32, Color32::from_rgb(220, 38, 38)), egui::StrokeKind::Middle);
                }
            }
        }
    }
    // Page boxes (Print Production → Set page boxes → show).
    if app.show_boxes {
        let boxes = app.session.as_ref().map(|s| glyphbind_core::production::page_boxes(&s.document, page)).unwrap_or_default();
        for (name, r) in boxes.into_iter().filter(|(n, _)| n != "MediaBox") {
            let c = match name.as_str() {
                "TrimBox" => Color32::from_rgb(22, 163, 74),
                "BleedBox" => Color32::from_rgb(37, 99, 235),
                "ArtBox" => Color32::from_rgb(220, 38, 38),
                _ => Color32::BLACK,
            };
            if let Some(sr) = user_rect(app, page, r, img) {
                painter.rect_stroke(sr, 0.0, Stroke::new(1.0_f32, c), egui::StrokeKind::Middle);
                painter.text(sr.left_top() + vec2(3.0, 2.0), egui::Align2::LEFT_TOP, name.trim_end_matches("Box"), FontId::proportional(10.0), c);
            }
        }
    }
    // Measurements: numbered, with their values in the page's scale.
    let mcol = Color32::from_rgb(234, 88, 12);
    // Scale bars found by "Find scale bar": outlined so the reading can be checked.
    if let Some(doc) = app.session.as_ref().map(|s| &s.document) {
        for (i, (_, b, text)) in app.scale_bars.iter().enumerate().filter(|(_, (p, _, _))| *p == page) {
            let to = |pt: (f64, f64)| glyphbind_core::stamp::page_user_to_frac(doc, page, pt.0, pt.1).ok().map(|f| screen(img, f));
            if let (Some(a), Some(e)) = (to(b.start), to(b.end)) {
                // The bar whose row in the panel the mouse is on stands out.
                let (col, width) = if app.scale_bar_hover == Some(i) { (Color32::from_rgb(194, 65, 12), 4.0_f32) } else { (Color32::from_rgb(4, 120, 87), 2.0) };
                painter.rect_stroke(Rect::from_two_pos(a, e).expand2(vec2(3.0, 6.0)), 2.0, Stroke::new(width, col), egui::StrokeKind::Middle);
                let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(12.0), Color32::WHITE);
                let r = Rect::from_min_size(pos2(a.x.min(e.x), a.y.min(e.y) - 10.0 - galley.size().y), galley.size() + vec2(8.0, 4.0));
                painter.rect_filled(r, 3.0, col);
                painter.galley(r.min + vec2(4.0, 2.0), galley, Color32::WHITE);
            }
        }
    }
    // Many of them, such as counted grains: numbers only, not to hide what they measure.
    let many = app.measurements.iter().filter(|m| m.page == page).count() > 12;
    for (i, m) in app.measurements.iter().enumerate().filter(|(_, m)| m.page == page) {
        let pts: Vec<Pos2> = m.points.iter().map(|f| screen(img, *f)).collect();
        let (v, unit, _) = app.measured(m);
        let label = format!("#{} {} {unit}", i + 1, glyphbind_core::measure::fmt(v));
        let at = if m.area {
            let mut closed = pts.clone();
            closed.push(pts[0]);
            painter.add(egui::Shape::line(closed, Stroke::new(if many { 1.0_f32 } else { 1.5 }, mcol)));
            pos2(pts.iter().map(|p| p.x).sum::<f32>() / pts.len() as f32, pts.iter().map(|p| p.y).sum::<f32>() / pts.len() as f32)
        } else {
            painter.line_segment([pts[0], pts[1]], Stroke::new(2.0_f32, mcol));
            for p in &pts {
                painter.line_segment([*p + vec2(0.0, -5.0), *p + vec2(0.0, 5.0)], Stroke::new(1.5_f32, mcol));
            }
            pos2((pts[0].x + pts[1].x) / 2.0, (pts[0].y + pts[1].y) / 2.0) + vec2(0.0, -10.0)
        };
        if many && m.area {
            // (Zoom in for those of small ones.)
            let number = painter.layout_no_wrap((i + 1).to_string(), FontId::proportional(10.0), mcol);
            let r = Rect::from_points(&pts);
            if number.size().x < r.width() && number.size().y < r.height() {
                painter.galley(at - number.size() / 2.0, number, mcol);
            }
            continue;
        }
        let galley = painter.layout_no_wrap(label, FontId::proportional(12.5), Color32::WHITE);
        let r = Rect::from_center_size(at, galley.size() + vec2(8.0, 4.0));
        painter.rect_filled(r, 3.0, mcol.gamma_multiply(0.9));
        painter.galley(r.min + vec2(4.0, 2.0), galley, Color32::WHITE);
    }
    if let Some(r) = image_handle(app, page, img) {
        let accent = theme::accent(app.dark);
        painter.rect_stroke(r, 0.0, Stroke::new(2.0_f32, accent), egui::StrokeKind::Middle);
        painter.rect_filled(Rect::from_center_size(r.right_bottom(), vec2(10.0, 10.0)), 2.0, accent);
    }
    if app.poly_page == page && !app.poly_points.is_empty() {
        let pts: Vec<Pos2> = app.poly_points.iter().map(|f| screen(img, *f)).collect();
        painter.add(egui::Shape::line(pts.clone(), Stroke::new(2.0_f32, rgb(app.markup_color))));
        for p in pts {
            painter.circle_filled(p, 3.0, rgb(app.markup_color));
        }
    }
    // Digitizer clicks: the four ticks as labelled crosses, then the data points.
    if app.digitize_page == page {
        let c = rgb(app.markup_color);
        for (i, f) in app.digitize_pts.iter().enumerate() {
            let p = screen(img, *f);
            if i < 4 {
                painter.line_segment([p + vec2(-6.0, 0.0), p + vec2(6.0, 0.0)], Stroke::new(1.5_f32, c));
                painter.line_segment([p + vec2(0.0, -6.0), p + vec2(0.0, 6.0)], Stroke::new(1.5_f32, c));
                painter.text(p + vec2(5.0, -5.0), egui::Align2::LEFT_BOTTOM, ["x1", "x2", "y1", "y2"][i], FontId::proportional(11.0), c);
            } else {
                painter.circle_filled(p, 3.0, c);
            }
        }
    }
    if app.ink_page == page {
        let c = if app.click_tool == ClickTool::Sign { Color32::from_rgb(13, 26, 115) } else { rgb(app.markup_color) };
        for s in &app.ink_strokes {
            let pts: Vec<Pos2> = s.iter().map(|f| screen(img, *f)).collect();
            painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, c)));
        }
    }
}

fn drag_preview(ui: &Ui, app: &GlyphbindApp, img: Rect, from: Frac, to: Pos2) {
    let painter = ui.painter_at(img);
    let a = screen(img, from);
    let b = to.clamp(img.min, img.max);
    let c = rgb(app.markup_color);
    let accent = theme::accent(app.dark);
    match app.click_tool {
        ClickTool::Line | ClickTool::Arrow | ClickTool::Measure | ClickTool::Calibrate | ClickTool::Callout => {
            let b = if matches!(app.click_tool, ClickTool::Measure | ClickTool::Calibrate) && ui.input(|i| i.modifiers.shift) { straighten(a, b) } else { b };
            painter.line_segment([a, b], Stroke::new(2.0_f32, if matches!(app.click_tool, ClickTool::Measure | ClickTool::Calibrate) { accent } else { c }));
        }
        ClickTool::Ellipse => {
            let r = Rect::from_two_pos(a, b);
            let pts: Vec<Pos2> = (0..=48)
                .map(|i| {
                    let t = i as f32 / 48.0 * std::f32::consts::TAU;
                    pos2(r.center().x + r.width() / 2.0 * t.cos(), r.center().y + r.height() / 2.0 * t.sin())
                })
                .collect();
            painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, c)));
        }
        ClickTool::Highlight => {
            painter.rect_filled(Rect::from_two_pos(a, b), 0.0, c.gamma_multiply(0.35));
        }
        ClickTool::Redact => {
            painter.rect(Rect::from_two_pos(a, b), 0.0, Color32::from_rgba_unmultiplied(220, 38, 38, 50), Stroke::new(1.5_f32, theme::DANGER), egui::StrokeKind::Middle);
        }
        ClickTool::Rectangle => {
            painter.rect_stroke(Rect::from_two_pos(a, b), 0.0, Stroke::new(2.0_f32, c), egui::StrokeKind::Middle);
        }
        ClickTool::SelectText | ClickTool::None => {} // the live selection is the preview
        ClickTool::SelectImage => {
            let Some(r) = image_handle(app, from_page(app), img) else { return };
            let preview = if a.distance(r.right_bottom()) < 14.0 { Rect::from_two_pos(r.left_top(), b) } else { r.translate(b - a) };
            painter.rect_stroke(preview, 0.0, Stroke::new(2.0_f32, accent), egui::StrokeKind::Middle);
        }
        _ => {
            let page = from_page(app);
            let light = light_at(page, frac(img, a));
            painter.rect(Rect::from_two_pos(a, b), 0.0, mark_fill(light).gamma_multiply(0.5), Stroke::new(1.5_f32, mark_stroke(light)), egui::StrokeKind::Middle);
        }
    }
}

fn from_page(app: &GlyphbindApp) -> u32 {
    app.drag_from.map_or(app.selected_page, |d| d.0)
}

/// The loupe's picture in a small window, with its magnification.
fn loupe_window(ctx: &egui::Context, app: &mut GlyphbindApp) {
    if app.click_tool != ClickTool::Loupe && app.loupe_img.is_none() {
        return;
    }
    let mut open = true;
    egui::Window::new("Loupe").open(&mut open).resizable(false).default_pos(pos2(ctx.content_rect().right() - 340.0, 120.0)).show(ctx, |ui| {
        ui.add(egui::Slider::new(&mut app.loupe_mag, 2.0..=10.0).suffix(" ×").text("of the page view"));
        match &app.loupe_img {
            Some((w, h, rgb)) => {
                let (w, h) = (*w as usize, *h as usize);
                let tex = app.loupe_tex.get_or_insert_with(|| ctx.load_texture("loupe", egui::ColorImage::from_rgb([w, h], rgb), egui::TextureOptions::LINEAR)).clone();
                ui.image((tex.id(), vec2(w as f32, h as f32) / ctx.pixels_per_point()));
            }
            None => {
                ui.label("Click a spot on the page.");
            }
        }
    });
    if !open {
        app.loupe_img = None;
        app.loupe_tex = None;
        if app.click_tool == ClickTool::Loupe {
            app.click_tool = ClickTool::None;
        }
    }
}

/// A small picture of the page with the visible part outlined; click or drag in it to move
/// there (Acrobat's Pan & Zoom window).
fn pan_zoom_window(ctx: &egui::Context, app: &mut GlyphbindApp, texture: egui::TextureId, aspect: f32) {
    let mut open = app.show_pan_zoom;
    egui::Window::new("Pan & Zoom").open(&mut open).resizable(false).default_pos(pos2(ctx.content_rect().right() - 220.0, ctx.content_rect().bottom() - 320.0)).show(ctx, |ui| {
        let size = vec2(180.0, 180.0 * aspect);
        let resp = ui.add(egui::Image::new((texture, size)).sense(Sense::click_and_drag()));
        let (off, vis, content) = app.view_scroll;
        if content.x > 0.0 && content.y > 0.0 {
            let r = resp.rect;
            let view = Rect::from_min_size(r.min + vec2(off.x / content.x * r.width(), off.y / content.y * r.height()), vec2((vis.x / content.x).min(1.0) * r.width(), (vis.y / content.y).min(1.0) * r.height()));
            ui.painter().rect_stroke(view, 0.0, Stroke::new(2.0_f32, Color32::from_rgb(220, 38, 38)), egui::StrokeKind::Middle);
            if let (true, Some(p)) = (resp.clicked() || resp.dragged(), resp.interact_pointer_pos()) {
                let f = (p - r.min) / r.size();
                app.pan_to = Some(vec2(f.x * content.x - vis.x / 2.0, f.y * content.y - vis.y / 2.0).max(vec2(0.0, 0.0)));
            }
        }
        ui.horizontal(|ui| {
            if ui.button("➖").clicked() {
                app.fit_width = false;
                app.fit_page = false;
                app.zoom = (app.zoom / 1.25).max(ZOOM_MIN);
            }
            ui.label(format!("{:.0} %", app.zoom * 100.0));
            if ui.button("➕").clicked() {
                app.fit_width = false;
                app.fit_page = false;
                app.zoom = (app.zoom * 1.25).min(ZOOM_MAX);
            }
        });
    });
    app.show_pan_zoom = open;
}

fn commit_click(app: &mut GlyphbindApp, page: u32, (fx, fy): Frac) {
    // A click away from a text box being typed places it.
    if app.finish_type_box() {
        return;
    }
    let author = app.author.clone();
    match app.click_tool {
        ClickTool::Loupe => {
            app.loupe_req = Some((page, (fx, fy)));
        }
        ClickTool::AlignOverlay => {
            app.align_pts.push((fx, fy));
            let n = app.align_pts.len();
            if n < 4 {
                app.status_message = format!("Click {} of 4 — next: {}", n, ["the same feature underneath", "a second feature on the overlay", "that feature underneath"][n - 1]);
            } else {
                let c = [app.align_pts[0], app.align_pts[1], app.align_pts[2], app.align_pts[3]];
                app.align_pts.clear();
                app.click_tool = ClickTool::None;
                app.edit(|d| glyphbind_core::media::align_image(d, page, c).map(|s| format!("Lined up the overlay (scaled × {s:.3}); undo with Ctrl+Z")));
            }
        }
        ClickTool::Digitize => {
            // Ticks and points belong to one plot: a click on another page starts over there.
            let moved = !app.digitize_pts.is_empty() && app.digitize_page != page;
            if moved {
                app.digitize_pts.clear();
            }
            app.digitize_page = page;
            app.digitize_pts.push((fx, fy));
            let n = app.digitize_pts.len();
            let msg = match n {
                1..=4 => format!("Tick {n} of 4 set — next: {}", ["second x tick", "first y tick", "second y tick", "the data points"][n - 1]),
                _ => format!("{} data point(s)", n - 4),
            };
            app.status_message = if moved { format!("Started over on page {page}. {msg}") } else { msg };
        }
        ClickTool::Corners => {
            app.corner_pts.push((fx, fy));
            let n = app.corner_pts.len();
            if n < 4 {
                app.status_message = format!("Corner {n} of 4 — next: {}", ["top-right", "bottom-right", "bottom-left"][n - 1]);
            } else {
                let c = [app.corner_pts[0], app.corner_pts[1], app.corner_pts[2], app.corner_pts[3]];
                app.corner_pts.clear();
                app.click_tool = ClickTool::None;
                app.edit(|d| glyphbind_core::perspective::correct_page(d, page, Some(c), 200.0).map(|_| format!("Straightened page {page}. Recognise its text again (OCR) if you need it searchable.")));
            }
        }
        ClickTool::SelectText | ClickTool::None => app.text_selection = None,
        ClickTool::SelectImage => {
            app.image_sel = image_at(app, page, (fx, fy)).map(|(op, b)| (page, op, b));
            if app.image_sel.is_none() {
                app.status_message = "No image there.".into();
            }
        }
        ClickTool::Polygon | ClickTool::PolyLine | ClickTool::Cloud | ClickTool::MeasureArea => {
            if app.poly_page != page {
                app.poly_points.clear();
                app.poly_page = page;
            }
            app.poly_points.push((fx, fy));
        }
        ClickTool::Caret => {
            let text = app.note_text.clone();
            app.edit(|d| ann::add_caret(d, page, fx, fy, &text, &author).map(|_| format!("Added an insert mark on page {page}")));
        }
        ClickTool::AddText => {
            let (text, style) = (app.new_text.clone(), app.text_style);
            if text.trim().is_empty() {
                app.status_message = "Type the text to add in the panel first.".into();
                return;
            }
            app.edit(|d| glyphbind_core::stamp::add_text_at(d, page, fx, fy, &text, &style).map(|_| format!("Added text on page {page}")));
        }
        ClickTool::AttachFile => {
            if let Some((name, data)) = app.pending_file.take() {
                app.edit(|d| ann::add_file_attachment(d, page, fx, fy, &name, data, &author).map(|_| format!("Attached {name} on page {page}")));
            }
            app.click_tool = ClickTool::None;
        }
        ClickTool::Note => {
            let text = app.note_text.clone();
            app.edit(|d| ann::add_note(d, page, fx, fy, &text, &author).map(|_| format!("Added a note on page {page}")));
            if text.is_empty() {
                app.start_comment_edit(page, None);
            }
        }
        ClickTool::FreeText => {
            // With no text prepared in the panel, the text is typed on the page.
            app.type_box = Some((page, (fx, fy), None, app.note_text.clone(), false));
            if !app.note_text.trim().is_empty() {
                app.finish_type_box();
            }
        }
        ClickTool::Mark => {
            let mark = ann::Mark::ALL[app.mark_kind.min(ann::Mark::ALL.len() - 1)];
            let (size, color) = (app.mark_size, app.markup_color);
            app.edit(|d| ann::add_mark(d, page, fx, fy, mark, size, color, &author).map(|_| format!("Added a {} on page {page}", mark.label().trim_start_matches(|c: char| !c.is_ascii_alphabetic()).to_lowercase())));
        }
        ClickTool::Stamp => {
            let label = STAMPS[app.stamp_label];
            let (color, dynamic) = (ann::stamp_color(label), app.stamp_dynamic);
            app.edit(|d| if dynamic { ann::add_dynamic_stamp(d, page, fx, fy, label, color, &author) } else { ann::add_stamp(d, page, fx, fy, label, color, &author) }.map(|_| format!("Stamped \"{label}\" on page {page}")));
        }
        _ => {}
    }
}

fn commit_drag(app: &mut GlyphbindApp, page: u32, from: Frac, to: Frac) {
    if app.finish_type_box() {
        return;
    }
    let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
    let Ok(rect) = page_frac_rect(doc, page, from, to) else { return };
    let (color, author, text) = (app.markup_color, app.author.clone(), app.note_text.clone());
    match app.click_tool {
        ClickTool::Snapshot => {
            app.snapshot_req = Some((page, from, to));
        }
        ClickTool::Equation => {
            app.equation_req = Some((page, from, to));
            app.click_tool = ClickTool::None;
        }
        ClickTool::Grains => count_grains(app, page, from, to),
        ClickTool::PlotCurves => {
            let area = [from.0, from.1, to.0, to.1];
            app.plot_series = glyphbind_core::plotdata::series_in(doc, page, area).unwrap_or_default();
            app.plot_axes = glyphbind_core::plotdata::find_axes(doc, page, area);
            app.plot_reading = None;
            let points: usize = app.plot_series.iter().map(|s| s.points.len()).sum();
            let calibrated = super::tools::clicked_axes(app).is_ok();
            app.status_message = if app.plot_series.is_empty() {
                "No curves or markers drawn as vectors in that area: the plot may be a picture. Click the points instead.".into()
            } else if !calibrated && app.plot_axes.is_none() {
                app.plot_req = Some((page, area));
                format!("Read {} series ({points} points); the axis numbers are drawn as shapes, reading them…", app.plot_series.len())
            } else {
                format!("Read {} series ({points} points) from the plot: copy or save them as CSV in the Digitize panel.", app.plot_series.len())
            };
            app.click_tool = ClickTool::None;
        }
        ClickTool::ZoomBox => {
            let (w, h) = shown_size(app, page);
            let (bw, bh) = (((to.0 - from.0).abs() as f32 * w).max(5.0), ((to.1 - from.1).abs() as f32 * h).max(5.0));
            app.fit_width = false;
            app.fit_page = false;
            app.zoom = ((app.view_size.x - 48.0) / bw).min((app.view_size.y - 40.0) / bh).clamp(ZOOM_MIN, ZOOM_MAX);
            app.view_mode = crate::state::ViewMode::Rendered;
            app.zoom_to = Some((page, (from.0.min(to.0), from.1.min(to.1))));
            app.click_tool = ClickTool::None;
        }
        ClickTool::PrintArea => {
            app.click_tool = ClickTool::None;
            if let Some(s) = &app.session {
                let mut d = glyphbind_core::pages::extract_pages(&s.document, &[page]).unwrap_or_else(|_| s.document.clone());
                let r = page_frac_rect(&d, 1, from, to);
                if let Ok(r) = r {
                    if let Some(id) = d.get_pages().get(&1).copied() {
                        if let Ok(pd) = d.get_dictionary_mut(id) {
                            pd.set("CropBox", lopdf::Object::Array(r.iter().map(|v| lopdf::Object::Real(*v as f32)).collect()));
                        }
                    }
                    crate::actions::print_document(app, d, "Selected area");
                }
            }
        }
        ClickTool::Article => {
            app.article_boxes.push((page, rect));
            app.status_message = format!("Box {} of the article; draw the next one or press Finish", app.article_boxes.len());
        }
        ClickTool::SelectText | ClickTool::None => {
            let _ = rect;
            select_text(app, page, from, to);
            if app.text_selection.is_none() {
                app.status_message = "No text there (scanned pages need OCR first).".into();
            }
        }
        ClickTool::Highlight | ClickTool::Underline | ClickTool::StrikeOut => {
            let lines: Vec<[f64; 4]> = marked_text(app, page, from, to).unwrap_or_else(|| text_in_rect(&app.glyphs(page), rect).into_iter().map(|l| l.bbox).collect());
            let kind = match app.click_tool {
                ClickTool::Underline => TextMarkup::Underline,
                ClickTool::StrikeOut => TextMarkup::StrikeOut,
                _ => TextMarkup::Highlight,
            };
            if lines.is_empty() && kind == TextMarkup::Highlight {
                app.edit(|d| ann::add_markup(d, page, from, to, Markup::Highlight, color, &text, &author).map(|_| format!("Highlighted an area on page {page}")));
            } else {
                app.edit(|d| ann::add_text_markup(d, page, &lines, kind, color, &text, &author).map(|_| format!("Marked up {} line(s) on page {page}", lines.len())));
            }
        }
        ClickTool::Rectangle => {
            app.edit(|d| ann::add_markup(d, page, from, to, Markup::Rectangle, color, &text, &author).map(|_| format!("Added a rectangle on page {page}")));
        }
        ClickTool::Ellipse | ClickTool::Line | ClickTool::Arrow => {
            let shape = match app.click_tool {
                ClickTool::Ellipse => Shape::Ellipse,
                ClickTool::Line => Shape::Line,
                _ => Shape::Arrow,
            };
            let width = app.ink_width;
            app.edit(|d| ann::add_shape(d, page, from, to, shape, color, width, &text, &author).map(|_| format!("Added a shape on page {page}")));
        }
        ClickTool::Link => {
            let target = if app.link_to_page { LinkTarget::Page(app.link_page) } else { LinkTarget::Url(app.link_url.clone()) };
            app.edit(|d| ann::add_link(d, page, from, to, &target).map(|_| format!("Added a link on page {page}")));
        }
        ClickTool::Image => match app.image_data.clone() {
            Some((name, data)) => {
                let opacity = app.image_opacity as f64;
                app.edit(|d| glyphbind_core::media::add_image_with_opacity(d, page, from, to, &data, opacity).map(|_| format!("Placed {name} on page {page}")))
            }
            None => app.status_message = "Choose an image in the Edit panel first.".into(),
        },
        ClickTool::Barcode => {
            let name = if app.field_name.trim().is_empty() { format!("barcode{}", app.fields.len() + 1) } else { app.field_name.trim().to_string() };
            let fixed = Some(app.barcode_text.trim().to_string()).filter(|t| !t.is_empty());
            let sym = glyphbind_core::barcode::Symbology::ALL[app.barcode_kind];
            app.edit(|d| glyphbind_core::barcode::add_barcode_field_as(d, page, from, to, &name, fixed.as_deref(), sym).map(|_| format!("Added {} \"{name}\"", sym.label())));
            app.field_name.clear();
        }
        ClickTool::SignatureField => {
            let name = if app.field_name.trim().is_empty() { format!("Signature{}", app.fields.len() + 1) } else { app.field_name.trim().to_string() };
            app.edit(|d| glyphbind_core::forms::add_signature_field(d, page, from, to, &name).map(|_| format!("Added signature field \"{name}\"; sign it in the Certificates tool")));
            app.field_name.clear();
        }
        ClickTool::ReadingOrder => {
            let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
            let (Ok(a), Ok(b)) = (glyphbind_core::stamp::page_frac_to_user(doc, page, from.0, from.1), glyphbind_core::stamp::page_frac_to_user(doc, page, to.0, to.1)) else { return };
            let typ = app.ro_type.clone();
            app.edit(|d| glyphbind_core::acccheck::retag_region(d, page, [a.0, a.1, b.0, b.1], &typ).map(|n| format!("{n} piece(s) of content tagged <{typ}>, after the others in reading order")));
        }
        ClickTool::GeoRegister => {
            let (tl, br) = (glyphbind_core::geo::parse_lat_lon(&app.geo_corners.0), glyphbind_core::geo::parse_lat_lon(&app.geo_corners.1));
            let (Some(tl), Some(br)) = (tl, br) else {
                app.status_message = "Type the map's top-left and bottom-right corners as lat, lon first.".into();
                return;
            };
            let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
            // Screen top-left / bottom-right in page coordinates.
            let (Ok(a), Ok(b)) = (glyphbind_core::stamp::page_frac_to_user(doc, page, from.0.min(to.0), from.1.min(to.1)), glyphbind_core::stamp::page_frac_to_user(doc, page, from.0.max(to.0), from.1.max(to.1))) else { return };
            let rect = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
            app.edit(|d| glyphbind_core::geo::register_map(d, page, rect, [tl, (tl.0, br.1), br, (br.0, tl.1)], "Map").map(|_| format!("Map on page {page} registered; point at it to read coordinates")));
            app.click_tool = ClickTool::Measure;
        }
        ClickTool::DateField | ClickTool::ImageField => {
            let date = app.click_tool == ClickTool::DateField;
            let name = if app.field_name.trim().is_empty() { format!("{}{}", if date { "date" } else { "image" }, app.fields.len() + 1) } else { app.field_name.trim().to_string() };
            let pattern = if app.fp_date.trim().is_empty() { "dd/mm/yyyy".to_string() } else { app.fp_date.trim().to_string() };
            app.edit(|d| {
                if date {
                    glyphbind_core::forms::add_field(d, page, from, to, glyphbind_core::forms::NewField::Text, &name)?;
                    glyphbind_core::formcalc::set_format(d, &name, &glyphbind_core::formcalc::Format::Date(pattern.clone()))?;
                    Ok(format!("Added date field \"{name}\" ({pattern})"))
                } else {
                    glyphbind_core::formcalc::add_image_field(d, page, from, to, &name)?;
                    Ok(format!("Added image field \"{name}\"; choose its picture in the field list"))
                }
            });
            app.field_name.clear();
        }
        ClickTool::TextField | ClickTool::CheckBox => {
            let kind = if app.click_tool == ClickTool::TextField { glyphbind_core::forms::NewField::Text } else { glyphbind_core::forms::NewField::CheckBox };
            let name = if app.field_name.trim().is_empty() { format!("field{}", app.fields.len() + 1) } else { app.field_name.trim().to_string() };
            app.edit(|d| glyphbind_core::forms::add_field(d, page, from, to, kind, &name).map(|_| format!("Added field \"{name}\"")));
            app.field_name.clear();
        }
        ClickTool::Redact => {
            app.redaction_marks.push((page, rect));
            app.status_message = format!("{} area(s) marked for redaction.", app.redaction_marks.len());
        }
        ClickTool::SelectImage => {
            let Some((op, b)) = image_at(app, page, from) else { return };
            // Work in page fractions so rotated pages behave like what is on screen.
            let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
            let (Ok(c0), Ok(c1)) = (page_user_to_frac(doc, page, b[0], b[1]), page_user_to_frac(doc, page, b[2], b[3])) else { return };
            let (l, t, r, btm) = (c0.0.min(c1.0), c0.1.min(c1.1), c0.0.max(c1.0), c0.1.max(c1.1));
            let near_corner = (from.0 - r).abs() < 0.02 && (from.1 - btm).abs() < 0.02;
            let (a, z) = if near_corner { ((l, t), to) } else { let (dx, dy) = (to.0 - from.0, to.1 - from.1); ((l + dx, t + dy), (r + dx, btm + dy)) };
            let Ok(nb) = page_frac_rect(doc, page, a, z) else { return };
            app.edit(|d| glyphbind_core::media::move_image(d, page, op, nb).map(|_| format!("{} the image", if near_corner { "Resized" } else { "Moved" })));
            app.image_sel = None;
        }
        ClickTool::Callout => {
            app.type_box = Some((page, to, Some(from), text.clone(), false));
            if !text.trim().is_empty() {
                app.finish_type_box();
            }
        }
        ClickTool::Media => match app.media_file.clone() {
            Some((name, data)) => app.edit(|d| glyphbind_core::multimedia::add_media(d, page, from, to, &name, data).map(|_| format!("Added {name} on page {page}"))),
            None => app.status_message = "Choose the video or sound file in the Edit panel first.".into(),
        },
        ClickTool::ImageStamp => match app.stamp_image.clone() {
            Some((name, data)) => app.edit(|d| ann::add_image_stamp(d, page, from, to, &data, &author).map(|_| format!("Stamped {name} on page {page}"))),
            None => app.status_message = "Choose the stamp image in the Comment panel first.".into(),
        },
        ClickTool::Radio => {
            let (g, v) = (app.radio_group.clone(), app.radio_value.clone());
            app.edit(|d| glyphbind_core::forms::add_radio(d, page, from, to, &g, &v).map(|_| format!("Added radio button {g} = {v}")));
        }
        ClickTool::Choice => {
            let name = if app.field_name.trim().is_empty() { format!("list{}", app.fields.len() + 1) } else { app.field_name.trim().to_string() };
            let opts: Vec<String> = app.choice_options.split(',').map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
            app.edit(|d| glyphbind_core::forms::add_choice(d, page, from, to, &name, &opts).map(|_| format!("Added drop-down \"{name}\"")));
        }
        ClickTool::DigitalSign => {
            app.click_tool = ClickTool::None;
            crate::actions::sign_digitally(app, page, Some(rect));
        }
        ClickTool::Measure | ClickTool::Calibrate => {
            let (Ok(a), Ok(b)) = (glyphbind_core::stamp::page_frac_to_user(doc, page, from.0, from.1), glyphbind_core::stamp::page_frac_to_user(doc, page, to.0, to.1)) else { return };
            let d = glyphbind_core::measure::distance(a, b);
            if app.click_tool == ClickTool::Calibrate {
                match glyphbind_core::measure::parse_length(&app.calib_text).and_then(|(v, u)| glyphbind_core::measure::Scale::from_bar(d, v, &u)) {
                    Some(s) => {
                        app.status_message = format!("Page {page} calibrated: {} = {} pt, so 1 pt = {} {}. Now measure.", app.calib_text.trim(), glyphbind_core::measure::fmt(d), glyphbind_core::measure::fmt(s.units_per_pt), s.unit);
                        // A scale set by hand is for the whole page.
                        app.picture_scales.retain(|(p, _)| *p != page);
                        app.calibrations.insert(page, s);
                        app.click_tool = ClickTool::Measure;
                    }
                    None => app.status_message = "Type the scale bar's length with its unit (e.g. 50 µm), then drag along the bar.".into(),
                }
                return;
            }
            let m = crate::state::Measurement { page, points: vec![from, to], area: false, size_pt: d, perimeter_pt: 0.0 };
            let (v, unit, _) = app.measured(&m);
            app.status_message = format!("Length #{}: {} {unit}", app.measurements.len() + 1, glyphbind_core::measure::fmt(v));
            if app.calibrations.contains_key(&page) && app.scale_for(&m).is_none() {
                app.status_message += " ⚠ Outside the picture the scale was read from: in millimetres of the page. Use this picture's own bar first.";
            }
            app.measurements.push(m);
        }
        _ => {}
    }
}

/// "Back" after following a citation.
fn cite_back_bar(ui: &mut Ui, app: &mut GlyphbindApp) {
    let Some(back) = app.cite_back else { return };
    egui::Frame::NONE.fill(ui.visuals().faint_bg_color).inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            if ui.button(format!("↩ Back to page {back}")).on_hover_text("Return to where you clicked").clicked() {
                // To the very spot, not the top of the page (the scrolling views).
                app.select_spot(back, app.cite_back_spot);
                app.cite_back = None;
            }
            if crate::ui::small(ui, "×").on_hover_text("Hide").clicked() {
                app.cite_back = None;
            }
        });
    });
}

/// Scroll bars of the page views: always visible and in the text colour (egui's own fade out
/// until the pointer comes near), so a bar along the bottom shows the page is wider than the window.
fn page_scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        bar_width: 10.0,
        foreground_color: true,
        dormant_background_opacity: 0.25,
        dormant_handle_opacity: 0.45,
        active_handle_opacity: 0.6,
        // No springing back at the ends: after zooming in or jumping, egui took the old page
        // size for the end, and the view slid away from the spot asked for.
        kinetic: egui::style::KineticScrollStyle { rubber_band: false, ..Default::default() },
        ..egui::style::ScrollStyle::solid()
    }
}

pub fn single(ui: &mut Ui, app: &mut GlyphbindApp) {
    if let Some(err) = &app.render_error {
        ui.vertical_centered(|ui| {
            ui.add_space(60.0);
            ui.colored_label(theme::danger(ui), format!("Cannot render this document: {err}"));
            ui.label("View → Show text layer still shows the extracted text.");
        });
        return;
    }
    if app.page_count() == 0 {
        return;
    }
    keep_spot(ui, app, 0);
    zoom_with_wheel(ui, app);
    let focus = zoom_focus(app);
    let page = app.selected_page;
    let (shown_w, shown_h) = shown_size(app, page);
    let resized = view_resized(ui, app);
    let avail = ui.available_size() - vec2(48.0, 40.0);
    if app.fit_width {
        app.zoom = (avail.x / shown_w.max(1.0)).clamp(ZOOM_MIN, ZOOM_MAX);
    } else if app.fit_page {
        app.zoom = (avail.x / shown_w.max(1.0)).min(avail.y / shown_h.max(1.0)).clamp(ZOOM_MIN, ZOOM_MAX);
    }
    // Never more pixels than the graphics card takes in one texture: past that, the
    // sharpest allowed picture is stretched instead of the app stopping.
    // ponytail: a tiled renderer would keep deep zoom sharp; add when 800 %+ is common.
    let max_side = ui.ctx().input(|i| i.max_texture_side) as f32;
    let wanted_px_per_pt = (app.zoom * ui.ctx().pixels_per_point()).min(max_side / shown_w.max(shown_h).max(1.0));
    // No snapshot means one is being rebuilt after an edit: keep showing the last bitmap.
    if let Some(snapshot) = app.render.clone() {
        picture_areas(app, page);
        app.page_view.update(ui.ctx(), &snapshot, page, wanted_px_per_pt);
    }
    if let Some((p, err)) = &app.page_view.error {
        if *p == page {
            ui.colored_label(theme::danger(ui), format!("Render failed: {err}"));
            return;
        }
    }
    let Some(tex) = &app.page_view.current else {
        ui.centered_and_justified(|ui| ui.spinner()); // first render still in flight
        return;
    };
    // Bitmap pixels -> PDF points -> logical screen points. While a sharper or newer
    // render is in flight, the current bitmap is stretched to the target size.
    let size = tex.texture.resolution_vec2() / tex.px_per_pt * app.zoom;
    let laid_zoom = app.zoom;
    // The zoom changed: keep the focus point (pointer, last click, or the middle) still.
    let from_id = Id::unique("single_zoom_from");
    if let Some((_, _, old_img, origin)) = ui.data(|d| d.get_temp::<(f32, u32, Rect, Pos2)>(from_id)).filter(|l| (l.0 - app.zoom).abs() > 1e-4 && l.1 == page) {
        let view = app.view_scroll.1;
        let focus = focus.unwrap_or(origin + vec2(view.x / 2.0, if resized { 0.0 } else { view.y / 2.0 }));
        let f = (focus - old_img.min) / old_img.size();
        let left = ((view.x - size.x) / 2.0).max(0.0);
        let at = vec2(left + f.x * size.x, 20.0 + f.y * size.y);
        app.pan_to = Some((at - (focus - origin)).max(egui::Vec2::ZERO));
    }
    // A page chosen: from its top (it opened as far down as the last one was scrolled), once its
    // picture is there.
    let mine = tex.page == page;
    if let Some(spot) = app.go_to.take_if(|_| mine) {
        app.scroll_by = 0.0;
        app.pan_to = Some(vec2(app.view_scroll.0.x, if spot > 0.0 { spot * size.y + 4.0 } else { 0.0 }));
    }
    // A place on it (a link, a bookmark, a comment in the list), as in continuous scrolling.
    if let Some((p, r)) = app.jump_to.take_if(|j| mine || j.0 != page).filter(|j| j.0 == page) {
        if let Some((_, fy)) = app.session.as_ref().and_then(|s| page_user_to_frac(&s.document, p, r[0], (r[1] + r[3]) / 2.0).ok()) {
            let y = 20.0 + fy as f32 * size.y - ui.available_height() * if r[1] == r[3] { 0.1 } else { 0.5 };
            app.pan_to = Some(vec2(app.view_scroll.0.x, y.max(0.0)));
        }
    }
    // Marquee zoom: scroll so the dragged box's corner is at the top-left.
    if let Some((p, (fx, fy))) = app.zoom_to.take() {
        if p == page {
            let left = ((ui.available_width() - size.x) / 2.0).max(0.0);
            app.pan_to = Some(vec2((left + fx as f32 * size.x - 10.0).max(0.0), (20.0 + fy as f32 * size.y - 10.0).max(0.0)));
        }
    }
    let texture_id = tex.texture.id();
    let pending = app.page_view.is_pending() || app.snapshots.is_pending();

    signature_bar(ui, app);
    cite_back_bar(ui, app);
    banner(ui, app);
    selection_bar(ui, app);

    let mut clicked_at = None;
    let mut drag_done = None;
    ui.spacing_mut().scroll = page_scroll_style();
    let mut area = ScrollArea::both().auto_shrink(false);
    if app.hand_pan != egui::Vec2::ZERO {
        app.pan_to = Some((app.pan_to.unwrap_or(app.view_scroll.0) - std::mem::take(&mut app.hand_pan)).max(egui::Vec2::ZERO));
    }
    if app.scroll_by != 0.0 {
        app.pan_to = Some(egui::vec2(app.view_scroll.0.x, (app.view_scroll.0.y + app.scroll_by).max(0.0)));
        app.scroll_by = 0.0;
    }
    if let Some(o) = app.pan_to.take() {
        area = area.scroll_offset(o);
    }
    let out = area.show(ui, |ui| {
        // At least as wide as the page: centring a wider page in the window put its left part
        // out of reach of the scroll bar.
        ui.set_min_width(size.x);
        ui.vertical_centered(|ui| {
            ui.add_space(20.0);
            egui::Frame::NONE
                .shadow(egui::epaint::Shadow { offset: [0, 3], blur: 14, spread: 0, color: Color32::from_black_alpha(70) })
                .show(ui, |ui| {
                    let shown = ui.add(egui::Image::new((texture_id, size)).sense(page_sense(app)));
                    let img = shown.rect;
                    app.page_rect = Some((page, img));
                    // (Not on the last page's picture, shown until this one's is there.)
                    if mine {
                        overlays(ui, app, page, img);
                    }
                    page_input(ui, app, page, &shown, (img, mine.then_some(texture_id)), &mut clicked_at, &mut drag_done);
                    if pending {
                        let spot = Rect::from_min_size(img.right_top() + vec2(-36.0, 12.0), vec2(24.0, 24.0));
                        ui.put(spot, egui::Spinner::new());
                    }
                });
            ui.add_space(20.0);
        });
    });
    app.view_scroll = (out.state.clamped_offset(), out.inner_rect.size(), out.content_size);
    if mine && app.go_to.is_none() {
        app.page_spot = ((app.view_scroll.0.y - 4.0) / size.y.max(1.0)).max(0.0);
    }
    if let Some((p, img)) = app.page_rect.filter(|r| r.0 == page) {
        ui.data_mut(|d| d.insert_temp(from_id, (laid_zoom, p, img, out.inner_rect.min)));
    }
    if app.show_pan_zoom {
        pan_zoom_window(ui.ctx(), app, texture_id, size.y / size.x.max(1.0));
    }

    if let Some((page, f)) = clicked_at {
        commit_click(app, page, f);
    }
    if let Some((page, from, to)) = drag_done {
        commit_drag(app, page, from, to);
    }
    if let Some(r) = app.snapshot_req.take() {
        crate::actions::snapshot(app, ui.ctx(), r);
    }
    if let Some(r) = app.equation_req.take() {
        crate::actions::equation_latex(app, ui.ctx(), r);
    }
    if let Some(r) = app.plot_req.take() {
        crate::actions::read_plot_axes(app, ui.ctx(), r);
    }
    if let Some(r) = app.loupe_req.take() {
        crate::actions::loupe(app, ui.ctx(), r);
    }
    loupe_window(ui.ctx(), app);
}

/// Mouse input on one shown page. With no tool chosen, dragging selects text and a
/// click clears the selection, as in other PDF readers.
/// Touch screens: with no tool that draws or selects, a finger drawn over the page belongs to the
/// scroll area under it, which moves the page (and lets it glide).
fn page_sense(app: &GlyphbindApp) -> Sense {
    if super::touch() && matches!(app.click_tool, ClickTool::None | ClickTool::Hand) { Sense::click() } else { Sense::click_and_drag() }
}

/// The pointer is on a link: the hand and where it leads; a click goes there. True when the view
/// left for another page.
fn follow_link(ui: &Ui, app: &mut GlyphbindApp, page: u32, shown: &egui::Response, to: &LinkTo) -> bool {
    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    let tip = match to {
        LinkTo::Web(url) => url.strip_prefix("mailto:").unwrap_or(url).to_string(),
        LinkTo::Page(p, _) => format!("Go to page {p}"),
        LinkTo::Other(what) => format!("{what}\nGlyphbind opens web, mail and page links only"),
    };
    shown.clone().on_hover_ui_at_pointer(|ui| {
        ui.set_max_width(420.0);
        ui.label(RichText::new(tip).small());
    });
    if !shown.clicked() {
        return false;
    }
    match to {
        LinkTo::Web(url) => {
            #[cfg(mobile)]
            if let Err(e) = crate::actions::open_external(url) {
                app.status_message = format!("⚠ {e}");
                return false;
            }
            #[cfg(not(mobile))]
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            app.status_message = format!("Opened {url}");
            false
        }
        LinkTo::Page(p, top) => {
            app.cite_back = Some(page);
            app.cite_back_spot = app.page_spot;
            app.show_spot(*p, *top);
            true
        }
        LinkTo::Other(what) => {
            app.status_message = format!("⚠ Not opened: {what}. Glyphbind opens web, mail and page links only");
            false
        }
    }
}

/// (`img`: where the page is on the screen; `picture`: what is painted there.)
fn page_input(ui: &mut Ui, app: &mut GlyphbindApp, page: u32, shown: &egui::Response, (img, picture): (Rect, Option<egui::TextureId>), clicked_at: &mut Option<(u32, Frac)>, drag_done: &mut Option<(u32, Frac, Frac)>) {
    if super::touch::hold(ui, app, page, shown, img, picture) || app.two_fingers {
        return;
    }
    let tool = if app.click_tool == ClickTool::None { ClickTool::SelectText } else { app.click_tool };
    if shown.secondary_clicked() {
        if let Some(p) = shown.interact_pointer_pos() {
            app.menu_at = (page, frac(img, p));
        }
    }
    let at = if app.menu_at.0 == page { app.menu_at.1 } else { (0.5, 0.5) };
    // (A finger that rests while it draws or marks asks for no menu.)
    if !super::touch() || matches!(app.click_tool, ClickTool::None | ClickTool::Hand | ClickTool::SelectText) {
        shown.context_menu(|ui| page_menu(ui, app, page, at));
    }
    // The last spot clicked (or where a selection started) centres the zoom buttons while it
    // is in view.
    if shown.clicked() || shown.drag_started() {
        if let Some(p) = ui.input(|i| i.pointer.press_origin()).or(shown.interact_pointer_pos()) {
            app.zoom_click = Some((page, frac(img, p)));
        }
    }
    if let Some((_, f)) = app.zoom_click.filter(|z| z.0 == page) {
        let s = screen(img, f);
        if ui.clip_rect().contains(s) {
            app.zoom_click_seen = Some(s);
        }
    }
    // Hand: dragging moves the view; the scroll areas apply `hand_pan` next frame. Holding
    // Space gives the hand for a moment whatever tool is chosen (as in Acrobat), unless a text
    // field has the keyboard.
    let space = ui.input(|i| i.key_down(egui::Key::Space)) && !ui.ctx().text_edit_focused();
    if app.click_tool == ClickTool::Hand || space {
        if shown.dragged() {
            app.hand_pan += shown.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if shown.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        return;
    }
    // Comments: hovering one on the page shows who wrote it and what it says; a double
    // click opens its text for typing.
    if let Some(pos) = ui.ctx().pointer_hover_pos().filter(|p| img.contains(*p)) {
        if shown.clicked() {
            if let Some(i) = app.annotations.iter().filter(|a| a.page == page).find(|a| user_rect(app, page, a.rect, img).is_some_and(|r| r.expand(1.0).contains(pos))).map(|a| a.index) {
                app.comment_focus = Some((page, i, true));
            }
        }
        if shown.double_clicked() {
            let hit = app.annotations.iter().filter(|a| a.page == page && a.subtype != "FreeText").find(|a| user_rect(app, page, a.rect, img).is_some_and(|r| r.expand(1.0).contains(pos))).map(|a| a.index);
            if hit.is_some() {
                app.start_comment_edit(page, hit);
            } else if tool == ClickTool::SelectText && super::touch::select_word(app, page, img, pos).is_some() {
                return;
            }
        }
        // Three clicks: the whole line.
        if shown.triple_clicked() && tool == ClickTool::SelectText {
            select_text(app, page, (0.0, frac(img, pos).1), (1.0, frac(img, pos).1));
            return;
        }
        let hit = app.annotations.iter().filter(|a| a.page == page && !a.contents.is_empty()).find(|a| user_rect(app, page, a.rect, img).is_some_and(|r| r.expand(1.0).contains(pos)));
        if let Some(a) = hit {
            shown.clone().on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(420.0);
                if !a.author.is_empty() {
                    ui.label(RichText::new(&a.author).small().strong());
                }
                ui.label(&a.contents);
            });
        }
    }
    // Citations: hovering shows the reference, clicking jumps to it.
    if tool == ClickTool::SelectText && !app.scrolling {
        app.ensure_citations(ui.ctx());
        // (A finger leaves no pointer behind when it lifts: the spot tapped stands in for it.)
        let over = ui.ctx().pointer_hover_pos().or(shown.interact_pointer_pos().filter(|_| shown.clicked())).filter(|p| img.contains(*p));
        let mut on_citation = false;
        if let (Some(refs), Some(pos)) = (app.cites.clone(), over) {
            for spot in app.page_citations(page) {
                let Some(r) = user_rect(app, page, spot.bbox, img) else { continue };
                if !r.expand(1.0).contains(pos) {
                    continue;
                }
                let accent = theme::accent(app.dark);
                ui.painter().line_segment([r.left_bottom() + vec2(0.0, 1.0), r.right_bottom() + vec2(0.0, 1.0)], Stroke::new(1.5_f32, accent));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                let shown_refs: Vec<&glyphbind_core::citations::Reference> = spot.refs.iter().filter_map(|i| refs.entries.get(*i)).collect();
                shown.clone().on_hover_ui_at_pointer(|ui| {
                    ui.set_max_width(420.0);
                    for e in shown_refs.iter().take(4) {
                        ui.label(RichText::new(&e.text).small());
                        ui.add_space(3.0);
                    }
                    if shown_refs.len() > 4 {
                        ui.label(RichText::new(format!("… and {} more", shown_refs.len() - 4)).small().italics());
                    }
                    ui.label(RichText::new(format!("Click to go to the reference (page {})", shown_refs[0].page)).small().color(theme::muted(app.dark)));
                });
                if shown.clicked() {
                    let target = shown_refs[0];
                    app.cite_back = Some(page);
                    app.cite_back_spot = app.page_spot;
                    app.show_place(target.page, target.bbox);
                    return;
                }
                on_citation = true;
                break;
            }
        }
        if let (false, Some(pos)) = (on_citation, over) {
            let links = app.page_links(page);
            if let Some((_, to)) = links.iter().find(|(r, _)| user_rect(app, page, *r, img).is_some_and(|r| r.contains(pos))) {
                if follow_link(ui, app, page, shown, to) {
                    return;
                }
            }
        }
    }
    if shown.hovered() || shown.dragged() {
        // Glyphbind's own pointer, in a colour that shows on this page; a link keeps the hand.
        let hand = ui.ctx().output(|o| o.cursor_icon) == CursorIcon::PointingHand;
        match ui.ctx().pointer_latest_pos().filter(|p| img.contains(*p)) {
            Some(at) if !hand => {
                ui.ctx().set_cursor_icon(CursorIcon::None);
                draw_pointer(ui.ctx(), page, img, at, tool == ClickTool::SelectText);
            }
            _ if !hand => ui.ctx().set_cursor_icon(if tool == ClickTool::SelectText { CursorIcon::Text } else { CursorIcon::Crosshair }),
            _ => {}
        }
    }
    // Ctrl+click: SyncTeX inverse search (to the LaTeX source line).
    if let (true, true, Some(p)) = (shown.clicked(), ui.input(|i| i.modifiers.command), shown.interact_pointer_pos()) {
        let f = frac(img, p);
        if crate::texsync::inverse_search(app, page, f.0, f.1) {
            return;
        }
    }
    // Outlines (area, polygon, polyline, cloud): a rubber band to the pointer; clicking the
    // first point, double-clicking or Enter closes it; Backspace takes back the last point.
    if matches!(tool, ClickTool::Polygon | ClickTool::PolyLine | ClickTool::Cloud | ClickTool::MeasureArea) {
        let mine = app.poly_page == page && !app.poly_points.is_empty();
        let closes = tool != ClickTool::PolyLine;
        let first = app.poly_points.first().map(|f| screen(img, *f));
        let hover = ui.ctx().pointer_hover_pos().filter(|p| img.contains(*p));
        let n = app.poly_points.len();
        let on_first = |p: Pos2| closes && n >= 3 && first.is_some_and(|f| f.distance(p) <= 10.0);
        if mine {
            if let (Some(h), Some(last)) = (hover, app.poly_points.last().map(|f| screen(img, *f))) {
                let painter = ui.painter_at(img);
                let c = rgb(app.markup_color);
                painter.line_segment([last, h], Stroke::new(1.5_f32, c.gamma_multiply(0.7)));
                if on_first(h) {
                    painter.circle_stroke(first.unwrap(), 8.0, Stroke::new(2.0_f32, theme::accent(app.dark)));
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                } else if closes && app.poly_points.len() >= 2 {
                    painter.add(egui::Shape::dashed_line(&[h, first.unwrap()], Stroke::new(1.0_f32, c.gamma_multiply(0.5)), 6.0, 4.0));
                }
            }
            let (enter, back) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Backspace)));
            if !ui.ctx().text_edit_focused() {
                if enter {
                    finish_polygon(app);
                    return;
                }
                if back {
                    app.poly_points.pop();
                }
            }
        }
        if shown.double_clicked() {
            // The first click of the pair already set the last point.
            if mine {
                finish_polygon(app);
            }
            return;
        }
        if let (true, Some(p)) = (shown.clicked(), shown.interact_pointer_pos()) {
            if mine && on_first(p) {
                finish_polygon(app);
                return;
            }
        }
    }
    if tool.is_click() {
        if let (true, Some(p)) = (shown.clicked(), shown.interact_pointer_pos()) {
            *clicked_at = Some((page, frac(img, p)));
        }
    } else if tool == ClickTool::EraseInk {
        // The eraser's path is gathered like an ink stroke and applied on release.
        if shown.drag_started() {
            app.ink_page = page;
            app.ink_strokes = vec![ui.input(|i| i.pointer.press_origin()).map(|p| frac(img, p)).into_iter().collect()];
        }
        if shown.dragged() {
            if let (Some(p), Some(stroke)) = (super::pointer(ui.ctx()), app.ink_strokes.last_mut()) {
                stroke.push(frac(img, p));
            }
        }
        if shown.drag_stopped() {
            let path = std::mem::take(&mut app.ink_strokes).concat();
            let radius = app.ink_width.max(1.0) * 2.0 + 2.0;
            app.edit(|d| ann::erase_ink(d, page, &path, radius).map(|n| if n == 0 { "Nothing drawn there to erase".to_string() } else { format!("Erased from {n} drawing(s)") }));
        }
    } else if matches!(tool, ClickTool::Ink | ClickTool::Sign) {
        if shown.drag_started() {
            if app.ink_page != page {
                app.ink_strokes.clear();
                app.ink_page = page;
            }
            let start = ui.input(|i| i.pointer.press_origin()).map(|p| frac(img, p));
            app.ink_strokes.push(start.into_iter().collect());
        }
        if shown.dragged() {
            if let (Some(p), Some(stroke)) = (super::pointer(ui.ctx()), app.ink_strokes.last_mut()) {
                let f = frac(img, p);
                if stroke.last() != Some(&f) {
                    stroke.push(f);
                }
            }
        }
    } else {
        if let (true, Some(p)) = (shown.clicked(), shown.interact_pointer_pos()) {
            *clicked_at = Some((page, frac(img, p)));
        }
        if shown.drag_started() {
            // Where the button went down: egui reports a drag only after the pointer has
            // moved a few pixels, and starting from there cut off the first letters.
            if let Some(p) = ui.input(|i| i.pointer.press_origin()).or(shown.interact_pointer_pos()) {
                app.drag_from = Some((page, frac(img, p)));
            }
        }
        if let (Some((p0, from)), Some(p)) = (app.drag_from, super::pointer(ui.ctx())) {
            if p0 == page {
                match marked_text(app, page, from, frac(img, p)) {
                    Some(lines) => {
                        for r in lines.iter().filter_map(|l| user_rect(app, page, *l, img)) {
                            ui.painter_at(img).rect_filled(r, 0.0, rgb(app.markup_color).gamma_multiply(0.35));
                        }
                    }
                    None => drag_preview(ui, app, img, from, p),
                }
            }
        }
        if shown.drag_stopped() {
            if let (Some((p0, from)), Some(p)) = (app.drag_from.take(), super::pointer(ui.ctx())) {
                if p0 == page {
                    let p = if matches!(tool, ClickTool::Measure | ClickTool::Calibrate) && ui.input(|i| i.modifiers.shift) { straighten(screen(img, from), p) } else { p };
                    *drag_done = Some((page, from, frac(img, p)));
                }
            }
        }
    }
    // Live selection while dragging.
    if tool == ClickTool::SelectText && shown.dragged() {
        if let (Some((p0, from)), Some(p)) = (app.drag_from, super::pointer(ui.ctx())) {
            if p0 == page {
                select_text(app, page, from, frac(img, p));
            }
        }
    }
}

/// The text from where a finger went down to where it is now, for marking: as it is read, not what
/// is inside a box. None where it did not start on text (an area is marked then) or with a mouse.
fn marked_text(app: &mut GlyphbindApp, page: u32, from: Frac, to: Frac) -> Option<Vec<[f64; 4]>> {
    if !super::touch() || !matches!(app.click_tool, ClickTool::Highlight | ClickTool::Underline | ClickTool::StrikeOut) {
        return None;
    }
    let doc = app.session.as_ref().map(|s| &s.document)?;
    let user = |f: Frac| glyphbind_core::stamp::page_frac_to_user(doc, page, f.0, f.1).ok();
    let (a, b) = (user(from)?, user(to)?);
    let glyphs = app.glyphs(page);
    glyphbind_core::text::word_at(&glyphs, a)?;
    Some(glyphbind_core::text::select_over(&glyphs, &[a, b])?.lines.into_iter().map(|l| l.bbox).collect())
}

fn select_text(app: &mut GlyphbindApp, page: u32, from: Frac, to: Frac) {
    let Some(doc) = app.session.as_ref().map(|s| &s.document) else { return };
    let (Ok(a), Ok(b)) = (glyphbind_core::stamp::page_frac_to_user(doc, page, from.0, from.1), glyphbind_core::stamp::page_frac_to_user(doc, page, to.0, to.1)) else { return };
    app.text_selection = glyphbind_core::text::select_over(&app.glyphs(page), &[a, b]).map(|s| TextSelection { page, lines: s.lines, ends: s.ends });
}

/// Another page view was chosen (`cols` pages side by side, 0 = one page at a time): it opens
/// at the spot being read, not wherever that view was last.
fn keep_spot(ui: &Ui, app: &mut GlyphbindApp, cols: u32) {
    let id = Id::unique("page_view_cols");
    if ui.data(|d| d.get_temp::<u32>(id)).is_some_and(|c| c != cols) {
        app.go_to.get_or_insert(app.page_spot);
    }
    ui.data_mut(|d| d.insert_temp(id, cols));
}

/// Notes the size of the view, and tells whether it is another one than before: the window was
/// resized or turned, or a panel opened or closed. A page fitted to it keeps its top line then, not
/// its middle: at the top of a page, turning a tablet and back ended half a page further down.
fn view_resized(ui: &Ui, app: &mut GlyphbindApp) -> bool {
    let before = std::mem::replace(&mut app.view_size, ui.available_size());
    (before - app.view_size).abs().max_elem() > 0.5
}

/// All pages stacked vertically; only those near the viewport are rendered.
pub fn continuous(ui: &mut Ui, app: &mut GlyphbindApp, cols: u32) {
    let n = app.page_count();
    if n == 0 {
        return;
    }
    signature_bar(ui, app);
    cite_back_bar(ui, app);
    banner(ui, app);
    selection_bar(ui, app);
    zoom_with_wheel(ui, app);
    const GAP: f32 = 16.0;
    // Fitted to the largest page, so the zoom does not change from page to page while scrolling.
    let max_w = (1..=n).map(|p| shown_size(app, p).0).fold(1.0, f32::max) * cols as f32 + GAP * (cols as f32 - 1.0);
    let max_h = (1..=n).map(|p| shown_size(app, p).1).fold(1.0, f32::max);
    let resized = view_resized(ui, app);
    let avail = app.view_size - vec2(48.0, 40.0);
    if app.fit_width {
        app.zoom = (avail.x / max_w).clamp(ZOOM_MIN, ZOOM_MAX);
    } else if app.fit_page {
        app.zoom = (avail.x / max_w).min(avail.y / max_h).clamp(ZOOM_MIN, ZOOM_MAX);
    }
    let ppp = ui.ctx().pixels_per_point();
    let max_side = ui.ctx().input(|i| i.max_texture_side) as f32;
    let px = (app.zoom * ppp).min(max_side / 1584.0);
    // Re-render when the zoom changed a lot; until then old bitmaps are stretched.
    if app.strip_px == 0.0 || px > app.strip_px * 1.25 || px < app.strip_px * 0.6 {
        app.strip.refresh();
        app.strip_px = px;
    }
    app.strip.poll(ui.ctx());

    // Rows of `cols` pages; each page gets its row's top and its x offset in the row.
    let sizes: Vec<(f32, f32)> = (1..=n).map(|p| shown_size(app, p)).collect();
    let shown_size = |_: &GlyphbindApp, p: u32| sizes[p as usize - 1];
    let layout = |zoom: f32| {
        let mut tops = Vec::with_capacity(n as usize);
        let mut xs = Vec::with_capacity(n as usize);
        let mut y = GAP;
        let mut p = 1;
        let mut widest = 0.0_f32;
        while p <= n {
            let row: Vec<u32> = (p..=(p + cols - 1).min(n)).collect();
            let row_w: f32 = row.iter().map(|q| sizes[*q as usize - 1].0 * zoom).sum::<f32>() + GAP * (row.len() as f32 - 1.0);
            widest = widest.max(row_w);
            let row_h = row.iter().map(|q| sizes[*q as usize - 1].1 * zoom).fold(0.0, f32::max);
            let mut x = -row_w / 2.0;
            for q in &row {
                tops.push(y);
                xs.push(x);
                x += sizes[*q as usize - 1].0 * zoom + GAP;
            }
            y += row_h + GAP;
            p += cols;
        }
        (tops, xs, widest, y)
    };
    let laid_zoom = app.zoom;
    let (tops, xs, widest, total) = layout(laid_zoom);

    // A page chosen elsewhere (toolbar, sidebar, keys) stays the current one until the view is
    // moved, also when the middle of the view shows another (short pages, the end of the document).
    let held_id = Id::unique("continuous_held");
    let mut held = ui.data(|d| d.get_temp::<bool>(held_id)).unwrap_or(false);
    // One and two pages side by side are laid out differently: stay at the spot being read.
    keep_spot(ui, app, cols);
    let page_height = |p: u32| (sizes[p as usize - 1].1 * laid_zoom).max(1.0);
    let go_to = app.go_to.take();
    let jump_to = app.jump_to.take().filter(|j| j.0 >= 1 && j.0 <= n);
    // Last frame's zoom, document and view's top-left on screen.
    let anchor_id = Id::unique("continuous_zoom_anchor");
    let zoom_from = ui.data(|d| d.get_temp::<(f32, u64, Rect)>(anchor_id));
    let zoomed = zoom_from.filter(|a| a.1 == app.doc_serial && (a.0 - laid_zoom).abs() > 1e-4);
    let banner_id = Id::unique("continuous_banner");
    let banner_now = app.click_tool != ClickTool::None;
    let banner_changed = ui.data(|d| d.get_temp::<bool>(banner_id)) == Some(!banner_now);
    ui.data_mut(|d| d.insert_temp(banner_id, banner_now));
    let focus = zoom_focus(app);
    // Both ways: zoomed past the window's width, the sides of the page are reached with the
    // bottom scroll bar (or the hand tool).
    // Scroll bars always shown (not egui's floating ones, which fade out): the bottom one tells
    // that the page is wider than the window.
    ui.spacing_mut().scroll = page_scroll_style();
    let mut area = ScrollArea::both().id_salt("continuous").auto_shrink(false);
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    if go_to.is_some() || jump_to.is_some() {
        app.scroll_by = 0.0;
        app.hand_pan = egui::Vec2::ZERO;
    }
    if let Some((p, r)) = jump_to {
        // A spot asked for (a comment picked in the list): its middle to the middle of the view.
        // A height alone (a link, a bookmark): near the top, as what it leads to starts there.
        let fy = app.session.as_ref().and_then(|s| page_user_to_frac(&s.document, p, r[0], (r[1] + r[3]) / 2.0).ok()).map_or(0.0, |f| f.1 as f32);
        let top = tops[p as usize - 1];
        let y = top + fy * page_height(p);
        let y = if r[1] == r[3] { (y - ui.available_height() * 0.1).max(top - GAP) } else { y - ui.available_height() / 2.0 };
        area = area.vertical_scroll_offset(y.max(0.0));
    } else if let Some(spot) = go_to {
        let p = app.selected_page;
        area = area.vertical_scroll_offset((tops[p as usize - 1] - GAP + spot * page_height(p)).max(0.0));
    } else if app.hand_pan != egui::Vec2::ZERO && zoomed.is_none() {
        let pan = std::mem::take(&mut app.hand_pan);
        area = area.scroll_offset((vec2(app.cont_offset_x, app.cont_offset) - pan).max(egui::Vec2::ZERO));
    } else if let Some((old_zoom, _, inner)) = zoomed {
        // The zoom changed (preset, fit, Ctrl+wheel): keep the focus point (pointer, last click,
        // or the middle of the view) still, up and down and sideways.
        let rel = focus.unwrap_or(if resized { inner.center_top() } else { inner.center() }) - inner.min;
        let (old_tops, _, old_widest, _) = layout(old_zoom);
        let c = vec2(app.cont_offset_x, app.cont_offset) + rel; // that point in the old content
        let p = (1..=n).rev().find(|p| old_tops[*p as usize - 1] <= c.y).unwrap_or(1);
        let fy = (c.y - old_tops[p as usize - 1]) / (shown_size(app, p).1 * old_zoom).max(1.0);
        let y = tops[p as usize - 1] + fy * shown_size(app, p).1 * laid_zoom;
        // Sideways from the middle of the content, which is where the rows are centred.
        let old_w = inner.width().max(old_widest + 2.0 * GAP);
        let new_w = inner.width().max(widest + 2.0 * GAP);
        let x = new_w / 2.0 + (c.x - old_w / 2.0) * laid_zoom / old_zoom;
        area = area.scroll_offset((vec2(x, y) - rel - std::mem::take(&mut app.hand_pan)).max(egui::Vec2::ZERO));
    } else if app.scroll_by != 0.0 {
        // Keys: a short glide, so the eye can follow where the text went.
        let step = app.scroll_by * (1.0 - (-25.0 * dt).exp());
        let step = if app.scroll_by.abs() < 1.0 { app.scroll_by } else { step };
        app.scroll_by -= step;
        area = area.vertical_scroll_offset((app.cont_offset + step).max(0.0));
        ui.ctx().request_repaint();
    } else if let Some(speed) = app.auto_scroll {
        // Automatic scrolling: a steady glide; Esc stops it.
        area = area.vertical_scroll_offset(app.cont_offset + speed * app.zoom * dt);
        ui.ctx().request_repaint();
    } else if let Some(dy) = zoom_from.map(|a| ui.cursor().top() - a.2.top()).filter(|d| d.abs() > 0.5 && banner_changed) {
        // A tool's banner came or went above the pages: they stay where they are on screen,
        // so the spot aimed at is still under the pointer.
        area = area.vertical_scroll_offset((app.cont_offset + dy).max(0.0));
    }
    let snapshot = app.render.clone();
    let mut visible_page = None;
    let asked = app.selected_page;
    let (mut clicked_at, mut drag_done) = (None, None);
    let out = area.show_viewport(ui, |ui, viewport| {
        ui.set_height(total);
        // Pages a screen above and below are rendered ahead, so they are there when scrolled
        // to. (Asked for first: the workers take the newest request, the pages in view.)
        if let Some(s) = snapshot.as_ref() {
            let ahead = viewport.height().max(400.0);
            // Bitmaps are kept for the pages around the view, for turning back a little.
            let near = |p: &u32| tops[*p as usize - 1] + page_height(*p) >= viewport.min.y - ahead && tops[*p as usize - 1] <= viewport.max.y + ahead;
            let (first, last) = ((1..=n).find(near).unwrap_or(1), (1..=n).rev().find(near).unwrap_or(n));
            app.strip.keep(first.saturating_sub(3).max(1), last + 3);
            for p in 1..=n {
                let (y0, h) = (tops[p as usize - 1], sizes[p as usize - 1].1 * app.zoom);
                let near = |m: f32| y0 + h >= viewport.min.y - m && y0 <= viewport.max.y + m;
                if near(ahead) && !near(400.0) {
                    app.strip.get(s, p, px);
                }
            }
        }
        let left = ui.min_rect().left();
        let width = ui.available_width().max(widest + 2.0 * GAP);
        ui.set_width(width);
        let top = ui.min_rect().top();
        for p in 1..=n {
            let (w, h) = shown_size(app, p);
            let (w, h) = (w * app.zoom, h * app.zoom);
            let y0 = tops[p as usize - 1];
            if y0 + h < viewport.min.y - 400.0 || y0 > viewport.max.y + 400.0 {
                continue;
            }
            let center = left + width / 2.0;
            let rect = Rect::from_min_size(pos2(center + xs[p as usize - 1], top + y0), vec2(w, h));
            let painter = ui.painter();
            painter.rect_filled(rect.translate(vec2(0.0, 3.0)).expand(2.0), 2.0, Color32::from_black_alpha(40));
            painter.rect_filled(rect, 0.0, Color32::WHITE);
            picture_areas(app, p);
            let picture = snapshot.as_ref().and_then(|s| app.strip.get(s, p, px)).map(|t| t.id());
            match picture {
                Some(t) => {
                    painter.image(t, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    painter.text(rect.center(), Align2::CENTER_CENTER, app.page_label(p).to_string(), FontId::proportional(22.0), Color32::from_gray(170));
                }
            }
            if p == asked {
                app.page_rect = Some((p, rect)); // where the current page is on screen, as in the single view
            }
            overlays(ui, app, p, rect);
            let resp = ui.interact(rect, Id::unique(("page_input", p)), page_sense(app));
            page_input(ui, app, p, &resp, (rect, picture), &mut clicked_at, &mut drag_done);
            let mid = viewport.center().y;
            if y0 <= mid && mid <= y0 + h + GAP && visible_page.is_none() {
                visible_page = Some(p);
            }
        }
    });
    if app.auto_scroll.is_some() && (out.state.clamped_offset().y - app.cont_offset).abs() < 0.01 && app.cont_offset > 0.0 {
        app.auto_scroll = None; // reached the end
        app.status_message = "Reached the end of the document.".into();
    }
    app.scrolling = (out.state.clamped_offset().y - app.cont_offset).abs() > 0.5;
    if app.scrolling {
        ui.ctx().request_repaint(); // one more frame once it rests, for what waited
    }
    if go_to.is_some() || jump_to.is_some() {
        held = true;
    } else if app.scrolling {
        held = false;
    }
    ui.data_mut(|d| d.insert_temp(held_id, held));
    app.cont_offset = out.state.clamped_offset().y;
    app.cont_offset_x = out.state.clamped_offset().x;
    ui.data_mut(|d| d.insert_temp(anchor_id, (laid_zoom, app.doc_serial, out.inner_rect)));
    scroll_markers(ui, app, out.inner_rect, &tops, total);
    if let Some((page, f)) = clicked_at {
        commit_click(app, page, f);
    }
    if let Some((page, from, to)) = drag_done {
        commit_drag(app, page, from, to);
    }
    if let Some(r) = app.snapshot_req.take() {
        crate::actions::snapshot(app, ui.ctx(), r);
    }
    if let Some(r) = app.equation_req.take() {
        crate::actions::equation_latex(app, ui.ctx(), r);
    }
    if let Some(r) = app.plot_req.take() {
        crate::actions::read_plot_axes(app, ui.ctx(), r);
    }
    if let Some(r) = app.loupe_req.take() {
        crate::actions::loupe(app, ui.ctx(), r);
    }
    loupe_window(ui.ctx(), app);
    // A page asked for this frame (a citation or a tick clicked) is gone to in the next one.
    if app.go_to.is_none() {
        if let Some(p) = visible_page.filter(|p| !held && *p != app.selected_page) {
            app.page_in_view(p);
        }
        let p = app.selected_page.clamp(1, n);
        app.page_spot = (app.cont_offset - (tops[p as usize - 1] - GAP)) / page_height(p);
    }
}

/// Counts the grains in the dragged area and adds each as an area measurement (so the
/// table, statistics, histogram and CSV of the Measure panel cover them).
fn count_grains(app: &mut GlyphbindApp, page: u32, from: Frac, to: Frac) {
    // Pixels per point.
    const FINE: f32 = 3.0;
    let Some(snap) = app.render.clone() else { return };
    let img = match snap.render_page(page, FINE) {
        Ok(i) => i,
        Err(e) => {
            app.status_message = format!("⚠ {e}");
            return;
        }
    };
    let (w, h) = (img.width as f64, img.height as f64);
    let (x0, x1) = ((from.0.min(to.0) * w) as usize, (from.0.max(to.0) * w).ceil() as usize);
    let (y0, y1) = ((from.1.min(to.1) * h) as usize, (from.1.max(to.1) * h).ceil() as usize);
    let (x1, y1) = (x1.min(img.width as usize), y1.min(img.height as usize));
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return;
    }
    let cw = x1 - x0;
    let mut crop = Vec::with_capacity(cw * (y1 - y0) * 4);
    for y in y0..y1 {
        let row = (y * img.width as usize + x0) * 4;
        crop.extend_from_slice(&img.rgba[row..row + cw * 4]);
    }
    let found = glyphbind_core::measure::particles(&crop, cw, y1 - y0, app.grain_threshold, app.grain_bright, app.grain_min, app.grain_split);
    let pt = 1.0 / FINE as f64;
    for p in &found {
        let sized: Vec<(f64, f64)> = p.outline.iter().map(|q| (q.0 * pt, q.1 * pt)).collect();
        let points = p.outline.iter().map(|q| ((x0 as f64 + q.0) / w, (y0 as f64 + q.1) / h)).collect();
        app.measurements.push(crate::state::Measurement { page, points, area: true, size_pt: p.pixels as f64 * pt * pt, perimeter_pt: glyphbind_core::measure::path_length(&sized, true) });
    }
    app.status_message = format!("Counted {} grain(s) on page {page} (grains cut by the box edge are left out)", found.len());
}
