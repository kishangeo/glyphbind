//! Left panel: page thumbnails, bookmarks, attachments, comments and search.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{pos2, vec2, Align2, Color32, Context, FontId, Id, Rect, RichText, ScrollArea, Sense, Stroke, Ui};
use glyphbind_core::inspect::PageSummary;

use super::{hint, wide};
use crate::state::{GlyphbindApp, LeftTab, Tool};
use crate::theme;

/// Bounding box for one thumbnail, in logical points (shared with the Organize grid,
/// so both reuse the same rendered textures).
pub const THUMB_W: f32 = 150.0;
pub const THUMB_H: f32 = 190.0;
pub const LABEL_H: f32 = 22.0;
pub const PAD: f32 = 8.0;
pub const CELL_W: f32 = THUMB_W + 2.0 * PAD;
pub const ROW_H: f32 = PAD + THUMB_H + LABEL_H;

/// Click / Ctrl-click / Shift-click selection.
pub fn click_select(app: &mut GlyphbindApp, page: u32, mods: egui::Modifiers) {
    if mods.command {
        if app.selection.is_empty() {
            app.selection.insert(app.selected_page);
        }
        if !app.selection.remove(&page) {
            app.selection.insert(page);
        }
    } else if mods.shift {
        let (a, b) = (app.selected_page.min(page), app.selected_page.max(page));
        app.selection = (a..=b).collect();
    } else {
        app.selection.clear();
    }
    app.select_page(page);
}

/// Touch screens, in Organize: there is no Ctrl or Shift to hold, so each tap adds a page to the
/// selection or takes it out.
pub fn tap_select(app: &mut GlyphbindApp, page: u32) {
    if !app.selection.remove(&page) {
        app.selection.insert(page);
    }
    app.select_page(page);
}

/// One thumbnail cell: draws it, handles selection and drag-to-reorder.
/// `vertical` says whether neighbours sit above/below (sidebar) or left/right (grid).
pub fn thumb_cell(
    ui: &mut Ui,
    app: &mut GlyphbindApp,
    info: &PageSummary,
    size: egui::Vec2,
    vertical: bool,
) {
    let ppp = ui.ctx().pixels_per_point();
    let page = info.page_number;
    // A finger dragging over the pages scrolls them; with a mouse it moves the page.
    let (cell, resp) = ui.allocate_exact_size(size, if super::touch() { Sense::click() } else { Sense::click_and_drag() });
    let resp = resp.on_hover_text(format!("Page {page} · {:.0} × {:.0} pt · {}°", info.width_pt, info.height_pt, info.rotation));
    let accent = theme::accent(app.dark);

    if resp.drag_started() {
        resp.dnd_set_drag_payload(page);
    }
    // Drop: move the dragged page (or the whole selection containing it) here.
    let pointer = ui.ctx().pointer_interact_pos();
    let after = pointer.is_some_and(|p| if vertical { p.y > cell.center().y } else { p.x > cell.center().x });
    if let Some(dragged) = resp.dnd_hover_payload::<u32>() {
        if *dragged != page {
            let x = if vertical { None } else { Some(if after { cell.right() } else { cell.left() }) };
            let line = match x {
                Some(x) => [pos2(x, cell.top() + PAD), pos2(x, cell.bottom() - LABEL_H)],
                None => {
                    let y = if after { cell.bottom() } else { cell.top() };
                    [pos2(cell.left() + PAD, y), pos2(cell.right() - PAD, y)]
                }
            };
            ui.painter().line_segment(line, Stroke::new(3.0_f32, accent));
        }
    }
    if let Some(dragged) = resp.dnd_release_payload::<u32>() {
        let dragged = *dragged;
        if dragged != page {
            let moving = if app.selection.contains(&dragged) { app.target_pages() } else { vec![dragged] };
            let before = if after { page + 1 } else { page };
            app.edit(|d| {
                glyphbind_core::pages::move_pages(d, &moving, before)
                    .map(|_| format!("Moved {} page(s)", moving.len()))
            });
            app.selection.clear();
        }
    }
    if resp.clicked() {
        // (A phone's page panel closes, also when its current page is tapped.)
        set_phone_pages(ui.ctx(), false);
        if super::touch() && !vertical {
            tap_select(app, page);
        } else {
            let mods = ui.input(|i| i.modifiers);
            click_select(app, page, mods);
        }
    }
    if resp.double_clicked() {
        app.selection.clear();
        app.select_page(page);
        app.tool = Tool::View;
    }
    if resp.secondary_clicked() && !app.selection.contains(&page) {
        app.selection.clear();
        if page != app.selected_page {
            app.select_page(page);
        }
    }
    resp.context_menu(|ui| thumb_menu(ui, app, info));

    // Fit the page (as displayed, i.e. after /Rotate) into the thumbnail box.
    let (w_pt, h_pt) = if info.rotation % 180 == 90 {
        (info.height_pt as f32, info.width_pt as f32)
    } else {
        (info.width_pt as f32, info.height_pt as f32)
    };
    // The thumbnail box: THUMB_W x THUMB_H in the sidebar, scaled in the Organize grid.
    let (tw, th) = (size.x - 2.0 * PAD, size.y - PAD - LABEL_H);
    let fit = (tw / w_pt.max(1.0)).min(th / h_pt.max(1.0));
    // Read the snapshot here, not once per frame: an edit made by an earlier cell this
    // frame clears it, and rendering the old one would cache stale thumbnails.
    let snapshot = app.render.clone();
    let tex = snapshot.as_ref().and_then(|snap| app.thumbs.get(snap, page, fit * ppp));
    // Prefer the bitmap's own shape: the renderer uses the CropBox, which may be smaller than
    // the MediaBox the overview reports. Scaled into the box, since the bitmap may have been
    // rendered for a larger thumbnail (the sidebar and the Organize grid share them).
    let img_size = tex.map_or(vec2(w_pt, h_pt) * fit, |t| {
        let px = t.resolution_vec2() / ppp;
        px * (tw / px.x.max(1.0)).min(th / px.y.max(1.0)).min(1.0)
    });
    let img = Rect::from_center_size(pos2(cell.center().x, cell.top() + PAD + th / 2.0), img_size);

    let selected = page == app.selected_page || app.selection.contains(&page);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(cell.shrink(2.0), 8.0, accent.gamma_multiply(0.12));
    } else if resp.hovered() {
        painter.rect_filled(cell.shrink(2.0), 8.0, ui.visuals().faint_bg_color);
    }
    painter.rect_filled(img.translate(vec2(0.0, 2.0)).expand(1.0), 2.0, Color32::from_black_alpha(30));
    painter.rect_filled(img, 0.0, Color32::WHITE);
    match tex {
        Some(t) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(t.id(), img, uv, Color32::WHITE);
        }
        None => {
            painter.text(img.center(), Align2::CENTER_CENTER, "…", FontId::proportional(18.0), Color32::from_gray(150));
        }
    }
    let border = if selected { Stroke::new(2.5_f32, accent) } else { Stroke::new(1.0_f32, Color32::from_gray(170)) };
    painter.rect_stroke(img.expand(1.0), 1.0, border, egui::StrokeKind::Middle);
    painter.text(
        pos2(cell.center().x, img.bottom() + LABEL_H / 2.0 + 2.0),
        Align2::CENTER_CENTER,
        app.page_label(page),
        FontId::proportional(12.5),
        if selected { accent } else { ui.visuals().text_color() },
    );
    // Organize grid: rotate and delete buttons on the page under the pointer (acting on the
    // whole selection when the page is part of it). Not under a finger, which would rotate or
    // delete a page it meant to select; the panel has the same buttons.
    if !vertical && !super::touch() && ui.rect_contains_pointer(cell) && ui.ctx().dragged_id().is_none() {
        let targets = if app.selection.contains(&page) { app.target_pages() } else { vec![page] };
        let n = targets.len();
        // In a child Ui: `ui.put` in the row's layout moved the row's cursor back, and the
        // pages after the one under the pointer were drawn over it.
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(cell));
        let at = |i: f32| Rect::from_min_size(pos2(img.right() - 26.0 * (i + 1.0), img.top() + 4.0), vec2(24.0, 22.0));
        if ui.put(at(0.0), egui::Button::new("🗑")).on_hover_text(format!("Delete {n} page(s)")).clicked() {
            if n >= app.page_count() as usize {
                app.status_message = "A document needs at least one page.".into();
            } else {
                app.edit(|d| glyphbind_core::pages::delete_pages(d, &targets).map(|_| format!("Deleted {n} page(s)")));
                app.selection.clear();
            }
        }
        if ui.put(at(1.0), egui::Button::new("⟳")).on_hover_text(format!("Rotate {n} page(s) clockwise")).clicked() {
            app.edit(|d| glyphbind_core::pages::rotate_pages(d, &targets, 90).map(|_| format!("Rotated {n} page(s)")));
        }
        if ui.put(at(2.0), egui::Button::new("⟲")).on_hover_text(format!("Rotate {n} page(s) anticlockwise")).clicked() {
            app.edit(|d| glyphbind_core::pages::rotate_pages(d, &targets, -90).map(|_| format!("Rotated {n} page(s)")));
        }
    }
}

fn pages_tab(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    let Some(overview) = app.overview.clone() else { return };
    // Keep the selected thumbnail in view when the page changes elsewhere
    // (arrow keys, toolbar, scrolling): moved only as far as needed, so the list follows the
    // reading steadily. Remembers last frame's selection and the part of the list in view.
    let follow_id = Id::unique("thumb_follow");
    let (last_sel, from, height) = ui.data(|d| d.get_temp::<(u32, f32, f32)>(follow_id)).unwrap_or((0, 0.0, 0.0));
    let top = app.selected_page.saturating_sub(1) as f32 * (ROW_H + ui.spacing().item_spacing.y);
    let mut scroll = ScrollArea::vertical().id_salt("thumbs").auto_shrink(false);
    if app.selected_page != last_sel {
        // (Height 0: the list is shown for the first time.)
        if top < from || height == 0.0 {
            scroll = scroll.vertical_scroll_offset(top);
        } else if top + ROW_H > from + height {
            scroll = scroll.vertical_scroll_offset((top + ROW_H - height).max(0.0));
        }
    }
    let shown = app.selected_page;
    app.thumbs.poll(ctx);
    let out = scroll.show_rows(ui, ROW_H, overview.pages.len(), |ui, rows| {
        for idx in rows {
            let size = vec2(ui.available_width(), ROW_H);
            thumb_cell(ui, app, &overview.pages[idx], size, true);
        }
    });
    ui.data_mut(|d| d.insert_temp(follow_id, (shown, out.state.clamped_offset().y, out.inner_rect.height())));
}

/// Named destinations: places links and other documents can point to by name.
fn destinations(ui: &mut Ui, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new("Destinations").id_salt("dests").show(ui, |ui| {
        let tip = format!("A destination at page {}", app.selected_page);
        if text_and_button(ui, &mut app.new_dest, "New destination name", "➕", &tip).1 {
            let (name, page) = (app.new_dest.trim().to_string(), app.selected_page);
            app.edit(|d| glyphbind_core::outline::add_destination(d, &name, page).map(|_| format!("Destination \"{name}\" → page {page}")));
            app.new_dest.clear();
        }
        let list = app.session.as_ref().map(|s| glyphbind_core::outline::list_destinations(&s.document)).unwrap_or_default();
        let (mut go, mut remove) = (None, None);
        for (name, page) in &list {
            ui.horizontal(|ui| {
                if crate::ui::small(ui, "🗑").on_hover_text("Delete (links to it stop working)").clicked() {
                    remove = Some(name.clone());
                }
                let label = match page {
                    Some(p) => format!("{name}  (p. {p})"),
                    None => name.clone(),
                };
                if ui.link(label).clicked() {
                    go = *page;
                }
            });
        }
        if let Some(p) = go {
            app.select_page(p);
        }
        if let Some(n) = remove {
            app.edit(|d| glyphbind_core::outline::remove_destination(d, &n).map(|_| format!("Deleted destination \"{n}\"")));
        }
    });
}

/// Article threads: follow one box by box, delete one, or draw a new one.
fn articles(ui: &mut Ui, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new("Articles").id_salt("articles").show(ui, |ui| {
        let list = app.session.as_ref().map(|s| glyphbind_core::articles::list_articles(&s.document)).unwrap_or_default();
        let (mut go, mut remove) = (None, None);
        for (i, a) in list.iter().enumerate() {
            ui.horizontal(|ui| {
                if crate::ui::small(ui, "🗑").on_hover_text("Delete the article").clicked() {
                    remove = Some(i);
                }
                ui.label(RichText::new(&a.title).strong());
            });
            ui.horizontal_wrapped(|ui| {
                for (n, bead) in a.beads.iter().enumerate() {
                    if crate::ui::small(ui, format!("{} · p.{}", n + 1, bead.0)).on_hover_text("Go to this part").clicked() {
                        go = Some(*bead);
                    }
                }
            });
        }
        if let Some((p, r)) = go {
            app.show_place(p, r);
        }
        if let Some(i) = remove {
            app.edit(|d| glyphbind_core::articles::remove_article(d, i).map(|_| "Deleted the article".to_string()));
        }
        ui.add(egui::TextEdit::singleline(&mut app.article_title).hint_text("New article title").desired_width(f32::INFINITY));
        if ui.button("⊞ Draw a new article…").on_hover_text("Drag a box around each column or part, in reading order").clicked() {
            app.article_boxes.clear();
            app.click_tool = crate::state::ClickTool::Article;
        }
    });
}

fn bookmarks_tab(ui: &mut Ui, app: &mut GlyphbindApp) {
    destinations(ui, app);
    articles(ui, app);
    let tip = format!("Bookmark page {}", app.selected_page);
    let (resp, clicked) = text_and_button(ui, &mut app.new_bookmark, "New bookmark title", "➕", &tip);
    if clicked || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
        let title = if app.new_bookmark.trim().is_empty() { format!("Page {}", app.selected_page) } else { app.new_bookmark.trim().to_string() };
        let page = app.selected_page;
        app.edit(|d| glyphbind_core::outline::add_bookmark(d, &title, page).map(|_| format!("Added bookmark \"{title}\"")));
        app.new_bookmark.clear();
    }
    ui.separator();
    if app.bookmarks.is_empty() {
        hint(ui, app, "This document has no bookmarks. Type a title above to bookmark the current page.");
        return;
    }
    let mut go = None;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for b in &app.bookmarks {
            ui.horizontal(|ui| {
                ui.add_space(b.level as f32 * 14.0);
                let text = if b.title.is_empty() { "(untitled)" } else { b.title.as_str() };
                let active = b.page == Some(app.selected_page);
                let label = ui.selectable_label(active, format!("🔖 {text}"));
                if let Some(p) = b.page {
                    if label.on_hover_text(format!("Page {p}")).clicked() {
                        go = Some((p, b.top));
                    }
                }
            });
        }
    });
    if let Some((p, top)) = go {
        app.show_spot(p, top);
    }
}

fn attachments_tab(ui: &mut Ui, app: &mut GlyphbindApp) {
    if wide(ui, "📎  Attach a file…").clicked() {
        crate::dialog::pick_file(app, crate::dialog::FileDialog::new(), move |app, path| {
            match std::fs::read(&path) {
                Ok(data) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
                    app.edit(|d| glyphbind_core::outline::add_attachment(d, &name, data).map(|_| format!("Attached {name}")));
                }
                Err(e) => app.status_message = format!("⚠ Could not read {}: {e}", crate::actions::display_name(&path)),
            }
        });
    }
    ui.separator();
    if app.attachments.is_empty() {
        hint(ui, app, "No embedded files.");
        return;
    }
    let mut remove = None;
    let mut save = None;
    let mut open = None;
    if app.session.as_ref().is_some_and(|s| glyphbind_core::create::is_portfolio(&s.document)) {
        hint(ui, app, "This is a PDF Portfolio: its files are below.");
    }
    for a in &app.attachments {
        ui.horizontal(|ui| {
            ui.label("📄");
            ui.vertical(|ui| {
                ui.label(&a.name);
                let place = a.page.map(|p| format!(" · comment on page {p}")).unwrap_or_default();
                ui.label(RichText::new(format!("{}{place}", human_size(a.size))).small().color(theme::muted(app.dark)));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::ui::small(ui, "🗑").on_hover_text("Remove").clicked() {
                    remove = Some(a.name.clone());
                }
                if crate::ui::small(ui, "💾").on_hover_text("Save to disk").clicked() {
                    save = Some(a.name.clone());
                }
                if a.name.to_ascii_lowercase().ends_with(".pdf") && crate::ui::small(ui, "📂").on_hover_text("Open in a new tab").clicked() {
                    open = Some(a.name.clone());
                }
            });
        });
    }
    if let Some(name) = save {
        if let Some(path) = crate::dialog::FileDialog::new().set_file_name(&name).save_file() {
            let data = app.session.as_ref().map(|s| glyphbind_core::outline::attachment_data(&s.document, &name));
            app.status_message = match data.map(|r| r.map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()))) {
                Some(Ok(())) => format!("Saved {}", path.display()),
                Some(Err(e)) => format!("⚠ {e}"),
                None => String::new(),
            };
        }
    }
    if let Some(name) = open {
        let data = app.session.as_ref().map(|s| glyphbind_core::outline::attachment_data(&s.document, &name));
        let dir = std::env::temp_dir().join(format!("glyphbind-attachments-{}", std::process::id()));
        let path = dir.join(std::path::Path::new(&name).file_name().unwrap_or_default());
        match data.map(|r| r.map_err(|e| e.to_string()).and_then(|b| std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, b)).map_err(|e| e.to_string()))) {
            Some(Ok(())) => app.open_path(path),
            Some(Err(e)) => app.status_message = format!("⚠ {e}"),
            None => {}
        }
    }
    if let Some(name) = remove {
        app.edit(|d| glyphbind_core::outline::remove_attachment(d, &name).map(|_| format!("Removed attachment {name}")));
    }
}

pub fn human_size(n: usize) -> String {
    match n {
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
        n if n >= 1 << 10 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{n} B"),
    }
}

pub fn comments_list(ui: &mut Ui, app: &mut GlyphbindApp) {
    if app.annotations.is_empty() {
        hint(ui, app, "No comments yet. Use the Comment tool to add notes, highlights and boxes.");
        return;
    }
    if app.fill_comment_where() {
        ui.ctx().request_repaint();
    }
    let mut go = None;
    let mut hovered = None;
    let mut delete = None;
    let mut reply_open = None;
    let mut send_reply = false;
    let mut edit_open = None;
    let mut edit_done = None;
    let mut set_state: Option<(u32, usize, String, Option<bool>)> = None;
    // Filters: type, author, status.
    let types: std::collections::BTreeSet<String> = app.annotations.iter().filter(|a| a.reply_to.is_none()).map(|a| a.subtype.clone()).collect();
    let authors: std::collections::BTreeSet<String> = app.annotations.iter().map(|a| a.author.clone()).filter(|a| !a.is_empty()).collect();
    ui.horizontal_wrapped(|ui| {
        let f = &mut app.comment_filter;
        for (id, value, options, all) in [("cf_type", &mut f.0, types.iter().cloned().collect::<Vec<_>>(), "All types"), ("cf_author", &mut f.1, authors.iter().cloned().collect(), "All reviewers")] {
            egui::ComboBox::from_id_salt(id).selected_text(if value.is_empty() { all.to_string() } else { value.clone() }).width(100.0).show_ui(ui, |ui| {
                ui.selectable_value(value, String::new(), all);
                for o in options {
                    ui.selectable_value(value, o.clone(), o);
                }
            });
        }
        egui::ComboBox::from_id_salt("cf_status").selected_text(if f.2.is_empty() { "Any status".to_string() } else { f.2.clone() }).width(90.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut f.2, String::new(), "Any status");
            for s in ["Accepted", "Rejected", "Cancelled", "Completed", "None"] {
                ui.selectable_value(&mut f.2, s.to_string(), s);
            }
        });
        ui.checkbox(&mut f.3, "Unchecked only");
    });
    if crate::ui::small(ui, "📄 Summarize comments…").on_hover_text("A PDF listing every comment page by page, with author, date and status").clicked() {
        if let (Some(s), Some(path)) = (&app.session, crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{} comments.pdf", crate::actions::stem(app))).save_file()) {
            let title = crate::actions::stem(app);
            app.status_message = match glyphbind_core::annotations::comment_summary(&s.document, &title).and_then(|mut d| glyphbind_core::save_bytes(&mut d, true)).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                Ok(()) => format!("Saved the comment summary to {}", path.display()),
                Err(e) => format!("⚠ {e}"),
            };
        }
    }
    let f = app.comment_filter.clone();
    let shown = |a: &glyphbind_core::annotations::AnnotationInfo| {
        (f.0.is_empty() || a.reply_to.is_some() || a.subtype == f.0)
            && (f.1.is_empty() || a.author == f.1)
            && (f.2.is_empty() || a.status.as_deref().unwrap_or("None") == f.2)
            && (!f.3 || !a.checked)
    };
    for a in app.annotations.iter().filter(|a| shown(a)) {
        let indent = if a.reply_to.is_some() { 18.0 } else { 0.0 };
        let icon = match a.subtype.as_str() {
            "Text" => "💬",
            "Highlight" => "🖊",
            "Square" | "Circle" => "□",
            "FreeText" => "T",
            "Ink" => "✒",
            _ => "•",
        };
        // The card's width is what is left minus its own margins and border: asking for all
        // the available width inside the frame made the panel grow a little every frame.
        let focus = app.comment_focus.filter(|f| (f.0, f.1) == (a.page, a.index));
        let mut frame = egui::Frame::group(ui.style()).corner_radius(8.0);
        if focus.is_some() {
            // Same width as the usual border, so picking a card moves nothing.
            frame = frame.stroke(egui::Stroke::new(frame.stroke.width, theme::accent(app.dark)));
        }
        let place = app.comment_where.get(&(a.page, a.rect.map(f64::to_bits)));
        // (A row also puts the usual gap between the indent and the card.)
        let gap = ui.spacing().item_spacing.x;
        let card_w = (ui.available_width() - indent - gap - frame.inner_margin.sum().x - frame.outer_margin.sum().x - 2.0 * frame.stroke.width - 1.0).max(60.0);
        ui.horizontal(|ui| {
        ui.add_space(indent);
        // One thing under another: a card in a row inherits the row's layout, where a long
        // comment ran on one line and pushed the whole tool panel off the window.
        let card = frame.show(ui, |ui| ui.vertical(|ui| {
            ui.set_width(card_w);
            let lines = place.filter(|p| !p.1.is_empty()).map(|p| format!(" · {}", p.1)).unwrap_or_default();
            let label = if a.reply_to.is_some() { format!("↳ Reply · page {}", a.page) } else { format!("{icon} {} · page {}{lines}", a.subtype, a.page) };
            if ui.link(label).on_hover_text("Show this comment on the page").clicked() {
                go = Some((a.page, a.reply_to.unwrap_or(a.index)));
            }
            if !a.author.is_empty() {
                ui.label(RichText::new(&a.author).small().color(theme::muted(app.dark)));
            }
            // The words it marks, so the card says where it belongs.
            if let Some(q) = place.map(|p| &p.0).filter(|q| !q.is_empty()) {
                let short: String = if q.chars().count() > 140 { q.chars().take(140).chain("…".chars()).collect() } else { q.clone() };
                ui.label(RichText::new(format!("“{short}”")).small().italics().color(theme::muted(app.dark)));
            }
            if let Some(e) = app.edit_comment.as_mut().filter(|e| (e.0, e.1) == (a.page, a.index)) {
                let r = ui.add(egui::TextEdit::multiline(&mut e.2).desired_rows(2).desired_width(f32::INFINITY).hint_text("Type the comment"));
                if e.3 {
                    r.request_focus();
                    r.scroll_to_me(Some(egui::Align::Center));
                    e.3 = false;
                }
                ui.horizontal(|ui| {
                    if crate::ui::small(ui, "Save").on_hover_text("Keep this text").clicked() {
                        edit_done = Some(true);
                    }
                    if crate::ui::small(ui, "Cancel").on_hover_text("Leave the comment as it was").clicked() {
                        edit_done = Some(false);
                    }
                });
            } else if !a.contents.is_empty() {
                ui.label(&a.contents);
            }
            // The card's buttons on one plain row (a right-aligned row nested in the title row
            // made the panel grow a little every frame).
            ui.horizontal_wrapped(|ui| {
                if a.reply_to.is_none() && app.reply_to != Some((a.page, a.index)) && crate::ui::small(ui, "Reply").on_hover_text("Reply").clicked() {
                    reply_open = Some((a.page, a.index));
                }
                if a.subtype != "FreeText" && crate::ui::small(ui, "Edit").on_hover_text("Change this comment's text (or double-click it on the page)").clicked() {
                    edit_open = Some((a.page, a.index));
                }
                ui.menu_button(RichText::new(a.status.clone().unwrap_or_else(|| "Status".into())).small(), |ui| {
                    for s in glyphbind_core::annotations::REVIEW_STATES {
                        if ui.button(s).clicked() {
                            set_state = Some((a.page, a.index, s.to_string(), None));
                            ui.close();
                        }
                    }
                });
                if crate::ui::small(ui, if a.checked { "☑" } else { "☐" }).on_hover_text("Mark with a check mark").clicked() {
                    set_state = Some((a.page, a.index, String::new(), Some(!a.checked)));
                }
                if crate::ui::small(ui, "🗑").on_hover_text("Delete").clicked() {
                    delete = Some((a.page, a.index));
                }
            });
        })).response;
        // Picked on the page: bring its card into sight once.
        if focus.is_some_and(|f| f.2) {
            card.scroll_to_me(Some(egui::Align::Center));
            app.comment_focus = focus.map(|f| (f.0, f.1, false));
        }
        // The pointer on a card outlines its comment on the page.
        if a.reply_to.is_none() && a.rect[2] > a.rect[0] && ui.rect_contains_pointer(card.rect) {
            hovered = Some((a.page, a.rect));
        }
        });
    }
    if let Some((page, index)) = edit_open {
        app.start_comment_edit(page, Some(index));
    }
    if let Some(save) = edit_done {
        if let (true, Some((page, index, text, _))) = (save, app.edit_comment.take()) {
            app.edit(|d| glyphbind_core::annotations::set_contents(d, page, index, &text).map(|_| "Changed the comment".to_string()));
        }
    }
    if let Some((page, index, state, marked)) = set_state {
        app.named(move |app| {
            let author = app.author.clone();
            app.edit(|d| glyphbind_core::annotations::set_review_state(d, page, index, &state, marked, &author).map(|_| match marked {
                Some(true) => "Checked".to_string(),
                Some(false) => "Unchecked".to_string(),
                None => format!("Status: {state}"),
            }));
        });
    }
    if let Some((page, index)) = app.reply_to {
        ui.separator();
        ui.label(RichText::new(format!("Reply to the comment on page {page}")).small());
        ui.add(egui::TextEdit::multiline(&mut app.reply_text).desired_rows(2).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if ui.button("Send").on_hover_text("Send").clicked() {
                send_reply = true;
            }
            if ui.button("Cancel").on_hover_text("Cancel").clicked() {
                app.reply_to = None;
            }
        });
        if send_reply {
            app.named(move |app| {
                let (text, author) = (std::mem::take(&mut app.reply_text), app.author.clone());
                app.edit(|d| glyphbind_core::annotations::add_reply(d, page, index, &text, &author).map(|_| "Added a reply".to_string()));
                app.reply_to = None;
            });
        }
    }
    if let Some(r) = reply_open {
        app.reply_to = Some(r);
    }
    if let Some((page, rect)) = hovered {
        app.cite_flash = Some((page, rect, std::time::Instant::now()));
    }
    if let Some((page, index)) = go {
        app.show_comment(page, index);
    }
    if let Some((page, index)) = delete {
        app.edit(|d| glyphbind_core::annotations::delete_annotation(d, page, index).map(|_| "Deleted comment".to_string()));
    }
}

/// A one-line text box with a button after it, filling the row exactly: the button is laid out
/// first (from the right) and the box takes what is left. Sizing the box as "the row minus a
/// guess at the button" overflowed by a few points, and the side panel grew every frame.
/// Returns (the box, whether the button was clicked).
pub fn text_and_button(ui: &mut Ui, text: &mut String, hint: &str, button: &str, tip: &str) -> (egui::Response, bool) {
    // One row high: a bare right-to-left layout takes the panel's whole height, centring the
    // box and pushing everything after it out of a short window.
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let clicked = ui.button(button).on_hover_text(tip).clicked();
        let resp = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(ui.available_width()));
        (resp, clicked)
    })
    .inner
}

fn search_tab(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    let (resp, clicked) = text_and_button(ui, &mut app.search_query, "Search text…", "🔍", "Search");
    if app.focus_search {
        resp.request_focus();
        app.focus_search = false;
    }
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if clicked || enter {
        app.search_or_next(ctx);
        if enter && !crate::ui::touch() {
            super::topbar::keep_typing(app, &resp);
        }
    }
    ui.horizontal_wrapped(|ui| {
        let o = &mut app.search_opts;
        ui.checkbox(&mut o.whole_words, "Whole words");
        ui.checkbox(&mut o.match_case, "Match case");
        ui.checkbox(&mut o.bookmarks, "Bookmarks");
        ui.checkbox(&mut o.comments, "Comments");
        ui.checkbox(&mut o.attachments, "Attachments").on_hover_text("Also search attached PDFs and text files");
    });
    if !cfg!(mobile) && crate::ui::small(ui, "📁 Search a folder of PDFs…").on_hover_text("Search a folder of PDFs").clicked() && !app.search_query.trim().is_empty() {
        if let Some(dir) = crate::dialog::FileDialog::new().set_title("Folder to search").pick_folder() {
            let q = app.search_query.clone();
            app.folder_hits.clear();
            app.folder_searched = None;
            app.spawn_job(ctx, "Searching the folder", move || {
                let (hits, n) = glyphbind_core::inspect::search_folder(&dir, &q, 500);
                crate::state::JobResult::Folder(hits, n)
            });
        }
    }
    if let Some(n) = app.folder_searched {
        hint(ui, app, &format!("{} match(es) in {n} file(s)", app.folder_hits.len()));
        let mut open = None;
        ScrollArea::vertical().id_salt("folder_hits").max_height(260.0).show(ui, |ui| {
            for h in &app.folder_hits {
                let resp = egui::Frame::group(ui.style()).corner_radius(8.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("{} · p.{}", h.file.file_name().unwrap_or_default().to_string_lossy(), h.page)).small().strong());
                    ui.label(RichText::new(&h.snippet).small());
                });
                if resp.response.interact(Sense::click()).clicked() {
                    open = Some((h.file.clone(), h.page));
                }
            }
        });
        if let Some((file, page)) = open {
            let same = app.session.as_ref().and_then(|s| s.path.clone()).is_some_and(|p| p == file);
            if !same {
                crate::actions::request(app, ui.ctx(), crate::state::Pending::OpenPath(file));
            }
            if app.page_count() >= page {
                app.select_page(page);
            }
        }
        ui.separator();
    }
    ui.separator();
    if !app.search_done {
        if !app.jobs.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Searching…");
            });
        } else {
            hint(ui, app, "Searches the text layer of every page (scanned pages need OCR first).");
        }
        return;
    }
    hint(ui, app, &format!("{} result(s)", app.search_hits.len()));
    let mut go = None;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (i, h) in app.search_hits.iter().enumerate() {
            let here = app.search_at == Some(i);
            let mut frame = egui::Frame::group(ui.style()).corner_radius(8.0);
            if here {
                frame = frame.fill(ui.visuals().selection.bg_fill);
            }
            let resp = frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("Page {}", h.page)).small().strong());
                ui.label(RichText::new(&h.snippet).small());
            });
            if resp.response.interact(Sense::click()).clicked() {
                go = Some(i);
            }
            // Gone to with Enter or F3: its line stays in sight.
            let seen = egui::Id::unique("search_hit_seen");
            if here && ui.data(|d| d.get_temp(seen)) != Some((app.doc_serial, i)) {
                ui.data_mut(|d| d.insert_temp(seen, (app.doc_serial, i)));
                resp.response.scroll_to_me(None);
            }
        }
    });
    if let Some(i) = go {
        app.show_hit(i);
        app.tool = if app.tool == Tool::Organize { Tool::View } else { app.tool };
    }
}

const PHONE_PAGES: &str = "phone_page_panel";

/// Narrow screens: is the page panel (pages, bookmarks, search results…) open over the page?
pub fn phone_pages(ctx: &Context) -> bool {
    super::compact(ctx) && ctx.data(|d| d.get_temp(Id::unique(PHONE_PAGES))).unwrap_or(false)
}

pub fn set_phone_pages(ctx: &Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::unique(PHONE_PAGES), open));
}

pub fn show(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    if super::compact(ctx) {
        // No room beside the page: the panel covers it while open, and closes when a page is
        // chosen in it.
        if !phone_pages(ctx) {
            return;
        }
        let page = app.selected_page;
        egui::Panel::left("page_sidebar_phone").exact_size(ctx.content_rect().width()).resizable(false).show(root, |ui| panel(ui, ctx, app));
        if app.selected_page != page || !app.show_left {
            app.show_left = true;
            set_phone_pages(ctx, false);
        }
        return;
    }
    // (Organize shows the pages in the middle instead.)
    if app.tool == Tool::Organize {
        return;
    }
    make_room(ctx, app);
    // Collapsed: a thin strip on the left edge with a button to open the panel again.
    if !app.show_left {
        egui::Panel::left("page_sidebar_collapsed").exact_size(if super::touch() { 60.0 } else { 26.0 }).resizable(false).show(root, |ui| {
            ui.add_space(6.0);
            if super::close_button(ui, "»", "Show the page panel (thumbnails, bookmarks, comments, search)") {
                app.show_left = true;
            }
        });
        return;
    }
    // At most 40 % of the window: whatever is in it, the page stays in view.
    // (On a touch screen its tabs and the button to close it are wider.)
    let min_w = if super::touch() { 330.0 } else { CELL_W + 24.0 };
    let max_w = (ctx.content_rect().width() * 0.4).max(min_w);
    egui::Panel::left("page_sidebar").resizable(true).default_size(min_w + 16.0).min_size(min_w).max_size(max_w).show(root, |ui| panel(ui, ctx, app));
}

/// An upright tablet has no room for this panel, a tool's and the page (it shrank to a sliver):
/// the panel closes when a tool opens, and is back after it. It can still be opened by hand.
fn make_room(ctx: &Context, app: &mut GlyphbindApp) {
    let id = egui::Id::unique("panel_closed_for_a_tool");
    let (mut last, mut closed): (Tool, bool) = ctx.data(|d| d.get_temp(id)).unwrap_or((Tool::View, false));
    if last == app.tool {
        return;
    }
    if last == Tool::View && app.show_left && super::touch() && ctx.content_rect().width() < 1100.0 {
        app.show_left = false;
        closed = true;
    } else if app.tool == Tool::View && closed {
        app.show_left = true;
        closed = false;
    }
    last = app.tool;
    ctx.data_mut(|d| d.insert_temp(id, (last, closed)));
}

/// The page panel's tabs and the chosen tab.
fn panel(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    ui.add_space(4.0);
    // The way out first, at the right edge: the tabs take the room that is left. After the tabs,
    // which are wider on a touch screen, it had almost none and could not be seen or tapped.
    let row = vec2(ui.available_width(), ui.spacing().interact_size.y.max(28.0));
    ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if super::close_button(ui, if super::compact(ctx) { "×" } else { "«" }, "Collapse the page panel") {
            app.show_left = false;
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        // (Close together, or the last tab lies over the button in the narrowest panel.)
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding.x = if super::touch() { 10.0 } else { 6.0 };
        for (tab, icon, tip) in [
            (LeftTab::Pages, "🗐", "Pages"),
            (LeftTab::Bookmarks, "🔖", "Bookmarks"),
            (LeftTab::Attachments, "📎", "Attachments"),
            (LeftTab::Layers, "▣", "Layers"),
            (LeftTab::Comments, "💬", "Comments"),
            (LeftTab::Search, "🔍", "Search"),
        ] {
            let text = RichText::new(icon).size(16.0);
            if ui.selectable_label(app.left_tab == tab, text).on_hover_text(tip).clicked() {
                app.left_tab = tab;
            }
        }
        });
    });
    ui.separator();
    match app.left_tab {
        LeftTab::Pages => pages_tab(ui, ctx, app),
        LeftTab::Bookmarks => bookmarks_tab(ui, app),
        LeftTab::Attachments => attachments_tab(ui, app),
        LeftTab::Layers => layers_tab(ui, app),
        LeftTab::Comments => {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| comments_list(ui, app));
        }
        LeftTab::Search => search_tab(ui, ctx, app),
    }
}

/// Layers (optional content): show or hide each, or flatten them.
fn layers_tab(ui: &mut Ui, app: &mut GlyphbindApp) {
    let layers = app.session.as_ref().map(|s| glyphbind_core::layers::list_layers(&s.document)).unwrap_or_default();
    if layers.is_empty() {
        hint(ui, app, "This document has no layers.");
        return;
    }
    hint(ui, app, "Untick a layer to hide it (saved as how the document opens).");
    let mut toggle = None;
    for l in &layers {
        let mut on = l.visible;
        let label = if l.locked { format!("{} 🔒", l.name) } else { l.name.clone() };
        if ui.add_enabled(!l.locked, egui::Checkbox::new(&mut on, label)).changed() {
            toggle = Some((l.id, on, l.name.clone()));
        }
    }
    if let Some((id, on, name)) = toggle {
        app.edit(|d| glyphbind_core::layers::set_layer_visible(d, id, on).map(|_| format!("{} layer \"{name}\"", if on { "Showing" } else { "Hiding" })));
    }
    ui.separator();
    if ui.button("Flatten layers").on_hover_text("Keeps what is shown as ordinary content and removes hidden layers' content").clicked() {
        app.edit(|d| glyphbind_core::layers::flatten_layers(d).map(|n| format!("Layers flattened; {n} hidden item(s) removed")));
    }
}

/// Right-click menu on a page thumbnail (as in Acrobat's Page Thumbnails panel): acts on the
/// selected pages, or the page clicked.
fn thumb_menu(ui: &mut Ui, app: &mut GlyphbindApp, info: &PageSummary) {
    use glyphbind_core::pages;
    let targets = app.target_pages();
    let k = targets.len();
    let cur = app.selected_page;
    let (first, last) = (*targets.first().unwrap_or(&cur), *targets.last().unwrap_or(&cur));
    let all = k >= app.page_count() as usize;
    let mut close = false;
    ui.menu_button("Insert pages", |ui| {
        if ui.button("From file…").clicked() {
            super::tools::pick_pdf(app, "Insert pages after this page", move |app, other| {
                app.edit(|d| pages::insert_document(d, other, last).map(|n| format!("Inserted {n} page(s) after page {last}")));
            });
            close = true;
        }
        let paste = ui.add_enabled(app.page_clipboard.is_some(), egui::Button::new("From clipboard"));
        if paste.clicked() {
            paste_pages(app, last);
            close = true;
        }
        let (w, h) = (info.width_pt, info.height_pt);
        if ui.button("A blank page").clicked() {
            app.edit(|d| pages::insert_blank_page(d, last, w, h).map(|_| format!("Inserted a blank page after page {last}")));
            close = true;
        }
    });
    if ui.button("Extract pages…").clicked() {
        if let Some(s) = &app.session {
            match pages::extract_pages(&s.document, &targets) {
                Ok(doc) => {
                    let name = format!("{}_pages.pdf", crate::actions::stem(app));
                    crate::actions::save_new_document(app, doc, &name);
                }
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        }
        close = true;
    }
    if ui.button("Replace pages…").clicked() {
        super::tools::pick_pdf(app, "Replace the selected pages with", move |app, other| {
            app.edit(|d| pages::replace_pages(d, first, last, other).map(|n| format!("Replaced pages {first}-{last} with {n} page(s)")));
            app.selection.clear();
        });
        close = true;
    }
    if ui.add_enabled(!all, egui::Button::new("Delete pages").shortcut_text("Del")).clicked() {
        super::tools::delete_selected(app);
        close = true;
    }
    ui.separator();
    if ui.button("Crop pages…").clicked() {
        app.tool = Tool::Edit;
        close = true;
    }
    ui.menu_button("Rotate pages", |ui| {
        for (label, deg) in [("Clockwise", 90), ("Anticlockwise", -90), ("180°", 180)] {
            if ui.button(label).clicked() {
                let p = targets.clone();
                app.edit(|d| pages::rotate_pages(d, &p, deg).map(|_| format!("Rotated {} page(s)", p.len())));
                close = true;
            }
        }
    });
    if ui.button("Page transitions…").clicked() {
        app.tool = Tool::Organize;
        close = true;
    }
    ui.separator();
    if ui.add_enabled(!all, egui::Button::new("Cut")).clicked() {
        copy_pages(app, &targets);
        super::tools::delete_selected(app);
        close = true;
    }
    if ui.button("Copy").clicked() {
        copy_pages(app, &targets);
        close = true;
    }
    if ui.add_enabled(app.page_clipboard.is_some(), egui::Button::new("Paste")).on_hover_text("After this page").clicked() {
        paste_pages(app, last);
        close = true;
    }
    ui.separator();
    if ui.button("Page labels…").clicked() {
        app.tool = Tool::Organize;
        close = true;
    }
    if ui.button("Print pages…").clicked() {
        if let Some(doc) = app.session.as_ref().and_then(|s| pages::extract_pages(&s.document, &targets).ok()) {
            crate::actions::print_document(app, doc, &format!("{k} page(s)"));
        }
        close = true;
    }
    ui.separator();
    if ui.button("Page properties…").clicked() {
        app.status_message = format!("Page {} · {:.0} × {:.0} pt ({:.0} × {:.0} mm) · rotated {}°", info.page_number, info.width_pt, info.height_pt, info.width_pt / 72.0 * 25.4, info.height_pt / 72.0 * 25.4, info.rotation);
        close = true;
    }
    if close {
        ui.close();
    }
}

fn copy_pages(app: &mut GlyphbindApp, pages: &[u32]) {
    let Some(s) = &app.session else { return };
    match glyphbind_core::pages::extract_pages(&s.document, pages) {
        Ok(doc) => {
            app.page_clipboard = Some(doc);
            app.status_message = format!("{} page(s) ready to paste", pages.len());
        }
        Err(e) => app.status_message = format!("⚠ {e}"),
    }
}

fn paste_pages(app: &mut GlyphbindApp, after: u32) {
    let Some(doc) = app.page_clipboard.clone() else { return };
    app.edit(|d| glyphbind_core::pages::insert_document(d, doc, after).map(|n| format!("Pasted {n} page(s) after page {after}")));
}
