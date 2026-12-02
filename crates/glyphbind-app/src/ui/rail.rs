//! The vertical tool rail on the far left. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, Sense, SidePanel, TopBottomPanel, Ui};

use crate::state::{ClickTool, GlyphbindApp, Tool};
use crate::theme;

pub fn show(ctx: &Context, app: &mut GlyphbindApp) {
    // Narrow screens: the tools are in the Tools menu instead.
    if super::compact(ctx) {
        return;
    }
    // The rail is RAIL_W wide with a 4 px margin: everything in it fits in RAIL_W - 8, so no
    // widget can make the panel's contents wider than its painted background.
    const RAIL_W: f32 = 86.0;
    let frame = egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(4.0, 4.0));
    SidePanel::left("tool_rail").exact_width(RAIL_W).resizable(false).frame(frame).show(ctx, |ui| {
        egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
        let inner = RAIL_W - 8.0;
        ui.set_width(inner);
        ui.add_space(2.0);
        // Workspace preset: a compact picker at the top of the rail.
        let current = app.settings.workspace.clone().unwrap_or_else(|| "Everything".into());
        let short: String = current.split(' ').next().unwrap_or("").chars().take(10).collect();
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
pub fn bottom_bar(ctx: &Context, app: &mut GlyphbindApp) {
    if !super::compact(ctx) || app.session.is_none() {
        return;
    }
    let frame = egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(0.0, 2.0));
    TopBottomPanel::bottom("phone_tabs").exact_height(56.0).frame(frame).show(ctx, |ui| {
        let w = ui.available_width() / 5.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let pages = super::sidebar::phone_pages(ctx);
            if tab(ui, app, w, "🗐", "Pages", pages).clicked() {
                super::sidebar::set_phone_pages(ctx, !pages);
            }
            for tool in [Tool::Comment, Tool::Edit, Tool::Forms] {
                let on = app.tool == tool && !pages;
                if tab(ui, app, w, tool.icon(), tool.rail_label(), on).clicked() {
                    open(ctx, app, if on { Tool::View } else { tool });
                }
            }
            let others = !pages && !matches!(app.tool, Tool::View | Tool::Comment | Tool::Edit | Tool::Forms);
            let resp = tab(ui, app, w, if others { app.tool.icon() } else { "☰" }, if others { app.tool.rail_label() } else { "Tools" }, others);
            let id = ui.make_persistent_id("all_tools");
            if resp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(id));
            }
            egui::popup::popup_above_or_below_widget(ui, id, &resp, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                ui.set_width(260.0);
                egui::Grid::new("all_tools_grid").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
                    for (i, tool) in Tool::ALL.into_iter().filter(|t| *t != Tool::View && t.here()).enumerate() {
                        let b = egui::Button::new(format!("{}  {}", tool.icon(), tool.rail_label())).min_size(egui::vec2(124.0, 40.0)).selected(app.tool == tool);
                        if ui.add(b).clicked() {
                            open(ctx, app, tool);
                            ui.memory_mut(|m| m.close_popup());
                        }
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
            });
        });
    });
}

fn open(ctx: &Context, app: &mut GlyphbindApp, tool: Tool) {
    app.tool = tool;
    app.click_tool = ClickTool::None;
    super::sidebar::set_phone_pages(ctx, false);
}

/// One tab of the bottom bar: an icon over a short label.
fn tab(ui: &mut Ui, app: &GlyphbindApp, w: f32, icon: &str, label: &str, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 52.0), Sense::click());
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
