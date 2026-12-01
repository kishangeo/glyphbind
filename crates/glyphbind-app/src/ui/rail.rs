//! The vertical tool rail on the far left. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, Sense, SidePanel};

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
        for tool in shown {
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
