//! Central area: welcome screen, page viewer (with click-to-place tools) and the
//! Organize grid. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{vec2, CentralPanel, Context, CursorIcon, RichText, ScrollArea, Sense, Stroke, Ui};

use super::sidebar::{thumb_cell, LABEL_H, PAD, THUMB_H, THUMB_W};
use crate::actions;
use crate::state::{GlyphbindApp, Pending, Tool, ViewMode};
use crate::theme;

pub fn show(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    // Under a phone's page panel the page is not laid out: with no width left for it, it shrank
    // and another page became the current one.
    if app.session.is_some() && root.available_rect_before_wrap().width() < 60.0 {
        return;
    }
    let frame = egui::Frame::central_panel(&ctx.global_style()).fill(theme::canvas(app.dark)).inner_margin(0.0);
    CentralPanel::default().frame(frame).show(root, |ui| {
        tab_bar(ui, ctx, app);
        if app.overview.is_none() {
            welcome(ui, ctx, app);
        } else if app.tool == Tool::Organize {
            organize_grid(ui, ctx, app);
        } else if app.view_mode == ViewMode::Text {
            reflow_view(ui, app);
        } else if matches!(app.view_mode, ViewMode::Continuous | ViewMode::TwoPage) {
            // Page tools work here too: swapping to the single page moved the page under the pointer.
            let cols = if app.view_mode == ViewMode::TwoPage { 2 } else { 1 };
            super::viewer::continuous(ui, app, cols);
        } else {
            super::viewer::single(ui, app);
        }
    });
}

fn card(ui: &mut Ui, app: &GlyphbindApp, icon: &str, title: &str, sub: &str) -> bool {
    card_sized(ui, app, icon, title, sub, vec2(210.0, 130.0))
}

fn card_sized(ui: &mut Ui, app: &GlyphbindApp, icon: &str, title: &str, sub: &str, size: egui::Vec2) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_text(title);
    let accent = theme::accent(app.dark);
    let hovered = resp.hovered();
    let painter = ui.painter();
    painter.rect(
        rect,
        12.0,
        ui.visuals().window_fill,
        Stroke::new(if hovered { 2.0_f32 } else { 1.0 }, if hovered { accent } else { ui.visuals().window_stroke.color }),
        egui::StrokeKind::Middle,
    );
    // A flat card (phones) has its icon beside the text, a tall one above it.
    let [at, name, hint] = if size.y < 100.0 { [vec2(20.0, size.y / 2.0), vec2(66.0, size.y / 2.0 - 11.0), vec2(66.0, size.y / 2.0 + 12.0)] } else { [vec2(20.0, 34.0), vec2(20.0, 78.0), vec2(20.0, 102.0)] };
    painter.text(rect.left_top() + at, egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(28.0), accent);
    painter.text(rect.left_top() + name, egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(16.0), ui.visuals().text_color());
    painter.text(rect.left_top() + hint, egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(12.0), theme::muted(app.dark));
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// A row centred in the available width: laid out once to measure it (remembered from the
/// previous frame under `id`), then indented by half the space left over.
fn centered_row(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    let key = egui::Id::unique(("centered_row", id));
    let width: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(0.0);
    let avail = ui.available_width();
    let r = ui.horizontal(|ui| {
        ui.add_space(((avail - width) / 2.0).max(0.0));
        let inner = ui.horizontal(|ui| add(ui));
        inner.response.rect.width()
    });
    if (r.inner - width).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, r.inner));
        ui.ctx().request_repaint();
    }
}

/// The start page's settings.
fn set_up(ui: &mut Ui, app: &mut GlyphbindApp, width: f32, narrow: bool) {
    // Set-up in one line: workspace, offline mode, the manual, saved sessions.
    ui.add_space(22.0);
    if narrow || ui.available_width() < 800.0 {
        // One line: the label and a drop-down (wrapped chips did not line up).
        ui.allocate_ui_with_layout(vec2(width, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(width);
            ui.label("Workspace");
            let current = app.settings.workspace.clone().unwrap_or_else(|| "Everything".into());
            egui::ComboBox::from_id_salt("workspace_phone").width(ui.available_width() - 4.0).selected_text(current.clone()).show_ui(ui, |ui| {
                for (name, what, _) in crate::state::WORKSPACES {
                    if ui.selectable_label(current == name, format!("{name}  ·  {what}")).clicked() {
                        app.settings.workspace = (name != "Everything").then(|| name.to_string());
                        app.settings.save();
                    }
                }
            });
        });
    } else { centered_row(ui, "workspace", |ui| {
        ui.label("Workspace");
        let current = app.settings.workspace.clone().unwrap_or_else(|| "Everything".into());
        for (name, what, _) in crate::state::WORKSPACES {
            if ui.selectable_label(current == name, name).on_hover_text(what).clicked() {
                app.settings.workspace = (name != "Everything").then(|| name.to_string());
                app.settings.save();
            }
        }
    }); }
    ui.add_space(4.0);
    centered_row(ui, "setup", |ui| {
        let mut off = app.settings.offline;
        if ui.checkbox(&mut off, "Offline mode").on_hover_text("No internet connections at all (Crossref, timestamps, revocation checks, web pages)").changed() {
            app.settings.offline = off;
            glyphbind_core::net::set_offline(off);
            app.settings.save();
        }
        if ui.button("📖 User manual").clicked() {
            actions::open_manual(app);
        }
        let sessions = app.settings.sessions.clone();
        for (name, tabs) in sessions.iter().take(3) {
            if ui.button(format!("📁 {name}")).on_hover_text("Reopen this reading session").clicked() {
                let missing = app.restore_session(tabs);
                if !missing.is_empty() {
                    app.status_message = format!("⚠ Not found: {}", missing.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
                }
            }
        }
    });
}

/// The start page's list of files opened before.
fn recent_files(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp, width: f32) {
    if !app.settings.recent.is_empty() {
        ui.add_space(30.0);
        let col = width.min(ui.available_width());
        // Heading, and (as in Acrobat) the ticked files opened together.
        let ticked = super::topbar::recent_selection(ctx).len();
        ui.label(RichText::new("Recent files").strong());
        ui.allocate_ui_with_layout(vec2(col, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(col);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ticked > 0 {
                    if ui.button(RichText::new(format!("Open {ticked} ticked")).strong()).on_hover_text("Each opens in its own tab").clicked() {
                        super::topbar::open_recent_selection(ctx, app);
                    }
                    if crate::ui::small(ui, "Clear ticks").clicked() {
                        super::topbar::set_recent_selection(ctx, Vec::new());
                    }
                }
                let n = app.settings.recent.len();
                if ui.link(if n > 8 { format!("All {n}…") } else { "Choose several…".into() }).on_hover_text("Every recent file, with tick boxes to open several together").clicked() {
                    super::topbar::open_recent_window(ctx);
                }
            });
        });
        ui.add_space(6.0);
        let mut open = None;
        let mut forget = None;
        let mut tick = None;
        // A fixed-width column, centred like the cards above; long names are cut
        // short (the full path is in the tooltip) so they cannot widen it.
        ui.allocate_ui_with_layout(vec2(col, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(col);
            egui::Frame::NONE.fill(ui.visuals().faint_bg_color).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                let inner = col - 20.0;
                ui.set_width(inner);
                let sel = super::topbar::recent_selection(ctx);
                for (i, r) in app.settings.recent.iter().take(8).enumerate() {
                    ui.allocate_ui_with_layout(vec2(inner, 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::ui::small(ui, "×").on_hover_text("Remove from recent files").clicked() {
                            forget = Some(r.path.clone());
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            // (A phone's line has room for the name; "Choose several…" has the ticks.)
                            let mut on = sel.contains(&r.path);
                            if !super::touch() && ui.checkbox(&mut on, "").on_hover_text("Tick several to open them together (Shift-click ticks a run)").clicked() {
                                tick = Some((i, on));
                            }
                            ui.label("📄");
                            let name = actions::display_name(&r.path);
                            let most = ((inner - 150.0) / 9.0).clamp(16.0, 58.0) as usize;
                            let shown: String = if name.chars().count() > most { format!("{}…", name.chars().take(most - 1).collect::<String>()) } else { name };
                            let link = egui::Label::new(RichText::new(shown).strong().color(ui.visuals().hyperlink_color)).sense(Sense::click());
                            let resp = ui.add(link).on_hover_text(r.path.display().to_string());
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                open = Some(r.path.clone());
                            }
                            let folder = r.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                            ui.add(egui::Label::new(RichText::new(if super::touch() { format!("page {}", r.page) } else { format!("page {} · {folder}", r.page) }).small().color(theme::muted(app.dark))).truncate());
                        });
                    });
                }
            });
        });
        if let Some((i, on)) = tick {
            super::topbar::tick_recent(ctx, app, i, on);
        }
        if let Some(p) = forget {
            app.settings.forget(&p);
            app.settings.save();
        }
        if let Some(p) = open {
            actions::open_recent(app, ctx, p);
        }
    }
}

fn welcome(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            let narrow = super::compact(ctx);
            ui.add_space(if narrow { 24.0 } else { 70.0 });
            ui.add(egui::Image::new(&theme::logo(ctx)).fit_to_exact_size(if narrow { vec2(64.0, 64.0) } else { vec2(84.0, 84.0) }));
            ui.label(RichText::new("Glyphbind").size(if narrow { 24.0 } else { 30.0 }).strong());
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width() - 32.0, 0.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                ui.label(RichText::new("The PDF editor built for research: read, cite, comment, measure and edit, offline.").color(theme::muted(app.dark)));
            });
            ui.add_space(if narrow { 18.0 } else { 30.0 });
            // Narrow screens: one column, as wide as the screen allows.
            let width = if narrow { (ui.available_width() - 24.0).max(240.0) } else { 3.0 * 210.0 + 2.0 * 16.0 };
            let open_hint = if cfg!(mobile) { if cfg!(target_os = "ios") { "From Files or iCloud Drive".into() } else { "From this device or Drive".into() } } else { super::keys("Ctrl+O, or drop a file here") };
            let cards = [("📂", "Open a PDF", &*open_hint, Pending::Open), ("🗐", "Combine files", "Merge several PDFs into one", Pending::Merge), ("📄", "New blank PDF", "Start from an empty page", Pending::New)];
            if narrow {
                for (icon, title, sub, p) in cards {
                    if card_sized(ui, app, icon, title, sub, vec2(width, 72.0)) {
                        actions::request(app, ctx, p);
                    }
                    ui.add_space(4.0);
                }
                if cfg!(any(mobile, feature = "demo")) && card_sized(ui, app, "📷", "Scan with the camera", "Paper into a searchable PDF", vec2(width, 72.0)) {
                    actions::scan(app, ctx, false);
                }
            } else {
                ui.allocate_ui(vec2(width, 130.0), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        for (icon, title, sub, p) in cards {
                            if card(ui, app, icon, title, sub) {
                                actions::request(app, ctx, p);
                            }
                        }
                    });
                });
            }
            // A phone shows the files read last first: they are what most visits are for.
            if narrow {
                recent_files(ui, ctx, app, width);
                set_up(ui, app, width, narrow);
            } else {
                set_up(ui, app, width, narrow);
                recent_files(ui, ctx, app, width);
            }
            ui.add_space(36.0);
            ui.label(RichText::new("What you can do").strong());
            ui.add_space(6.0);
            // Left-aligned in the same centred column as the recent files.
            let col = width.min(ui.available_width());
            ui.allocate_ui_with_layout(vec2(col, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(col);
                if narrow {
                    // One column: the tool's name, its description under it.
                    for tool in Tool::ALL[1..].iter().filter(|t| t.here()) {
                        ui.label(RichText::new(format!("{}  {}", tool.icon(), tool.label())).strong());
                        ui.add(egui::Label::new(RichText::new(tool.hint()).color(theme::muted(app.dark))).wrap());
                        ui.add_space(6.0);
                    }
                } else {
                    egui::Grid::new("what_you_can_do").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
                        for tool in Tool::ALL[1..].iter().filter(|t| t.here()) {
                            ui.label(RichText::new(format!("{}  {}", tool.icon(), tool.label())).strong());
                            ui.add(egui::Label::new(RichText::new(tool.hint()).color(theme::muted(app.dark))).wrap());
                            ui.end_row();
                        }
                    });
                }
            });
            ui.add_space(30.0);
        });
    });
}

fn organize_grid(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    let Some(overview) = app.overview.clone() else { return };
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
        let help = if super::touch() { "Tap pages to select them · hold one for more · double-tap to open" } else { "Click to select · Ctrl/Shift-click for several · drag to reorder · double-click to open · Del deletes" };
        let help = RichText::new(help).small().color(theme::muted(app.dark));
        // Narrow screens: under the page count, wrapped (it ran off the side and took the grid's
        // last column with it).
        let narrow = super::compact(ctx);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} pages", overview.page_count)).strong());
            if !narrow {
                ui.label(help.clone());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Slider::new(&mut app.grid_scale, 0.45..=1.6).show_value(false).text("Size")).on_hover_text("Smaller thumbnails show more pages at once (Ctrl + mouse wheel also works)");
            });
        });
        if narrow {
            ui.add(egui::Label::new(help).wrap());
        }
    });
    // Ctrl + wheel over the grid resizes the thumbnails.
    if ui.rect_contains_pointer(ui.max_rect()) {
        let (zoom, wheel) = ui.input(|i| (i.modifiers.command, i.zoom_delta()));
        if zoom && wheel != 0.0 {
            app.grid_scale = (app.grid_scale * if wheel > 0.0 { 1.1 } else { 1.0 / 1.1 }).clamp(0.45, 1.6);
        }
    }
    app.thumbs.poll(ctx);
    let s = app.grid_scale;
    let cell = vec2(THUMB_W * s + 2.0 * PAD, PAD + THUMB_H * s + LABEL_H);
    let cols = ((ui.available_width() - 24.0) / cell.x).floor().max(1.0) as usize;
    let rows = overview.pages.len().div_ceil(cols);
    ScrollArea::vertical().id_salt("organize").auto_shrink(false).show_rows(ui, cell.y, rows, |ui, range| {
        for row in range {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                for info in overview.pages.iter().skip(row * cols).take(cols) {
                    thumb_cell(ui, app, info, cell, false);
                }
            });
        }
    });
}


/// At most this many tabs are shown at once (as in Acrobat); arrows move along the rest.
pub(crate) const TABS_SHOWN: usize = 14;
const TAB_MIN_W: f32 = 80.0;
const TAB_MAX_W: f32 = 220.0;
const TAB_ARROWS_W: f32 = 80.0;

/// Open documents as tabs (shown when more than one is open).
fn tab_bar(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    if app.tabs.len() < 2 {
        return;
    }
    let mut switch = None;
    let mut close = None;
    let mut dropped = None;
    egui::Frame::NONE.fill(ui.visuals().panel_fill).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // As in Acrobat: tabs share the width (narrower as more open, names cut short), up to
        // 14 at a time; past that, arrows move along them.
        let n = app.tabs.len();
        let gap = ui.spacing().item_spacing.x;
        let avail = ui.available_width();
        let fits = |w: f32| (((w + gap) / (TAB_MIN_W + gap)) as usize).clamp(1, TABS_SHOWN);
        let overflow = n > fits(avail);
        let shown = if overflow { fits(avail - TAB_ARROWS_W) } else { n };
        let room = if overflow { avail - TAB_ARROWS_W } else { avail };
        // The current tab is wider by its × button, so its name is not the one cut shortest.
        let close_w = 24.0;
        let tab_w = ((room - gap * (shown as f32 - 1.0) - close_w) / shown as f32).min(TAB_MAX_W);
        // First tab shown: kept while the arrows move it, brought round to the active tab when
        // that changes or the window's width does.
        let id = egui::Id::unique("tab_first");
        let (mut first, seen, seen_shown) = ctx.data(|d| d.get_temp::<(usize, usize, usize)>(id)).unwrap_or((0, usize::MAX, 0));
        if seen != app.active_tab || seen_shown != shown {
            if app.active_tab < first {
                first = app.active_tab;
            } else if app.active_tab >= first + shown {
                first = app.active_tab + 1 - shown;
            }
        }
        first = first.min(n - shown);
        ui.horizontal(|ui| {
            let h = ui.spacing().interact_size.y;
            for i in first..first + shown {
                let active = i == app.active_tab;
                let (name, dirty, path) = match &app.tabs[i] {
                    Some(t) => (t.name(), t.session.dirty, t.session.path.clone()),
                    None => (app.file_name(), app.is_dirty(), app.session.as_ref().and_then(|s| s.path.clone())),
                };
                let tip = path.map(|p| p.display().to_string()).unwrap_or_else(|| "Not saved yet".into());
                let w = if active { tab_w + close_w } else { tab_w };
                ui.allocate_ui_with_layout(egui::vec2(w, h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.set_min_width(w);
                    // As in Acrobat, × only on the current tab (and the one under the pointer),
                    // which leaves the names room.
                    if (active || ui.rect_contains_pointer(ui.max_rect())) && crate::ui::small(ui, "×").on_hover_text(format!("Close {name}")).clicked() {
                        close = Some(i);
                    }
                    // Without ".pdf", as in Acrobat: more of the name fits.
                    let short = name.len().checked_sub(4).filter(|&i| name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(".pdf")).map_or(name.as_str(), |i| &name[..i]);
                    let label = RichText::new(format!("{}{short}", if dirty { "● " } else { "" })).strong();
                    let resp = ui
                        .add_sized([ui.available_width(), h], egui::Button::selectable(active, label).truncate())
                        .on_hover_text(format!("{tip}\n(drop page thumbnails here to copy them to the end of this document)"));
                    if resp.clicked() {
                        switch = Some(i);
                    }
                    // Page thumbnails dragged from the sidebar: copied into this tab.
                    if !active {
                        if resp.dnd_hover_payload::<u32>().is_some() {
                            ui.painter().rect_stroke(resp.rect.expand(2.0), 4.0, egui::Stroke::new(2.0_f32, crate::theme::accent(app.dark)), egui::StrokeKind::Middle);
                        }
                        if let Some(p) = resp.dnd_release_payload::<u32>() {
                            dropped = Some((i, *p));
                        }
                    }
                });
            }
            if overflow {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let hidden_right = n - first - shown;
                    if ui.add_enabled(hidden_right > 0, egui::Button::new("▶")).on_hover_text(format!("{hidden_right} more tab(s) to the right")).clicked() {
                        first += 1;
                    }
                    if ui.add_enabled(first > 0, egui::Button::new("◀")).on_hover_text(format!("{first} more tab(s) to the left")).clicked() {
                        first -= 1;
                    }
                });
            }
        });
        ctx.data_mut(|d| d.insert_temp(id, (first, app.active_tab, shown)));
    });
    if let Some((tab, page)) = dropped {
        let pages = if app.selection.contains(&page) { app.target_pages() } else { vec![page] };
        app.status_message = match app.copy_pages_to_tab(tab, &pages) {
            Ok(m) => m,
            Err(e) => format!("⚠ {e}"),
        };
    }
    if let Some(i) = switch {
        app.switch_tab(i);
    }
    if let Some(i) = close {
        app.switch_tab(i);
        actions::request(app, ctx, crate::state::Pending::Close);
    }
}

/// Reflow: the current page's text as paragraphs that wrap to the window, sized by the
/// zoom, with page buttons. Images and layout are left out.
fn reflow_view(ui: &mut egui::Ui, app: &mut GlyphbindApp) {
    let key = (app.doc_serial, app.edits, app.selected_page);
    if app.reflow.as_ref().map(|r| r.0) != Some(key) {
        let paras = app.session.as_ref().map(|s| glyphbind_core::text::reflow_paragraphs(&s.document, app.selected_page)).unwrap_or_default();
        app.reflow = Some((key, paras));
    }
    let size = (15.0 * app.zoom).clamp(9.0, 40.0);
    let total = app.page_count();
    let mut go = None;
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        if ui.add_enabled(app.selected_page > 1, egui::Button::new("◀ Previous page")).clicked() {
            go = Some(app.selected_page - 1);
        }
        ui.label(format!("Page {} of {total} · reflowed text (images and layout left out)", app.selected_page));
        if ui.add_enabled(app.selected_page < total, egui::Button::new("Next page ▶")).clicked() {
            go = Some(app.selected_page + 1);
        }
        if ui.button("✖ Back to page view").clicked() {
            app.view_mode = crate::state::ViewMode::Continuous;
        }
    });
    ScrollArea::vertical().id_salt(("reflow", app.selected_page)).auto_shrink(false).show(ui, |ui| {
        let width = ui.available_width().min(size * 40.0);
        let side = ((ui.available_width() - width) / 2.0).max(16.0);
        // A centred column (frame margins are whole points up to 127, too small for wide windows).
        ui.add_space(12.0);
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
            ui.set_max_width(width);
            let paras = app.reflow.as_ref().map(|r| r.1.clone()).unwrap_or_default();
            if paras.is_empty() {
                ui.label("No text on this page (a scanned page needs OCR first).");
            }
            for (text, heading) in paras {
                let rich = egui::RichText::new(text).size(if heading { size * 1.3 } else { size });
                ui.add(egui::Label::new(if heading { rich.strong() } else { rich }).wrap());
                ui.add_space(size * 0.6);
            }
            if let Some(p) = (app.selected_page < total).then_some(app.selected_page + 1) {
                if ui.button("Next page ▶").clicked() {
                    go = Some(p);
                }
            }
            ui.add_space(40.0);
            });
        });
    });
    if let Some(p) = go {
        app.select_page(p);
    }
}
