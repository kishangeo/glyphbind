//! The vertical tool rail on the far left. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, Sense, Ui};

use crate::state::{ClickTool, GlyphbindApp, Tool};
use crate::theme;

pub fn show(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    // Narrow screens: the tools are in the Tools menu instead.
    if super::compact(ctx) {
        return;
    }
    // The rail is RAIL_W wide with a 4 px margin: everything in it fits in RAIL_W - 8, so no
    // widget can make the panel's contents wider than its painted background.
    const RAIL_W: f32 = 86.0;
    let frame = egui::Frame::side_top_panel(&ctx.global_style()).inner_margin(egui::Margin::symmetric(4, 4));
    egui::Panel::left("tool_rail").exact_size(RAIL_W).resizable(false).frame(frame).show(root, |ui| {
        egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
        let inner = RAIL_W - 8.0;
        ui.set_width(inner);
        ui.add_space(2.0);
        // Workspace preset: a compact picker at the top of the rail.
        let current = app.settings.workspace.clone().unwrap_or_else(|| "Everything".into());
        // ("Everything" does not fit the rail beside the arrow: it read "Ever…".)
        let short: String = if current == "Everything" { "All".into() } else { current.split(' ').next().unwrap_or("").chars().take(10).collect() };
        ui.spacing_mut().combo_width = inner;
        egui::ComboBox::from_id_salt("workspace").width(inner - 2.0).truncate().selected_text(egui::RichText::new(short).small()).show_ui(ui, |ui| {
            for (name, what, _) in crate::state::WORKSPACES {
                if ui.selectable_label(current == name, name).on_hover_text(what).clicked() {
                    app.settings.workspace = (name != "Everything").then(|| name.to_string());
                    app.settings.save();
                }
            }
        });
        let enabled = app.session.is_some();
        let accent = theme::accent(app.dark);
        let preset = app.settings.workspace.clone().unwrap_or_default();
        let shown: Vec<Tool> = crate::state::WORKSPACES.iter().find(|w| w.0 == preset).map(|w| w.2.to_vec()).unwrap_or_else(|| Tool::ALL.to_vec());
        for tool in shown.into_iter().filter(|t| t.here()) {
            let active = enabled && app.tool == tool;
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(inner, 52.0), Sense::click());
            let resp = resp.on_hover_text(format!("{} — {}\n(right-click to add it to the toolbar)", tool.label(), tool.hint()));
            super::commands::pin_menu(&resp, &format!("tool:{}", tool.label()));
            if enabled && resp.clicked() {
                app.tool = tool;
                app.click_tool = ClickTool::None;
            }
            let painter = ui.painter();
            if active {
                painter.rect_filled(rect.shrink2(egui::vec2(6.0, 2.0)), 8.0, accent.gamma_multiply(0.16));
                painter.rect_filled(egui::Rect::from_min_size(rect.left_top() + egui::vec2(0.0, 10.0), egui::vec2(3.0, 30.0)), 2.0, accent);
            } else if enabled && resp.hovered() {
                painter.rect_filled(rect.shrink2(egui::vec2(6.0, 2.0)), 8.0, ui.visuals().faint_bg_color);
            }
            let color = if !enabled {
                ui.visuals().weak_text_color().gamma_multiply(0.6)
            } else if active {
                accent
            } else {
                ui.visuals().text_color()
            };
            painter.text(rect.center() - egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, tool.icon(), egui::FontId::proportional(21.0), color);
            // The label, shrunk to fit the rail if it is long ("Certificates", "Print Production").
            let mut size = 11.5;
            let galley = loop {
                let g = ui.painter().layout_no_wrap(tool.rail_label().to_string(), egui::FontId::proportional(size), color);
                if g.size().x <= inner - 4.0 || size <= 9.0 {
                    break g;
                }
                size -= 0.5;
            };
            let pos = egui::pos2(rect.center().x - galley.size().x / 2.0, rect.center().y + 14.0 - galley.size().y / 2.0);
            ui.painter().galley(pos, galley, color);
        }
        });
    });
}

/// Narrow screens: a bar along the bottom with the page list, the tools used most and the rest,
/// in place of the rail.
pub fn bottom_bar(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    if !super::compact(ctx) || app.session.is_none() {
        return;
    }
    if super::typing(ctx) {
        return super::hidden_panel(root, egui::Panel::bottom("phone_tabs"));
    }
    let frame = egui::Frame::side_top_panel(&ctx.global_style()).inner_margin(egui::Margin::symmetric(0, 2));
    egui::Panel::bottom("phone_tabs").exact_size(if super::lying(ctx) { 46.0 } else { 56.0 }).frame(frame).show(root, |ui| {
        let w = ui.available_width() / 6.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let pages = super::sidebar::phone_pages(ctx);
            if tab(ui, app, w, "🗐", "Pages", pages).clicked() {
                super::sidebar::set_phone_pages(ctx, !pages);
            }
            // What a phone is used for most is one tap away.
            let marks = matches!(app.click_tool, ClickTool::Highlight | ClickTool::Underline | ClickTool::StrikeOut) && !pages;
            if tab(ui, app, w, "🖊", "Highlight", marks).clicked() {
                open(ctx, app, Tool::View);
                if !marks {
                    app.click_tool = ClickTool::Highlight;
                    app.status_message = crate::ui::instruction(ClickTool::Highlight.prompt());
                }
            }
            for tool in [Tool::Comment, Tool::Edit, Tool::Forms] {
                let on = app.tool == tool && !pages;
                if tab(ui, app, w, tool.icon(), tool.rail_label(), on).clicked() {
                    open(ctx, app, if on { Tool::View } else { tool });
                }
            }
            let others = !pages && !matches!(app.tool, Tool::View | Tool::Comment | Tool::Edit | Tool::Forms);
            let resp = tab(ui, app, w, if others { app.tool.icon() } else { "☰" }, if others { app.tool.rail_label() } else { "Tools" }, others);
            egui::Popup::from_toggle_button_response(&resp).align(egui::RectAlign::TOP_START).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_width(260.0);
                // (Sideways a phone is lower than the list.)
                let height = ctx.content_rect().height() - 90.0;
                // (A popup is 400 high unless told otherwise, and the last tools were below its edge.)
                egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| tool_list(ui, ctx, app));
            });
        });
    });
}

/// What is done at once, then the tools with a panel of their own.
fn tool_list(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    let button = |text: String| egui::Button::new(text).min_size(egui::vec2(124.0, 40.0));
    let reading = app.speech.is_some();
    let now = [
        ("📷", "Scan a page", "scan"),
        ("🔡", "Select all text", "select_all_text"),
        (if reading { "⏹" } else { "🔊" }, if reading { "Stop reading" } else { "Read aloud" }, "read_aloud"),
        ("🔢", "Word count", "words"),
        ("📤", "Share", "share"),
    ];
    egui::Grid::new("quick_grid").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
        let here = |id: &str| (id != "scan" || super::CAN_SCAN) && (id != "share" || cfg!(target_os = "ios"));
        for (i, (icon, label, id)) in now.into_iter().filter(|n| here(n.2)).enumerate() {
            if ui.add(button(format!("{icon}  {label}"))).clicked() {
                super::commands::run(ctx, app, id);
                ui.close();
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.separator();
    egui::Grid::new("all_tools_grid").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
        for (i, tool) in Tool::ALL.into_iter().filter(|t| *t != Tool::View && t.here()).enumerate() {
            if ui.add(button(format!("{}  {}", tool.icon(), tool.rail_label())).selected(app.tool == tool)).clicked() {
                open(ctx, app, tool);
                ui.close();
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
}

fn open(ctx: &Context, app: &mut GlyphbindApp, tool: Tool) {
    app.tool = tool;
    app.click_tool = ClickTool::None;
    super::sidebar::set_phone_pages(ctx, false);
}

/// One tab of the bottom bar: an icon over a short label.
pub fn tab(ui: &mut Ui, app: &GlyphbindApp, w: f32, icon: &str, label: &str, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, if super::lying(ui.ctx()) { 42.0 } else { 52.0 }), Sense::click());
    let accent = theme::accent(app.dark);
    let painter = ui.painter();
    if on {
        painter.rect_filled(rect.shrink2(egui::vec2(8.0, 3.0)), 10.0, accent.gamma_multiply(0.16));
    }
    let color = if on { accent } else { ui.visuals().text_color() };
    painter.text(rect.center() - egui::vec2(0.0, 9.0), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(20.0), color);
    painter.text(rect.center() + egui::vec2(0.0, 13.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.0), color);
    resp
}
