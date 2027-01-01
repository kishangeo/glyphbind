//! Text with a finger: held on a word it selects the word, moved on it selects more; then two
//! handles change the ends, and a card offers what can be done with the text.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{pos2, vec2, Color32, CursorIcon, Id, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use glyphbind_core::text::{line_at, select_over, word_at};

use super::viewer::{apply_selection, frac, user_rect, SelAction};
use crate::state::{ClickTool, GlyphbindApp, TextSelection};
use crate::theme;

/// The colours offered for marking text.
pub const MARK_COLORS: [([f32; 3], &str); 4] = [([1.0, 0.85, 0.0], "Yellow"), ([0.3, 0.85, 0.4], "Green"), ([0.35, 0.6, 1.0], "Blue"), ([0.95, 0.25, 0.25], "Red")];

/// A finger choosing text.
pub struct Hold {
    page: u32,
    /// Points of the text that stay selected wherever the finger goes.
    keep: Vec<(f64, f64)>,
    /// From the finger to the end of the text it moves (a handle hangs below the text).
    offset: Vec2,
    /// Whole words (the finger that was held on one), or letter by letter (a handle).
    words: bool,
}

/// The place on the page (its own units) at a spot of the screen.
fn on_page(app: &GlyphbindApp, page: u32, img: Rect, p: Pos2) -> Option<(f64, f64)> {
    let f = frac(img, p);
    glyphbind_core::stamp::page_frac_to_user(&app.session.as_ref()?.document, page, f.0, f.1).ok()
}

/// Selects the shortest stretch of text with all of `points` in it.
pub fn select(app: &mut GlyphbindApp, page: u32, points: &[(f64, f64)]) {
    app.text_selection = select_over(&app.glyphs(page), points).map(|s| TextSelection { page, lines: s.lines, ends: s.ends });
}

/// Selects the word at a spot of the screen; false where there is none.
pub fn select_word(app: &mut GlyphbindApp, page: u32, img: Rect, p: Pos2) -> Option<[(f64, f64); 2]> {
    let word = on_page(app, page, img, p).and_then(|p| word_at(&app.glyphs(page), p))?;
    select(app, page, &word);
    Some(word)
}

/// Selects the line at a spot of the screen, in its column.
pub fn select_line(app: &mut GlyphbindApp, page: u32, img: Rect, p: Pos2) {
    if let Some(line) = on_page(app, page, img, p).and_then(|p| line_at(&app.glyphs(page), p)) {
        select(app, page, &line);
    }
}

/// Choosing text with a finger on the page shown in `img`: true while that is going on.
pub fn hold(ui: &Ui, app: &mut GlyphbindApp, page: u32, shown: &egui::Response, img: Rect, picture: Option<egui::TextureId>) -> bool {
    if !super::touch() {
        return false;
    }
    if shown.long_touched() && matches!(app.click_tool, ClickTool::None | ClickTool::Hand | ClickTool::SelectText) {
        if let Some(word) = shown.interact_pointer_pos().and_then(|p| select_word(app, page, img, p)) {
            #[cfg(mobile)]
            crate::mobile::buzz();
            app.hold = Some(Hold { page, keep: word.to_vec(), offset: Vec2::ZERO, words: true });
        }
    }
    handles(ui, app, page, img);
    let Some(h) = app.hold.as_ref().filter(|h| h.page == page) else { return false };
    let (down, finger) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
    let Some(finger) = finger.filter(|_| down) else {
        app.hold = None;
        return true;
    };
    let end = finger + h.offset;
    if let Some(at) = on_page(app, page, img, end) {
        let mut points = h.keep.clone();
        match word_at(&app.glyphs(page), at).filter(|_| app.hold.as_ref().is_some_and(|h| h.words)) {
            Some(word) => points.extend(word),
            None => points.push(at),
        }
        select(app, page, &points);
    }
    if let Some(picture) = picture {
        lens(ui, app, page, img, picture, end);
    }
    // At the edge of the view the page moves on under the finger.
    let view = ui.clip_rect();
    let past = (finger.y - (view.bottom() - 48.0)).max(0.0) - (view.top() + 48.0 - finger.y).max(0.0);
    if past != 0.0 {
        app.hand_pan.y -= past.clamp(-48.0, 48.0) * 0.25;
        ui.ctx().request_repaint();
    }
    true
}

/// Where the lens goes for a finger at `at`: above it, or below it at the top of the screen.
fn lens_rect(view: Rect, at: Pos2) -> Rect {
    let size = vec2(176.0_f32.min(view.width() - 12.0), 56.0);
    let up = at.y - 84.0;
    let y = if up - size.y / 2.0 >= view.top() { up } else { at.y + 96.0 };
    let half = size.x / 2.0 + 6.0;
    Rect::from_center_size(pos2(at.x.clamp(view.left() + half, (view.right() - half).max(view.left() + half)), y), size)
}

/// The text being chosen, enlarged beside the finger that covers it.
fn lens(ui: &Ui, app: &GlyphbindApp, page: u32, img: Rect, picture: egui::TextureId, at: Pos2) {
    let Some(sel) = app.text_selection.as_ref().filter(|s| s.page == page) else { return };
    let boxes = |r: &[f64; 4]| user_rect(app, page, *r, img);
    // The end that the finger moves, on its line.
    let Some(end) = sel.ends.iter().filter_map(boxes).min_by(|a, b| a.distance_to_pos(at).total_cmp(&b.distance_to_pos(at))) else { return };
    let zoom = (26.0 / end.height().max(1.0)).clamp(1.5, 4.0);
    let rect = lens_rect(ui.ctx().content_rect().shrink(4.0), at);
    let from = Rect::from_center_size(pos2(at.x, end.center().y), rect.size() / zoom);
    let uv = |p: Pos2| ((p - img.min) / img.size()).to_pos2();
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("lens")));
    painter.rect_filled(rect.expand(3.0), 12.0, theme::accent(app.dark));
    painter.rect_filled(rect, 9.0, Color32::WHITE);
    painter.image(picture, rect, Rect::from_min_max(uv(from.min), uv(from.max)), Color32::WHITE);
    let inside = painter.with_clip_rect(rect);
    for l in sel.lines.iter().filter_map(|l| boxes(&l.bbox)) {
        inside.rect_filled(Rect::from_min_max(rect.min + (l.min - from.min) * zoom, rect.min + (l.max - from.min) * zoom), 1.0, super::viewer::mark_fill(!app.dark));
    }
}

/// The two handles at the ends of the selected text: drops that hang from it and lean apart, so
/// that they cover neither a short word nor each other.
fn handles(ui: &Ui, app: &mut GlyphbindApp, page: u32, img: Rect) {
    let Some(sel) = app.text_selection.as_ref().filter(|s| s.page == page) else { return };
    let ends = sel.ends;
    // (Arabic and Hebrew begin at the right.)
    let rtl = |c: Option<char>| c.is_some_and(glyphbind_core::text::is_rtl);
    let (first, last) = (sel.lines.first().and_then(|l| l.text.chars().next()), sel.lines.last().and_then(|l| l.text.chars().next_back()));
    let color = theme::accent(app.dark);
    for (i, side) in [(0, if rtl(first) { 1.0_f32 } else { -1.0 }), (1, if rtl(last) { -1.0 } else { 1.0 })] {
        let Some(r) = user_rect(app, page, ends[i], img) else { continue };
        let x = if side < 0.0 { r.left() } else { r.right() };
        let knob = pos2(x + side * 8.0, r.bottom() + 9.0);
        // (A finger needs more room than the drop.)
        let resp = ui.interact(Rect::from_center_size(knob + vec2(side * 4.0, 4.0), vec2(44.0, 44.0)), Id::unique(("text_handle", i)), Sense::drag());
        ui.painter().line_segment([pos2(x, r.top()), pos2(x, r.bottom() + 2.0)], Stroke::new(2.0_f32, color));
        ui.painter().circle_filled(knob, 8.5, color);
        ui.painter().rect_filled(Rect::from_two_pos(pos2(x - side, r.bottom()), knob), 0.0, color);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if let Some(finger) = resp.interact_pointer_pos().filter(|_| resp.drag_started()) {
            let other = ends[1 - i];
            let keep = vec![((other[0] + other[2]) / 2.0, (other[1] + other[3]) / 2.0)];
            app.hold = Some(Hold { page, keep, offset: r.center() - finger, words: false });
        }
    }
}

/// One button of the card: a picture over its name, wide enough for a thumb.
fn key(ui: &mut Ui, app: &GlyphbindApp, w: f32, icon: &str, label: &str) -> egui::Response {
    super::rail::tab(ui, app, w, icon, label, false)
}

/// What can be done with the text selected, beside it. Nothing is shown while a finger chooses.
pub fn card(ui: &mut Ui, app: &mut GlyphbindApp) {
    // (Noted when the page was last drawn; none when the text is out of sight.)
    let Some(text) = app.sel_rect.take().filter(|_| app.text_selection.is_some() && app.hold.is_none()) else { return };
    let view = ui.max_rect().shrink(6.0);
    if !text.intersects(view) {
        return;
    }
    let id = Id::unique("selection_card");
    let w = ((view.width() - 16.0) / 5.0).min(66.0);
    let size = ui.ctx().memory(|m| m.area_rect(id)).map_or(vec2(5.0 * w + 16.0, 190.0), |r| r.size());
    // Above the text, or below it and the handles; over its end where neither has room.
    let y = if text.top() - 8.0 - size.y >= view.top() { text.top() - 8.0 - size.y } else { (text.bottom() + 28.0).min(view.bottom() - size.y) };
    let x = (text.center().x - size.x / 2.0).clamp(view.left(), (view.right() - size.x).max(view.left()));
    let mut action = None;
    egui::Area::new(id).order(egui::Order::Middle).fixed_pos(pos2(x, y.max(view.top()))).constrain(false).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).inner_margin(6).show(ui, |ui| {
            ui.set_width(5.0 * w);
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            ui.horizontal(|ui| {
                for (icon, label, a) in [
                    ("📋", "Copy", SelAction::Copy),
                    ("🖊", "Highlight", SelAction::Highlight),
                    ("U", "Underline", SelAction::Underline),
                    ("S", "Strike out", SelAction::StrikeOut),
                    ("💬", "Note", SelAction::Note),
                ] {
                    let resp = key(ui, app, w, icon, label);
                    let line = match a {
                        SelAction::Underline => 2.0,
                        SelAction::StrikeOut => -9.0,
                        _ => f32::NAN,
                    };
                    if line.is_finite() {
                        let c = resp.rect.center();
                        ui.painter().hline(c.x - 8.0..=c.x + 8.0, c.y + line, Stroke::new(1.5_f32, ui.visuals().text_color()));
                    }
                    if resp.clicked() {
                        action = Some(a);
                    }
                }
            });
            if app.replace_open {
                ui.add_space(4.0);
                ui.add(egui::TextEdit::singleline(&mut app.replacement).hint_text("New text").desired_width(f32::INFINITY));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (label, a) in [("Replace", SelAction::Replace), ("¶ Whole paragraph", SelAction::ReplaceParagraph)] {
                        if ui.button(label).clicked() {
                            action = Some(a);
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        app.replace_open = false;
                    }
                });
                return;
            }
            // One tap marks the text in that colour.
            ui.horizontal(|ui| {
                for (c, name) in MARK_COLORS {
                    let (rect, resp) = ui.allocate_exact_size(vec2(5.0 * w / MARK_COLORS.len() as f32, 40.0), Sense::click());
                    let [r, g, b] = c.map(|v| (v * 255.0) as u8);
                    ui.painter().circle_filled(rect.center(), 12.0, Color32::from_rgb(r, g, b));
                    if app.markup_color == c {
                        ui.painter().circle_stroke(rect.center(), 15.0, Stroke::new(2.0_f32, theme::accent(app.dark)));
                    }
                    if resp.on_hover_text(format!("Highlight in {}", name.to_lowercase())).clicked() {
                        app.markup_color = c;
                        action = Some(SelAction::Highlight);
                    }
                }
            });
            ui.horizontal(|ui| {
                let w = 5.0 * w / 4.0;
                if key(ui, app, w, "🔡", "Select all").clicked() {
                    if let Some(page) = app.text_selection.as_ref().map(|s| s.page) {
                        app.select_all_text(page);
                    }
                }
                if key(ui, app, w, "✏", "Edit text").clicked() {
                    app.replacement = app.text_selection.as_ref().map(|s| s.text().replace('\n', " ")).unwrap_or_default();
                    app.replace_open = true;
                }
                let reading = app.speech.is_some();
                if key(ui, app, w, if reading { "⏹" } else { "🔊" }, if reading { "Stop" } else { "Read aloud" }).clicked() {
                    action = Some(SelAction::ReadAloud);
                }
                let more = key(ui, app, w, "☰", "More");
                egui::Popup::menu(&more).show(|ui| {
                    for (label, a) in [
                        ("🔍  Find in document", SelAction::Search),
                        ("“  Copy with citation", SelAction::Cite),
                        ("M↓  Copy as Markdown", SelAction::CopyMarkdown),
                        ("📖  Look up the word", SelAction::LookUp),
                        ("⬛  Mark for redaction", SelAction::Redact),
                    ] {
                        if ui.button(label).clicked() {
                            action = Some(a);
                        }
                    }
                    if ui.button(RichText::new("🔢  Word count")).clicked() {
                        app.show_words = true;
                    }
                });
            });
        });
    });
    if let Some(a) = action {
        apply_selection(ui.ctx(), app, a);
    }
}

/// In the bar over the page while text is marked with a finger: how it is marked, and the colour.
/// False for the other tools.
pub fn mark_choice(ui: &mut Ui, app: &mut GlyphbindApp) -> bool {
    if !matches!(app.click_tool, ClickTool::Highlight | ClickTool::Underline | ClickTool::StrikeOut) {
        return false;
    }
    ui.spacing_mut().item_spacing.x = 0.0;
    let white = |on: bool| if on { Color32::from_white_alpha(70) } else { Color32::TRANSPARENT };
    for (tool, text) in [(ClickTool::Highlight, RichText::new("🖊")), (ClickTool::Underline, RichText::new("U").underline()), (ClickTool::StrikeOut, RichText::new("S").strikethrough())] {
        let on = app.click_tool == tool;
        if ui.add(egui::Button::new(text.size(18.0).color(Color32::WHITE)).fill(white(on)).stroke(Stroke::NONE).min_size(vec2(40.0, 36.0))).clicked() {
            app.click_tool = tool;
        }
    }
    ui.add_space(8.0);
    for (c, _) in MARK_COLORS {
        let (rect, resp) = ui.allocate_exact_size(vec2(38.0, 36.0), Sense::click());
        let [r, g, b] = c.map(|v| (v * 255.0) as u8);
        let on = app.markup_color == c;
        ui.painter().circle(rect.center(), if on { 13.0 } else { 10.0 }, Color32::from_rgb(r, g, b), Stroke::new(if on { 3.0_f32 } else { 1.0 }, Color32::WHITE));
        if resp.clicked() {
            app.markup_color = c;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lens stays in view and away from the finger, also at the edges.
    #[test]
    fn the_lens_is_beside_the_finger() {
        let view = Rect::from_min_size(pos2(0.0, 80.0), vec2(412.0, 700.0));
        for at in [pos2(200.0, 400.0), pos2(2.0, 90.0), pos2(410.0, 770.0)] {
            let r = lens_rect(view, at);
            assert!(view.contains_rect(r), "{at:?}: {r:?}");
            assert!(r.distance_to_pos(at) > 40.0, "{at:?}: {r:?}");
        }
    }
}
