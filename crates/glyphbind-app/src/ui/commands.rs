//! Every action that can be pinned to the toolbar: menu commands, tools in the left
//! rail and the tools inside panels (highlight, note, measure…). Right-click any of
//! them → "Add to toolbar"; pinned buttons can be dragged to reorder.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, Id, Response, Ui};

use crate::actions;
use crate::state::{ClickTool, GlyphbindApp, LeftTab, Pending, Tool, ViewMode};

#[derive(Clone, Debug)]
pub struct Command {
    pub id: String,
    pub icon: &'static str,
    pub label: String,
    pub group: &'static str,
}

fn c(id: &str, icon: &'static str, label: &str, group: &'static str) -> Command {
    Command { id: id.into(), icon, label: label.into(), group }
}

/// Tools inside panels that can be pinned: (tool, icon, name).
pub const CLICK_TOOLS: &[(ClickTool, &str, &str)] = &[
    (ClickTool::SelectText, "🔡", "Select text"),
    (ClickTool::Highlight, "🖊", "Highlight"),
    (ClickTool::Underline, "U", "Underline"),
    (ClickTool::StrikeOut, "S", "Strike out"),
    (ClickTool::Note, "📝", "Sticky note"),
    (ClickTool::FreeText, "🅰", "Text box"),
    (ClickTool::Callout, "💬", "Callout"),
    (ClickTool::Stamp, "✚", "Stamp"),
    (ClickTool::Ink, "✏", "Draw"),
    (ClickTool::Rectangle, "⬜", "Rectangle"),
    (ClickTool::Ellipse, "⭕", "Ellipse"),
    (ClickTool::Line, "⁄", "Line"),
    (ClickTool::Arrow, "➡", "Arrow"),
    (ClickTool::Polygon, "⬟", "Polygon"),
    (ClickTool::PolyLine, "〰", "Polyline"),
    (ClickTool::Cloud, "☁", "Cloud"),
    (ClickTool::Caret, "^", "Insert mark"),
    (ClickTool::AddText, "🔤", "Add text"),
    (ClickTool::Image, "🖼", "Add image"),
    (ClickTool::Link, "🔗", "Add link"),
    (ClickTool::SelectImage, "🖱", "Select image"),
    (ClickTool::Snapshot, "📷", "Snapshot"),
    (ClickTool::EraseInk, "⌫", "Erase drawing"),
    (ClickTool::Redact, "⬛", "Mark for redaction"),
    (ClickTool::Measure, "📏", "Measure length"),
    (ClickTool::MeasureArea, "⬟", "Measure area"),
    (ClickTool::Calibrate, "📐", "Calibrate scale bar"),
    (ClickTool::Sign, "✒", "Draw signature"),
    (ClickTool::TextField, "□", "Text field"),
    (ClickTool::CheckBox, "☑", "Check box"),
];

/// All commands, in menu order.
pub fn all() -> Vec<Command> {
    let mut v = vec![
        c("new", "📄", "New blank PDF", "File"),
        c("open", "📂", "Open", "File"),
        c("combine", "🗐", "Combine files", "File"),
        c("save", "💾", "Save", "File"),
        c("save_as", "🗁", "Save as", "File"),
        c("print", "🖶", "Print", "File"),
        c("email", "✉", "Send by e-mail", "File"),
        c("scan", "📷", if cfg!(mobile) { "Scan with the camera" } else { "Scan a page" }, "File"),
        c("close", "✖", "Close", "File"),
        c("undo", "⟲", "Undo", "Edit"),
        c("redo", "⟳", "Redo", "Edit"),
        c("find", "🔍", "Find", "Edit"),
        c("spelling", "✓", "Check spelling", "Edit"),
        c("words", "🔢", "Word count", "Edit"),
        c("select_all_text", "🔡", "Select all text on the page", "Edit"),
        c("select_all_pages", "⊞", "Select all pages", "Edit"),
        c("zoom_in", "➕", "Zoom in", "View"),
        c("zoom_out", "➖", "Zoom out", "View"),
        c("hand", "✋", "Hand tool (drag the page to move it)", "View"),
        c("actual_size", "1:1", "Actual size", "View"),
        c("fit_page", "⛶", "Fit page", "View"),
        c("fit_width", "↔", "Fit width", "View"),
        c("view_single", "🗋", "Single page", "View"),
        c("view_continuous", "☰", "Continuous scroll", "View"),
        c("view_two", "📖", "Two pages", "View"),
        c("view_text", "📃", "Reflow (text only)", "View"),
        c("first_page", "⏮", "First page", "View"),
        c("prev_page", "⏴", "Previous page", "View"),
        c("next_page", "⏵", "Next page", "View"),
        c("last_page", "⏭", "Last page", "View"),
        c("rotate_left", "↺", "Rotate page left", "View"),
        c("rotate_right", "↻", "Rotate page right", "View"),
        c("night", "🌙", "Night reading", "View"),
        c("read_aloud", "🔊", "Read page aloud", "View"),
        c("side_panel", "▣", "Show or hide side panel", "View"),
        c("theme", "☀", "Light or dark theme", "View"),
        c("export_tables", "📊", "Export tables to Excel, Word or CSV", "Tools"),
        c("export_figures", "🖼", "Export figures with their captions", "Tools"),
        c("export_word", "📄", "Export to Word (.docx)", "Tools"),
        c("export_notes", "📝", "Export highlights and notes to Word", "Tools"),
        c("grain_batch", "🔬", "Grain sizes of a folder of micrographs", "Tools"),
        // Research features inside tool panels: "section:<tool>:<section>[:<name>]".
        c("section:Inspect:reference", "📋", "Cite this paper: citation, BibTeX, RIS from its DOI", "Research"),
        c("section:Inspect:reference:rename", "🏷", "Rename the file to Author_Year_Journal_Title", "Research"),
        c("section:Comment:peer_review", "🎓", "Check references: retracted papers, unknown DOIs", "Research"),
        c("section:Comment:peer_review:manuscript", "📝", "Check the manuscript: captions, abbreviations, units", "Research"),
        c("section:Comment:peer_review:bib", "📚", "Reference list to BibTeX (for Zotero, LaTeX)", "Research"),
        c("section:Comment:response_letter", "✉", "Response to reviewers", "Research"),
        c("section:Measure:", "🔍", "Find the scale bar of a micrograph", "Research"),
        c("section:Measure:grains", "🔬", "Count grains in a micrograph", "Research"),
        c("section:Measure:digitize", "📈", "Digitize a plot: read data and curves", "Research"),
        c("section:Library:", "📚", "Search your library (also by value, e.g. 20-25 GPa), citation map", "Research"),
        c("equation_latex", "∑", "Equation to LaTeX (drag over it; local AI)", "Tools"),
        c("manual", "📖", "User manual", "Help"),
        c("manual_search", "🔎", "Search the user manual", "Help"),
        c("manual_save", "💾", "Save the user manual as PDF", "Help"),
        c("shortcuts", "⌨", "Keyboard shortcuts", "Help"),
    ];
    if cfg!(mobile) {
        // These need folders of files, a keyboard or a program that phones do not have.
        v.retain(|c| !c.id.starts_with("section:Library:") && !["grain_batch", "equation_latex", "shortcuts"].contains(&c.id.as_str()));
    }
    if !super::CAN_SCAN {
        v.retain(|c| c.id != "scan");
    }
    for t in Tool::ALL.into_iter().filter(|t| t.here()) {
        v.push(Command { id: format!("tool:{}", t.label()), icon: t.icon(), label: format!("{} tool", t.label()), group: "Tools" });
    }
    for (t, icon, name) in CLICK_TOOLS {
        v.push(Command { id: format!("click:{t:?}"), icon, label: (*name).to_string(), group: "Page tools" });
    }
    v
}

pub fn by_id(id: &str) -> Option<Command> {
    all().into_iter().find(|c| c.id == id)
}

/// The command a menu entry stands for, matched by its text ("💾  Save" → save).
pub fn by_menu_text(text: &str) -> Option<Command> {
    let name = crate::ui::hover_name(text);
    let name = name.trim_end_matches('…').trim();
    all().into_iter().find(|c| c.label.eq_ignore_ascii_case(name))
}

pub fn click_tool_id(tool: ClickTool) -> String {
    format!("click:{tool:?}")
}

const PIN_REQUEST: &str = "glyphbind_pin_request";

/// Adds "Add to toolbar" to the right-click menu of a menu entry, tool or button.
pub fn pin_menu(resp: &Response, id: &str) {
    let id = id.to_string();
    resp.context_menu(|ui| {
        if ui.button("📌  Add to toolbar").clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(Id::unique(PIN_REQUEST), id.clone()));
            ui.close();
        }
        if ui.button("🛠  Customize toolbar…").clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(Id::unique(PIN_REQUEST), "#customize".to_string()));
            ui.close();
        }
    });
}

/// Applies an "Add to toolbar" chosen in a right-click menu this frame.
pub fn take_pin_request(ctx: &Context, app: &mut GlyphbindApp) {
    let Some(id) = ctx.data_mut(|d| d.remove_temp::<String>(Id::unique(PIN_REQUEST))) else { return };
    if id == "#customize" {
        app.show_customize = true;
        return;
    }
    if !app.settings.toolbar.contains(&id) {
        let name = by_id(&id).map(|c| c.label).unwrap_or_else(|| id.clone());
        app.settings.toolbar.push(id);
        app.settings.save();
        app.status_message = format!("Added \"{name}\" to the toolbar (drag it to move, right-click to remove).");
    }
}

/// Runs a command.
pub fn run(ctx: &Context, app: &mut GlyphbindApp, id: &str) {
    let has = app.session.is_some();
    if let Some(tool) = id.strip_prefix("tool:") {
        if let Some(t) = Tool::ALL.into_iter().find(|t| t.label() == tool) {
            if has {
                app.tool = t;
                app.click_tool = ClickTool::None;
            }
        }
        return;
    }
    if let Some(rest) = id.strip_prefix("section:") {
        let mut parts = rest.split(':');
        let (tool, key) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if let (true, Some(t)) = (has, Tool::ALL.into_iter().find(|t| t.label() == tool)) {
            app.tool = t;
            app.click_tool = ClickTool::None;
            app.open_section = (!key.is_empty()).then(|| key.to_string());
        }
        return;
    }
    if let Some(name) = id.strip_prefix("click:") {
        if let Some((t, _, _)) = CLICK_TOOLS.iter().find(|(t, _, _)| format!("{t:?}") == name) {
            if has {
                app.click_tool = if app.click_tool == *t { ClickTool::None } else { *t };
                if matches!(t, ClickTool::Measure | ClickTool::MeasureArea | ClickTool::Calibrate) {
                    app.tool = Tool::Measure;
                }
            }
        }
        return;
    }
    if let Some(page) = id.strip_prefix("manual_page:").and_then(|p| p.parse().ok()) {
        crate::manual::open_at(app, ctx, page, None);
        return;
    }
    let n = app.page_count();
    match id {
        "manual" => actions::open_manual(app),
        "manual_search" => app.manual_search = Some(String::new()),
        "manual_save" => crate::manual::save_copy(app),
        "shortcuts" => app.show_shortcuts = true,
        "new" => actions::request(app, ctx, Pending::New),
        "open" => actions::request(app, ctx, Pending::Open),
        "combine" => actions::request(app, ctx, Pending::Merge),
        "save" if has => {
            actions::save(app);
        }
        "save_as" if has => {
            actions::save_as(app);
        }
        "print" if has => actions::print(app, ctx),
        "email" if has => actions::send_by_email(app, ctx),
        "close" if has => actions::request(app, ctx, Pending::Close),
        "undo" => app.undo(),
        "redo" => app.redo(),
        "spelling" if has => {
            app.tool = crate::state::Tool::Comment;
            app.spell_open = true;
        }
        "find" if has => {
            app.left_tab = LeftTab::Search;
            app.show_left = true;
            app.focus_search = true;
        }
        "scan" => actions::scan(app, ctx, has),
        #[cfg(target_os = "ios")]
        "share" if has => actions::share(app),
        "words" if has => app.show_words = true,
        "select_all_text" if has => app.select_all_text(app.selected_page),
        "select_all_pages" if has => {
            app.selection = (1..=n).collect();
            app.tool = Tool::Organize;
        }
        "zoom_in" => crate::ui::zoom_by(app, crate::ui::ZOOM_STEP),
        "zoom_out" => crate::ui::zoom_by(app, 1.0 / crate::ui::ZOOM_STEP),
        "hand" => app.click_tool = if app.click_tool == crate::state::ClickTool::Hand { crate::state::ClickTool::None } else { crate::state::ClickTool::Hand },
        "actual_size" => {
            app.fit_width = false;
            app.fit_page = false;
            app.zoom = 1.0;
        }
        "fit_page" => {
            app.fit_width = false;
            app.fit_page = true;
        }
        "fit_width" => {
            app.fit_page = false;
            app.fit_width = true;
        }
        "view_single" => app.view_mode = ViewMode::Rendered,
        // Choosing the view that is already on (a pinned button clicked again) goes back to
        // continuous scrolling, or from continuous to single pages.
        "view_continuous" | "view_two" | "view_text" => {
            let mode = match id {
                "view_continuous" => ViewMode::Continuous,
                "view_two" => ViewMode::TwoPage,
                _ => ViewMode::Text,
            };
            app.view_mode = match (app.view_mode == mode, mode) {
                (false, _) => mode,
                (true, ViewMode::Continuous) => ViewMode::Rendered,
                (true, _) => ViewMode::Continuous,
            };
        }
        "first_page" if has => app.select_page(1),
        "prev_page" if has => app.turn_page(-1),
        "next_page" if has => app.turn_page(1),
        "last_page" if has => app.select_page(n.max(1)),
        "rotate_left" | "rotate_right" if has => {
            let p = app.target_pages();
            let deg = if id == "rotate_left" { -90 } else { 90 };
            app.edit(|d| glyphbind_core::pages::rotate_pages(d, &p, deg).map(|_| format!("Rotated {} page(s)", p.len())));
        }
        "night" => {
            let night = !crate::render_worker::NIGHT.load(std::sync::atomic::Ordering::Relaxed);
            crate::render_worker::NIGHT.store(night, std::sync::atomic::Ordering::Relaxed);
            app.page_view.clear();
            app.strip.reset();
            app.settings.night = night;
            app.settings.save();
        }
        "read_aloud" if has => actions::toggle_read_aloud(app),
        "export_tables" => super::tables::open(ctx, app),
        "export_figures" => super::tools::export_figures(ctx, app),
        "export_word" => super::tools::export_doc(ctx, app, "docx"),
        "export_notes" => super::tools::export_notes(app, "docx"),
        "grain_batch" => app.grain_batch.open = true,
        "equation_latex" => crate::ui::more::start_equation(app),
        "side_panel" => app.show_left = !app.show_left,
        "theme" => app.dark = !app.dark,
        _ => {}
    }
}

/// Whether a pinned command is "on" (for highlighting its button).
pub fn is_active(app: &GlyphbindApp, id: &str) -> bool {
    if let Some(name) = id.strip_prefix("click:") {
        return format!("{:?}", app.click_tool) == name;
    }
    if let Some(tool) = id.strip_prefix("tool:") {
        return app.tool.label() == tool;
    }
    match id {
        "night" => crate::render_worker::NIGHT.load(std::sync::atomic::Ordering::Relaxed),
        "view_single" => app.view_mode == ViewMode::Rendered,
        "view_continuous" => app.view_mode == ViewMode::Continuous,
        "view_two" => app.view_mode == ViewMode::TwoPage,
        "view_text" => app.view_mode == ViewMode::Text,
        "fit_width" => app.fit_width,
        "fit_page" => app.fit_page,
        "read_aloud" => app.speech.is_some(),
        _ => false,
    }
}

/// The pinned buttons, after the built-in ones. Drag to reorder; right-click to remove.
pub fn pinned_buttons(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    if app.settings.toolbar.is_empty() {
        return;
    }
    ui.separator();
    let ids = app.settings.toolbar.clone();
    let mut rects = Vec::new();
    let (mut run_id, mut dropped, mut remove, mut shift) = (None, None, None, None);
    for (i, id) in ids.iter().enumerate() {
        let Some(cmd) = by_id(id) else { continue };
        let active = is_active(app, id);
        let mut text = egui::RichText::new(cmd.icon).size(16.0);
        if cmd.icon == "U" {
            text = text.underline();
        } else if cmd.icon == "S" {
            text = text.strikethrough();
        }
        let resp = ui
            .add(egui::Button::new(text).frame(active).selected(active).min_size(egui::vec2(30.0, 28.0)).sense(egui::Sense::click_and_drag()))
            .on_hover_text(format!("{}\n(drag to move · right-click for options)", cmd.label));
        if resp.clicked() {
            run_id = Some(id.clone());
        }
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if resp.drag_stopped() {
            dropped = Some(i);
        }
        resp.context_menu(|ui| {
            if ui.button("⏴  Move left").clicked() {
                shift = Some((i, -1));
                ui.close();
            }
            if ui.button("⏵  Move right").clicked() {
                shift = Some((i, 1));
                ui.close();
            }
            if ui.button("✖  Remove from toolbar").clicked() {
                remove = Some(i);
                ui.close();
            }
            if ui.button("🛠  Customize toolbar…").clicked() {
                app.show_customize = true;
                ui.close();
            }
        });
        rects.push(resp.rect);
    }
    let list = &mut app.settings.toolbar;
    let mut changed = false;
    if let (Some(from), Some(p)) = (dropped, crate::ui::pointer(ctx)) {
        let to = rects.iter().position(|r| p.x < r.center().x).unwrap_or(rects.len());
        if to != from && to != from + 1 && from < list.len() {
            let item = list.remove(from);
            list.insert(if to > from { to - 1 } else { to }, item);
            changed = true;
        }
    }
    if let Some((i, d)) = shift {
        let j = i as i64 + d;
        if j >= 0 && (j as usize) < list.len() {
            list.swap(i, j as usize);
            changed = true;
        }
    }
    if let Some(i) = remove {
        list.remove(i);
        changed = true;
    }
    if changed {
        app.settings.save();
    }
    if let Some(id) = run_id {
        run(ctx, app, &id);
    }
}

/// View → Customize toolbar: tick the commands to show; drag or use the arrows to order them.
pub fn customize_window(ctx: &Context, app: &mut GlyphbindApp) {
    if !app.show_customize {
        return;
    }
    let mut open = true;
    egui::Window::new("Customize toolbar").open(&mut open).default_width(560.0).default_height(520.0).collapsible(false).show(ctx, |ui| {
        ui.label("Tick a command to put it on the toolbar. On the toolbar, drag a button to move it, or right-click it.");
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            cols[0].label(egui::RichText::new("On the toolbar").strong());
            let mut swap = None;
            let mut remove = None;
            let list = app.settings.toolbar.clone();
            egui::ScrollArea::vertical().id_salt("pinned").max_height(420.0).show(&mut cols[0], |ui| {
                if list.is_empty() {
                    ui.label(egui::RichText::new("Nothing yet").italics());
                }
                for (i, id) in list.iter().enumerate() {
                    let Some(cmd) = by_id(id) else { continue };
                    ui.horizontal(|ui| {
                        if crate::ui::small(ui, "⏶").on_hover_text("Move left").clicked() && i > 0 {
                            swap = Some((i, i - 1));
                        }
                        if crate::ui::small(ui, "⏷").on_hover_text("Move right").clicked() && i + 1 < list.len() {
                            swap = Some((i, i + 1));
                        }
                        if crate::ui::small(ui, "×").on_hover_text("Remove").clicked() {
                            remove = Some(i);
                        }
                        ui.label(format!("{}  {}", cmd.icon, cmd.label));
                    });
                }
                if !list.is_empty() && ui.button("Remove all").clicked() {
                    remove = Some(usize::MAX);
                }
            });
            cols[1].label(egui::RichText::new("All commands").strong());
            egui::ScrollArea::vertical().id_salt("all_cmds").max_height(420.0).show(&mut cols[1], |ui| {
                let all = all();
                for group in ["File", "Edit", "View", "Tools", "Page tools"] {
                    egui::CollapsingHeader::new(group).default_open(group == "View" || group == "Page tools").show(ui, |ui| {
                        for cmd in all.iter().filter(|c| c.group == group) {
                            let mut on = app.settings.toolbar.contains(&cmd.id);
                            if ui.checkbox(&mut on, format!("{}  {}", cmd.icon, cmd.label)).changed() {
                                if on {
                                    app.settings.toolbar.push(cmd.id.clone());
                                } else {
                                    app.settings.toolbar.retain(|x| x != &cmd.id);
                                }
                                app.settings.save();
                            }
                        }
                    });
                }
            });
            if let Some((a, b)) = swap {
                app.settings.toolbar.swap(a, b);
                app.settings.save();
            }
            if let Some(i) = remove {
                if i == usize::MAX {
                    app.settings.toolbar.clear();
                } else {
                    app.settings.toolbar.remove(i);
                }
                app.settings.save();
            }
        });
    });
    if !open {
        app.show_customize = false;
    }
}

/// How well a typed query matches a command name: its letters must appear in order;
/// runs of letters and word starts score higher. `None` when it does not match.
fn fuzzy(query: &str, label: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let l: Vec<char> = label.to_lowercase().chars().collect();
    let (mut qi, mut score, mut prev) = (0, 0, usize::MAX);
    for (i, ch) in l.iter().enumerate() {
        if qi < q.len() && *ch == q[qi] {
            score += if prev.wrapping_add(1) == i { 5 } else { 1 };
            if i == 0 || !l[i - 1].is_alphanumeric() {
                score += 3;
            }
            prev = i;
            qi += 1;
        }
    }
    (qi == q.len()).then(|| score - l.len() as i32 / 8)
}

/// A label that has the typed text as a whole word ("RIS", "BibTeX") beats one that only has
/// its letters scattered in order.
fn word_bonus(query: &str, label: &str) -> i32 {
    let q = query.trim().to_lowercase();
    let whole = !q.is_empty() && label.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == q);
    if whole { 50 } else { 0 }
}

/// Commands matching `query`, best first (menu order among equals).
fn palette_hits(query: &str, has_doc: bool) -> Vec<Command> {
    let mut hits: Vec<(i32, Command)> = all()
        .into_iter()
        .filter(|c| has_doc || matches!(c.id.as_str(), "new" | "open" | "combine" | "theme" | "manual" | "manual_search" | "manual_save" | "shortcuts"))
        .filter_map(|c| fuzzy(query, &c.label).or_else(|| fuzzy(query, &format!("{} {}", c.group, c.label)).map(|s| s - 6)).map(|s| (s + word_bonus(query, &c.label), c)))
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<Command> = hits.into_iter().map(|h| h.1).collect();
    // Sections of the user manual whose heading has the typed words, after the commands.
    if query.trim().chars().count() >= 3 {
        for h in crate::manual::search(query, 40).into_iter().filter(|h| h.heading).take(6) {
            out.push(Command { id: format!("manual_page:{}", h.page), icon: "📖", label: format!("Manual: {}", h.section), group: "Manual" });
        }
    }
    out
}

/// Ctrl+K: type part of any command's name, Enter (or click) runs it, Esc closes.
pub fn palette_window(ctx: &Context, app: &mut GlyphbindApp) {
    let Some((mut query, mut sel)) = app.palette.take() else { return };
    let none = egui::Modifiers::NONE;
    let (up, down, enter, esc, toggle) = ctx.input_mut(|i| {
        (
            i.consume_key(none, egui::Key::ArrowUp),
            i.consume_key(none, egui::Key::ArrowDown),
            i.consume_key(none, egui::Key::Enter),
            i.consume_key(none, egui::Key::Escape),
            i.consume_key(egui::Modifiers::COMMAND, egui::Key::K),
        )
    });
    if esc || toggle {
        return;
    }
    let hits = palette_hits(&query, app.session.is_some());
    if down {
        sel = (sel + 1).min(hits.len().saturating_sub(1));
    }
    if up {
        sel = sel.saturating_sub(1);
    }
    let mut chosen = if enter { hits.get(sel).map(|c| c.id.clone()) } else { None };
    let mut clicked_outside = false;
    let area = egui::Area::new(Id::unique("command_palette")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_TOP, [0.0, 70.0]).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(480.0_f32.min(ui.ctx().content_rect().width() - 32.0));
            let edit = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Type a command…   ↑↓ choose · Enter runs · Esc closes").desired_width(f32::INFINITY));
            edit.request_focus();
            if edit.changed() {
                sel = 0;
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                if hits.is_empty() {
                    ui.weak("No command matches");
                }
                for (i, c) in hits.iter().enumerate() {
                    let row = ui.horizontal(|ui| {
                        let r = ui.selectable_label(i == sel, format!("{}  {}", c.icon, c.label));
                        // (On a phone the group's name lay over the command's.)
                        if !super::compact(ctx) {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(c.group));
                        }
                        r
                    });
                    if i == sel && (up || down) {
                        row.response.scroll_to_me(None);
                    }
                    if row.inner.clicked() {
                        chosen = Some(c.id.clone());
                    }
                }
            });
        });
    });
    if ctx.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer() {
        clicked_outside = true;
    }
    match chosen {
        Some(id) => run(ctx, app, &id),
        None if !clicked_outside => app.palette = Some((query, sel)),
        None => {}
    }
}

#[cfg(test)]
pub fn fuzzy_for_test(query: &str, label: &str) -> Option<i32> {
    fuzzy(query, label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_unique_and_menus_map_to_them() {
        let all = all();
        let mut ids: Vec<&str> = all.iter().map(|c| c.id.as_str()).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate command ids");
        for (text, id) in [("💾  Save", "save"), ("🗐  Combine files…", "combine"), ("Fit width", "fit_width"), ("📂  Open…", "open"), ("Two pages", "view_two"), ("🔍  Find…", "find")] {
            assert_eq!(by_menu_text(text).map(|c| c.id), Some(id.to_string()), "{text}");
        }
        assert!(by_menu_text("About Glyphbind").is_none());
        for (t, _, _) in CLICK_TOOLS {
            assert!(by_id(&click_tool_id(*t)).is_some());
        }
        assert!(by_id("tool:Measure").is_some() && by_id("tool:Library").is_some());
        // The research features are reached by the words people type for them.
        for (query, id) in [("bibtex", "section:Inspect:reference"), ("cite", "section:Inspect:reference"), ("ris", "section:Inspect:reference"), ("retracted", "section:Comment:peer_review"), ("manuscript", "section:Comment:peer_review:manuscript"), ("grains", "section:Measure:grains"), ("digitize", "section:Measure:digitize"), ("rename", "section:Inspect:reference:rename"), ("reviewers", "section:Comment:response_letter"), ("figures", "export_figures"), ("word", "export_word"), ("highlights", "export_notes"), ("find scale bar", "section:Measure:"), ("tables", "export_tables")] {
            assert!(palette_hits(query, true).iter().take(3).any(|c| c.id == id), "{query}: {:?}", palette_hits(query, true).iter().take(3).map(|c| &c.label).collect::<Vec<_>>());
        }
    }
}
