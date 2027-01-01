//! UI building blocks shared by the panels. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

pub mod commands;
pub mod compare;
pub mod dialogs;
pub mod grains;
pub mod more;
pub mod present;
pub mod rail;
pub mod sidebar;
pub mod tables;
pub mod tools;
pub mod topbar;
pub mod touch;
pub mod viewer;
pub mod workspace;

use egui::{Color32, Context, Key, KeyboardShortcut, Modifiers, RichText, Ui};
use glyphbind_core::stamp::{Anchor, TextStyle};

use crate::actions;
use crate::state::{GlyphbindApp, LeftTab, Pending, Scope, Tool};
use crate::theme;

pub const ZOOM_STEP: f32 = 1.2;
pub const ZOOM_MIN: f32 = 0.1;
pub const ZOOM_MAX: f32 = 8.0;

pub fn zoom_by(app: &mut GlyphbindApp, factor: f32) {
    app.fit_width = false;
    app.fit_page = false;
    app.zoom = (app.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
}

/// A bold section title with a little space above.
pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).strong().size(15.0));
    ui.add_space(2.0);
}

/// Phones and tablets: fingers, no mouse, and usually no keyboard.
pub fn touch() -> bool {
    #[cfg(test)]
    if TOUCH_TEST.get() {
        return true;
    }
    #[cfg(feature = "demo")]
    if crate::demo::touch() {
        return true;
    }
    cfg!(mobile)
}

#[cfg(test)]
thread_local! {
    /// Set by a test to run the app as on a touch screen.
    pub static TOUCH_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the on-screen keyboard belongs on the screen (`was`: it is there now), and whether the
/// field was tapped just now: that brings back a keyboard the user has put away.
/// The request is taken out of the frame's output. Otherwise egui-winit asks Android for the
/// keyboard too: it hides it at each touch of a field and shows it for a view that takes no text,
/// so on a quick phone the keyboard was gone as soon as it came.
#[cfg_attr(not(any(test, feature = "demo", mobile)), allow(dead_code))]
pub fn keyboard_wanted(ctx: &Context, was: bool) -> (bool, bool) {
    let ime = ctx.output_mut(|o| o.ime.take());
    // (The request's own rectangle holds the text only, not the whole field.)
    let field = ime.as_ref().and_then(|_| ctx.memory(|m| m.focused())).and_then(|id| ctx.read_response(id));
    let tapped = field.is_some_and(|f| ctx.input(|x| x.pointer.any_released() && x.pointer.interact_pos().is_some_and(|p| f.interact_rect.contains(p))));
    // A field that the keyboard's coming pushed out of sight is still being typed in.
    (ime.is_some() || was && ctx.text_edit_focused(), tapped)
}

/// Phones scan with the camera, Windows with a scanner (WIA).
pub const CAN_SCAN: bool = cfg!(any(mobile, windows));

/// Where the pointer is; for a finger that has just been lifted, where it was (it leaves no pointer
/// behind, and what it had drawn or marked was lost).
pub fn pointer(ctx: &Context) -> Option<egui::Pos2> {
    ctx.input(|i| i.pointer.latest_pos().or(i.pointer.interact_pos()))
}

/// A small button; on a touch screen as high as the others, so a finger can hit it.
pub fn small(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let b = egui::Button::new(text.into());
    ui.add(if touch() { b } else { b.small() })
}

/// An instruction in the words of a touch screen: "tap" for "click", and no keys to press.
pub fn for_touch(text: &str) -> String {
    let mut t = text.to_string();
    for (from, to) in [
        (" (hold Shift for a straight line)", ""),
        (" (hold Shift to keep it straight)", ""),
        ("; hold Shift for a straight line", ""),
        (", double-click or press Enter", ""),
        (" or press Enter", ""),
        ("clickable", "a link"),
        ("click", "tap"),
        ("Click", "Tap"),
    ] {
        t = t.replace(from, to);
    }
    t
}

/// `text` as it is, or in a touch screen's words on one.
pub fn instruction(text: &str) -> String {
    if touch() { for_touch(text) } else { text.to_string() }
}

pub fn hint(ui: &mut Ui, app: &GlyphbindApp, text: &str) {
    ui.label(RichText::new(instruction(text)).small().color(theme::muted(app.dark)));
}

/// A full-width primary (accent-filled) button.
pub fn primary(ui: &mut Ui, app: &GlyphbindApp, text: &str) -> egui::Response {
    let fill = theme::accent(app.dark);
    ui.add_sized(
        [ui.available_width(), 30.0],
        egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(fill),
    )
    .on_hover_text(hover_name(text))
}

/// Things side by side in a tool panel; on a narrow screen what does not fit goes on the next line
/// (it ran off the screen, where it cannot be tapped).
/// On a tablet too: the panel widened to 540 points for them and left a third of the page's size.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    if compact(ui.ctx()) || touch() { ui.horizontal_wrapped(add) } else { ui.horizontal(add) }
}

/// Shortcuts as this system writes them: "Ctrl+S" is ⌘S on a Mac. (Tabs change with Ctrl+Tab there
/// too: ⌘Tab belongs to the system.)
pub fn keys(text: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(target_os = "macos") && text.contains("Ctrl+") { text.replace("Ctrl+", "⌘").replace("⌘Tab", "Ctrl+Tab").replace("⌘Shift+Tab", "Ctrl+Shift+Tab").into() } else { text.into() }
}

/// A narrow screen (phones, narrow windows): no tool rail or page sidebar, tool panels take the
/// whole width, the start screen is one column.
pub fn compact(ctx: &Context) -> bool {
    ctx.content_rect().width() < 700.0 || lying(ctx)
}

/// A phone held sideways: as compact, but with the tool panel beside the page.
pub fn lying(ctx: &Context) -> bool {
    let window = ctx.viewport_rect();
    touch() && window.height() < 500.0 && window.width() > window.height()
}

/// The on-screen keyboard is up (it takes far more room than the system's bars): the bars that
/// are not needed for typing make way for the field.
pub fn typing(ctx: &Context) -> bool {
    touch() && ctx.input(|i| i.safe_area_insets()).0.bottom > 120.0
}

/// A bar left out while typing keeps its place in the order: the ids of the fields after it, and
/// with them the focus, depend on it.
pub fn hidden_panel(root: &mut Ui, panel: egui::Panel) {
    panel.exact_size(0.0).resizable(false).frame(egui::Frame::NONE).show_separator_line(false).show(root, |_| {});
}

/// In a scrolled panel: when the keyboard comes up, the field typed in is scrolled above it.
pub fn keep_field_in_sight(ui: &Ui) {
    let id = ui.scope_id().with("keyboard_up");
    let up = typing(ui.ctx());
    // For a few frames: the panel is still changing its size.
    let left = ui.data(|d| d.get_temp::<(bool, u8)>(id)).map_or(4, |(was, left)| if was { left } else { 4 });
    ui.data_mut(|d| d.insert_temp(id, (up, left.saturating_sub(1))));
    if up && left > 0 {
        if let Some(r) = ui.memory(|m| m.focused()).and_then(|f| ui.ctx().read_response(f)) {
            ui.scroll_to_rect(r.rect, Some(egui::Align::Center));
        }
        ui.ctx().request_repaint();
    }
}

/// The button that closes a panel, big enough for a finger on a touch screen.
pub fn close_button(ui: &mut Ui, sign: &str, tip: &str) -> bool {
    let text = RichText::new(sign).size(if touch() { 24.0 } else { 16.0 });
    let b = egui::Button::new(text);
    let b = if touch() { b.min_size(egui::vec2(44.0, 40.0)) } else { b.frame(false) };
    ui.add(b).on_hover_text(tip).clicked()
}

/// A full-width secondary button.
pub fn wide(ui: &mut Ui, text: &str) -> egui::Response {
    // (As high as its label needs: on a phone a long one takes two lines, and the second was cut.)
    ui.vertical_centered_justified(|ui| ui.add(egui::Button::new(text).min_size(egui::vec2(0.0, 28.0)))).inner.on_hover_text(hover_name(text))
}

/// A button's name for its tooltip: the label without its leading icon.
pub fn hover_name(label: &str) -> String {
    let t = label.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '(').trim();
    let t = t.trim_end_matches('…').trim();
    if t.is_empty() { label.to_string() } else { t.to_string() }
}

pub fn color_edit(ui: &mut Ui, color: &mut [f32; 3]) {
    ui.color_edit_button_rgb(color);
}

pub fn anchor_combo(ui: &mut Ui, id: &str, anchor: &mut Anchor) {
    egui::ComboBox::from_id_salt(id).selected_text(anchor.label()).show_ui(ui, |ui| {
        for a in Anchor::ALL {
            ui.selectable_value(anchor, a, a.label());
        }
    });
}

/// "All / Selected / Range" page picker.
pub fn scope_picker(ui: &mut Ui, id: &str, scope: &mut Scope, range: &mut String) {
    ui.horizontal(|ui| {
        ui.label("Pages");
        ui.push_id(id, |ui| {
            ui.selectable_value(scope, Scope::All, "All");
            ui.selectable_value(scope, Scope::Selected, "Selected");
            ui.selectable_value(scope, Scope::Range, "Range");
        });
    });
    if *scope == Scope::Range {
        ui.add(egui::TextEdit::singleline(range).hint_text("e.g. 1-3, 5, 8-").desired_width(f32::INFINITY));
    }
}

/// Font size / colour / opacity / rotation controls.
pub fn style_editor(ui: &mut Ui, style: &mut TextStyle, rotation: bool, margin: bool) {
    egui::Grid::new(ui.next_auto_id()).num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Size");
        ui.add(egui::Slider::new(&mut style.size, 4.0..=144.0).suffix(" pt"));
        ui.end_row();
        ui.label("Colour");
        color_edit(ui, &mut style.color);
        ui.end_row();
        ui.label("Opacity");
        ui.add(egui::Slider::new(&mut style.opacity, 0.05..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
        ui.end_row();
        if rotation {
            ui.label("Rotation");
            ui.add(egui::Slider::new(&mut style.angle_deg, -90.0..=90.0).suffix("°"));
            ui.end_row();
        }
        if margin {
            ui.label("Margin");
            ui.add(egui::Slider::new(&mut style.margin, 0.0..=144.0).suffix(" pt"));
            ui.end_row();
        }
    });
}

fn pressed(ctx: &Context, mods: Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(mods, key)))
}

pub fn shortcuts(ctx: &Context, app: &mut GlyphbindApp) {
    let cmd = Modifiers::COMMAND;
    let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    if app.session.is_some() && ctx.input(|i| i.key_pressed(Key::F7)) {
        app.tool = crate::state::Tool::Comment;
        app.spell_open = true;
    }
    if ctx.input(|i| i.key_pressed(Key::F1)) {
        if ctx.input(|i| i.modifiers.shift) {
            app.manual_search = Some(String::new());
        } else {
            actions::open_manual(app);
        }
    }
    if pressed(ctx, cmd, Key::K) {
        app.palette = Some((String::new(), 0));
    }
    if pressed(ctx, cmd, Key::O) {
        actions::request(app, ctx, Pending::Open);
    }
    if pressed(ctx, cmd, Key::N) {
        actions::request(app, ctx, Pending::New);
    }
    if app.session.is_none() {
        return;
    }
    if pressed(ctx, cmd, Key::L) {
        present::enter(ctx, app);
    }
    if app.tabs.len() > 1 && ctx.input(|i| (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(Key::Tab)) {
        let n = app.tabs.len();
        let back = ctx.input(|i| i.modifiers.shift);
        app.switch_tab(if back { (app.active_tab + n - 1) % n } else { (app.active_tab + 1) % n });
    }
    if pressed(ctx, cmd, Key::W) {
        actions::request(app, ctx, Pending::Close);
    }
    if pressed(ctx, cmd_shift, Key::S) {
        actions::save_as(app);
    } else if pressed(ctx, cmd, Key::S) {
        actions::save(app);
    }
    if pressed(ctx, cmd_shift, Key::Z) || pressed(ctx, cmd, Key::Y) {
        app.redo();
    } else if pressed(ctx, cmd, Key::Z) {
        app.undo();
    }
    if pressed(ctx, cmd, Key::P) {
        actions::print(app, ctx);
    }
    if pressed(ctx, cmd, Key::W) {
        actions::request(app, ctx, Pending::Close);
    }
    if pressed(ctx, cmd, Key::F) {
        app.left_tab = LeftTab::Search;
        app.show_left = true;
        app.focus_search = true;
    }
    if pressed(ctx, cmd, Key::Plus) || pressed(ctx, cmd, Key::Equals) {
        zoom_by(app, ZOOM_STEP);
    }
    if pressed(ctx, cmd, Key::Minus) {
        zoom_by(app, 1.0 / ZOOM_STEP);
    }
    if pressed(ctx, cmd, Key::Num0) {
        app.fit_width = false;
        app.fit_page = true;
    }
    if pressed(ctx, cmd, Key::Num1) {
        app.fit_width = false;
        app.fit_page = false;
        app.zoom = 1.0;
    }

    if ctx.input(|i| i.key_pressed(Key::F3)) {
        app.step_hit(ctx.input(|i| i.modifiers.shift));
    }

    // Page navigation and Organize keys, only when no text field has focus.
    if ctx.memory(|m| m.focused().is_some()) {
        return;
    }
    // Ctrl+C copies the selected page text (egui turns Ctrl+C into a Copy event).
    if let Some(sel) = &app.text_selection {
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)) || i.modifiers.command && i.key_pressed(Key::C)) {
            ctx.copy_text(sel.text());
            app.status_message = "Copied to the clipboard.".into();
        }
    }
    let n = app.page_count();
    let before = app.selected_page;
    let mut target = before;
    if app.settings.keymap.as_deref() == Some("vim") {
        let ctrl = Modifiers::CTRL;
        let half = (app.view_size.y / 2.0).max(100.0);
        if pressed(ctx, ctrl, Key::D) {
            app.scroll_by += half;
        }
        if pressed(ctx, ctrl, Key::U) {
            app.scroll_by -= half;
        }
        let (j, k, g, shift_g, slash, nn, shift_n, h, l) = ctx.input(|i| {
            let plain = !i.modifiers.command && !i.modifiers.alt;
            let k = |key| plain && !i.modifiers.shift && i.key_pressed(key);
            (k(Key::J), k(Key::K), k(Key::G), plain && i.modifiers.shift && i.key_pressed(Key::G), k(Key::Slash), k(Key::N), plain && i.modifiers.shift && i.key_pressed(Key::N), k(Key::H), k(Key::L))
        });
        if j {
            app.scroll_by += 60.0;
        }
        if k {
            app.scroll_by -= 60.0;
        }
        if g {
            if app.vim_g.is_some_and(|t| t.elapsed().as_millis() < 700) {
                target = 1;
                app.vim_g = None;
            } else {
                app.vim_g = Some(std::time::Instant::now());
            }
        }
        if shift_g {
            target = n;
        }
        if h {
            target = target.saturating_sub(1).max(1);
        }
        if l {
            target = (target + 1).min(n);
        }
        if slash {
            app.left_tab = LeftTab::Search;
            app.show_left = true;
            app.focus_search = true;
        }
        // n / N: the next / previous search hit.
        if nn || shift_n {
            app.step_hit(shift_n);
        }
    }
    // Scrolling views: Page Up / Down move by a screen, less a little to find the line again,
    // so no text is skipped on a page taller than the window.
    let scrolls = app.tool != Tool::Organize && matches!(app.view_mode, crate::state::ViewMode::Continuous | crate::state::ViewMode::TwoPage);
    let screen = (app.view_size.y - 60.0).max(60.0);
    // (`key_pressed` is also true while a key is held down.)
    let key = |k| ctx.input(|i| i.key_pressed(k) && i.modifiers.is_none());
    for (k, by) in [(Key::PageDown, 1), (Key::PageUp, -1)] {
        if key(k) {
            if scrolls { app.scroll_by += screen * by as f32 } else { app.turn_page(by) }
        }
    }
    if app.tool != Tool::Organize && app.view_mode != crate::state::ViewMode::Text {
        for (k, by) in [(Key::ArrowDown, 60.0), (Key::ArrowUp, -60.0)] {
            if key(k) {
                app.scroll_by += by;
            }
        }
    }
    for (k, by) in [(Key::ArrowRight, 1), (Key::ArrowLeft, -1)] {
        if key(k) {
            app.turn_page(by);
        }
    }
    // Also from partway down the first or last page.
    if key(Key::Home) {
        app.select_page(1);
    }
    if key(Key::End) {
        app.select_page(n);
    }
    if target != before {
        app.select_page(target);
    }
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        app.click_tool = crate::state::ClickTool::None;
        app.drag_from = None;
        app.selection.clear();
        app.ink_strokes.clear();
        app.poly_points.clear();
        app.auto_scroll = None;
        app.measure = None;
        app.text_selection = None;
    }
    if app.tool != Tool::Organize && pressed(ctx, cmd, Key::A) {
        app.select_all_text(app.selected_page);
    }
    if app.tool == Tool::Organize {
        if pressed(ctx, cmd, Key::A) {
            app.selection = (1..=n).collect();
        }
        if ctx.input(|i| i.key_pressed(Key::Delete)) {
            tools::delete_selected(app);
        }
    }
}

/// Back on a phone: closes the topmost thing open. False when there was nothing to close.
pub fn back(ctx: &Context, app: &mut GlyphbindApp) -> bool {
    use crate::state::ClickTool;
    if egui::Popup::is_any_open(ctx) {
        egui::Popup::close_all(ctx);
    } else if app.palette.take().is_some() || app.pending.take().is_some() || app.web_url.take().is_some() || app.presenting.take().is_some() {
    } else if app.show_about || app.show_shortcuts || app.show_customize || app.show_words {
        (app.show_about, app.show_shortcuts, app.show_customize, app.show_words) = (false, false, false, false);
    } else if let Some(field) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(field));
    } else if topbar::close_phone_search(ctx) {
    } else if app.table_export.open {
        app.table_export.open = false;
    } else if app.text_selection.take().is_some() {
        app.replace_open = false;
    } else if app.click_tool != ClickTool::None {
        app.click_tool = ClickTool::None;
    } else if sidebar::phone_pages(ctx) {
        sidebar::set_phone_pages(ctx, false);
    } else if app.tool != Tool::View {
        app.tool = Tool::View;
    } else {
        return false;
    }
    true
}

pub fn statusbar(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    // (Sideways a phone has no height for it: the message is in the menu row.)
    if compact(ctx) && typing(ctx) || lying(ctx) {
        return hidden_panel(root, egui::Panel::bottom("status_bar"));
    }
    egui::Panel::bottom("status_bar").exact_size(26.0).show(root, |ui| {
        // One line of text: a finger-high button ("1 running") pushed it out of its row.
        ui.spacing_mut().interact_size.y = 20.0;
        ui.spacing_mut().button_padding.y = 1.0;
        ui.horizontal_centered(|ui| {
            // The details on the right first, so a long message is shortened instead of drawn
            // over them.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                status_details(ui, app);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if !app.jobs.is_empty() || app.snapshots.is_pending() {
                        ui.spinner();
                    }
                    if !app.jobs.is_empty() {
                        // Running jobs: what, for how long, and Cancel where the job can stop early.
                        ui.menu_button(RichText::new(format!("{} running", app.jobs.len())).small(), |ui| {
                            for job in &app.jobs {
                                ui.horizontal(|ui| {
                                    ui.label(format!("{}  ·  {} s", job.label, job.started.elapsed().as_secs()));
                                    if let Some(flag) = &job.cancel {
                                        let stopping = flag.load(std::sync::atomic::Ordering::Relaxed);
                                        if ui.add_enabled(!stopping, egui::Button::new(if stopping { "Stopping…" } else { "Cancel" })).on_hover_text("Stops after the file being processed now").clicked() {
                                            flag.store(true, std::sync::atomic::Ordering::Relaxed);
                                        }
                                    }
                                });
                            }
                        });
                        ctx.request_repaint_after(std::time::Duration::from_secs(1));
                    }
                    let msg = readable(&app.status_message);
                    ui.add(egui::Label::new(RichText::new(&msg).small()).truncate()).on_hover_text(msg);
                });
            });
        });
    });
}

/// The status line without Windows' "(os error 32)" codes, which mean nothing to a reader.
pub fn readable(msg: &str) -> String {
    let mut out = msg.to_string();
    while let Some(i) = out.find(" (os error ") {
        let Some(j) = out[i..].find(')') else { break };
        out.replace_range(i..i + j + 1, "");
    }
    out
}

#[test]
fn os_error_codes_are_hidden() {
    assert_eq!(readable("⚠ Access is denied. (os error 5): a.pdf (os error 32)"), "⚠ Access is denied.: a.pdf");
    assert_eq!(readable("Saved"), "Saved");
}

/// 12345 as "12,345".
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    digits.char_indices().flat_map(|(i, c)| (i > 0 && (digits.len() - i) % 3 == 0).then_some(',').into_iter().chain([c])).collect()
}

/// "518 words" of the document; "39 of 518 words" while text is selected, as in Word.
pub fn word_label(app: &GlyphbindApp) -> Option<String> {
    let all: Option<usize> = app.counted().map(|p| p.iter().map(|c| c.words).sum());
    let selected = app.text_selection.as_ref().map(|s| s.counts().words);
    let word = |n: usize| if n == 1 { "word" } else { "words" };
    match (selected, all) {
        (Some(s), Some(n)) => Some(format!("{} of {} {}", grouped(s), grouped(n), word(n))),
        (Some(n), None) | (None, Some(n)) => Some(format!("{} {}", grouped(n), word(n))),
        (None, None) => None,
    }
}

/// Zoom, words, page size, protection, selection, PDF version and the section trail.
fn status_details(ui: &mut Ui, app: &mut GlyphbindApp) {
    if app.overview.is_none() {
        return;
    }
    let muted = theme::muted(app.dark);
    ui.label(RichText::new(format!("{:.0}%", app.zoom * 100.0)).small().color(muted));
    if let Some(words) = word_label(app) {
        ui.separator();
        let words = egui::Label::new(RichText::new(words).small().color(muted)).sense(egui::Sense::click());
        if ui.add(words).on_hover_text("Word count: click for characters, this page and the selection").clicked() {
            app.show_words = true;
        }
    }
    let Some(ov) = &app.overview else { return };
    // A phone has room for the message, the zoom and the words only: the rest drew over the message.
    if compact(ui.ctx()) {
        return;
    }
    ui.separator();
    if let Some(p) = ov.pages.get(app.selected_page as usize - 1) {
        let (w, h) = if p.rotation % 180 == 90 { (p.height_pt, p.width_pt) } else { (p.width_pt, p.height_pt) };
        ui.label(RichText::new(format!("{:.0} × {:.0} mm", w / 72.0 * 25.4, h / 72.0 * 25.4)).small().color(muted));
        ui.separator();
    }
    if app.session.as_ref().is_some_and(|s| s.protection.is_some()) {
        ui.label(RichText::new("🔒 Protected on save").small().color(theme::warn(ui)));
        ui.separator();
    }
    if !app.selection.is_empty() {
        ui.label(RichText::new(format!("{} selected", app.selection.len())).small().color(muted));
        ui.separator();
    }
    ui.label(RichText::new(format!("PDF {}", ov.pdf_version)).small().color(muted));
    // Where the page is in the document's sections; click one to go to its start.
    let trail = glyphbind_core::outline::breadcrumb(&app.bookmarks, app.selected_page);
    if !trail.is_empty() {
        ui.separator();
        let mut go = None;
        for (i, e) in trail.iter().enumerate().rev() {
            let name: String = if e.title.chars().count() > 28 { format!("{}…", e.title.chars().take(27).collect::<String>()) } else { e.title.clone() };
            if ui.add(egui::Label::new(RichText::new(name).small().color(muted)).sense(egui::Sense::click())).on_hover_text(format!("{} (page {})", e.title, e.page.unwrap_or(1))).clicked() {
                go = e.page.map(|p| (p, e.top));
            }
            if i > 0 {
                ui.label(RichText::new("›").small().color(muted));
            }
        }
        if let Some((p, top)) = go {
            app.show_spot(p, top);
        }
    }
}
