//! Right panel: options and actions for the active tool.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::sync::Arc;

use egui::{Context, RichText, ScrollArea, Ui};
use glyphbind_core::forms::{set_field_value, FieldKind};
use glyphbind_core::inspect::update_metadata;
use glyphbind_core::pages::{self, parse_page_ranges};
use glyphbind_core::preflight::Severity;
use glyphbind_core::security::{optimize_document, sanitize_document};
use glyphbind_core::stamp::{expand_template, stamp_pages, Anchor};

use super::sidebar::{comments_list, human_size};
use super::{anchor_combo, color_edit, hint, primary, scope_picker, section, style_editor, wide};
use crate::actions;
use crate::state::{ClickTool, GlyphbindApp, JobResult, Tool, PAPER};
use crate::theme;

/// Narrow screens: the full-width tool panel can be slid away to see the page (a small button
/// brings it back). Remembered per frame in egui's memory, reset when the tool changes.
const PANEL_HIDDEN: &str = "tool_panel_hidden";

pub fn show(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    if app.tool == Tool::View || super::sidebar::phone_pages(ctx) {
        return;
    }
    if super::compact(ctx) {
        let key = egui::Id::unique(PANEL_HIDDEN);
        let (hidden, for_tool): (bool, Option<Tool>) = ctx.data(|d| d.get_temp(key)).unwrap_or((false, None));
        let hidden = hidden && for_tool == Some(app.tool);
        if hidden {
            // A button over the page's bottom-right corner opens the panel again.
            let free = root.available_rect_before_wrap();
            egui::Area::new(egui::Id::unique("tool_panel_reopen")).fixed_pos(free.right_bottom() - egui::vec2(16.0, 16.0)).pivot(egui::Align2::RIGHT_BOTTOM).order(egui::Order::Foreground).show(ctx, |ui| {
                let b = egui::Button::new(RichText::new(format!("{}  {}", app.tool.icon(), app.tool.label())).size(16.0).color(egui::Color32::WHITE)).fill(theme::accent(app.dark)).corner_radius(22.0).min_size(egui::vec2(0.0, 44.0));
                if ui.add(b).on_hover_text("Show the tool panel").clicked() {
                    ctx.data_mut(|d| d.insert_temp(key, (false, Some(app.tool))));
                }
            });
            return;
        }
    }
    // Never more than about half the window, whatever a panel's contents ask for.
    let max_w = (ctx.content_rect().width() * 0.5).max(320.0);
    // Narrow screens: a sheet along the bottom, so the page stays in sight above it; drag its top
    // edge to make it taller or shorter.
    let phone = super::compact(ctx) && !super::lying(ctx);
    let grab = root.style().interaction.resize_grab_radius_side;
    // The keyboard squeezes the sheet: its height from before comes back when the keyboard goes.
    let (height, typing) = (egui::Id::unique("tool_sheet_height"), super::typing(ctx));
    let (before, squeezed) = ctx.data(|d| d.get_temp::<(f32, bool)>(height)).unwrap_or((140.0, false));
    let panel = if phone {
        let h = root.available_height();
        // Its edge, with the handle, is caught by a finger. (Only here: the side panels have
        // buttons that near to their edges.)
        root.style_mut().interaction.resize_grab_radius_side = 14.0;
        egui::Panel::bottom("tool_sheet").resizable(true).default_size(h * 0.6).max_size((h - 120.0).max(160.0)).min_size(if squeezed && !typing { before.min((h - 120.0).max(160.0)) } else { 140.0 })
    } else {
        // (Its own width for each tool: one that needs a wide panel left it wide for all others.)
        egui::Panel::right(egui::Id::unique(("tool_panel", app.tool.label()))).resizable(true).default_size(320.0).min_size(280.0).max_size(max_w)
    };
    let click_tool = app.click_tool;
    let shown = panel.show(root, |ui| {
        if phone {
            // The grab handle of the sheet.
            let top = ui.max_rect().center_top();
            ui.painter().rect_filled(egui::Rect::from_center_size(top + egui::vec2(0.0, 6.0), egui::vec2(36.0, 4.0)), 2.0, ui.visuals().weak_text_color());
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(app.tool.icon()).size(20.0).color(theme::accent(app.dark)));
            ui.label(RichText::new(app.tool.label()).heading().strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if super::close_button(ui, "×", "Close tool") {
                    app.tool = Tool::View;
                    app.click_tool = ClickTool::None;
                }
                // Narrow screens: slide the panel away to see (and use) the page.
                if super::compact(ui.ctx()) && ui.button("Show page").on_hover_text("Show the page; the tool stays on").clicked() {
                    let tool = app.tool;
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(PANEL_HIDDEN), (true, Some(tool))));
                }
            });
        });
        if super::typing(ctx) {
            // (The fields below keep their ids, and so the focus.)
            ui.skip_ahead_auto_ids(1);
        } else {
            hint(ui, app, app.tool.hint());
        }
        ui.separator();
        // Each tool keeps its own scroll position (one panel opened halfway down hid the next one's top).
        // Sideways too: a row wider than the panel scrolls inside it, and cannot push the panel off the window.
        let rows = ScrollArea::both().id_salt(("tool_panel", app.tool.label())).auto_shrink(false).show(ui, |ui| {
            ui.set_width(ui.available_width() - 6.0);
            match app.tool {
                Tool::View => {}
                Tool::Measure => measure_panel(ui, ctx, app),
                Tool::Library => library_panel(ui, ctx, app),
                Tool::Organize => organize(ui, ctx, app),
                Tool::Edit => edit(ui, app),
                Tool::Comment => comment(ui, app),
                Tool::Forms => forms(ui, app),
                Tool::Protect => protect(ui, app),
                Tool::Optimize => optimize(ui, app),
                Tool::Export => export(ui, ctx, app),
                Tool::Inspect => inspect(ui, app),
                Tool::Redact => redact(ui, app),
                Tool::Compare => compare(ui, ctx, app),
                Tool::Ocr => ocr(ui, ctx, app),
                Tool::Certificates => certificates(ui, ctx, app),
                Tool::Batch => batch(ui, ctx, app),
                Tool::Production => production(ui, ctx, app),
            }
            ui.add_space(20.0);
            super::keep_field_in_sight(ui);
        });
        // The panel widens to fit its widest row, as far as its cap; past that the row scrolls.
        // Not while a tool is being used on the page: at Fit width a wider panel makes the page
        // smaller, and the spot aimed at moved between two measurements.
        // Nor after it is put down: the page would shrink as soon as Esc ends a measurement. Once a
        // page tool has been used, the panel keeps its width until another tool is chosen.
        let used_id = egui::Id::unique("tool_panel_page_tool_used");
        let label = app.tool.label();
        let used = ui.data(|d| d.get_temp::<(&'static str, bool)>(used_id)).filter(|(l, _)| *l == label).is_some_and(|(_, u)| u)
            || click_tool != ClickTool::None;
        ui.data_mut(|d| d.insert_temp(used_id, (label, used)));
        if !used {
            ui.set_min_width((rows.content_size.x + 6.0).min(max_w - 20.0));
        }
    });
    if phone {
        ctx.data_mut(|d| d.insert_temp(height, (if typing { before } else { shown.response.rect.height() }, typing)));
    }
    root.style_mut().interaction.resize_grab_radius_side = grab;
    // Narrow screens: a tool that works on the page (sticky note, highlight, measure…) was
    // chosen: show the page to use it on.
    if super::compact(ctx) && app.click_tool != click_tool && app.click_tool != ClickTool::None {
        let tool = app.tool;
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PANEL_HIDDEN), (true, Some(tool))));
    }
}

pub fn delete_selected(app: &mut GlyphbindApp) {
    let p = app.target_pages();
    app.edit(|d| pages::delete_pages(d, &p).map(|_| format!("Deleted {} page(s)", p.len())));
    app.selection.clear();
}

/// Asks for a PDF, then runs `then` with it.
pub(crate) fn pick_pdf(app: &mut GlyphbindApp, title: &str, then: impl FnOnce(&mut GlyphbindApp, lopdf::Document) + 'static) {
    crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("PDF documents", &["pdf"]).set_title(title), |app, path| match lopdf::Document::load(&path) {
        Ok(d) => then(app, d),
        Err(e) => app.status_message = format!("⚠ {e}"),
    });
}

fn organize(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    let mut insert_scan = false;
    organize_inner(ui, app, &mut insert_scan);
    if insert_scan {
        actions::scan(app, ctx, true);
    }
}

fn organize_inner(ui: &mut Ui, app: &mut GlyphbindApp, insert_scan: &mut bool) {
    let targets = app.target_pages();
    let n = app.page_count();
    let what = if app.selection.is_empty() { format!("Page {}", app.selected_page) } else { format!("{} selected pages", targets.len()) };
    ui.label(RichText::new(what).strong());
    crate::ui::row(ui, |ui| {
        if crate::ui::small(ui, "Select all").on_hover_text("Select all").clicked() {
            app.selection = (1..=n).collect();
        }
        if crate::ui::small(ui, "Odd").on_hover_text("Odd").clicked() {
            app.selection = (1..=n).step_by(2).collect();
        }
        if crate::ui::small(ui, "Even").on_hover_text("Even").clicked() {
            app.selection = (2..=n).step_by(2).collect();
        }
        if crate::ui::small(ui, "None").on_hover_text("None").clicked() {
            app.selection.clear();
        }
    });

    section(ui, "Pages");
    ui.columns(2, |c| {
        if wide(&mut c[0], "↺ Rotate left").clicked() {
            let p = targets.clone();
            app.edit(|d| pages::rotate_pages(d, &p, -90).map(|_| format!("Rotated {} page(s) left", p.len())));
        }
        if wide(&mut c[1], "↻ Rotate right").clicked() {
            let p = targets.clone();
            app.edit(|d| pages::rotate_pages(d, &p, 90).map(|_| format!("Rotated {} page(s) right", p.len())));
        }
        if wide(&mut c[0], "⏶ Move to start").clicked() {
            let p = targets.clone();
            app.edit(|d| pages::move_pages(d, &p, 1).map(|_| "Moved to start".to_string()));
            app.selection.clear();
        }
        if wide(&mut c[1], "⏷ Move to end").clicked() {
            let p = targets.clone();
            app.edit(|d| pages::move_pages(d, &p, n + 1).map(|_| "Moved to end".to_string()));
            app.selection.clear();
        }
    });
    if wide(ui, "🗑 Delete").clicked() {
        delete_selected(app);
    }

    section(ui, "Insert");
    crate::ui::row(ui, |ui| {
        ui.label("Blank page");
        egui::ComboBox::from_id_salt("blank").selected_text(PAPER[app.blank_size].0).show_ui(ui, |ui| {
            for (i, p) in PAPER.iter().enumerate() {
                ui.selectable_value(&mut app.blank_size, i, p.0);
            }
        });
    });
    ui.columns(2, |c| {
        let (_, w, h) = PAPER[app.blank_size];
        let cur = app.selected_page;
        if wide(&mut c[0], "Before page").clicked() {
            app.edit(|d| pages::insert_blank_page(d, cur - 1, w, h).map(|_| format!("Inserted a blank page before page {cur}")));
        }
        if wide(&mut c[1], "After page").clicked() {
            app.edit(|d| pages::insert_blank_page(d, cur, w, h).map(|_| format!("Inserted a blank page after page {cur}")));
        }
    });
    if cfg!(windows) && wide(ui, "📠 Insert a page from the scanner…").clicked() {
        app.status_message = "Waiting for the scanner…".into();
        *insert_scan = true;
    }
    if wide(ui, "📂 Insert pages from a file…").clicked() {
        pick_pdf(app, "Insert pages after the current page", |app, other| {
            let cur = app.selected_page;
            app.edit(|d| pages::insert_document(d, other, cur).map(|k| format!("Inserted {k} page(s) after page {cur}")));
        });
    }
    if wide(ui, "↔ Replace pages with a file…").on_hover_text("Replaces the selected range (first to last selected page)").clicked() {
        let (a, b) = (*targets.first().unwrap_or(&1), *targets.last().unwrap_or(&1));
        pick_pdf(app, "Replace the selected pages with", move |app, other| {
            app.edit(|d| pages::replace_pages(d, a, b, other).map(|k| format!("Replaced pages {a}-{b} with {k} page(s)")));
            app.selection.clear();
        });
    }

    section(ui, "Extract & split");
    if wide(ui, "📤 Extract selected pages…").clicked() {
        if let Some(s) = &app.session {
            match pages::extract_pages(&s.document, &targets) {
                Ok(doc) => {
                    let name = format!("{}_pages.pdf", actions::stem(app));
                    actions::save_new_document(app, doc, &name);
                }
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        }
    }
    crate::ui::row(ui, |ui| {
        ui.selectable_value(&mut app.split_mode, 0, "By pages");
        ui.selectable_value(&mut app.split_mode, 1, "By size");
        ui.selectable_value(&mut app.split_mode, 2, "By bookmarks");
    });
    crate::ui::row(ui, |ui| match app.split_mode {
        0 => {
            ui.label("Split every");
            ui.add(egui::DragValue::new(&mut app.split_every).range(1..=n.max(1)));
            ui.label("page(s)");
        }
        1 => {
            ui.label("Files of at most");
            ui.add(egui::DragValue::new(&mut app.split_mb).range(0.1..=2000.0).speed(0.1).suffix(" MB"));
        }
        _ => {
            ui.label("One file per top-level bookmark");
        }
    });
    if wide(ui, "✂ Split into files…").clicked() {
        split(app);
    }

    section(ui, "Page labels");
    hint(ui, app, "Number front matter i, ii, iii and the body 1, 2, 3 — shown in thumbnails and readers.");
    let mut remove = None;
    for (i, r) in app.label_ranges.iter().enumerate() {
        crate::ui::row(ui, |ui| {
            ui.label(format!("From page {}: {}{} (start {})", r.first_page, r.prefix, r.style.label(), r.start));
            if crate::ui::small(ui, "×").on_hover_text("Remove this page-label range").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        let mut ranges = app.label_ranges.clone();
        ranges.remove(i);
        app.edit(|d| glyphbind_core::outline::set_page_labels(d, &ranges).map(|_| "Updated page labels".to_string()));
    }
    egui::Grid::new("labels").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        let r = &mut app.label_new;
        ui.label("From page");
        ui.add(egui::DragValue::new(&mut r.first_page).range(1..=n.max(1)));
        ui.end_row();
        ui.label("Style");
        egui::ComboBox::from_id_salt("label_style").selected_text(r.style.label()).show_ui(ui, |ui| {
            for st in glyphbind_core::outline::LabelStyle::ALL {
                ui.selectable_value(&mut r.style, st, st.label());
            }
        });
        ui.end_row();
        ui.label("Prefix");
        ui.add(egui::TextEdit::singleline(&mut r.prefix).desired_width(120.0));
        ui.end_row();
        ui.label("Start at");
        ui.add(egui::DragValue::new(&mut r.start).range(1..=99_999));
        ui.end_row();
    });
    ui.columns(2, |c| {
        if wide(&mut c[0], "➕ Add range").clicked() {
            let mut ranges = app.label_ranges.clone();
            ranges.retain(|r| r.first_page != app.label_new.first_page);
            ranges.push(app.label_new.clone());
            app.edit(|d| glyphbind_core::outline::set_page_labels(d, &ranges).map(|_| "Updated page labels".to_string()));
        }
        if wide(&mut c[1], "Reset to 1, 2, 3").clicked() {
            app.edit(|d| glyphbind_core::outline::set_page_labels(d, &[]).map(|_| "Removed page labels".to_string()));
        }
    });
    transitions_section(ui, app);
    print_layouts(ui, app);
    super::more::organize(ui, app);
}

/// Acrobat's field Properties: tooltip, read-only, required, multi-line, limit, alignment,
/// font size, colours, default value.
fn field_look(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::forms::{field_props, set_field_props};
    egui::CollapsingHeader::new(RichText::new("Field properties").strong()).id_salt("field_look").show(ui, |ui| {
        let names: Vec<String> = app.fields.iter().filter(|f| f.kind != FieldKind::Signature).map(|f| f.name.clone()).collect();
        egui::ComboBox::from_id_salt("look_field").selected_text(if app.look_field.is_empty() { "Choose a field".to_string() } else { app.look_field.clone() }).width(200.0).show_ui(ui, |ui| {
            for n in &names {
                ui.selectable_value(&mut app.look_field, n.clone(), n);
            }
        });
        let Some(field) = app.fields.iter().find(|f| f.name == app.look_field).cloned() else { return };
        if app.look_loaded != app.look_field {
            app.look_loaded = app.look_field.clone();
            if let Some(s) = &app.session {
                app.look = field_props(&s.document, &field);
            }
        }
        let p = &mut app.look;
        ui.add(egui::TextEdit::singleline(&mut p.tooltip).hint_text("Tooltip (also read by screen readers)").desired_width(f32::INFINITY));
        crate::ui::row(ui, |ui| {
            ui.checkbox(&mut p.read_only, "Read only");
            ui.checkbox(&mut p.required, "Required");
        });
        if field.kind == FieldKind::Text {
            crate::ui::row(ui, |ui| {
                ui.checkbox(&mut p.multiline, "Multi-line");
                ui.add(egui::DragValue::new(&mut p.max_len).range(0..=10_000).prefix("Limit ").suffix(" chars"));
            });
            crate::ui::row(ui, |ui| {
                for (i, n) in ["Left", "Centre", "Right"].iter().enumerate() {
                    ui.selectable_value(&mut p.align, i as u8, *n);
                }
                ui.add(egui::DragValue::new(&mut p.font_size).range(0.0..=72.0).speed(0.5).suffix(" pt")).on_hover_text("0 = fit the box");
            });
            ui.add(egui::TextEdit::singleline(&mut p.default).hint_text("Default value").desired_width(f32::INFINITY));
        }
        crate::ui::row(ui, |ui| {
            for (label, slot, fallback) in [("Border", &mut p.border, [0.0, 0.0, 0.0]), ("Fill", &mut p.fill, [1.0, 1.0, 0.85])] {
                let mut on = slot.is_some();
                if ui.checkbox(&mut on, label).changed() {
                    *slot = on.then_some(fallback);
                }
                if let Some(c) = slot.as_mut() {
                    ui.color_edit_button_rgb(c);
                }
            }
        });
        if ui.button("Apply").clicked() {
            let p = app.look.clone();
            app.edit(|d| set_field_props(d, &field, &p).map(|_| format!("Updated \"{}\"", field.name)));
        }
    });
}

/// Format and calculation of a text field, and the calculation order.
fn field_properties(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::formcalc::{self as fc, Calculation, Format};
    egui::CollapsingHeader::new(RichText::new("Field format and calculation").strong()).id_salt("field_props").show(ui, |ui| {
        let texts: Vec<String> = app.fields.iter().filter(|f| f.kind == FieldKind::Text).map(|f| f.name.clone()).collect();
        if texts.is_empty() {
            hint(ui, app, "Add a text field first.");
            return;
        }
        egui::ComboBox::from_id_salt("fp_field").selected_text(if app.fp_field.is_empty() { "Choose a text field".to_string() } else { app.fp_field.clone() }).width(200.0).show_ui(ui, |ui| {
            for n in &texts {
                ui.selectable_value(&mut app.fp_field, n.clone(), n);
            }
        });
        if !texts.contains(&app.fp_field) {
            return;
        }
        // Load the chosen field's settings once.
        if app.fp_loaded != app.fp_field {
            app.fp_loaded = app.fp_field.clone();
            let (doc, id) = match (&app.session, app.fields.iter().find(|f| f.name == app.fp_field)) {
                (Some(s), Some(f)) => (&s.document, f.id),
                _ => return,
            };
            match fc::field_format(doc, id) {
                Format::None => app.fp_format = 0,
                Format::Number { decimals, currency, .. } => (app.fp_format, app.fp_decimals, app.fp_currency) = (1, decimals, currency),
                Format::Percent { decimals } => (app.fp_format, app.fp_decimals) = (2, decimals),
                Format::Date(p) => (app.fp_format, app.fp_date) = (3, p),
            }
            match fc::calculation(doc, id) {
                None => app.fp_calc = 0,
                Some(Calculation::Simple { op, fields }) => {
                    app.fp_calc = fc::OPS.iter().position(|(o, _)| *o == op).map(|i| i + 1).unwrap_or(0);
                    app.fp_calc_fields = fields;
                }
                Some(Calculation::Expression(e)) => (app.fp_calc, app.fp_expr) = (6, e),
                Some(Calculation::Script(js)) => (app.fp_calc, app.fp_script) = (7, js),
            }
            for (i, k) in ["K", "V", "F"].iter().enumerate() {
                app.fp_kvf[i] = fc::custom_script(doc, id, k).unwrap_or_default();
            }
        }
        crate::ui::row(ui, |ui| {
            ui.label("Format");
            egui::ComboBox::from_id_salt("fp_format").selected_text(["None", "Number", "Percentage", "Date"][app.fp_format]).show_ui(ui, |ui| {
                for (i, n) in ["None", "Number", "Percentage", "Date"].iter().enumerate() {
                    ui.selectable_value(&mut app.fp_format, i, *n);
                }
            });
        });
        match app.fp_format {
            1 | 2 => {
                crate::ui::row(ui, |ui| {
                    ui.add(egui::DragValue::new(&mut app.fp_decimals).range(0..=10).suffix(" decimals"));
                    if app.fp_format == 1 {
                        ui.add(egui::TextEdit::singleline(&mut app.fp_currency).hint_text("Currency, e.g. ₹").desired_width(70.0));
                    }
                });
            }
            3 => {
                crate::ui::row(ui, |ui| {
                    egui::ComboBox::from_id_salt("fp_date").selected_text(app.fp_date.clone()).show_ui(ui, |ui| {
                        for p in fc::DATE_PATTERNS {
                            ui.selectable_value(&mut app.fp_date, p.to_string(), p);
                        }
                    });
                    ui.add(egui::TextEdit::singleline(&mut app.fp_date).desired_width(100.0)).on_hover_text("d dd m mm mmm mmmm yy yyyy HH MM");
                });
            }
            _ => {}
        }
        crate::ui::row(ui, |ui| {
            ui.label("Calculate");
            let names = ["None", "Sum", "Product", "Average", "Minimum", "Maximum", "Expression", "Custom script"];
            egui::ComboBox::from_id_salt("fp_calc").selected_text(names[app.fp_calc]).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    ui.selectable_value(&mut app.fp_calc, i, *n);
                }
            });
        });
        if (1..=5).contains(&app.fp_calc) {
            for n in texts.iter().filter(|n| **n != app.fp_field) {
                let mut on = app.fp_calc_fields.contains(n);
                if ui.checkbox(&mut on, n).changed() {
                    if on {
                        app.fp_calc_fields.push(n.clone());
                    } else {
                        app.fp_calc_fields.retain(|x| x != n);
                    }
                }
            }
        } else if app.fp_calc == 6 {
            ui.add(egui::TextEdit::singleline(&mut app.fp_expr).hint_text("e.g. price * qty + shipping").desired_width(f32::INFINITY));
            hint(ui, app, "Field names with + − × ÷ and brackets; put \\ before a space in a name.");
        } else if app.fp_calc == 7 {
            ui.add(egui::TextEdit::multiline(&mut app.fp_script).code_editor().desired_rows(4).desired_width(f32::INFINITY).hint_text("event.value = this.getField(\"mass\").value / this.getField(\"volume\").value;"));
        }
        egui::CollapsingHeader::new("Keystroke, validation and format scripts").id_salt("fp_kvf").show(ui, |ui| {
            hint(ui, app, "JavaScript run when a value is typed (event.value; set event.rc = false to refuse it) and to show it.");
            for (i, label) in ["Keystroke", "Validate", "Format"].iter().enumerate() {
                ui.label(*label);
                ui.add(egui::TextEdit::multiline(&mut app.fp_kvf[i]).code_editor().desired_rows(2).desired_width(f32::INFINITY));
            }
        });
        if ui.button("Apply").clicked() {
            let name = app.fp_field.clone();
            let format = match app.fp_format {
                1 => Format::Number { decimals: app.fp_decimals, separator: true, currency: app.fp_currency.trim().to_string() },
                2 => Format::Percent { decimals: app.fp_decimals },
                3 => Format::Date(app.fp_date.trim().to_string()),
                _ => Format::None,
            };
            let calc = match app.fp_calc {
                0 => None,
                6 => Some(Calculation::Expression(app.fp_expr.trim().to_string())),
                7 => Some(Calculation::Script(app.fp_script.clone())),
                i => Some(Calculation::Simple { op: fc::OPS[i - 1].0.to_string(), fields: app.fp_calc_fields.iter().filter(|f| texts.contains(f)).cloned().collect() }),
            };
            let kvf = app.fp_kvf.clone();
            app.edit(|d| {
                fc::set_format(d, &name, &format)?;
                fc::set_calculation(d, &name, calc.as_ref())?;
                for (k, js) in ["K", "V", "F"].iter().zip(&kvf) {
                    // A built-in format keeps its own keystroke / format scripts.
                    if !(matches!(format, Format::None) || *k == "V") {
                        continue;
                    }
                    fc::set_custom_script(d, &name, k, js)?;
                }
                let n = fc::recalculate(d)?;
                Ok(format!("Updated \"{name}\"; {n} calculated field(s) changed"))
            });
        }
        let order = app.session.as_ref().map(|s| fc::calculation_order(&s.document)).unwrap_or_default();
        if !order.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new("Calculation order").strong());
            hint(ui, app, "Fields are worked out top to bottom; put a field after those it uses.");
            let mut swap = None;
            for (i, n) in order.iter().enumerate() {
                crate::ui::row(ui, |ui| {
                    if ui.add_enabled(i > 0, egui::Button::new("▲").small()).clicked() {
                        swap = Some(i - 1);
                    }
                    if ui.add_enabled(i + 1 < order.len(), egui::Button::new("▼").small()).clicked() {
                        swap = Some(i);
                    }
                    ui.label(n);
                });
            }
            if let Some(i) = swap {
                let mut o = order.clone();
                o.swap(i, i + 1);
                app.edit(|d| {
                    fc::set_calculation_order(d, &o)?;
                    fc::recalculate(d)?;
                    Ok("Calculation order changed".into())
                });
            }
            if crate::ui::small(ui, "Recalculate").clicked() {
                app.edit(|d| fc::recalculate(d).map(|n| format!("{n} calculated field(s) changed")));
            }
        }
    });
}

/// Document JavaScripts and the JavaScript console (Acrobat: Tools → JavaScript).
fn javascript_section(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::js;
    egui::CollapsingHeader::new(RichText::new("JavaScript").strong()).id_salt("javascript").show(ui, |ui| {
        let scripts = app.session.as_ref().map(|s| js::document_scripts(&s.document)).unwrap_or_default();
        ui.label(RichText::new(format!("Document scripts ({})", scripts.len())).strong());
        hint(ui, app, "Run before every field script; define shared functions here.");
        let mut edit = None;
        let mut remove = None;
        for (name, src) in &scripts {
            crate::ui::row(ui, |ui| {
                if crate::ui::small(ui, "✏").on_hover_text("Edit").clicked() {
                    edit = Some((name.clone(), src.clone()));
                }
                if crate::ui::small(ui, "🗑").on_hover_text("Remove").clicked() {
                    remove = Some(name.clone());
                }
                ui.label(name);
            });
        }
        if let Some((n, s)) = edit {
            (app.js_name, app.js_source) = (n, s);
        }
        if let Some(n) = remove {
            app.edit(|d| js::set_document_script(d, &n, "").map(|_| format!("Removed script \"{n}\"")));
        }
        ui.add(egui::TextEdit::singleline(&mut app.js_name).hint_text("Script name").desired_width(f32::INFINITY));
        ui.add(egui::TextEdit::multiline(&mut app.js_source).code_editor().desired_rows(4).desired_width(f32::INFINITY).hint_text("function density(m, v) { return m / v; }"));
        if ui.button("Save script").clicked() {
            let (n, s) = (app.js_name.clone(), app.js_source.clone());
            app.edit(|d| js::set_document_script(d, &n, &s).map(|_| format!("Saved script \"{n}\"")));
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Document actions").strong());
        hint(ui, app, "Scripts Acrobat runs when the document closes, saves or prints.");
        ui.horizontal_wrapped(|ui| {
            for (i, (k, label)) in js::DOC_ACTIONS.iter().enumerate() {
                let set = app.session.as_ref().is_some_and(|s| !js::document_action(&s.document, k).is_empty());
                if ui.selectable_label(app.doc_action == i, format!("{}{}", label.trim_start_matches("Document "), if set { " •" } else { "" })).clicked() {
                    app.doc_action = i;
                    app.doc_action_src = None;
                }
            }
        });
        let key = js::DOC_ACTIONS[app.doc_action.min(4)].0;
        if app.doc_action_src.is_none() {
            app.doc_action_src = Some(app.session.as_ref().map(|s| js::document_action(&s.document, key)).unwrap_or_default());
        }
        if let Some(src) = app.doc_action_src.as_mut() {
            ui.add(egui::TextEdit::multiline(src).code_editor().desired_rows(3).desired_width(f32::INFINITY).hint_text("app.alert(\"Remember to sign the form.\");"));
        }
        if ui.button("Save action").on_hover_text("Empty removes it").clicked() {
            let src = app.doc_action_src.clone().unwrap_or_default();
            app.edit(|d| js::set_document_action(d, key, &src).map(|_| if src.trim().is_empty() { format!("Removed the {key} action") } else { format!("Saved the {key} action") }));
            app.doc_action_src = None;
        }
        ui.add_space(6.0);
        let page = app.selected_page;
        ui.label(RichText::new(format!("Page actions (page {page})")).strong());
        if app.page_actions.as_ref().is_none_or(|p| p.0 != page) {
            let (o, c) = app.session.as_ref().map(|s| (js::page_action(&s.document, page, "O"), js::page_action(&s.document, page, "C"))).unwrap_or_default();
            app.page_actions = Some((page, o, c));
        }
        if let Some((_, o, c)) = app.page_actions.as_mut() {
            ui.label("When the page opens");
            ui.add(egui::TextEdit::multiline(o).code_editor().desired_rows(2).desired_width(f32::INFINITY));
            ui.label("When the page closes");
            ui.add(egui::TextEdit::multiline(c).code_editor().desired_rows(2).desired_width(f32::INFINITY));
        }
        if ui.button("Save page actions").clicked() {
            if let Some((p, o, c)) = app.page_actions.clone() {
                app.edit(|d| js::set_page_action(d, p, "O", &o).and_then(|_| js::set_page_action(d, p, "C", &c)).map(|_| format!("Saved the actions of page {p}")));
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Console").strong());
        hint(ui, app, "this.getField(\"name\").value, numPages, info, app.alert, console.println, util.printf…; field changes are kept.");
        ui.add(egui::TextEdit::multiline(&mut app.js_console).code_editor().desired_rows(3).desired_width(f32::INFINITY));
        crate::ui::row(ui, |ui| {
            if ui.button("▶ Run").clicked() {
                let src = app.js_console.clone();
                let mut out = Vec::new();
                app.edit(|d| match js::console(d, &src) {
                    Ok(r) => {
                        out.extend(r.log.iter().cloned());
                        out.extend(r.alerts.iter().map(|a| format!("⚠ {a}")));
                        if !r.result.is_empty() {
                            out.push(format!("→ {}", r.result));
                        }
                        Ok(format!("Script ran; {} field(s) changed", r.changes.len()))
                    }
                    Err(e) => {
                        out.push(format!("✖ {e}"));
                        Err(e)
                    }
                });
                app.js_output.extend(out);
                let n = app.js_output.len();
                if n > 200 {
                    app.js_output.drain(..n - 200);
                }
            }
            if ui.button("Clear").clicked() {
                app.js_output.clear();
            }
        });
        egui::ScrollArea::vertical().id_salt("js_out").max_height(140.0).show(ui, |ui| {
            for l in &app.js_output {
                ui.label(RichText::new(l).monospace().small());
            }
        });
    });
}

/// Page transitions for full-screen mode (Acrobat: Organize Pages → Page Transitions).
/// N-up, booklet and poster layouts (Acrobat's Print dialog), saved as a new PDF to print.
fn print_layouts(ui: &mut Ui, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new(RichText::new("Print layouts").strong()).id_salt("print_layouts").show(ui, |ui| {
        hint(ui, app, "Makes a new PDF laid out for printing; comments and filled fields are drawn in.");
        crate::ui::row(ui, |ui| {
            ui.selectable_value(&mut app.layout_mode, 0, "Pages per sheet");
            ui.selectable_value(&mut app.layout_mode, 1, "Booklet");
            ui.selectable_value(&mut app.layout_mode, 2, "Poster");
        });
        match app.layout_mode {
            0 => {
                crate::ui::row(ui, |ui| {
                    ui.add(egui::DragValue::new(&mut app.nup.0).range(1..=8).prefix("Across "));
                    ui.add(egui::DragValue::new(&mut app.nup.1).range(1..=8).prefix("Down "));
                    ui.checkbox(&mut app.nup_border, "Frame");
                });
            }
            1 => {
                hint(ui, app, "Print double-sided, flipping on the short edge, then fold the stack in the middle.");
            }
            _ => {
                crate::ui::row(ui, |ui| {
                    ui.add(egui::DragValue::new(&mut app.poster_scale).range(10.0..=2000.0).suffix(" %").prefix("Size "));
                    ui.add(egui::DragValue::new(&mut app.poster_overlap).range(0.0..=144.0).suffix(" pt").prefix("Overlap "));
                });
                crate::ui::row(ui, |ui| {
                    ui.label("Tiles");
                    ui.selectable_value(&mut app.poster_a4, true, "A4");
                    ui.selectable_value(&mut app.poster_a4, false, "Letter");
                });
            }
        }
        if ui.button("Make the layout…").clicked() {
            let Some(s) = &app.session else { return };
            use glyphbind_core::impose;
            let made = match app.layout_mode {
                0 => impose::n_up(&s.document, app.nup.0, app.nup.1, None, app.nup_border),
                1 => impose::booklet(&s.document),
                _ => impose::poster(&s.document, app.poster_scale / 100.0, if app.poster_a4 { (595.28, 841.89) } else { (612.0, 792.0) }, app.poster_overlap),
            };
            let name = format!("{}_{}.pdf", actions::stem(app), ["n-up", "booklet", "poster"][app.layout_mode.min(2) as usize]);
            match made {
                Ok(mut doc) => {
                    if let Some(path) = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(&name).save_file() {
                        match doc.save(&path) {
                            Ok(_) => app.open_path(path),
                            Err(e) => app.status_message = format!("⚠ {e}"),
                        }
                    }
                }
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        }
    });
}

fn transitions_section(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::pages::{set_transition, TRANSITIONS};
    egui::CollapsingHeader::new(RichText::new("Page transitions").strong()).id_salt("transitions").show(ui, |ui| {
        hint(ui, app, "How the selected pages (or this one) appear in full-screen mode, here and in Acrobat.");
        let t = &mut app.trans;
        crate::ui::row(ui, |ui| {
            egui::ComboBox::from_id_salt("trans_style").selected_text(TRANSITIONS.iter().find(|(c, _)| *c == t.style).map(|(_, n)| *n).unwrap_or("None")).show_ui(ui, |ui| {
                for (code, name) in TRANSITIONS {
                    ui.selectable_value(&mut t.style, code.to_string(), name);
                }
            });
            ui.add(egui::DragValue::new(&mut t.duration).range(0.1..=10.0).speed(0.05).suffix(" s"));
        });
        if matches!(t.style.as_str(), "Wipe" | "Push" | "Cover" | "Uncover" | "Fly" | "Glitter") {
            egui::ComboBox::from_id_salt("trans_dir").selected_text(match t.direction { 90 => "Up", 180 => "Left", 270 => "Down", _ => "Right" }).show_ui(ui, |ui| {
                for (d, n) in [(0, "Right"), (90, "Up"), (180, "Left"), (270, "Down")] {
                    ui.selectable_value(&mut t.direction, d, n);
                }
            });
        }
        if matches!(t.style.as_str(), "Split" | "Blinds") {
            ui.checkbox(&mut t.horizontal, "Horizontal");
        }
        if matches!(t.style.as_str(), "Split" | "Box") {
            ui.checkbox(&mut t.inward, "Inward");
        }
        crate::ui::row(ui, |ui| {
            let mut on = t.advance.is_some();
            if ui.checkbox(&mut on, "Next page after").changed() {
                t.advance = on.then_some(5.0);
            }
            if let Some(a) = t.advance.as_mut() {
                ui.add(egui::DragValue::new(a).range(0.5..=600.0).speed(0.2).suffix(" s"));
            }
        });
        let pages = app.target_pages();
        crate::ui::row(ui, |ui| {
            if ui.button("Apply").clicked() {
                let t = app.trans.clone();
                app.edit(|d| set_transition(d, &pages, Some(&t)).map(|n| format!("Transition set on {n} page(s)")));
            }
            if ui.button("Remove").clicked() {
                app.edit(|d| set_transition(d, &pages, None).map(|n| format!("Transitions removed from {n} page(s)")));
            }
            if ui.button("🖵 Full screen").on_hover_text(crate::ui::keys("Ctrl+L; Esc to leave")).clicked() {
                super::present::enter(ui.ctx(), app);
            }
        });
    });
}

fn split(app: &mut GlyphbindApp) {
    let Some(s) = &app.session else { return };
    let Some(dir) = crate::dialog::FileDialog::new().set_title("Folder for the split files").pick_folder() else { return };
    let stem = actions::stem(app);
    let by = match app.split_mode {
        0 => pages::SplitBy::Pages(app.split_every),
        1 => pages::SplitBy::Size((app.split_mb * 1_048_576.0) as u64),
        _ => pages::SplitBy::Bookmarks,
    };
    app.status_message = match pages::split_by(&s.document, by) {
        Ok(parts) => {
            let total = parts.len();
            let mut err = None;
            for (name, mut part) in parts {
                if let Err(e) = part.save(dir.join(format!("{stem}_{name}.pdf"))) {
                    err = Some(e.to_string());
                    break;
                }
            }
            match err {
                Some(e) => format!("⚠ Split failed: {e}"),
                None => format!("Wrote {total} files to {}", dir.display()),
            }
        }
        Err(e) => format!("⚠ {e}"),
    };
}

fn click_tool_button(ui: &mut Ui, app: &mut GlyphbindApp, tool: ClickTool, label: &str) {
    let on = app.click_tool == tool;
    // A framed button, lit while the tool is on (a plain label looked like text, not a button).
    let resp = ui.add_sized([ui.available_width(), 30.0], egui::Button::new(super::instruction(label)).selected(on)).on_hover_text(crate::ui::hover_name(label));
    if super::commands::CLICK_TOOLS.iter().any(|(t, _, _)| *t == tool) {
        super::commands::pin_menu(&resp, &super::commands::click_tool_id(tool));
    }
    if resp.clicked() {
        app.click_tool = if on { ClickTool::None } else { tool };
        app.poly_points.clear(); // a new tool starts a new outline
        app.tool = if app.tool == Tool::Organize { Tool::View } else { app.tool };
    }
}

fn edit(ui: &mut Ui, app: &mut GlyphbindApp) {
    section(ui, "Edit existing text");
    hint(ui, app, "Select text on the page, type the replacement in the bar above the page, press Replace.");
    click_tool_button(ui, app, ClickTool::SelectText, "🔡 Select text");

    section(ui, "Links");
    let web = app.session.as_ref().map(|s| glyphbind_core::patterns::web_links(&s.document)).unwrap_or_default();
    if !web.is_empty() {
        egui::CollapsingHeader::new(format!("Web links ({})", web.len())).show(ui, |ui| {
            let mut go = None;
            for (p, url) in web.iter().take(300) {
                crate::ui::row(ui, |ui| {
                    if ui.link(format!("p.{p}")).clicked() {
                        go = Some(*p);
                    }
                    ui.label(RichText::new(url).small());
                });
            }
            if let Some(p) = go {
                app.select_page(p);
            }
        });
        if wide(ui, "Remove all links").clicked() {
            app.edit(|d| glyphbind_core::patterns::remove_all_links(d).map(|n| format!("Removed {n} link(s)")));
        }
    }
    if wide(ui, "🔗 Link web addresses, DOIs and e-mails").on_hover_text("Makes every web address, DOI and e-mail address printed in the text clickable (addresses broken over two lines included); text that already has a link is left alone").clicked() {
        app.edit(|d| glyphbind_core::patterns::link_addresses(d).map(|n| if n == 0 { "No unlinked addresses found".to_string() } else { format!("Linked {n} address(es)") }));
    }

    section(ui, "Images on the page");
    click_tool_button(ui, app, ClickTool::SelectImage, "👆 Select / move / resize an image");
    click_tool_button(ui, app, ClickTool::Snapshot, "📷 Snapshot: copy an area as a picture");
    if let Some((page, op, _)) = app.image_sel {
        ui.columns(3, |c| {
            if wide(&mut c[0], "Replace…").clicked() {
                crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg"]), move |app, path| {
                    match std::fs::read(&path) {
                        Ok(data) => app.edit(|d| glyphbind_core::media::replace_image(d, page, op, &data).map(|_| "Replaced the image".to_string())),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                });
                app.image_sel = None;
            }
            if wide(&mut c[1], "Save as…").clicked() {
                save_selected_image(app, page, op);
            }
            if wide(&mut c[2], "Delete").clicked() {
                app.edit(|d| glyphbind_core::media::delete_image(d, page, op).map(|_| "Deleted the image".to_string()));
                app.image_sel = None;
            }
        });
        use glyphbind_core::media::ImageTurn;
        ui.columns(4, |c| {
            for (i, (turn, label, tip)) in [(ImageTurn::FlipHorizontal, "⇔", "Flip horizontally"), (ImageTurn::FlipVertical, "↕", "Flip vertically"), (ImageTurn::CounterClockwise, "⟲", "Rotate counter-clockwise"), (ImageTurn::Clockwise, "⟳", "Rotate clockwise")].into_iter().enumerate() {
                if wide(&mut c[i], label).on_hover_text(tip).clicked() {
                    app.edit(|d| glyphbind_core::media::turn_image(d, page, op, turn).map(|_| format!("{tip}: done")));
                    app.image_sel = None;
                }
            }
        });
    }
    if wide(ui, "Export all images…").clicked() {
        export_all_images(app);
    }

    section(ui, "Add an image");
    crate::ui::row(ui, |ui| {
        if ui.button("🖼 Choose image…").on_hover_text("Choose image").clicked() {
            crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg"]), move |app, path| {
                match std::fs::read(&path) {
                    Ok(data) => {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        app.image_data = Some((name, data));
                        app.click_tool = ClickTool::Image;
                    }
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            });
        }
        if let Some((name, _)) = &app.image_data {
            ui.label(RichText::new(name).small());
        }
    });
    if app.image_data.is_some() {
        crate::ui::row(ui, |ui| {
            ui.label("Opacity");
            ui.add(egui::Slider::new(&mut app.image_opacity, 0.1..=1.0).show_value(true)).on_hover_text("Below 1 the image is see-through: lay a map (EBSD, EDS) over the micrograph of the same area, then move and resize it with Select image until they line up");
        });
        click_tool_button(ui, app, ClickTool::Image, "✚ Drag out where it goes");
        click_tool_button(ui, app, ClickTool::AlignOverlay, "📐 Line up an overlay (2 features)");
        if app.click_tool != ClickTool::AlignOverlay {
            app.align_pts.clear(); // a fresh start each time the tool is chosen
        }
    }

    section(ui, "Video & sound");
    crate::ui::row(ui, |ui| {
        if ui.button("🎬 Choose video or sound…").on_hover_text("Choose video or sound").clicked() {
            crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Video and sound", &["mp4", "m4v", "mov", "avi", "wmv", "webm", "mp3", "m4a", "wav"]), move |app, path| {
                match std::fs::read(&path) {
                    Ok(data) => {
                        app.media_file = Some((path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), data));
                        app.click_tool = ClickTool::Media;
                    }
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            });
        }
        if let Some((name, data)) = &app.media_file {
            ui.label(RichText::new(format!("{name} ({})", human_size(data.len()))).small());
        }
    });
    if app.media_file.is_some() {
        click_tool_button(ui, app, ClickTool::Media, "✚ Drag out where it plays");
        hint(ui, app, "The file is embedded in the PDF. Readers that support PDF multimedia play it when the area is clicked; in Glyphbind, play it from Inspect → Video, sound & 3D.");
    }

    section(ui, "Link");
    crate::ui::row(ui, |ui| {
        ui.selectable_value(&mut app.link_to_page, false, "Web address");
        ui.selectable_value(&mut app.link_to_page, true, "Page");
    });
    if app.link_to_page {
        let n = app.page_count().max(1);
        ui.add(egui::DragValue::new(&mut app.link_page).range(1..=n).prefix("Page "));
    } else {
        ui.add(egui::TextEdit::singleline(&mut app.link_url).desired_width(f32::INFINITY));
    }
    click_tool_button(ui, app, ClickTool::Link, "✚ Drag over the link area");

    section(ui, "Add text");
    ui.add(egui::TextEdit::multiline(&mut app.new_text).desired_rows(2).desired_width(f32::INFINITY).hint_text("Text to place"));
    style_editor(ui, &mut app.text_style, false, false);
    click_tool_button(ui, app, ClickTool::AddText, "✚ Click on the page to place");

    section(ui, "Watermark");
    ui.add(egui::TextEdit::singleline(&mut app.watermark.text).desired_width(f32::INFINITY));
    crate::ui::row(ui, |ui| {
        ui.label("Position");
        anchor_combo(ui, "wm_anchor", &mut app.watermark.anchor);
    });
    style_editor(ui, &mut app.watermark.style, true, true);
    scope_picker(ui, "wm_scope", &mut app.watermark.scope, &mut app.watermark.range);
    if let Ok(p) = app.scope_pages(app.watermark.scope, &app.watermark.range) {
        let (text, anchor, style) = (app.watermark.text.clone(), app.watermark.anchor, app.watermark.style);
        super::more::preview_button(ui, app, "watermark", move |d| stamp_pages(d, &p, anchor, &style, |_, _| text.clone()).map(|_| ()));
    }
    if primary(ui, app, "Add watermark").clicked() {
        match app.scope_pages(app.watermark.scope, &app.watermark.range) {
            Ok(p) => {
                let (text, anchor, style) = (app.watermark.text.clone(), app.watermark.anchor, app.watermark.style);
                app.edit(|d| stamp_pages(d, &p, anchor, &style, |_, _| text.clone()).map(|k| format!("Watermarked {k} page(s)")));
            }
            Err(e) => app.status_message = format!("⚠ {e}"),
        }
    }

    section(ui, "Header & footer");
    hint(ui, app, "Use {page} and {total} for page numbers.");
    egui::Grid::new("hf").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        let labels = ["Header left", "Header center", "Header right", "Footer left", "Footer center", "Footer right"];
        for (i, l) in labels.iter().enumerate() {
            ui.label(*l);
            ui.add(egui::TextEdit::singleline(&mut app.header_footer.slots[i]).desired_width(160.0));
            ui.end_row();
        }
    });
    crate::ui::row(ui, |ui| {
        if crate::ui::small(ui, "Page numbers").on_hover_text("Footer: Page 1 of N").clicked() {
            app.header_footer.slots[4] = "Page {page} of {total}".into();
        }
        if crate::ui::small(ui, "Clear").on_hover_text("Clear").clicked() {
            app.header_footer.slots = Default::default();
        }
    });
    style_editor(ui, &mut app.header_footer.style, false, true);
    scope_picker(ui, "hf_scope", &mut app.header_footer.scope, &mut app.header_footer.range);
    if primary(ui, app, "Apply header & footer").clicked() {
        match app.scope_pages(app.header_footer.scope, &app.header_footer.range) {
            Ok(p) => {
                let slots = app.header_footer.slots.clone();
                let style = app.header_footer.style;
                let anchors = [Anchor::TopLeft, Anchor::TopCenter, Anchor::TopRight, Anchor::BottomLeft, Anchor::BottomCenter, Anchor::BottomRight];
                if slots.iter().all(|s| s.trim().is_empty()) {
                    app.status_message = "Type a header or footer first.".into();
                } else {
                    app.edit(|d| {
                        let mut pages_done = 0;
                        for (slot, anchor) in slots.iter().zip(anchors) {
                            if !slot.trim().is_empty() {
                                pages_done = stamp_pages(d, &p, anchor, &style, |pg, t| expand_template(slot, pg, t))?;
                            }
                        }
                        Ok(format!("Added header/footer to {pages_done} page(s)"))
                    });
                }
            }
            Err(e) => app.status_message = format!("⚠ {e}"),
        }
    }

    section(ui, "Bates numbering");
    egui::Grid::new("bates").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Prefix");
        ui.text_edit_singleline(&mut app.bates_prefix);
        ui.end_row();
        ui.label("Start at");
        ui.add(egui::DragValue::new(&mut app.bates_start).range(0..=99_999_999));
        ui.end_row();
        ui.label("Digits");
        ui.add(egui::DragValue::new(&mut app.bates_pad).range(1..=12));
        ui.end_row();
        ui.label("Position");
        anchor_combo(ui, "bates_anchor", &mut app.bates_anchor);
        ui.end_row();
    });
    hint(ui, app, &format!("Preview: {}{:0w$}", app.bates_prefix, app.bates_start, w = app.bates_pad));
    if primary(ui, app, "Apply Bates numbers").clicked() {
        let (prefix, start, pad, anchor) = (app.bates_prefix.clone(), app.bates_start, app.bates_pad, app.bates_anchor);
        app.edit(|d| {
            stamp_pages(d, &[], anchor, &Default::default(), |pg, _| format!("{prefix}{:0pad$}", start + pg as u64 - 1))
                .map(|k| format!("Stamped Bates numbers on {k} page(s)"))
        });
    }

    section(ui, "Crop pages");
    hint(ui, app, "Trim the visible area, in points (72 pt = 1 inch).");
    egui::Grid::new("crop").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
        for (i, l) in ["Left", "Bottom", "Right", "Top"].iter().enumerate() {
            ui.label(*l);
            ui.add(egui::DragValue::new(&mut app.crop[i]).range(0.0..=2000.0).speed(1.0));
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    scope_picker(ui, "crop_scope", &mut app.crop_scope, &mut app.crop_range);
    if primary(ui, app, "Crop").clicked() {
        match app.scope_pages(app.crop_scope, &app.crop_range) {
            Ok(p) => {
                let m = app.crop.map(f64::from);
                app.edit(|d| pages::crop_pages(d, &p, m).map(|k| format!("Cropped {k} page(s)")));
            }
            Err(e) => app.status_message = format!("⚠ {e}"),
        }
    }
    super::more::edit(ui, app);
}

/// Peer review: the reviewer report from the comments (with the manuscript's line numbers)
/// and the reference-list check.
fn peer_review(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::peerreview;
    hint(ui, app, "Comment the manuscript as usual; start a comment with \"Major:\" (or make it red) for a major point. The report gives each comment its line numbers (L42–45).");
    let report = |app: &GlyphbindApp| app.session.as_ref().map(|s| peerreview::reviewer_report(&s.document, &actions::stem(app)));
    ui.columns(2, |c| {
        if wide(&mut c[0], "📋 Copy report").on_hover_text("Major and minor comments with line numbers, ready to paste into the journal's form").clicked() {
            if let Some(r) = report(app) {
                c[0].ctx().copy_text(r);
                app.status_message = "Copied the reviewer report".into();
            }
        }
        if wide(&mut c[1], "💾 Save report…").clicked() {
            if let Some(r) = report(app) {
                let name = format!("{}_review.txt", actions::stem(app));
                if let Some(path) = crate::dialog::FileDialog::new().add_filter("Text", &["txt"]).set_file_name(&name).save_file() {
                    app.status_message = match std::fs::write(&path, r) {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => format!("⚠ {e}"),
                    };
                }
            }
        }
    });
    let check = |ui: &Ui, app: &mut GlyphbindApp, online: bool| {
        let Some(doc) = app.session.as_ref().map(|s| s.document.clone()) else { return };
        app.ref_issues = None;
        app.spawn_job(ui.ctx(), "Checking the references", move || {
            let refs = glyphbind_core::citations::reference_list(&doc);
            let dois = online.then(|| refs.entries.iter().filter(|r| glyphbind_core::reference::find_doi(&r.text).is_some()).count());
            JobResult::RefCheck(peerreview::check_references(&doc, online).map_err(|e| e.to_string()), refs.entries.len(), dois)
        });
    };
    ui.columns(2, |c| {
        if wide(&mut c[0], "📚 Check references").on_hover_text("References never cited in the text (no internet)").clicked() {
            check(&c[0], app, false);
        }
        if wide(&mut c[1], "🌐 …and DOIs online").on_hover_text("Also looks every DOI up on Crossref: unknown DOIs and retracted papers. Only the DOIs are sent.").clicked() {
            check(&c[1], app, true);
        }
    });
    if wide(ui, "📝 Check the manuscript").on_hover_text("Figures and tables without captions, never mentioned or out of order; abbreviations never explained; units written in two ways; word count (no internet)").clicked() {
        if let Some(doc) = app.session.as_ref().map(|s| s.document.clone()) {
            app.ms_issues = None;
            app.spawn_job(ui.ctx(), "Checking the manuscript", move || JobResult::Manuscript(peerreview::check_manuscript(&doc)));
        }
    }
    if let Some(issues) = app.ms_issues.clone() {
        // (The last one is the word count.)
        match issues.len() {
            0 | 1 => ui.label("✔ Nothing to correct found in the manuscript."),
            2 => ui.label("1 point to look at:"),
            n => ui.label(format!("{} points to look at:", n - 1)),
        };
        for i in issues {
            if ui.link(format!("p. {} · {}: {}", i.page, i.what, i.problem)).clicked() {
                app.select_page(i.page);
            }
        }
    }
    if wide(ui, "📚 Save the reference list as BibTeX…").on_hover_text("For Zotero (File → Import), JabRef or LaTeX. Entries with a DOI are filled in from Crossref unless offline mode is on.").clicked() {
        if let Some(doc) = app.session.as_ref().map(|s| s.document.clone()) {
            let name = format!("{}_references.bib", actions::stem(app));
            if let Some(path) = crate::dialog::FileDialog::new().add_filter("BibTeX", &["bib"]).set_file_name(&name).save_file() {
                let online = !glyphbind_core::net::is_offline();
                app.spawn_job(ui.ctx(), "Writing the reference list", move || {
                    JobResult::Status(match peerreview::references_bibtex(&doc, online).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => format!("⚠ {e}"),
                    })
                });
            }
        }
    }
    if let Some(issues) = app.ref_issues.clone() {
        if issues.is_empty() {
            ui.label("✔ No problems found in the reference list.");
        }
        for i in issues {
            if ui.link(format!("p. {} · {}: {}", i.page, i.what, i.problem)).on_hover_text("Go to the reference").clicked() {
                app.select_page(i.page);
            }
        }
    }
}

/// Response to reviewers: the reviewers' points (a pasted decision letter, or this PDF's
/// comments) laid out point by point, with room for the response and the changes.
fn response_letter(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::response;
    hint(ui, app, "Paste the decision letter (the reviewers' comments) below, or leave it empty to use the comments reviewers left in this PDF. Each reviewer's numbered points become Comment 1.1, 1.2, … with a Response and Changes to fill in.");
    ui.add(egui::TextEdit::multiline(&mut app.review_letter).hint_text("Reviewer #1:\n1. …\n2. …\n\nReviewer #2:\n…").desired_rows(5).desired_width(f32::INFINITY));
    // The letter is cheap to read every frame; the PDF's comments are read when a button is pressed.
    let from_pdf = app.review_letter.trim().is_empty();
    if !from_pdf {
        let points = response::parse_letter(&app.review_letter);
        let mut reviewers: Vec<&str> = points.iter().map(|p| p.reviewer.as_str()).collect();
        reviewers.dedup();
        ui.label(RichText::new(if points.is_empty() { "No points found in the text.".to_string() } else { format!("{} point(s): {}", points.len(), reviewers.join(", ")) }).small());
    }
    let points = || if from_pdf { app.session.as_ref().map(|s| response::points_from_comments(&s.document)).unwrap_or_default() } else { response::parse_letter(&app.review_letter) };
    let title = actions::stem(app);
    let (mut save, mut copy) = (false, false);
    ui.columns(2, |c| {
        save = wide(&mut c[0], "💾 Save as Word…").on_hover_text("Each comment quoted, then Response and Changes to fill in").clicked();
        copy = wide(&mut c[1], "📋 Copy as text").clicked();
    });
    if !(save || copy) {
        return;
    }
    let points = points();
    if points.is_empty() {
        app.status_message = if from_pdf { "This PDF has no comments: paste the decision letter instead.".into() } else { "No points found in the letter.".into() };
        return;
    }
    if save {
        let name = format!("{title}_response.docx");
        if let Some(path) = crate::dialog::FileDialog::new().add_filter("Word", &["docx"]).set_file_name(&name).save_file() {
            app.status_message = match response::response_docx(&points, &title).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                Ok(()) => format!("Saved {}", path.display()),
                Err(e) => format!("⚠ {e}"),
            };
        }
    }
    if copy {
        ui.ctx().copy_text(response::response_text(&points, &title));
        app.status_message = format!("Copied the response letter ({} points)", points.len());
    }
}

/// Opens the section `key` when Ctrl+K asked for it.
fn asked(app: &GlyphbindApp, key: &str) -> Option<bool> {
    (app.open_section.as_deref() == Some(key)).then_some(true)
}

/// Scrolls the section Ctrl+K asked for into view, once.
fn reached(app: &mut GlyphbindApp, key: &str, header: &egui::Response) {
    if app.open_section.as_deref() == Some(key) {
        header.scroll_to_me(Some(egui::Align::TOP));
        app.open_section = None;
    }
}

fn comment(ui: &mut Ui, app: &mut GlyphbindApp) {
    let r = egui::CollapsingHeader::new(RichText::new("🎓 Peer review").strong()).id_salt("peer_review").open(asked(app, "peer_review")).show(ui, |ui| peer_review(ui, app));
    reached(app, "peer_review", &r.header_response);
    let r = egui::CollapsingHeader::new(RichText::new("✉ Response to reviewers").strong()).id_salt("response_letter").open(asked(app, "response_letter")).show(ui, |ui| response_letter(ui, app));
    reached(app, "response_letter", &r.header_response);
    let open = std::mem::take(&mut app.spell_open).then_some(true);
    egui::CollapsingHeader::new(RichText::new("✓ Spelling").strong()).open(open).show(ui, |ui| spelling(ui, app));
    section(ui, "Text");
    ui.columns(2, |c| {
        click_tool_button(&mut c[0], app, ClickTool::Highlight, "🖊 Highlight");
        click_tool_button(&mut c[1], app, ClickTool::Underline, "U  Underline");
        click_tool_button(&mut c[0], app, ClickTool::StrikeOut, "S  Strike out");
        click_tool_button(&mut c[1], app, ClickTool::SelectText, "🔡 Select");
    });
    section(ui, "Notes & text");
    ui.columns(2, |c| {
        click_tool_button(&mut c[0], app, ClickTool::Note, "💬 Sticky note");
        click_tool_button(&mut c[1], app, ClickTool::FreeText, "T Text box");
    });
    if wide(ui, "📎 Attach a file as a comment").on_hover_text("Pick a file, then click where its paper clip goes").clicked() {
        crate::dialog::pick_file(app, crate::dialog::FileDialog::new().set_title("File to attach"), move |app, path| {
            match std::fs::read(&path) {
                Ok(data) => {
                    app.pending_file = Some((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), data));
                    app.click_tool = ClickTool::AttachFile;
                }
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        });
    }
    crate::ui::row(ui, |ui| {
        ui.label("Text box size");
        ui.add(egui::Slider::new(&mut app.free_text_size, 6.0..=36.0).suffix(" pt"));
    });
    section(ui, "Drawing");
    ui.columns(2, |c| {
        click_tool_button(&mut c[0], app, ClickTool::Ink, "✒ Pencil");
        click_tool_button(&mut c[1], app, ClickTool::EraseInk, "⌫ Pencil eraser");
        click_tool_button(&mut c[0], app, ClickTool::Rectangle, "□ Rectangle");
        click_tool_button(&mut c[0], app, ClickTool::Ellipse, "○ Ellipse");
        click_tool_button(&mut c[1], app, ClickTool::Line, "⁄ Line");
        click_tool_button(&mut c[0], app, ClickTool::Arrow, "↗ Arrow");
        click_tool_button(&mut c[1], app, ClickTool::Polygon, "⬟ Polygon");
        click_tool_button(&mut c[0], app, ClickTool::PolyLine, "〰 Polyline");
        click_tool_button(&mut c[1], app, ClickTool::Caret, "^ Insert mark");
        click_tool_button(&mut c[0], app, ClickTool::Cloud, "☁ Cloud");
        click_tool_button(&mut c[1], app, ClickTool::Callout, "↗ Callout");
    });
    crate::ui::row(ui, |ui| {
        ui.label("Line width");
        ui.add(egui::Slider::new(&mut app.ink_width, 0.5..=8.0).suffix(" pt"));
    });
    section(ui, "Stamp");
    crate::ui::row(ui, |ui| {
        egui::ComboBox::from_id_salt("stamp").selected_text(glyphbind_core::annotations::STAMPS[app.stamp_label]).show_ui(ui, |ui| {
            for (i, s) in glyphbind_core::annotations::STAMPS.iter().enumerate() {
                ui.selectable_value(&mut app.stamp_label, i, *s);
            }
        });
    });
    ui.checkbox(&mut app.stamp_dynamic, "Add my name, date and time").on_hover_text("A dynamic stamp: the name set as comment author, and the time of stamping");
    click_tool_button(ui, app, ClickTool::Stamp, "✚ Click to stamp");
    crate::ui::row(ui, |ui| {
        if ui.button("Custom stamp image…").on_hover_text("Custom stamp image").clicked() {
            crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg"]), move |app, path| {
                match std::fs::read(&path) {
                    Ok(data) => {
                        app.stamp_image = Some((path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), data));
                        app.click_tool = ClickTool::ImageStamp;
                    }
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            });
        }
        if let Some((n, _)) = &app.stamp_image {
            ui.label(RichText::new(n).small());
        }
    });
    section(ui, "Style");
    crate::ui::row(ui, |ui| {
        ui.label("Colour");
        color_edit(ui, &mut app.markup_color);
        for (c, name) in super::touch::MARK_COLORS {
            let col = egui::Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8);
            if ui.add(egui::Button::new("").fill(col).min_size(egui::vec2(18.0, 18.0))).on_hover_text(name).clicked() {
                app.markup_color = c;
            }
        }
    });
    ui.label("Comment text");
    ui.add(egui::TextEdit::multiline(&mut app.note_text).desired_rows(3).desired_width(f32::INFINITY).hint_text("Shown in the note's pop-up"));
    crate::ui::row(ui, |ui| {
        ui.label("Author");
        if ui.add(egui::TextEdit::singleline(&mut app.author).hint_text("Your name")).changed() {
            app.settings.author_asked = true;
        }
    });
    section(ui, &format!("All comments ({})", app.annotations.len()));
    ui.columns(2, |c| {
        if wide(&mut c[0], "Import comments…").on_hover_text("Merge the comments from a reviewer's copy of this document (PDF) or a comments file (FDF)").clicked() {
            crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("PDF or FDF", &["pdf", "fdf"]), move |app, path| {
                if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fdf")) {
                    match std::fs::read(&path) {
                        Ok(b) => app.edit(|d| glyphbind_core::annotations::import_comments_fdf(d, &b).map(|n| format!("Imported {n} comment(s) from {}", path.display()))),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                } else {
                    match glyphbind_core::DocumentSession::open(&path) {
                        Ok(other) => app.edit(|d| glyphbind_core::annotations::import_comments(d, &other.document).map(|n| format!("Imported {n} comment(s) from {}", path.display()))),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
            });
        }
        if wide(&mut c[1], "Export comments (FDF)…").on_hover_text("A small file with just the comments, to send back to the author").clicked() {
            let name = app.file_name();
            if let (Some(s), Some(path)) = (&app.session, crate::dialog::FileDialog::new().add_filter("FDF", &["fdf"]).set_file_name(format!("{}_comments.fdf", actions::stem(app))).save_file()) {
                app.status_message = match glyphbind_core::annotations::export_comments_fdf(&s.document, &name).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(e) => format!("⚠ {e}"),
                };
            }
        }
        if wide(&mut c[1], "Comment list (.csv)…").clicked() {
            if let Some(csv) = app.session.as_ref().map(|s| glyphbind_core::annotations::comments_csv(&s.document)) {
                let name = format!("{}_comments.csv", actions::stem(app));
                actions::save_csv(app, &name, &csv);
            }
        }
    });
    if !app.annotations.is_empty() && wide(ui, "Flatten all comments").on_hover_text("Burns comments into the page so they can no longer be edited").clicked() {
        app.edit(|d| glyphbind_core::annotations::flatten(d, false).map(|n| format!("Flattened {n} comment(s)")));
    }
    comments_list(ui, app);
    super::more::comments(ui, app);
}

fn forms(ui: &mut Ui, app: &mut GlyphbindApp) {
    section(ui, "Sign");
    hint(ui, app, "Draw your signature on the page (a visual signature, not a certificate-based one).");
    click_tool_button(ui, app, ClickTool::Sign, "✒ Sign here");
    click_tool_button(ui, app, ClickTool::AddText, "T Add text (name, date…)");
    crate::ui::row(ui, |ui| {
        egui::ComboBox::from_id_salt("mark_kind").selected_text(glyphbind_core::annotations::Mark::ALL[app.mark_kind].label()).show_ui(ui, |ui| {
            for (i, m) in glyphbind_core::annotations::Mark::ALL.iter().enumerate() {
                ui.selectable_value(&mut app.mark_kind, i, m.label());
            }
        });
        ui.add(egui::DragValue::new(&mut app.mark_size).range(6.0..=48.0).suffix(" pt"));
        color_edit(ui, &mut app.markup_color);
    });
    click_tool_button(ui, app, ClickTool::Mark, "✔ Click to place the mark");
    if wide(ui, "🔏 Certificate signature…").on_hover_text("Cryptographic signature with a digital ID").clicked() {
        app.tool = Tool::Certificates;
    }

    section(ui, "Create fields");
    if wide(ui, "🔍 Detect form fields").on_hover_text("Finds fill-in lines, empty boxes and check boxes on the selected pages (or all) and creates named fields there").clicked() {
        let pages = if app.selection.is_empty() { (1..=app.page_count()).collect::<Vec<u32>>() } else { app.target_pages() };
        app.edit(|d| glyphbind_core::fieldrec::recognize_fields(d, &pages).map(|m| if m.is_empty() { "No fill-in places found".to_string() } else { format!("Created {} field(s): {}", m.len(), m.join(", ")) }));
    }
    ui.add(egui::TextEdit::singleline(&mut app.field_name).hint_text("Field name").desired_width(f32::INFINITY));
    ui.columns(2, |c| {
        click_tool_button(&mut c[0], app, ClickTool::TextField, "□ Text field");
        click_tool_button(&mut c[1], app, ClickTool::CheckBox, "☑ Check box");
    });
    ui.columns(2, |c| {
        click_tool_button(&mut c[0], app, ClickTool::DateField, "📅 Date field");
        click_tool_button(&mut c[1], app, ClickTool::ImageField, "🖼 Image field");
    });
    click_tool_button(ui, app, ClickTool::SignatureField, "✏ Signature field (to sign later)");
    crate::ui::row(ui, |ui| {
        ui.add(egui::TextEdit::singleline(&mut app.choice_options).hint_text("Options, comma separated").desired_width(170.0));
    });
    click_tool_button(ui, app, ClickTool::Choice, "⏷ Drop-down list");
    crate::ui::row(ui, |ui| {
        ui.add(egui::TextEdit::singleline(&mut app.radio_group).hint_text("Group").desired_width(80.0));
        ui.add(egui::TextEdit::singleline(&mut app.radio_value).hint_text("Value").desired_width(80.0));
    });
    click_tool_button(ui, app, ClickTool::Radio, "● Radio button");
    ui.add(egui::TextEdit::singleline(&mut app.barcode_text).hint_text("Barcode text (empty = the form's data)").desired_width(f32::INFINITY));
    crate::ui::row(ui, |ui| {
        egui::ComboBox::from_id_salt("barcode_kind").selected_text(glyphbind_core::barcode::Symbology::ALL[app.barcode_kind].label()).show_ui(ui, |ui| {
            for (i, s) in glyphbind_core::barcode::Symbology::ALL.iter().enumerate() {
                ui.selectable_value(&mut app.barcode_kind, i, s.label());
            }
        });
    });
    click_tool_button(ui, app, ClickTool::Barcode, "⊞ Barcode field");
    hint(ui, app, "With no text, the code holds every field's name and value and is redrawn as the form is filled, so returned paper copies can be scanned back.");

    if !app.fields.is_empty() {
        ui.checkbox(&mut app.highlight_fields, "Highlight fields").on_hover_text("Tints every form field; required ones are outlined in red");
    }
    if !app.fields.is_empty() && wide(ui, "✨ Clear form").on_hover_text("Every field back to its default value, or empty").clicked() {
        app.edit(|d| glyphbind_core::forms::clear_form(d).map(|n| format!("Cleared {n} field(s)")));
    }
    field_properties(ui, app);
    field_look(ui, app);
    crate::ui::row(ui, |ui| {
        ui.label("Tab order");
        for (code, name) in glyphbind_core::forms::TAB_ORDERS {
            if crate::ui::small(ui, name).on_hover_text("The order Tab moves through the fields, on every page").clicked() {
                app.edit(|d| glyphbind_core::forms::set_tab_order(d, code).map(|n| format!("Tab order {} on {n} page(s)", name.to_lowercase())));
            }
        }
    });

    egui::CollapsingHeader::new(RichText::new("Arrange fields").strong()).show(ui, |ui| {
        hint(ui, app, "Tick the fields; the first ticked is the one the others line up with or match.");
        let names: Vec<String> = app.fields.iter().filter(|f| f.kind != FieldKind::Signature).map(|f| f.name.clone()).collect();
        for n in &names {
            let mut on = app.arrange_sel.contains(n);
            if ui.checkbox(&mut on, n).changed() {
                if on {
                    app.arrange_sel.push(n.clone());
                } else {
                    app.arrange_sel.retain(|x| x != n);
                }
            }
        }
        app.arrange_sel.retain(|n| names.contains(n));
        use glyphbind_core::forms::Arrange;
        crate::ui::row(ui, |ui| {
            egui::ComboBox::from_id_salt("arrange_how").selected_text(Arrange::ALL[app.arrange_how].label()).show_ui(ui, |ui| {
                for (i, a) in Arrange::ALL.iter().enumerate() {
                    ui.selectable_value(&mut app.arrange_how, i, a.label());
                }
            });
            if ui.add_enabled(app.arrange_sel.len() >= 2, egui::Button::new("Apply")).clicked() {
                let (sel, how) = (app.arrange_sel.clone(), Arrange::ALL[app.arrange_how]);
                app.edit(|d| glyphbind_core::forms::arrange_fields(d, &sel, how).map(|n| format!("{}: {n} field(s) changed", how.label())));
            }
        });
    });

    egui::CollapsingHeader::new(RichText::new("Duplicate a field across pages").strong()).show(ui, |ui| {
        let names: Vec<String> = app.fields.iter().filter(|f| f.kind != FieldKind::Signature).map(|f| f.name.clone()).collect();
        egui::ComboBox::from_id_salt("dup_field").selected_text(if app.dup_field.is_empty() { "Choose a field".to_string() } else { app.dup_field.clone() }).width(180.0).show_ui(ui, |ui| {
            for n in names {
                ui.selectable_value(&mut app.dup_field, n.clone(), n);
            }
        });
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.dup_pages).hint_text("Pages, e.g. 2-5 (empty = all)").desired_width(150.0));
            if ui.add_enabled(!app.dup_field.is_empty(), egui::Button::new("Duplicate")).clicked() {
                let total = app.page_count();
                let pages = if app.dup_pages.trim().is_empty() { Ok((1..=total).collect::<Vec<u32>>()) } else { parse_page_ranges(&app.dup_pages, total) };
                match pages {
                    Ok(pages) => {
                        let name = app.dup_field.clone();
                        app.edit(|d| glyphbind_core::forms::duplicate_field(d, &name, &pages).map(|n| format!("Put \"{name}\" on {n} more page(s); the copies share its value")));
                    }
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            }
        });
    });
    javascript_section(ui, app);
    section(ui, "Form data");
    if wide(ui, "📊 Merge filled forms into a spreadsheet…").on_hover_text("Choose the returned copies of a form: one row per file, one column per field (.xlsx or .csv)").clicked() {
        let ctx = ui.ctx().clone();
        crate::dialog::pick_files(app, crate::dialog::FileDialog::new().add_filter("PDF forms", &["pdf"]).set_title("Filled-in forms to merge"), move |app, files| {
            if let Some(out) = crate::dialog::FileDialog::new().add_filter("Excel", &["xlsx"]).add_filter("CSV", &["csv"]).set_file_name("form_data.xlsx").save_file() {
                let csv = out.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
                app.spawn_job(&ctx, "Merging form data", move || {
                    let table = glyphbind_core::forms::merge_form_data(&files);
                    let bytes = if csv { Ok(actions::csv_bytes(&glyphbind_core::forms::table_csv(&table))) } else { glyphbind_core::office::xlsx_from_sheets(&[("Form data".to_string(), table.clone())]) };
                    JobResult::Status(match bytes.map_err(|e| e.to_string()).and_then(|b| std::fs::write(&out, b).map_err(|e| e.to_string())) {
                        Ok(()) => format!("Merged {} form(s) with {} field(s) into {}", table.len() - 1, table[0].len() - 1, out.display()),
                        Err(e) => format!("⚠ {e}"),
                    })
                });
            }
        });
    }
    ui.columns(2, |c| {
        if wide(&mut c[0], "Export XFDF…").clicked() {
            if let Some(s) = &app.session {
                let xfdf = glyphbind_core::forms::export_xfdf(&s.document);
                let name = format!("{}.xfdf", actions::stem(app));
                if let Some(path) = crate::dialog::FileDialog::new().add_filter("XFDF", &["xfdf"]).set_file_name(&name).save_file() {
                    app.status_message = match std::fs::write(&path, xfdf) {
                        Ok(()) => format!("Exported form data to {}", path.display()),
                        Err(e) => format!("⚠ {e}"),
                    };
                }
            }
        }
        if wide(&mut c[1], "Import XFDF…").clicked() {
            crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("XFDF", &["xfdf", "xml"]), move |app, path| {
                match std::fs::read_to_string(&path) {
                    Ok(x) => app.edit(|d| glyphbind_core::forms::import_xfdf(d, &x).map(|n| format!("Filled {n} field(s) from {}", path.display()))),
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            });
        }
    });
    if !app.fields.is_empty() && wide(ui, "Flatten form").on_hover_text("Turns fields into fixed page content").clicked() {
        app.edit(|d| glyphbind_core::annotations::flatten(d, true).map(|n| format!("Flattened {n} item(s)")));
    }

    section(ui, &format!("Fields ({})", app.fields.len()));
    if app.fields.is_empty() {
        hint(ui, app, "This document has no form fields.");
        return;
    }
    let mut change = None;
    let mut image_for = None;
    let mut click = None;
    for (i, f) in app.fields.iter().enumerate() {
        ui.add_space(4.0);
        ui.label(RichText::new(&f.name).strong());
        match f.kind {
            FieldKind::Text => {
                let resp = ui.add(egui::TextEdit::singleline(&mut app.field_edits[i]).desired_width(f32::INFINITY));
                if resp.lost_focus() && app.field_edits[i] != f.value {
                    change = Some((i, app.field_edits[i].clone()));
                }
            }
            FieldKind::CheckBox => {
                let on_state = f.options.first().cloned().unwrap_or_else(|| "Yes".into());
                let mut on = f.value != "Off" && !f.value.is_empty();
                if ui.checkbox(&mut on, "Checked").changed() {
                    change = Some((i, if on { on_state } else { "Off".into() }));
                }
            }
            FieldKind::Radio | FieldKind::Choice => {
                let current = if f.value.is_empty() { "—".to_string() } else { f.value.clone() };
                egui::ComboBox::from_id_salt(("field", i)).selected_text(current).width(ui.available_width() - 10.0).show_ui(ui, |ui| {
                    let mut opts = f.options.clone();
                    if f.kind == FieldKind::Radio {
                        opts.push("Off".into());
                    }
                    for o in opts {
                        if ui.selectable_label(o == f.value, &o).clicked() {
                            change = Some((i, o));
                        }
                    }
                });
            }
            FieldKind::PushButton => {
                let action = app.session.as_ref().and_then(|s| glyphbind_core::js::button_action(&s.document, f.id));
                match action {
                    Some(js) if !js.contains("buttonImportIcon") => {
                        if crate::ui::small(ui, "▶ Click").on_hover_text(js).clicked() {
                            click = Some(f.name.clone());
                        }
                    }
                    _ => {
                        if crate::ui::small(ui, "🖼 Choose image…").on_hover_text("Show a picture in this button (image field)").clicked() {
                            image_for = Some(f.name.clone());
                        }
                    }
                }
            }
            FieldKind::Signature => hint(ui, app, "Signature field: sign it in the Certificates tool"),
        }
    }
    if let Some(name) = click {
        app.edit(|d| {
            let r = glyphbind_core::js::click_button(d, &name)?;
            Ok(if r.alerts.is_empty() { format!("Ran \"{name}\"") } else { r.alerts.join(" ") })
        });
    }
    if let Some(name) = image_for {
        crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg"]), move |app, path| {
            match std::fs::read(&path) {
                Ok(data) => app.edit(|d| glyphbind_core::formcalc::set_button_image(d, &name, &data).map(|_| format!("Put {} in \"{name}\"", path.display()))),
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        });
    }
    if let Some((i, value)) = change {
        let field = app.fields[i].clone();
        app.edit(|d| {
            set_field_value(d, &field, &value)?;
            // A check box or radio button's own action (e.g. showing more fields) runs as in Acrobat.
            if matches!(field.kind, FieldKind::CheckBox | FieldKind::Radio) && glyphbind_core::js::button_action(d, field.id).is_some() {
                glyphbind_core::js::click_button(d, &field.name)?;
            }
            glyphbind_core::formcalc::recalculate(d)?;
            glyphbind_core::barcode::update_form_barcodes(d)?;
            Ok(format!("Set {} = {value}", field.name))
        });
    }
    super::more::forms(ui, app);
    super::more::signature_vault(ui, app);
}

fn protect(ui: &mut Ui, app: &mut GlyphbindApp) {
    policies_section(ui, app);
    let active = app.session.as_ref().and_then(|s| s.protection.clone());
    section(ui, "Password protection");
    if let Some(p) = &active {
        let what = if !p.recipients.is_empty() {
            format!("✔ Encrypted for {} certificate(s) — applied when you save", p.recipients.len())
        } else if p.user_password.is_empty() {
            "✔ Permissions password set — applied when you save".to_string()
        } else {
            "✔ Open password set — applied when you save".to_string()
        };
        ui.colored_label(theme::ok(ui), what);
        if wide(ui, "Remove protection").clicked() {
            if let Some(s) = &mut app.session {
                s.protection = None;
                s.dirty = true;
            }
            app.status_message = "Protection removed; save to write an unprotected file.".into();
        }
        return;
    }
    hint(ui, app, "AES-256 encryption, as in Acrobat. The open copy stays editable; protection is written when you save.");
    egui::Grid::new("pw").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Open password");
        ui.add(egui::TextEdit::singleline(&mut app.protection.user_password).password(true));
        ui.end_row();
        ui.label("Confirm");
        ui.add(egui::TextEdit::singleline(&mut app.confirm_password).password(true));
        ui.end_row();
        ui.label("Permissions password");
        ui.add(egui::TextEdit::singleline(&mut app.protection.owner_password).password(true));
        ui.end_row();
    });
    ui.label(RichText::new("Allow without the permissions password").strong());
    let perms = &mut app.protection.permissions;
    ui.checkbox(&mut perms.print, "Printing");
    ui.checkbox(&mut perms.copy, "Copying text and images");
    ui.checkbox(&mut perms.modify, "Editing");
    ui.checkbox(&mut perms.annotate, "Commenting");
    ui.checkbox(&mut perms.fill_forms, "Filling forms");
    ui.checkbox(&mut perms.assemble, "Inserting, deleting, rotating pages");
    if primary(ui, app, "Protect on save").clicked() {
        let p = app.protection.clone();
        if p.user_password.is_empty() && p.owner_password.is_empty() {
            app.status_message = "⚠ Enter an open password, a permissions password, or both.".into();
        } else if p.user_password != app.confirm_password {
            app.status_message = "⚠ The open passwords do not match.".into();
        } else if let Some(s) = &mut app.session {
            s.protection = Some(p);
            s.dirty = true;
            app.confirm_password.clear();
            app.status_message = "Protection set. Save to write the encrypted file.".into();
        }
    }

    section(ui, "Encrypt with certificates");
    hint(ui, app, "Instead of a password: only the people whose certificates you add can open the file, each with their own digital ID (AES-256, as Acrobat's certificate security). The permissions above apply to them. Add your own ID too, or you cannot open the saved file yourself.");
    let mut remove = None;
    for (i, der) in app.cert_recipients.iter().enumerate() {
        crate::ui::row(ui, |ui| {
            ui.label(RichText::new(glyphbind_core::certsec::certificate_name(der)).small());
            if crate::ui::small(ui, "×").on_hover_text("Remove this recipient").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        app.cert_recipients.remove(i);
    }
    crate::ui::row(ui, |ui| {
        if let Some(id) = app.digital_id.clone() {
            let mine = id.certificate_der();
            if !app.cert_recipients.contains(&mine) && ui.button("Add my ID").clicked() {
                app.cert_recipients.push(mine);
            }
        }
        if ui.button("Add certificate files…").on_hover_text("Colleagues' public certificates (.cer, .crt, .pem), e.g. exported from Glyphbind or Acrobat").clicked() {
            crate::dialog::pick_files(app, crate::dialog::FileDialog::new().add_filter("Certificate", &["cer", "crt", "der", "pem"]), |app, paths| {
                for path in paths {
                    match std::fs::read(&path).ok().and_then(|b| glyphbind_core::sign::certificate_der(&b)) {
                        Some(d) if !app.cert_recipients.contains(&d) => app.cert_recipients.push(d),
                        Some(_) => {}
                        None => app.status_message = format!("⚠ {} is not a certificate", crate::actions::display_name(&path)),
                    }
                }
            });
        }
    });
    ui.add_enabled_ui(!app.cert_recipients.is_empty(), |ui| {
        if wide(ui, "🔐 Encrypt for these people on save").clicked() {
            let p = glyphbind_core::security::Protection { permissions: app.protection.permissions, recipients: app.cert_recipients.clone(), ..Default::default() };
            if let Some(s) = &mut app.session {
                s.protection = Some(p);
                s.dirty = true;
                app.status_message = "Certificate encryption set. Save to write the encrypted file.".into();
            }
        }
    });

    section(ui, "Remove hidden content");
    hint(ui, app, "Removes JavaScript, auto-run actions and metadata, and prunes unused objects.");
    if wide(ui, "✨ Sanitize document").clicked() {
        app.edit(|d| {
            let r = sanitize_document(d, true);
            Ok(format!(
                "Sanitized: {} script(s), {} action(s) removed, {} unused object(s) pruned",
                r.removed_javascript_entries, r.removed_action_triggers, r.pruned_objects
            ))
        });
    }
}

fn optimize(ui: &mut Ui, app: &mut GlyphbindApp) {
    section(ui, "Fast Web View");
    hint(ui, app, "Saves the file linearized: browsers and viewers show the first page while the rest downloads, and jump to any page without loading the whole file.");
    let protected = app.session.as_ref().is_some_and(|s| s.protection.is_some());
    if let Some(s) = &mut app.session {
        let before = s.fast_web_view;
        ui.add_enabled(!protected, egui::Checkbox::new(&mut s.fast_web_view, "Save with Fast Web View"));
        if s.fast_web_view != before {
            s.dirty = true;
        }
    }
    if protected {
        hint(ui, app, "Not available while password protection is set (encrypted files are saved without it).");
    }

    section(ui, "Downsample images");
    hint(ui, app, "Scanned and photo-heavy PDFs shrink the most. Images above the target resolution are resampled; photos are re-encoded as JPEG.");
    ui.add(egui::Slider::new(&mut app.ds_dpi, 72.0..=600.0).suffix(" dpi").text("Target"));
    ui.add(egui::Slider::new(&mut app.ds_quality, 30..=95).text("JPEG quality"));
    {
        let (dpi, q) = (app.ds_dpi, app.ds_quality);
        super::more::preview_button(ui, app, "downsample", move |d| glyphbind_core::media::downsample_images(d, dpi, q).map(|_| ()));
    }
    if wide(ui, "🖼 Downsample images").clicked() {
        let (dpi, q) = (app.ds_dpi, app.ds_quality);
        app.edit(|d| {
            let r = glyphbind_core::media::downsample_images(d, dpi, q)?;
            Ok(if r.images == 0 {
                format!("No image is above {dpi:.0} dpi")
            } else {
                format!("Resampled {} image(s): {} → {}", r.images, human_size(r.bytes_before), human_size(r.bytes_after))
            })
        });
    }

    section(ui, "Links and destinations");
    if wide(ui, "🔗 Remove invalid links and bookmarks").on_hover_text("Links and bookmarks that point to missing pages or destinations, and named destinations nothing uses").clicked() {
        app.edit(|d| glyphbind_core::outline::clean_links(d).map(|r| format!("Removed {} invalid link(s), {} invalid bookmark(s), {} unused destination(s)", r.links_removed, r.bookmarks_removed, r.destinations_removed)));
    }
    egui::CollapsingHeader::new(RichText::new("Content stream audit").strong()).show(ui, |ui| {
        if let Some(s) = &app.session {
            let audit = glyphbind_core::production::content_audit(&s.document);
            let total: usize = audit.iter().map(|u| u.count).sum();
            hint(ui, app, &format!("{total} drawing operations in all"));
            egui::Grid::new("ops").num_columns(3).spacing([10.0, 2.0]).show(ui, |ui| {
                for u in audit.iter().take(40) {
                    ui.label(RichText::new(&u.operator).monospace());
                    ui.label(u.description);
                    ui.label(u.count.to_string());
                    ui.end_row();
                }
            });
        }
    });
    section(ui, "Space usage");
    if app.space_report.as_ref().is_some_and(|r| r.0 != app.edits) {
        app.space_report = None;
    }
    if wide(ui, "📊 Audit space usage").on_hover_text("What the file's bytes are spent on").clicked() {
        if let Some(s) = &app.session {
            app.space_report = Some((app.edits, glyphbind_core::production::space_usage(&s.document)));
        }
    }
    if let Some((_, rows)) = &app.space_report {
        let total: usize = rows.iter().map(|r| r.bytes).sum::<usize>().max(1);
        egui::Grid::new("space").num_columns(3).spacing([10.0, 2.0]).show(ui, |ui| {
            for r in rows {
                ui.label(r.category);
                ui.label(human_size(r.bytes));
                ui.label(format!("{:.1} %", r.bytes as f64 * 100.0 / total as f64));
                ui.end_row();
            }
        });
    }

    section(ui, "Reduce file size");
    hint(ui, app, "Removes unused and empty objects and compresses uncompressed streams. Lossless: images are not resampled.");
    if primary(ui, app, "📉 Optimize now").clicked() {
        app.edit(|d| {
            let r = optimize_document(d);
            let saved = r.bytes_before.saturating_sub(r.bytes_after);
            Ok(format!(
                "Optimized: {} → {} ({:.0}% smaller, {} objects removed)",
                human_size(r.bytes_before),
                human_size(r.bytes_after),
                saved as f64 * 100.0 / r.bytes_before.max(1) as f64,
                r.removed_objects
            ))
        });
    }
    if wide(ui, "⬛ Black-and-white scans (CCITT G4)").on_hover_text("Scanned text pages become black and white with fax (CCITT Group 4) compression, often 5–10× smaller. Pages with a photo or a coloured figure, and small pictures, are left alone.").clicked() {
        app.edit(|d| {
            let r = glyphbind_core::media::monochrome_images(d, true)?;
            Ok(if r.images == 0 { "No scanned text pages to convert".to_string() } else { format!("{} scan(s) to black and white: {} → {}", r.images, human_size(r.bytes_before), human_size(r.bytes_after)) })
        });
    }
    super::more::optimize(ui, app);
}

fn export(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    section(ui, "Images (PNG)");
    crate::ui::row(ui, |ui| {
        ui.label("Resolution");
        ui.add(egui::Slider::new(&mut app.export_dpi, 36.0..=600.0).suffix(" dpi"));
    });
    scope_picker(ui, "export_scope", &mut app.export_scope, &mut app.export_range);
    if primary(ui, app, "🖼 Export pages as PNG…").clicked() {
        export_png(ctx, app);
    }
    ui.columns(2, |c| {
        if wide(&mut c[0], "TIFF…").on_hover_text("All chosen pages in one multi-page TIFF").clicked() {
            export_raster(ctx, app, "tif");
        }
        if wide(&mut c[1], "JPEG 2000…").on_hover_text("The current page as a JPEG 2000 image (.jp2)").clicked() {
            app.export_scope = crate::state::Scope::Range;
            app.export_range = app.selected_page.to_string();
            export_raster(ctx, app, "jp2");
        }
        if wide(&mut c[0], "PostScript…").on_hover_text("Chosen pages as images in a PostScript file").clicked() {
            export_raster(ctx, app, "ps");
        }
        if wide(&mut c[1], "EPS…").on_hover_text("The current page as an EPS image (for layout programs)").clicked() {
            export_raster(ctx, app, "eps");
        }
    });

    section(ui, "Documents");
    ui.columns(2, |c| {
        if wide(&mut c[0], "📝 Word (.rtf)…").on_hover_text("Headings, paragraphs, tables and figures; opens in Word, LibreOffice, WordPad").clicked() {
            export_doc(ctx, app, "rtf");
        }
        if wide(&mut c[1], "🌐 HTML…").clicked() {
            export_doc(ctx, app, "html");
        }
        if wide(&mut c[1], "XML…").on_hover_text("XML 1.0 following the document's tags (or its paragraphs when untagged)").clicked() {
            export_doc(ctx, app, "xml");
        }
        if wide(&mut c[0], "📄 Word (.docx)…").on_hover_text("Text with headings, tables, and figures above their captions").clicked() {
            export_doc(ctx, app, "docx");
        }
        if wide(&mut c[1], "📊 Excel (.xlsx)…").clicked() {
            export_doc(ctx, app, "xlsx");
        }
        if wide(&mut c[1], "🌐 HTML by bookmarks…").on_hover_text("One web page per top-level bookmark, with contents and next / previous links").clicked() {
            if let (Some(s), Some(dir)) = (&app.session, crate::dialog::FileDialog::new().set_title("Folder for the web pages").pick_folder()) {
                let title = actions::stem(app);
                let doc = s.document.clone();
                app.spawn_job(ctx, "Exporting", move || {
                    let files = glyphbind_core::convert::to_html_sections(&doc, &title);
                    let n = files.len() - 1;
                    JobResult::Status(match files.into_iter().try_for_each(|(name, html)| std::fs::write(dir.join(name), html)) {
                        Ok(()) => format!("Saved {n} section(s) and index.html to {}", dir.display()),
                        Err(e) => format!("⚠ {e}"),
                    })
                });
            }
        }
        if wide(&mut c[0], "📽 PowerPoint (.pptx)…").on_hover_text("One slide per page, as a picture").clicked() {
            export_pptx(ctx, app);
        }
    });

    section(ui, "Tables");
    hint(ui, app, "The tables of the paper as they are printed: caption, merged heads, small letters, lines and notes. You can name the pages when one is not found.");
    if wide(ui, "📊 Export tables…").on_hover_text("Finds the tables, shows them, and saves the ones you choose to Excel, Word or CSV").clicked() {
        super::tables::open(ctx, app);
    }

    section(ui, "Figures");
    hint(ui, app, "Each figure (found from its \"Fig. N\" caption) as a picture, plus a Markdown file with all captions.");
    if wide(ui, "🖼 Figures with captions…").clicked() {
        export_figures(ctx, app);
    }

    section(ui, "Reading notes");
    hint(ui, app, "Your highlights with the text they mark, plus notes, text boxes and replies, page by page.");
    // (Not on Android: apps there cannot keep writing into a folder of their choice.)
    if !cfg!(mobile) {
        ui.horizontal_wrapped(|ui| {
            let mut on = app.settings.notes_folder.is_some();
            if ui.checkbox(&mut on, "Keep notes in a folder").on_hover_text("Each time you save a PDF, its highlights and notes are written to <folder>/<file name>.md (for Obsidian, Logseq or any notes folder)").changed() {
                if on {
                    if let Some(dir) = crate::dialog::FileDialog::new().set_title("Folder for reading notes").pick_folder() {
                        app.settings.notes_folder = Some(dir);
                        app.settings.save();
                    }
                } else {
                    app.settings.notes_folder = None;
                    app.settings.save();
                }
            }
            if let Some(d) = &app.settings.notes_folder {
                ui.label(RichText::new(d.display().to_string()).small());
            }
        });
    }
    ui.columns(2, |c| {
        if wide(&mut c[0], "📝 Notes → Markdown…").clicked() {
            export_notes(app, "md");
        }
        if wide(&mut c[1], "📄 Notes → Word…").clicked() {
            export_notes(app, "docx");
        }
    });

    section(ui, "Text");
    if wide(ui, "📝 Export all text (.txt)…").clicked() {
        if let (Some(s), Some(path)) = (&app.session, crate::dialog::FileDialog::new().add_filter("Text", &["txt"]).set_file_name(format!("{}.txt", actions::stem(app))).save_file()) {
            let doc = s.document.clone();
            app.spawn_job(ctx, "Exporting text", move || {
                let n = doc.get_pages().len() as u32;
                let mut out = String::new();
                for p in 1..=n {
                    out.push_str(&format!("———— Page {p} ————\n"));
                    out.push_str(&glyphbind_core::inspect::extract_page_text(&doc, p));
                    out.push('\n');
                }
                JobResult::Status(match std::fs::write(&path, out) {
                    Ok(()) => format!("Exported text of {n} page(s) to {}", path.display()),
                    Err(e) => format!("⚠ {e}"),
                })
            });
        }
    }

    section(ui, "PDF");
    if wide(ui, "🖼 Create a PDF from images…").clicked() {
        actions::images_to_pdf(app);
    }
    crate::ui::row(ui, |ui| {
        ui.label("Pages");
        ui.add(egui::TextEdit::singleline(&mut app.extract_range).hint_text("e.g. 2-5, 9").desired_width(f32::INFINITY));
    });
    if wide(ui, "📄 Save pages as a new PDF…").clicked() {
        if let Some(s) = &app.session {
            let result = parse_page_ranges(&app.extract_range, app.page_count()).and_then(|p| pages::extract_pages(&s.document, &p));
            match result {
                Ok(doc) => {
                    let name = format!("{}_extract.pdf", actions::stem(app));
                    actions::save_new_document(app, doc, &name);
                }
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        }
    }
    if wide(ui, "✂ Split into files…").on_hover_text("Uses the Organize tool's pages-per-file setting").clicked() {
        split(app);
    }
    super::more::export(ui, app);
    super::more::tables(ui, app);
    super::more::plugin_exports(ui, app);
}

pub fn export_figures(ctx: &Context, app: &mut GlyphbindApp) {
    let Some(s) = &app.session else { return };
    let Some(dir) = crate::dialog::FileDialog::new().set_title("Folder for the figures").pick_folder() else { return };
    let doc = s.document.clone();
    let title = actions::stem(app);
    app.spawn_job(ctx, "Exporting figures", move || {
        use glyphbind_core::figures::{figures_markdown, find_figures, render_figures};
        let figs = find_figures(&doc);
        if figs.is_empty() {
            return JobResult::Status("No figure captions (\"Fig. 1 …\") found.".into());
        }
        let snap = match glyphbind_core::render::RenderSnapshot::from_document(&doc) {
            Ok(s) => s,
            Err(e) => return JobResult::Status(format!("⚠ {e}")),
        };
        let saved = render_figures(&doc, &snap, &figs, 200.0, |f, img| {
            let name = f.file_name();
            let Ok(png) = img.to_png() else { return Ok(None) };
            std::fs::write(dir.join(&name), png).map(|_| Some(name.clone())).map_err(|e| format!("⚠ Could not save {name}: {e}"))
        });
        let files: Vec<Option<String>> = match saved.into_iter().map(|f| f.unwrap_or(Ok(None))).collect() {
            Ok(files) => files,
            Err(e) => return JobResult::Status(e),
        };
        let pictures = files.iter().flatten().count();
        let md = figures_markdown(&figs, &files, &title);
        JobResult::Status(match std::fs::write(dir.join(format!("{title}_figures.md")), md) {
            Ok(()) => format!("Exported {} figure(s) ({pictures} with pictures) to {}", figs.len(), dir.display()),
            Err(e) => format!("⚠ {e}"),
        })
    });
}

pub fn export_notes(app: &mut GlyphbindApp, ext: &str) {
    let Some(s) = &app.session else { return };
    let notes = glyphbind_core::annotations::review_notes(&s.document);
    if notes.is_empty() {
        app.status_message = "This document has no highlights or comments yet.".into();
        return;
    }
    let title = actions::stem(app);
    let Some(path) = crate::dialog::FileDialog::new().add_filter(if ext == "md" { "Markdown" } else { "Word" }, &[ext]).set_file_name(format!("{title}_notes.{ext}")).save_file() else {
        return;
    };
    let bytes = if ext == "md" { Ok(glyphbind_core::annotations::notes_markdown(&notes, &title).into_bytes()) } else { glyphbind_core::annotations::notes_docx(&notes, &title).map_err(|e| e.to_string()) };
    app.status_message = match bytes.and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
        Ok(()) => format!("Exported {} note(s) to {}", notes.len(), path.display()),
        Err(e) => format!("⚠ {e}"),
    };
}

pub fn export_doc(ctx: &Context, app: &mut GlyphbindApp, ext: &'static str) {
    let Some(s) = &app.session else { return };
    let Some(path) = crate::dialog::FileDialog::new().add_filter(ext.to_uppercase(), &[ext]).set_file_name(format!("{}.{ext}", actions::stem(app))).save_file() else {
        return;
    };
    let doc = s.document.clone();
    let title = app.file_name();
    app.spawn_job(ctx, "Exporting", move || {
        let out: Result<Vec<u8>, String> = match ext {
            "rtf" => Ok(glyphbind_core::convert::to_rtf(&doc).into_bytes()),
            "xml" => Ok(glyphbind_core::convert::to_xml(&doc).into_bytes()),
            "docx" => glyphbind_core::office::to_docx(&doc).map_err(|e| e.to_string()),
            "xlsx" => glyphbind_core::office::to_xlsx(&doc).map_err(|e| e.to_string()),
            _ => Ok(glyphbind_core::convert::to_html(&doc, &title).into_bytes()),
        };
        JobResult::Status(match out.and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
            Ok(()) => format!("Exported {}", path.display()),
            Err(e) => format!("⚠ {e}"),
        })
    });
}

fn export_pptx(ctx: &Context, app: &mut GlyphbindApp) {
    let Some(snapshot) = app.render.clone() else {
        app.status_message = "Still preparing the document — try again in a moment.".into();
        return;
    };
    let Some(path) = crate::dialog::FileDialog::new().add_filter("PowerPoint", &["pptx"]).set_file_name(format!("{}.pptx", actions::stem(app))).save_file() else {
        return;
    };
    let n = app.page_count();
    app.spawn_job(ctx, "Exporting slides", move || {
        let mut painter = snapshot.painter();
        let pages: Result<Vec<_>, String> = (1..=n)
            .map(|p| {
                let img = painter.page(p, 150.0 / 72.0).map_err(|e| e.to_string())?;
                Ok((img.to_png().map_err(|e| e.to_string())?, img.width, img.height))
            })
            .collect();
        let out = pages.and_then(|p| glyphbind_core::office::to_pptx(&p).map_err(|e| e.to_string()));
        JobResult::Status(match out.and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
            Ok(()) => format!("Exported {n} slide(s) to {}", path.display()),
            Err(e) => format!("⚠ {e}"),
        })
    });
}

fn redact(ui: &mut Ui, app: &mut GlyphbindApp) {
    hint(ui, app, "Redaction deletes the text and images under the marked areas from the file itself — it cannot be recovered from the saved PDF. Vector drawings stay under the box.");
    section(ui, "Mark");
    click_tool_button(ui, app, ClickTool::Redact, "▢ Mark an area");
    click_tool_button(ui, app, ClickTool::SelectText, "🔡 Select text, then “Mark for redaction”");
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.search_query).hint_text("Word or phrase").desired_width(150.0));
        if ui.button("Mark every occurrence").on_hover_text("Mark every occurrence").clicked() {
            if let Some(s) = &app.session {
                let q = app.search_query.clone();
                let mut marks = Vec::new();
                for p in 1..=app.page_count() {
                    if let Ok((seen, cropped)) = glyphbind_core::text::glyphs_and_cropped(&s.document, p) {
                        marks.extend([seen, cropped].iter().flat_map(|g| glyphbind_core::text::find_on_page(g, &q)).map(|r| (p, [r[0] - 0.5, r[1] - 0.5, r[2] + 0.5, r[3] + 0.5])));
                    }
                }
                app.status_message = format!("Marked {} occurrence(s) of \"{}\"", marks.len(), q.trim());
                app.redaction_marks.extend(marks);
            }
        }
    });
    {
        use glyphbind_core::patterns::{find_custom, find_pattern, Pattern};
        let custom = Pattern::ALL.len();
        crate::ui::row(ui, |ui| {
            let label = Pattern::ALL.get(app.redact_pattern).map_or("Regular expression", |p| p.label());
            egui::ComboBox::from_id_salt("redact_pattern").selected_text(label).width(170.0).show_ui(ui, |ui| {
                for (i, p) in Pattern::ALL.iter().enumerate() {
                    ui.selectable_value(&mut app.redact_pattern, i, p.label());
                }
                ui.selectable_value(&mut app.redact_pattern, custom, "Regular expression");
            });
            if ui.button("Mark all").on_hover_text("Search & Redact: mark every match of the pattern on every page").clicked() {
                if let Some(s) = &app.session {
                    let found = match Pattern::ALL.get(app.redact_pattern) {
                        Some(p) => Ok(find_pattern(&s.document, *p)),
                        None => find_custom(&s.document, &app.redact_regex),
                    };
                    match found {
                        Ok(hits) => {
                            let sample: Vec<String> = hits.iter().take(3).map(|h| h.text.clone()).collect();
                            app.status_message = if hits.is_empty() { "No matches".into() } else { format!("Marked {} match(es), e.g. {} — check them before applying", hits.len(), sample.join(", ")) };
                            for h in hits {
                                app.redaction_marks.extend(h.rects.into_iter().map(|r| (h.page, [r[0] - 0.5, r[1] - 0.5, r[2] + 0.5, r[3] + 0.5])));
                            }
                        }
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
            }
        });
        if app.redact_pattern == custom {
            ui.add(egui::TextEdit::singleline(&mut app.redact_regex).hint_text(r"e.g. Sample \d+ or [A-Z]{2}\d{6}").desired_width(f32::INFINITY));
        }
    }
    section(ui, &format!("Marked areas ({})", app.redaction_marks.len()));
    let mut remove = None;
    for (i, (p, _)) in app.redaction_marks.iter().enumerate() {
        crate::ui::row(ui, |ui| {
            if ui.link(format!("Area {} · page {p}", i + 1)).clicked() {
                remove = Some((i, false));
            }
            if crate::ui::small(ui, "×").on_hover_text("Remove this redaction mark").clicked() {
                remove = Some((i, true));
            }
        });
    }
    match remove {
        Some((i, true)) => {
            app.redaction_marks.remove(i);
        }
        Some((i, false)) => {
            let (p, r) = app.redaction_marks[i];
            app.show_place(p, r);
        }
        None => {}
    }
    crate::ui::row(ui, |ui| {
        ui.label("Box colour");
        color_edit(ui, &mut app.redact_fill);
    });
    crate::ui::row(ui, |ui| {
        ui.label("Text on boxes");
        ui.add(egui::TextEdit::singleline(&mut app.redact_label).hint_text("none, or e.g. (b)(6)").desired_width(110.0));
        egui::ComboBox::from_id_salt("redact_codes").selected_text("Codes").width(70.0).show_ui(ui, |ui| {
            for (set, codes) in glyphbind_core::stamp::REDACTION_CODES {
                ui.label(RichText::new(set).strong());
                for c in codes {
                    if ui.selectable_label(app.redact_label == *c, *c).clicked() {
                        app.redact_label = c.to_string();
                    }
                }
            }
        });
    });
    ui.add_enabled_ui(!app.redaction_marks.is_empty(), |ui| {
        if primary(ui, app, "Apply redactions").clicked() {
            let marks = std::mem::take(&mut app.redaction_marks);
            let (fill, label) = (app.redact_fill, app.redact_label.clone());
            let mut log = Vec::new();
            app.edit(|d| {
                let mut pages: Vec<u32> = marks.iter().map(|m| m.0).collect();
                pages.sort_unstable();
                pages.dedup();
                let (mut g, mut im, mut an) = (0, 0, 0);
                let mut phrases: Vec<String> = Vec::new();
                for p in pages {
                    let rects: Vec<[f64; 4]> = marks.iter().filter(|m| m.0 == p).map(|m| m.1).collect();
                    let (seen, cropped) = glyphbind_core::text::glyphs_and_cropped(d, p)?;
                    for g in [seen, cropped] {
                        phrases.extend(rects.iter().map(|r| glyphbind_core::text::text_in_rect(&g, *r).into_iter().map(|l| l.text).collect::<Vec<_>>().join(" ")));
                    }
                    log.push(glyphbind_core::review::RedactionEntry { page: p, areas: rects.len(), label: label.clone() });
                    let r = glyphbind_core::text::redact(d, p, &rects, Some(fill))?;
                    glyphbind_core::stamp::label_areas(d, p, &rects, &label, fill)?;
                    g += r.glyphs;
                    im += r.images;
                    an += r.annotations;
                }
                let (hidden, noted) = glyphbind_core::hidden::forget(d, &phrases);
                let more = if hidden > 0 { format!(" Also taken out of {hidden} bookmark(s), alternative text(s) or properties.") } else { String::new() };
                let left = match noted {
                    0 => String::new(),
                    n => format!(" ⚠ {n} comment(s) still contain it."),
                };
                Ok(format!("Redacted {g} character(s), {im} image(s), {an} comment(s).{more}{left} Save to make it permanent."))
            });
            app.redaction_log.extend(log);
        }
        if wide(ui, "Clear marks").clicked() {
            app.redaction_marks.clear();
        }
    });
    section(ui, "Hidden information");
    if wide(ui, "✨ Remove scripts, actions & metadata").clicked() {
        app.edit(|d| {
            let r = sanitize_document(d, true);
            Ok(format!("Removed {} script(s) and {} action(s)", r.removed_javascript_entries, r.removed_action_triggers))
        });
    }
    super::more::redact(ui, app);
}

fn compare(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    hint(ui, app, "Compares the open document with an earlier version of it, word by word: what came in is green, what is gone is red and struck through. Text that only moved to another line or page is no change.");
    if primary(ui, app, "⚖ Compare with another PDF…").clicked() {
        let ctx = ctx.clone();
        crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("PDF documents", &["pdf"]), move |app, path| {
            let Some(s) = &app.session else { return };
            let new = s.document.clone();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            app.compare_with = name.clone();
            app.spawn_job(&ctx, "Comparing", move || match glyphbind_core::DocumentSession::open(&path) {
                Ok(old) => JobResult::Compare(name, glyphbind_core::convert::compare_documents(&old.document, &new)),
                Err(e) => JobResult::Status(format!("⚠ Could not open {name}: {e}")),
            });
        });
    }
    if wide(ui, "🖼 Visual comparison…").on_hover_text("Compares the pages as pictures; each with the page of the other file that has the same text").clicked() {
        let ctx = ctx.clone();
        crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("PDF documents", &["pdf"]), move |app, path| {
            let (Some(snap), Some(s)) = (app.render.clone(), &app.session) else { return };
            let doc = s.document.clone();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let n = app.page_count();
            app.spawn_job(&ctx, "Comparing pages", move || {
                let other = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| glyphbind_core::render::RenderSnapshot::from_bytes(b).map_err(|e| e.to_string()));
                let other = match other {
                    Ok(o) => o,
                    Err(e) => return JobResult::Status(format!("⚠ {e}")),
                };
                // ponytail: at most 200 pages, at 1 px per point, to bound memory.
                let same = match glyphbind_core::DocumentSession::open(&path) {
                    Ok(o) => glyphbind_core::convert::same_pages(&doc, &o.document),
                    Err(_) => (1..=n).map(|p| Some(p).filter(|p| *p <= other.page_count() as u32)).collect(),
                };
                let mut out = Vec::new();
                let (mut before, mut after) = (snap.painter(), other.painter());
                for (p, q) in (1..=n.min(200)).zip(same) {
                    let Ok(b) = before.page(p, 1.0) else { continue };
                    let Some(q) = q else {
                        out.push((p, None, 1.0, b));
                        continue;
                    };
                    if let Ok(a) = after.page(q, 1.0) {
                        let (img, share) = glyphbind_core::pixels::visual_diff(&a, &b);
                        out.push((p, Some(q), share, img));
                    }
                }
                JobResult::Visual(name, out)
            });
        });
    }
    if !app.visual.is_empty() {
        section(ui, &format!("Visual differences vs {}", app.compare_with));
        let mut show = None;
        for (i, (p, other, share, _)) in app.visual.iter().enumerate() {
            crate::ui::row(ui, |ui| {
                let at = match other {
                    Some(q) if q != p => format!("Page {p} (there {q})"),
                    _ => format!("Page {p}"),
                };
                let txt = if other.is_none() { format!("{at}: not in the other file") } else if *share == 0.0 { format!("{at}: identical") } else { format!("{at}: {:.2}% changed", share * 100.0) };
                ui.colored_label(if *share == 0.0 { theme::ok(ui) } else { theme::warn(ui) }, txt);
                if *share > 0.0 && other.is_some() && crate::ui::small(ui, "Show").on_hover_text("Show").clicked() {
                    show = Some(i);
                }
            });
        }
        if let Some(i) = show {
            let img = &app.visual[i].3;
            let tex = ctx.load_texture("visual_diff", egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba), egui::TextureOptions::LINEAR);
            app.visual_shown = Some((i, tex));
        }
        if let Some((i, tex)) = &app.visual_shown {
            hint(ui, app, &format!("Page {}: changes in red", app.visual[*i].0));
            let w = ui.available_width();
            let size = tex.resolution_vec2() * (w / tex.resolution_vec2().x);
            ui.image((tex.id(), size));
        }
    }
    let Some(result) = &app.compare_result else { return };
    section(ui, &format!("Changes vs {}", app.compare_with));
    if crate::ui::small(ui, "Save report…").on_hover_text("An HTML summary of every change").clicked() {
        if let Some(path) = crate::dialog::FileDialog::new().add_filter("HTML", &["html"]).set_file_name("comparison.html").save_file() {
            let html = glyphbind_core::convert::compare_report_html(&app.compare_with, &app.file_name(), result);
            app.status_message = match std::fs::write(&path, html) {
                Ok(()) => format!("Saved {}", path.display()),
                Err(e) => format!("⚠ {e}"),
            };
            return;
        }
    }
    if result.is_empty() {
        ui.colored_label(theme::ok(ui), "✔ No text differences.");
        return;
    }
    let mut go = None;
    let mut find: Option<(u32, glyphbind_core::convert::Change)> = None;
    for d in result {
        egui::CollapsingHeader::new(RichText::new(format!("Page {} — {} change(s)", d.page, d.changes.len())).strong())
            .id_salt(("cmp", d.page))
            .default_open(result.len() <= 5)
            .show(ui, |ui| {
                if ui.link("Go to page").clicked() {
                    go = Some(d.page);
                }
                for c in &d.changes {
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let plain = |color| egui::TextFormat::simple(font.clone(), color);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(&format!("{} ", c.before), 0.0, plain(ui.visuals().weak_text_color()));
                    if !c.removed.is_empty() {
                        let red = theme::danger(ui);
                        job.append(&glyphbind_core::convert::shortened(&c.removed), 0.0, egui::TextFormat { strikethrough: egui::Stroke::new(1.0, red), ..plain(red) });
                        job.append(" ", 0.0, plain(red));
                    }
                    if !c.added.is_empty() {
                        job.append(&format!("{} ", glyphbind_core::convert::shortened(&c.added)), 0.0, plain(theme::ok(ui)));
                    }
                    job.append(&c.after, 0.0, plain(ui.visuals().weak_text_color()));
                    if ui.add(egui::Label::new(job).sense(egui::Sense::click())).on_hover_text(format!("Click to show it on the page (page {} of the other file)", c.old_page)).clicked() {
                        find = Some((d.page, c.clone()));
                    }
                    ui.add_space(4.0);
                }
            });
    }
    if let Some(p) = go {
        if p <= app.page_count() {
            app.select_page(p);
        }
    }
    if let Some((p, c)) = find {
        if p <= app.page_count() {
            app.select_page(p);
            let glyphs = app.glyphs(p);
            // With the words around it, else what of it stands on one page.
            let first = |t: &str| t.split_whitespace().take(5).collect::<Vec<_>>().join(" ");
            let phrases = [format!("{} {} {}", c.before, c.added, c.after), format!("{} {}", c.before, c.added), format!("{} {}", c.added, c.after), first(&c.added), c.before.clone(), c.after.clone()];
            let hits = phrases.iter().filter(|t| t.trim().chars().count() > 1).map(|t| glyphbind_core::text::find_on_page(&glyphs, t.trim())).find(|h| !h.is_empty()).unwrap_or_default();
            match hits.into_iter().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) {
                Some(b) => app.show_place(p, b),
                None => app.status_message = "That place could not be found on the page".into(),
            }
        }
    }
}

fn ocr(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    recognize(ui, ctx, app);
    ocr_suspects_section(ui, ctx, app);
    egui::CollapsingHeader::new(RichText::new("Straighten a photographed page").strong()).show(ui, |ui| {
        hint(ui, app, "For a page photographed at an angle: the sheet is found against a darker background and flattened into a rectangle. Or click its four corners yourself.");
        ui.columns(2, |c| {
            if wide(&mut c[0], "Find the sheet").clicked() {
                let page = app.selected_page;
                app.edit(|d| glyphbind_core::perspective::correct_page(d, page, None, 200.0).map(|_| format!("Straightened page {page}. Recognise its text again (OCR) if you need it searchable.")));
            }
            if wide(&mut c[1], "Click 4 corners").clicked() {
                app.corner_pts.clear();
                app.click_tool = ClickTool::Corners;
                app.status_message = "Click the sheet's top-left corner".into();
            }
        });
        let page = app.selected_page;
        super::more::preview_button(ui, app, "find the sheet", move |d| glyphbind_core::perspective::correct_page(d, page, None, 200.0).map(|_| ()));
    });
    if super::CAN_SCAN {
        section(ui, "Scan");
        ui.columns(2, |c| {
            if wide(&mut c[0], if cfg!(mobile) { "📷 New from camera" } else { "📠 New from scanner" }).clicked() {
                actions::scan(app, ctx, false);
            }
            if wide(&mut c[1], "📠 Add a page").clicked() {
                actions::scan(app, ctx, true);
            }
        });
    }
    section(ui, "Clean up");
    ui.add(egui::Slider::new(&mut app.clean_whiten, 150..=250).text("Whiten above"));
    ui.checkbox(&mut app.clean_despeckle, "Remove specks");
    crate::ui::row(ui, |ui| {
        ui.selectable_value(&mut app.clean_all, false, "Current page");
        ui.selectable_value(&mut app.clean_all, true, "All pages");
    });
    if wide(ui, "✨ Clean up scanned images").clicked() {
        let pages: Vec<u32> = if app.clean_all { (1..=app.page_count()).collect() } else { vec![app.selected_page] };
        let (w, d) = (app.clean_whiten, app.clean_despeckle);
        app.edit(|doc| {
            let mut n = 0;
            for p in &pages {
                n += glyphbind_core::media::clean_scan(doc, *p, w, d)?;
            }
            Ok(format!("Cleaned {n} scanned image(s)"))
        });
    }
    section(ui, "Straighten");
    hint(ui, app, "Detects tilted scans (up to ±5°) and rotates their content level.");
    if wide(ui, "📐 Straighten skewed pages").clicked() {
        match app.render.clone() {
            Some(snapshot) => {
                let n = app.page_count();
                app.spawn_job(ctx, "Measuring skew", move || {
                    let mut painter = snapshot.painter();
                    JobResult::Deskew((1..=n).filter_map(|p| painter.page(p, 1.0).ok().map(|img| (p, glyphbind_core::pixels::detect_skew(&img, 5.0)))).collect())
                });
            }
            None => app.status_message = "Still preparing the document — try again in a moment.".into(),
        }
    }
    // Preview on the current page: measure its skew and level it in a copy.
    if let Some(snapshot) = app.render.clone() {
        let page = app.selected_page;
        super::more::preview_button(ui, app, "straighten this page", move |d| {
            let a = glyphbind_core::pixels::detect_skew(&snapshot.render_page(page, 1.0)?, 5.0);
            glyphbind_core::pixels::rotate_page_content(d, page, -a)
        });
    }
}

/// Recognizes the text of `pages` beside the app.
pub fn start_ocr(ctx: &Context, app: &mut GlyphbindApp, pages: Vec<u32>) {
    let Some(snapshot) = app.render.clone() else {
        app.status_message = "Still preparing the document — try again in a moment.".into();
        return;
    };
    let lang = app.ocr_lang.clone();
    let progress = std::sync::Arc::new(glyphbind_core::library::Progress::default());
    progress.total.store(pages.len(), std::sync::atomic::Ordering::Relaxed);
    app.ocr_progress = Some(progress.clone());
    app.spawn_job(ctx, "Recognizing text", move || {
        JobResult::Ocr(glyphbind_core::ocr::engine_for(&lang).and_then(|engine| glyphbind_core::ocr::recognize_pages(&engine, &snapshot, &pages, &lang, &progress)).map_err(|e| e.to_string()))
    });
}

/// Makes scanned pages searchable: what most people open this panel for, so it comes first.
fn recognize(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    section(ui, "Recognize text (OCR)");
    hint(ui, app, "Built in, nothing to install, and nothing leaves this device. Reads English and other Latin scripts, Greek letters and symbols such as µ, Chinese and Japanese; more scripts below.");
    use crate::state::OcrPages;
    let (needing, hidden, all_seen) = app.pages_needing_ocr();
    if !all_seen {
        ctx.request_repaint();
    }
    ui.label(format!("{} of {} page(s) have no text layer{}", needing.len(), app.page_count(), if all_seen { "." } else { " so far…" }));
    ocr_languages(ui, app);
    crate::ui::row(ui, |ui| {
        ui.selectable_value(&mut app.ocr_which, OcrPages::NoText, "Without text");
        ui.selectable_value(&mut app.ocr_which, OcrPages::Current, "Current page");
        if !hidden.is_empty() {
            ui.selectable_value(&mut app.ocr_which, OcrPages::Scans, "All scans").on_hover_text(format!("Also the {} page(s) whose hidden text came with the scan or was recognized before: the new text replaces it", hidden.len()));
        } else if app.ocr_which == OcrPages::Scans && all_seen {
            app.ocr_which = OcrPages::NoText;
        }
    });
    let pages = match app.ocr_which {
        OcrPages::NoText => needing,
        OcrPages::Current => vec![app.selected_page],
        OcrPages::Scans => {
            let mut all = [needing, hidden].concat();
            all.sort_unstable();
            all
        }
    };
    let press = ui.add_enabled_ui(!pages.is_empty(), |ui| primary(ui, app, &format!("🔤 Recognize text ({} page(s))", pages.len())).on_disabled_hover_text("Every page has text already")).inner;
    if press.clicked() && (all_seen || app.ocr_which == OcrPages::Current) {
        start_ocr(ctx, app, pages);
    }
    if let Some(p) = &app.ocr_progress {
        let (done, total) = (p.done.load(std::sync::atomic::Ordering::Relaxed), p.total.load(std::sync::atomic::Ordering::Relaxed));
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(format!("{done} / {total} pages")));
        ctx.request_repaint_after(std::time::Duration::from_millis(300));
    }
}

/// Other scripts (Russian, Hindi, Arabic…): read by the Tesseract that comes with Glyphbind.
fn ocr_languages(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::ocr::{language_name, BUILT_IN_LANGUAGES};
    let r = egui::CollapsingHeader::new("Russian, Hindi, Arabic and other scripts").id_salt("ocr_languages").open(asked(app, "ocr_languages")).show(ui, |ui| {
        let langs = app.tesseract.get_or_insert_with(|| glyphbind_core::ocr::find_tesseract().map(|p| glyphbind_core::ocr::tesseract_languages(&p))).clone();
        let Some(langs) = langs else {
            hint(ui, app, if cfg!(target_os = "ios") { "These need Glyphbind on a computer or an Android phone: iPhone and iPad allow no second program inside an app." } else { "The part that reads these is missing from this copy of Glyphbind. Install Glyphbind again." });
            return;
        };
        let extra = |l: &str| !BUILT_IN_LANGUAGES.contains(&l);
        let mut chosen: Vec<String> = app.ocr_lang.split('+').filter(|l| extra(l) && langs.iter().any(|x| x == l)).map(str::to_string).collect();
        ui.horizontal_wrapped(|ui| {
            for l in langs.iter().filter(|l| extra(l)) {
                let mut on = chosen.contains(l);
                if ui.checkbox(&mut on, language_name(l)).changed() {
                    if on {
                        chosen.push(l.clone());
                    } else {
                        chosen.retain(|c| c != l);
                    }
                }
            }
        });
        // English last: Tesseract leans on the first language.
        chosen.push("eng".into());
        app.ocr_lang = chosen.join("+");
        hint(ui, app, "Tick a language only for pages written in it: Tesseract, which comes with Glyphbind, then reads them instead of the built-in reader.");
    });
    reached(app, "ocr_languages", &r.header_response);
}

/// Measuring lengths and areas, calibrated from a scale bar (SEM / BSE images, maps).
/// The paper behind the PDF: DOI → Crossref → citation, BibTeX, RIS, file name, properties.
fn reference_section(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    use glyphbind_core::reference;
    let open = asked(app, "reference");
    let r = egui::CollapsingHeader::new(RichText::new("Reference (DOI)").strong()).default_open(true).open(open).show(ui, |ui| {
        app.read_reference();
        crate::ui::row(ui, |ui| {
            ui.label("DOI");
            ui.add(egui::TextEdit::singleline(&mut app.ref_doi).hint_text("10.xxxx/…").desired_width(170.0));
            let doi = app.ref_doi.trim().trim_start_matches("https://doi.org/").to_string();
            if ui.add_enabled(!doi.is_empty(), egui::Button::new("🔍 Look up")).on_hover_text("Get the details from Crossref (sends only the DOI)").clicked() {
                app.spawn_job(ctx, "Looking up the DOI on Crossref", move || JobResult::Reference(reference::lookup(&doi).map(|w| vec![w]).map_err(|e| e.to_string()), false));
            }
        });
        if app.ref_doi.trim().is_empty() {
            hint(ui, app, "No DOI was found in this PDF. Search Crossref by title instead:");
            ui.add(egui::TextEdit::multiline(&mut app.ref_query).desired_rows(2).desired_width(f32::INFINITY).hint_text("Title of the paper"));
            let q = app.ref_query.clone();
            if ui.add_enabled(!q.trim().is_empty(), egui::Button::new("🔍 Search by title")).on_hover_text("Sends only the title text to Crossref").clicked() {
                app.spawn_job(ctx, "Searching Crossref", move || JobResult::Reference(reference::search(&q, 5).map_err(|e| e.to_string()), true));
            }
        }
        let mut chosen = None;
        for (i, m) in app.ref_matches.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                if crate::ui::small(ui, "Use").on_hover_text("This is the paper").clicked() {
                    chosen = Some(i);
                }
                ui.label(RichText::new(m.citation()).small());
            });
        }
        if let Some(i) = chosen {
            let w = app.ref_matches.swap_remove(i);
            app.ref_doi = w.doi.clone();
            app.ref_work = Some(w);
            app.ref_matches.clear();
        }
        let Some(w) = app.ref_work.clone() else { return };
        ui.add_space(4.0);
        let style = reference::STYLES[app.cite_style.min(reference::STYLES.len() - 1)];
        egui::ComboBox::from_id_salt("cite_style").selected_text(format!("Style: {style}")).show_ui(ui, |ui| {
            for (i, s) in reference::STYLES.iter().enumerate() {
                ui.selectable_value(&mut app.cite_style, i, *s).on_hover_text(match *s {
                    "APA" => "APA 7th edition",
                    "Nature" => "Nature and its journals",
                    "Elsevier" => "Elsevier name–year journals (EPSL, GCA, Icarus …)",
                    "Vancouver" => "Numbered medical style (ICMJE)",
                    _ => "Glyphbind's own short style",
                });
            }
        });
        let cited = w.cite(style);
        egui::Frame::NONE.fill(ui.visuals().faint_bg_color).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
            ui.add(egui::Label::new(cited.clone()).wrap().selectable(true));
        });
        ui.horizontal_wrapped(|ui| {
            for (label, text, tip) in [("📋 Citation", cited, "Copy the formatted reference in the chosen style"), ("📋 BibTeX", w.bibtex(), "Copy a BibTeX entry (LaTeX, Zotero, JabRef)"), ("📋 RIS", w.ris(), "Copy an RIS record (EndNote, Mendeley, Zotero)")] {
                if ui.button(label).on_hover_text(tip).clicked() {
                    ui.ctx().copy_text(text);
                    app.status_message = format!("{} copied to the clipboard.", label.trim_start_matches("📋 "));
                }
            }
            if ui.button("➕ Zotero").on_hover_text("Adds the reference to the collection open in Zotero (Zotero must be running; nothing leaves this computer)").clicked() {
                let w = w.clone();
                app.spawn_job(ui.ctx(), "Sending to Zotero", move || {
                    JobResult::Status(match glyphbind_core::zotero::save(&w) {
                        Ok(()) => "Added to Zotero.".into(),
                        Err(e) => format!("⚠ {e}"),
                    })
                });
            }
            if ui.button("💾 Save .bib…").on_hover_text("Save the BibTeX entry as a file").clicked() {
                if let Some(path) = crate::dialog::FileDialog::new().add_filter("BibTeX", &["bib"]).set_file_name(format!("{}.bib", w.key())).save_file() {
                    app.status_message = match std::fs::write(&path, w.bibtex()) {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => format!("⚠ {e}"),
                    };
                }
            }
        });
        let name = w.file_name();
        let has_file = app.session.as_ref().is_some_and(|s| s.path.is_some());
        let current = app.session.as_ref().and_then(|s| s.path.as_ref()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if has_file && current != name {
            ui.label(RichText::new(format!("Rename to: {name}")).small());
            if ui.add_enabled(!app.is_dirty(), egui::Button::new("✏ Rename file")).on_hover_text(if app.is_dirty() { "Save your changes first" } else { "Renames the file in its folder" }).clicked() {
                actions::rename_current(app, &name);
            }
        }
        if ui.button("📝 Fill document properties").on_hover_text(crate::ui::keys("Sets Title, Author, Subject (the citation) and Keywords (the DOI); undo with Ctrl+Z")).clicked() {
            let mut meta = app.editable_meta.clone();
            meta.title = w.title.clone();
            meta.author = w.authors.iter().map(|(f, g)| if g.is_empty() { f.clone() } else { format!("{g} {f}") }).collect::<Vec<_>>().join("; ");
            meta.subject = w.citation();
            meta.keywords = format!("doi:{}", w.doi);
            app.edit(move |d| {
                update_metadata(d, &meta);
                Ok("Filled the document properties from the reference".into())
            });
        }
    });
    reached(app, "reference", &r.header_response);
}

fn library_file() -> std::path::PathBuf {
    actions::settings_dir().join("library.bin")
}

/// Search all PDFs in a folder at once, and find duplicates (index kept in %APPDATA%).
fn library_panel(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    super::more::ai_panel(ui, ctx, app);
    use glyphbind_core::library::{Library, Progress};
    // Load the saved index once, in the background.
    if !app.library_loaded && app.lib_progress.is_none() {
        app.library_loaded = true;
        app.lib_progress = Some(Default::default());
        app.spawn_job(ctx, "Loading the library index", || {
            let lib = Library::load(&library_file());
            let msg = match &lib {
                Some(l) => format!("Library: {} PDFs, {} pages", l.entries.len(), l.pages()),
                None => "No library index yet: choose a folder and press Build index.".into(),
            };
            JobResult::Library(lib, msg)
        });
    }
    section(ui, "Folder");
    let root = app.settings.library_root.clone();
    ui.label(RichText::new(root.as_ref().map_or("No folder chosen".to_string(), |r| r.display().to_string())).small());
    let busy = app.lib_progress.is_some();
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!busy, egui::Button::new("📂 Choose folder…")).on_hover_text("The folder whose PDFs (and all subfolders) are indexed").clicked() {
            if let Some(dir) = crate::dialog::FileDialog::new().pick_folder() {
                app.settings.library_root = Some(dir);
                app.settings.save();
            }
        }
        if let Some(z) = glyphbind_core::zotero::storage_dir().filter(|z| root.as_ref() != Some(z)) {
            if ui.add_enabled(!busy, egui::Button::new("Zotero's PDFs")).on_hover_text(format!("Index the PDFs attached in Zotero ({})", z.display())).clicked() {
                app.settings.library_root = Some(z);
                app.settings.save();
                app.lib_refreshed = false;
            }
        }
        let label = if app.library.is_some() { "🔄 Update index" } else { "🔄 Build index" };
        // Once a session the saved index is brought up to date by itself (only new and
        // changed files are read, so this is quick).
        let auto = !busy && !app.lib_refreshed && app.library.is_some() && root.is_some();
        if auto || ui.add_enabled(!busy && root.is_some(), egui::Button::new(label)).on_hover_text("Reads new and changed PDFs; unchanged ones are kept").clicked() {
            app.lib_refreshed = true;
            let root = root.clone().unwrap();
            let prev = app.library.take();
            let progress = std::sync::Arc::new(Progress::default());
            app.lib_progress = Some(progress.clone());
            app.lib_map = None;
            app.spawn_job(ctx, "Indexing the library", move || {
                let t = std::time::Instant::now();
                // A drive that is not plugged in must not empty the saved index.
                if std::fs::read_dir(&root).is_err() {
                    return JobResult::Library(prev, format!("⚠ {} cannot be opened (is the drive connected?): the index was left as it is", root.display()));
                }
                let before = prev.as_ref().map(|l| l.entries.len());
                let lib = Library::build(&root, prev, &progress);
                let msg = match lib.save(&library_file()) {
                    Ok(()) if before.is_some() => format!("Library up to date: {} PDFs, {} pages", lib.entries.len(), lib.pages()),
                    Ok(()) => format!("Indexed {} PDFs ({} pages) in {:.0} s", lib.entries.len(), lib.pages(), t.elapsed().as_secs_f32()),
                    Err(e) => format!("⚠ Index built but not saved: {e}"),
                };
                JobResult::Library(Some(lib), msg)
            });
        }
    });
    if let Some(p) = &app.lib_progress {
        let (done, total) = (p.done.load(std::sync::atomic::Ordering::Relaxed), p.total.load(std::sync::atomic::Ordering::Relaxed));
        if total > 0 {
            ui.add(egui::ProgressBar::new(done as f32 / total as f32).text(format!("{done} / {total} PDFs")));
        } else {
            ui.add(egui::ProgressBar::new(0.0).animate(true).text("Working…"));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    let Some(lib) = &app.library else {
        if !busy {
            hint(ui, app, "Choose the folder with your papers and build the index. It is read once; later updates only read new or changed files.");
        }
        return;
    };
    let unreadable = lib.entries.iter().filter(|e| e.failed).count();
    let large = lib.entries.iter().filter(|e| e.large).count();
    hint(ui, app, &format!("{} PDFs, {} pages indexed{}{}.", lib.entries.len(), lib.pages(), if unreadable > 0 { format!("; {unreadable} could not be read (damaged or password-protected)") } else { String::new() }, if large > 0 { format!("; {large} very large file(s) over 250 MB indexed by name only") } else { String::new() }));

    section(ui, "Search");
    let resp = ui.add(egui::TextEdit::singleline(&mut app.lib_query).hint_text("e.g. ringwoodite 20-25 GPa year:2010-2024").desired_width(f32::INFINITY));
    let go = ui.button("🔍 Search").on_hover_text("Every word must appear in the PDF; quotes match a phrase.\nA range with a unit (20-25 GPa, 5 to 10 µm) finds papers that give a value in it.\nyear:2015 or year:2010-2020 keeps papers from those years.\nauthor:name and journal:name keep papers with that name in the file name or on page 1.").clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
    if go {
        let t = std::time::Instant::now();
        app.lib_hits = lib.search(&app.lib_query, 300);
        app.status_message = format!("{} PDF(s) match ({} ms)", app.lib_hits.len(), t.elapsed().as_millis());
    }
    let mut open = None;
    for h in &app.lib_hits {
        ui.add_space(3.0);
        let name = actions::display_name(&h.path);
        if ui.link(RichText::new(name).strong()).on_hover_text(h.path.display().to_string()).clicked() {
            open = Some((h.path.clone(), h.page));
        }
        // The page line and the snippet open the paper too: they are where the eye lands.
        let page = ui.add(egui::Label::new(RichText::new(format!("p. {} · {} match(es)", h.page, h.count)).small().color(theme::muted(app.dark))).sense(egui::Sense::click()));
        let snip = ui.add(egui::Label::new(RichText::new(&h.snippet).small()).sense(egui::Sense::click()));
        if page.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || snip.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open at this page").clicked() {
            open = Some((h.path.clone(), h.page));
        }
    }

    section(ui, "Literature map");
    let mut save_map = None;
    if ui.button("🕸 Map citations").on_hover_text("From the DOIs in each paper's reference list: which of your papers cite which, and what they cite that is not in the folder").clicked() {
        let t = std::time::Instant::now();
        let map = lib.literature_map();
        app.status_message = format!("{} citation(s) with a DOI; {} paper(s) here are cited by others here; {} cited paper(s) are not in the folder ({} ms)", map.links.len(), map.cited.len(), map.missing.len(), t.elapsed().as_millis());
        app.lib_map = Some(map);
    }
    if let Some(map) = &app.lib_map {
        if map.links.is_empty() {
            hint(ui, app, "No DOIs were found in the reference lists (older papers often print none).");
        }
        if !map.cited.is_empty() {
            egui::CollapsingHeader::new(format!("Most cited in your library ({})", map.cited.len())).id_salt("map_cited").default_open(true).show(ui, |ui| {
                for (p, by) in map.cited.iter().take(30) {
                    ui.horizontal_wrapped(|ui| {
                        if ui.link(actions::display_name(p)).on_hover_text(by.iter().map(|b| format!("cited by {}", actions::display_name(b))).collect::<Vec<_>>().join("\n")).clicked() {
                            open = Some((p.clone(), 1));
                        }
                        ui.label(RichText::new(format!("× {}", by.len())).small().color(theme::muted(app.dark)));
                    });
                }
            });
        }
        if !map.missing.is_empty() {
            egui::CollapsingHeader::new(format!("Cited here, missing from the folder ({})", map.missing.len())).id_salt("map_missing").default_open(true).show(ui, |ui| {
                ui.label(RichText::new("Papers your papers cite that are not in the folder, most cited first.").small());
                for (doi, by) in map.missing.iter().take(40) {
                    ui.horizontal_wrapped(|ui| {
                        if ui.link(doi).on_hover_text(by.iter().map(|b| format!("cited by {}", actions::display_name(b))).collect::<Vec<_>>().join("\n")).clicked() {
                            let _ = actions::open_external(format!("https://doi.org/{}", glyphbind_core::reference::doi_in_url(doi)));
                        }
                        ui.label(RichText::new(format!("× {}", by.len())).small().color(theme::muted(app.dark)));
                    });
                }
                if ui.button("📋 Copy all DOIs").on_hover_text("One per line, for Zotero's \"Add item by identifier\"").clicked() {
                    ui.ctx().copy_text(map.missing.iter().map(|(d, _)| d.as_str()).collect::<Vec<_>>().join("\n"));
                    app.status_message = format!("{} DOI(s) copied.", map.missing.len());
                }
            });
        }
        if !map.links.is_empty() && ui.button("💾 Save as CSV…").on_hover_text("Every citation (citing file, cited DOI, cited file): open in a spreadsheet or a network program such as Gephi").clicked() {
            save_map = Some(map.csv(lib));
        }
    }

    if let Some(csv) = save_map {
        actions::save_csv(app, "literature-map.csv", &csv);
    }

    section(ui, "Duplicates");
    if ui.button("🔎 Find duplicates").on_hover_text("Identical files, the same DOI or text, and papers contained in a binder. Nothing is deleted.").clicked() {
        app.lib_dups = Some(app.library.as_ref().map(|l| l.duplicates()).unwrap_or_default());
    }
    if let Some(groups) = &app.lib_dups {
        if groups.is_empty() {
            hint(ui, app, "No duplicates found.");
        }
        for (gi, g) in groups.iter().enumerate() {
            egui::CollapsingHeader::new(format!("{} — {}", g.reason, actions::display_name(&g.files[0]))).id_salt(("dup", gi)).show(ui, |ui| {
                for f in &g.files {
                    crate::ui::row(ui, |ui| {
                        if crate::ui::small(ui, "📂").on_hover_text("Show in folder").clicked() {
                            let _ = actions::show_in_folder(f);
                        }
                        if ui.link(actions::display_name(f)).on_hover_text(f.display().to_string()).clicked() {
                            open = Some((f.clone(), 1));
                        }
                    });
                }
            });
        }
    }
    if let Some((path, page)) = open {
        // Look for the words in the paper, not the range or filters ("20-25 GPa" is not in its text as such).
        let query = glyphbind_core::library::query_words(&app.lib_query);
        actions::open_recent(app, ctx, path.clone());
        if app.session.as_ref().and_then(|s| s.path.as_ref()) == Some(&path) {
            app.select_page(page);
            if !query.trim().is_empty() && !query.contains('"') {
                app.search_query = query;
                app.start_search(ctx);
            }
        }
    }
}

/// Grain counting on a micrograph: threshold, then drag over the image.
fn grains_section(ui: &mut Ui, app: &mut GlyphbindApp) {
    let open = asked(app, "grains");
    let r = egui::CollapsingHeader::new(RichText::new("🔬 Count grains").strong()).id_salt("grains").open(open).show(ui, |ui| {
        hint(ui, app, "Grains darker (or lighter) than the threshold are counted in the area you drag; each becomes an area measurement with its equivalent diameter. Calibrate the scale first for real units.");
        crate::ui::row(ui, |ui| {
            ui.label("Threshold");
            ui.add(egui::Slider::new(&mut app.grain_threshold, 1..=254));
        });
        crate::ui::row(ui, |ui| {
            ui.checkbox(&mut app.grain_bright, "Grains are lighter");
            ui.label("Smallest");
            ui.add(egui::DragValue::new(&mut app.grain_min).range(1..=100_000).suffix(" px"));
        });
        ui.checkbox(&mut app.grain_split, "Part touching grains").on_hover_text("Grains that touch are parted at their necks; otherwise they count as one");
        click_tool_button(ui, app, ClickTool::Grains, "🔬 Drag over the micrograph");
        if !cfg!(mobile) && ui.button("📁 Grain sizes of a folder…").on_hover_text("Every micrograph in a folder, with the scale from the microscope's metadata or scale bar").clicked() {
            app.grain_batch.open = true;
        }
    });
    reached(app, "grains", &r.header_response);
}

/// The plot's axes from the four clicked ticks and their typed values, or what is missing.
pub fn clicked_axes(app: &GlyphbindApp) -> Result<(glyphbind_core::measure::Axis, glyphbind_core::measure::Axis), String> {
    use glyphbind_core::measure::{parse_number, Axis};
    let p = &app.digitize_pts;
    if p.len() < 4 {
        return Err(format!("{} of 4 ticks clicked", p.len()));
    }
    let mut v = [0.0; 4];
    for (i, name) in ["x1", "x2", "y1", "y2"].iter().enumerate() {
        v[i] = parse_number(&app.digitize_vals[i]).ok_or_else(|| format!("Type the value of tick {name}"))?;
    }
    let x = Axis::new((p[0].0, v[0]), (p[1].0, v[1]), app.digitize_log[0]).map_err(|e| format!("x axis: {e}"))?;
    let y = Axis::new((p[2].1, v[2]), (p[3].1, v[3]), app.digitize_log[1]).map_err(|e| format!("y axis: {e}"))?;
    Ok((x, y))
}

/// Plot digitizer: four axis ticks, then data points, out as CSV.
fn digitizer_section(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::measure::fmt;
    let open = asked(app, "digitize");
    let r = egui::CollapsingHeader::new(RichText::new("📈 Digitize a plot").strong()).id_salt("digitize").open(open).show(ui, |ui| {
        hint(ui, app, "Vector plot (most recent papers): press Read all curves and drag around the data area; the axes are read from the tick numbers. Otherwise type the values of two x-axis ticks and two y-axis ticks, click those four ticks (x1, x2, y1, y2), then click the data points.");
        egui::Grid::new("digitize_ticks").num_columns(4).show(ui, |ui| {
            for (i, name) in ["x1", "x2", "y1", "y2"].iter().enumerate() {
                ui.label(*name);
                ui.add(egui::TextEdit::singleline(&mut app.digitize_vals[i]).desired_width(60.0));
                if i % 2 == 1 {
                    ui.checkbox(&mut app.digitize_log[i / 2], "log");
                    ui.end_row();
                }
            }
        });
        click_tool_button(ui, app, ClickTool::Digitize, "📈 Click ticks and points");
        let n = app.digitize_pts.len();
        let clicked = clicked_axes(app);
        click_tool_button(ui, app, ClickTool::PlotCurves, "〰 Read all curves (vector plots)");
        if !app.plot_series.is_empty() {
            // Clicked ticks win; otherwise the axes read from the plot's numbers.
            let axes = clicked.clone().ok().or(app.plot_axes);
            if clicked.is_err() {
                if let Some((x, y)) = axes {
                    ui.label(RichText::new(format!("Axes read from the plot: x {} to {}{}, y {} to {}{}", fmt(x.a.1), fmt(x.b.1), if x.log { " (log)" } else { "" }, fmt(y.a.1), fmt(y.b.1), if y.log { " (log)" } else { "" })).small());
                }
            }
            for s in &app.plot_series {
                let [r, g, b] = s.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8);
                crate::ui::row(ui, |ui| {
                    ui.label(RichText::new("■").color(egui::Color32::from_rgb(r, g, b)));
                    ui.label(RichText::new(format!("{} · {} points", s.name(), s.points.len())).small());
                });
            }
            if let Some((x, y)) = axes {
                let csv = glyphbind_core::plotdata::series_csv(&app.plot_series, &x, &y);
                crate::ui::row(ui, |ui| {
                    if ui.button("📋 Copy curves").on_hover_text("As CSV: series, x, y for every point of every curve").clicked() {
                        ui.ctx().copy_text(csv.clone());
                        app.status_message = "Copied the curves as CSV".into();
                    }
                    if ui.button("💾 Save…").clicked() {
                        actions::save_csv(app, "plot-data.csv", &csv);
                    }
                    if ui.button("Clear").clicked() {
                        app.plot_series.clear();
                        app.plot_reading = None;
                    }
                });
            }
        }
        match &clicked {
            Err(e) if n >= 4 => ui.label(RichText::new(format!("⚠ {e}")).color(theme::danger(ui))),
            Err(e) => ui.label(e),
            Ok(_) => ui.label(format!("4 ticks, {} data point(s)", n - 4)),
        };
        crate::ui::row(ui, |ui| {
            let copy = ui.add_enabled(n > 4 && clicked.is_ok(), egui::Button::new("📋 Copy CSV")).on_hover_text("x,y for every data point").clicked();
            if let (true, Ok((x, y))) = (copy, &clicked) {
                ui.ctx().copy_text(glyphbind_core::measure::digitize_csv(x, y, &app.digitize_pts[4..], ("x", "y")));
                app.status_message = format!("Copied {} point(s) as CSV", n - 4);
            }
            if ui.add_enabled(n > 0, egui::Button::new("↺ Undo point")).clicked() {
                app.digitize_pts.pop();
            }
            if ui.add_enabled(n > 0, egui::Button::new("Clear")).clicked() {
                app.digitize_pts.clear();
            }
        });
    });
    reached(app, "digitize", &r.header_response);
}

fn measure_panel(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    use glyphbind_core::measure::{fmt, parse_length, stats};
    section(ui, "Measure");
    hint(ui, app, "For a micrograph: type its scale bar's length, press Calibrate and drag along the bar. Zoom in first for accuracy; hold Shift for a straight line.");
    crate::ui::row(ui, |ui| {
        ui.label("Scale bar");
        let ok = parse_length(&app.calib_text).is_some();
        ui.add(egui::TextEdit::singleline(&mut app.calib_text).desired_width(80.0).text_color_opt((!ok).then_some(theme::danger(ui)))).on_hover_text("Length written on the scale bar, e.g. 50 µm, 0.5 mm, 200 nm");
        let on = app.click_tool == ClickTool::Calibrate;
        if ui.add_enabled(ok, egui::Button::selectable(on, "📐 Calibrate")).on_hover_text("Then drag along the scale bar on the page").clicked() {
            app.click_tool = if on { ClickTool::None } else { ClickTool::Calibrate };
        }
    });
    let page = app.selected_page;
    const SEARCH: &str = "Looking for scale bars";
    let searching = app.jobs.iter().position(|j| j.label == SEARCH);
    if let (Some(i), Some(p)) = (searching, app.scale_progress.clone()) {
        // Reading the pictures takes a while (a quarter of a minute on a page of micrographs).
        use std::sync::atomic::Ordering::Relaxed;
        let (done, total) = (p.done.load(Relaxed), p.total.load(Relaxed));
        crate::ui::row(ui, |ui| {
            let stopping = app.jobs[i].cancel.as_ref().is_some_and(|c| c.load(Relaxed));
            if ui.add_enabled(!stopping, egui::Button::new(if stopping { "Stopping…" } else { "Stop" })).on_hover_text("Stops after the pictures being read now; what was found so far is kept").clicked() {
                if let Some(c) = &app.jobs[i].cancel {
                    c.store(true, Relaxed);
                }
            }
            let text = if total == 0 { "Reading the page…".to_string() } else { format!("{done} / {total} pictures") };
            ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).text(text));
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(300));
    }
    if ui
        .add_enabled(searching.is_none(), egui::Button::new("🔍 Find scale bar").min_size(egui::vec2(ui.available_width(), 0.0)))
        .on_hover_text("Looks for a label such as \"50 µm\" (in the page text, or read from the image) and the bar next to it")
        .clicked()
    {
        if let Some(s) = &app.session {
            let doc = s.document.clone();
            let snapshot = app.render.clone();
            let progress = std::sync::Arc::new(glyphbind_core::library::Progress::default());
            app.scale_progress = Some(progress.clone());
            app.spawn_cancellable(ctx, SEARCH, move |stop| {
                let reader = glyphbind_core::ocr::label_reader();
                let result = match snapshot {
                    Some(s) => Ok(s),
                    None => glyphbind_core::render::RenderSnapshot::from_document(&doc).map(std::sync::Arc::new).map_err(|e| e.to_string()),
                }
                .and_then(|snap| glyphbind_core::scalebar::find_scale_bars_watched(&doc, &snap, page, Some(&reader), stop, &progress).map_err(|e| e.to_string()));
                JobResult::ScaleBars(page, result)
            });
        }
    }
    let mut use_bar = None;
    for (i, (p, b, text)) in app.scale_bars.iter_mut().enumerate().filter(|(_, (p, _, _))| *p == page) {
        let _ = p;
        let row = crate::ui::row(ui, |ui| {
            let ok = parse_length(text).is_some();
            ui.add(egui::TextEdit::singleline(text).desired_width(70.0).text_color_opt((!ok).then_some(theme::danger(ui))))
                .on_hover_text(if b.from_image { "Read from the image: check it against the figure" } else { "From the page's text" });
            ui.label(RichText::new(format!("{:.1} pt{}", b.length_pt, if b.from_image { " · from image" } else { " bar" })).small());
            if ui.add_enabled(ok, egui::Button::new("Use")).on_hover_text("Calibrate this page with this bar").clicked() {
                use_bar = Some(i);
            }
        });
        if row.response.contains_pointer() {
            app.scale_bar_hover = Some(i);
        }
    }
    if let Some(i) = use_bar {
        let (p, b, text) = app.scale_bars[i].clone();
        if let Some(s) = parse_length(&text).and_then(|(v, u)| glyphbind_core::measure::Scale::from_bar(b.length_pt, v, &u)) {
            // The typed value may differ from the one read; the picture is the bar's.
            let s = glyphbind_core::measure::Scale { within: b.scale.within, ..s };
            let whose = if s.within.is_some() { "The bar's picture" } else { "Page" };
            app.status_message = format!("{whose} on page {p} calibrated: {} = {} pt, so 1 pt = {} {}.", text.trim(), fmt(b.length_pt), fmt(s.units_per_pt), s.unit);
            app.calib_text = text.trim().to_string();
            if s.within.is_some() {
                app.picture_scales.retain(|(q, o)| !(*q == p && o.within == s.within));
                app.picture_scales.push((p, s.clone()));
            }
            app.calibrations.insert(p, s);
            app.click_tool = ClickTool::Measure;
        }
    }
    match app.calibrations.get(&page).cloned() {
        Some(s) => {
            let whose = if s.within.is_some() { " (the bar's picture only)" } else { "" };
            ui.label(RichText::new(format!("Page {page}{whose}: 1 pt = {} {}", fmt(s.units_per_pt), s.unit)).color(theme::ok(ui)));
            crate::ui::row(ui, |ui| {
                if crate::ui::small(ui, "Use on all pages").on_hover_text("When every image has the same magnification").clicked() {
                    let s = glyphbind_core::measure::Scale { within: None, ..s.clone() };
                    app.picture_scales.clear();
                    for p in 1..=app.page_count() {
                        app.calibrations.insert(p, s.clone());
                    }
                    app.status_message = format!("Scale applied to all {} pages.", app.page_count());
                }
                if crate::ui::small(ui, "Remove scale").on_hover_text("Measure in millimetres of the page again").clicked() {
                    app.calibrations.remove(&page);
                    app.picture_scales.retain(|(p, _)| *p != page);
                    app.status_message = format!("Scale removed from page {page}: values are millimetres on the page.");
                }
            });
        }
        None => hint(ui, app, &format!("Page {page} has no scale: values are millimetres on the page.")),
    }
    ui.add_space(4.0);
    ui.columns(2, |c| {
        click_tool_button(&mut c[0], app, ClickTool::Measure, "📏 Length");
        click_tool_button(&mut c[1], app, ClickTool::MeasureArea, "⬟ Area");
    });
    grains_section(ui, app);
    digitizer_section(ui, app);
    if app.measurements.is_empty() {
        let n = app.cleared_measurements.len();
        if n > 0 && ui.button(format!("↺ Bring back {n} measurement(s)")).on_hover_text("The list as it was before it was cleared").clicked() {
            app.measurements = std::mem::take(&mut app.cleared_measurements);
            app.status_message = format!("{n} measurement(s) are back in the list.");
        }
        geospatial_section(ui, app);
        return;
    }
    section(ui, "Measurements");
    let rows: Vec<(usize, u32, bool, f64, String, f64)> = app
        .measurements
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let (v, unit, _) = app.measured(m);
            let extra = if m.area { glyphbind_core::measure::equivalent_diameter(v) } else { 0.0 };
            (i + 1, m.page, m.area, v, unit, extra)
        })
        .collect();
    let mut remove = None;
    egui::Grid::new("measurements").striped(true).num_columns(5).spacing([10.0, 3.0]).show(ui, |ui| {
        for h in ["#", "Page", "Value", "Eq. diameter", ""] {
            ui.label(RichText::new(h).small().strong());
        }
        ui.end_row();
        for (n, p, area, v, unit, d) in &rows {
            ui.label(n.to_string());
            ui.label(p.to_string());
            ui.label(format!("{} {unit}", fmt(*v)));
            ui.label(if *area { format!("{} {}", fmt(*d), unit.trim_end_matches('²')) } else { String::new() }).on_hover_text("Diameter of a circle with the same area");
            if crate::ui::small(ui, "✖").on_hover_text(format!("Remove measurement #{n}")).clicked() {
                remove = Some(n - 1);
            }
            ui.end_row();
        }
    });
    // Summary per kind and unit (e.g. lengths in µm), as used for grain-size statistics.
    let mut groups: Vec<(bool, String)> = rows.iter().map(|r| (r.2, r.4.clone())).collect();
    groups.sort();
    groups.dedup();
    for (area, unit) in groups {
        let vals: Vec<f64> = rows.iter().filter(|r| r.2 == area && r.4 == unit).map(|r| r.3).collect();
        let s = stats(&vals);
        ui.label(RichText::new(format!("{} ({unit}): n = {}, mean {} ± {} (1σ), median {}, range {}–{}", if area { "Areas" } else { "Lengths" }, s.n, fmt(s.mean), fmt(s.sd), fmt(s.median), fmt(s.min), fmt(s.max))).small());
        super::more::histogram(ui, &vals, &unit);
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button("📋 Copy as CSV").on_hover_text("Paste into Excel or Origin").clicked() {
            let mut csv = String::from("number,page,type,value,unit,equivalent_diameter,perimeter\n");
            for ((n, p, area, v, unit, d), m) in rows.iter().zip(&app.measurements) {
                let perim = if *area { app.scale_for(m).map_or(m.perimeter_pt * 25.4 / 72.0, |s| s.length(m.perimeter_pt)) } else { 0.0 };
                let (d, perim) = if *area { (d.to_string(), perim.to_string()) } else { (String::new(), String::new()) };
                csv.push_str(&format!("{n},{p},{},{v},{unit},{d},{perim}\n", if *area { "area" } else { "length" }));
            }
            ui.ctx().copy_text(csv);
            app.status_message = format!("Copied {} measurement(s) as CSV.", rows.len());
        }
        if ui.button("📌 Save as comments").on_hover_text("Puts the measurements in the PDF as measurement comments (Acrobat lists them with its measuring tools)").clicked() {
            app.named(save_measurements);
        }
        if ui.button("Undo last").on_hover_text("Remove the last measurement").clicked() {
            app.measurements.pop();
            app.status_message = format!("Measurement #{} removed.", app.measurements.len() + 1);
        }
        if ui.button("Clear").on_hover_text("Remove all measurements").clicked() {
            app.cleared_measurements = std::mem::take(&mut app.measurements);
            app.status_message = "Measurements cleared.".into();
        }
    });
    if let Some(i) = remove.filter(|i| *i < app.measurements.len()) {
        app.measurements.remove(i);
        app.status_message = format!("Measurement #{} removed.", i + 1);
    }
    hint(ui, app, "Measurements are shown on the page; 📌 Save as comments puts them in the PDF, or copy them as CSV.");
    geospatial_section(ui, app);
}

/// Geo-registered maps: list, find a location, register a map from its corners.
fn geospatial_section(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::geo;
    section(ui, "Geospatial");
    let maps = app.session.as_ref().map(|s| geo::geo_maps(&s.document)).unwrap_or_default();
    if maps.is_empty() {
        hint(ui, app, "No geo-registered maps. On one, the pointer shows latitude and longitude and measurements are in km.");
    } else {
        hint(ui, app, "Point at a map to read latitude and longitude; Measure gives distances and areas on the Earth.");
        for m in &maps {
            ui.label(RichText::new(format!("p.{} {}{}", m.page, if m.name.is_empty() { "Map" } else { &m.name }, if m.gcs.is_empty() { String::new() } else { format!(" · {}", m.gcs.split(',').next().unwrap_or("").trim_start_matches("GEOGCS[").trim_start_matches("PROJCS[")) })).small());
        }
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.geo_find).hint_text("lat, lon").desired_width(140.0));
            if ui.button("Find location").clicked() {
                match geo::parse_lat_lon(&app.geo_find) {
                    Some((lat, lon)) => {
                        let hit = maps.iter().find_map(|m| m.to_page(lat, lon).filter(|p| m.contains(p.0, p.1)).map(|p| (m.page, p)));
                        match hit {
                            Some((page, (x, y))) => {
                                app.show_place(page, [x - 6.0, y - 6.0, x + 6.0, y + 6.0]);
                                app.status_message = format!("{} is on page {page}", geo::format_lat_lon(lat, lon));
                            }
                            None => app.status_message = "That location is not on any map in this document.".into(),
                        }
                    }
                    None => app.status_message = "Type a location such as 21.27, 78.58 or 21°16'N 78°35'E".into(),
                }
            }
        });
    }
    egui::CollapsingHeader::new("Register a map").id_salt("geo_register").show(ui, |ui| {
        hint(ui, app, "For a north-up map with known corners: type them, then drag over the map area.");
        ui.add(egui::TextEdit::singleline(&mut app.geo_corners.0).hint_text("Top-left: lat, lon").desired_width(f32::INFINITY));
        ui.add(egui::TextEdit::singleline(&mut app.geo_corners.1).hint_text("Bottom-right: lat, lon").desired_width(f32::INFINITY));
        click_tool_button(ui, app, ClickTool::GeoRegister, "🗺 Drag over the map");
    });
}

fn save_selected_image(app: &mut GlyphbindApp, page: u32, op: usize) {
    let Some(s) = &app.session else { return };
    let found = glyphbind_core::media::page_images(&s.document, page).ok().and_then(|v| v.into_iter().find(|i| i.op_index == Some(op))).and_then(|i| i.id);
    let Some(id) = found else { return };
    match glyphbind_core::media::extract_image(&s.document, id) {
        Ok((bytes, ext)) => {
            if let Some(path) = crate::dialog::FileDialog::new().set_file_name(format!("image.{ext}")).save_file() {
                app.status_message = match std::fs::write(&path, bytes) {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(e) => format!("⚠ {e}"),
                };
            }
        }
        Err(e) => app.status_message = format!("⚠ {e}"),
    }
}

fn export_all_images(app: &mut GlyphbindApp) {
    let Some(s) = &app.session else { return };
    let Some(dir) = crate::dialog::FileDialog::new().set_title("Folder for the images").pick_folder() else { return };
    let mut seen = std::collections::HashSet::new();
    let (mut saved, mut skipped) = (0, 0);
    for p in 1..=app.page_count() {
        for img in glyphbind_core::media::page_images(&s.document, p).unwrap_or_default() {
            let Some(id) = img.id else { continue };
            if !seen.insert(id) {
                continue;
            }
            let Ok((bytes, ext)) = glyphbind_core::media::extract_image(&s.document, id) else {
                skipped += 1;
                continue;
            };
            if let Err(e) = std::fs::write(dir.join(format!("{}_p{p:03}_{}.{ext}", actions::stem(app), id.0)), bytes) {
                app.status_message = format!("⚠ Stopped after {saved} image(s): {e}");
                return;
            }
            saved += 1;
        }
    }
    app.status_message = format!("Saved {saved} image(s) to {}{}", dir.display(), if skipped > 0 { format!(" ({skipped} in unsupported formats skipped)") } else { String::new() });
}

fn certificates(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    section(ui, "Signatures in this file");
    if app.sig_status.is_empty() {
        hint(ui, app, "This file has no digital signatures.");
    }
    let mut trust_now = None;
    let mut view = None;
    for (si, s) in app.sig_status.iter().enumerate() {
        egui::Frame::group(ui.style()).corner_radius(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let ok = s.ok();
            ui.colored_label(if ok { theme::ok(ui) } else { theme::danger(ui) }, if ok { "✔ Valid signature" } else { "✖ Signature not valid" });
            ui.label(RichText::new(&s.signer).strong());
            if let Some(p) = s.certification {
                ui.label(RichText::new(format!("📜 Certified by the author — allows: {}", glyphbind_core::sign::certify_level_label(p).to_lowercase())).small());
            }
            if !s.date.is_empty() {
                ui.label(RichText::new(&s.date).small());
            }
            if !s.reason.is_empty() {
                ui.label(format!("Reason: {}", s.reason));
            }
            if let Some(t) = &s.timestamp {
                ui.label(RichText::new(format!("🕑 Timestamped {t}")).small());
            }
            ui.colored_label(if s.trusted { theme::ok(ui) } else { theme::warn(ui) }, RichText::new(&s.trust_note).small());
            if s.expired {
                ui.colored_label(theme::danger(ui), "The certificate was not valid when the document was signed");
            }
            for c in &s.changes_after {
                ui.colored_label(theme::danger(ui), RichText::new(format!("Changed after signing: {c}")).small());
            }
            if !s.trusted && !s.certificate.is_empty() && crate::ui::small(ui, "Trust this signer").on_hover_text("Only if you have confirmed the fingerprint with the signer").clicked() {
                trust_now = Some(s.certificate.clone());
            }
            if let Some(p) = &s.problem {
                ui.colored_label(theme::danger(ui), p);
            } else if s.later_signed && !s.covers_whole_file {
                ui.label(RichText::new("Later signatures were added after this one").small().color(theme::muted(app.dark)));
            } else if !s.covers_whole_file {
                ui.colored_label(theme::warn(ui), "The file was changed after this signature");
            }
            if s.self_signed {
                hint(ui, app, "Self-signed: the certificate is not issued by a certificate authority, so confirm the signer's identity another way.");
            }
            if !s.covers_whole_file && s.signed_end > 0 {
                crate::ui::row(ui, |ui| {
                    if crate::ui::small(ui, "View signed version").on_hover_text("Opens the document exactly as it was signed, in a new tab").clicked() {
                        view = Some((si, false));
                    }
                    if crate::ui::small(ui, "Compare with current").on_hover_text("What changed in the text since this signature").clicked() {
                        view = Some((si, true));
                    }
                });
            }
        });
    }
    if let Some((si, cmp)) = view {
        let path = app.session.as_ref().and_then(|s| s.path.clone());
        let bytes = path.as_ref().and_then(|p| std::fs::read(p).ok());
        match (bytes, app.sig_status.get(si)) {
            (Some(file), Some(st)) => match glyphbind_core::sign::signed_version(&file, st) {
                Some(signed) if cmp => match lopdf::Document::load_mem(signed) {
                    Ok(old) => {
                        let current = app.session.as_ref().map(|s| s.document.clone()).unwrap();
                        let name = format!("signed version ({})", st.signer);
                        app.compare_with = name.clone();
                        app.tool = Tool::Compare;
                        app.spawn_job(ctx, "Comparing", move || JobResult::Compare(name, glyphbind_core::convert::compare_documents(&old, &current)));
                    }
                    Err(e) => app.status_message = format!("⚠ {e}"),
                },
                Some(signed) => {
                    let stem = path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let out = std::env::temp_dir().join(format!("{stem} (signed version {}).pdf", si + 1));
                    match std::fs::write(&out, signed) {
                        Ok(()) => app.open_path(out),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
                None => app.status_message = "No signed version found.".into(),
            },
            _ => app.status_message = "Save the file first; the signed version is read from the saved file.".into(),
        }
        return;
    }
    // Empty signature fields prepared for signing.
    let empty: Vec<String> = app.fields.iter().filter(|f| f.kind == FieldKind::Signature && app.session.as_ref().is_some_and(|s| s.document.get_dictionary(f.id).is_ok_and(|d| !d.has(b"V")))).map(|f| f.name.clone()).collect();
    if !empty.is_empty() {
        section(ui, "Empty signature fields");
        for n in empty {
            if wide(ui, &format!("✏ Sign \"{n}\"")).on_hover_text("Signs with your digital ID in this field").clicked() {
                app.sig_field = Some(n);
                actions::sign_digitally(app, 1, None);
            }
        }
    }
    if !app.sig_status.is_empty() && wide(ui, "Clear all signatures").on_hover_text("Removes the signatures and leaves empty signature fields; the file is no longer signed").clicked() {
        app.edit(|d| glyphbind_core::sign::clear_signatures(d).map(|n| format!("Cleared {n} signature(s); save to keep the change")));
    }

    if let Some(der) = trust_now {
        actions::trust(app, der);
    }

    if !app.sig_status.is_empty() {
        for (i, (r, embedded)) in app.revocation.iter().enumerate() {
            let who = app.sig_status.get(i).map(|s| s.signer.clone()).unwrap_or_default();
            let src = if *embedded { " (validation data in the file)" } else { " (checked online)" };
            match r {
                glyphbind_core::sign::Revocation::Good => ui.colored_label(theme::ok(ui), format!("✔ {who}: not revoked{src}")),
                glyphbind_core::sign::Revocation::Revoked(d) => ui.colored_label(theme::danger(ui), format!("✖ {who}: certificate revoked on {d}{src}")),
                glyphbind_core::sign::Revocation::Unknown(why) => ui.colored_label(theme::warn(ui), format!("? {who}: {why}")),
            };
        }
        // The saved file (unchanged since opening) may carry validation data of its own.
        let saved = app.session.as_ref().filter(|s| !s.dirty).and_then(|s| s.path.clone());
        if wide(ui, "Check revocation").on_hover_text("Uses the validation data stored in the file if there is any; otherwise asks each signer's certificate authority (OCSP) or downloads its revocation list").clicked() {
            let anchors = app.trust_anchors();
            let items: Vec<(Vec<u8>, Vec<Vec<u8>>)> = app.sig_status.iter().map(|s| (s.certificate.clone(), s.embedded.iter().cloned().chain(anchors.iter().cloned()).collect())).collect();
            let file = saved.as_ref().and_then(|p| std::fs::read(p).ok());
            app.spawn_job(ctx, "Checking revocation", move || {
                JobResult::Revocation(
                    items
                        .iter()
                        .map(|(c, pool)| match file.as_deref().and_then(|f| glyphbind_core::sign::embedded_revocation(f, c, pool)) {
                            Some(r) => (r, true),
                            None => (glyphbind_core::sign::check_revocation(c, pool), false),
                        })
                        .collect(),
                )
            });
        }
        let ltv = ui.add_enabled(saved.is_some(), egui::Button::new("Add long-term validation data…").min_size(egui::vec2(ui.available_width(), 0.0)));
        if ltv.on_hover_text("Fetches revocation answers and certificate chains for every signature and stores them in a copy of the file (PAdES-LTV), so the signatures can still be checked offline and after the certificates expire. The signatures stay valid.").on_disabled_hover_text("Save the file first").clicked() {
            actions::add_validation_data(app, ctx);
        }
    }
    if cfg!(windows) && ui.checkbox(&mut app.use_windows_roots, "Also trust certificate authorities trusted by Windows").changed() {
        actions::recheck_signatures(app);
    }
    section(ui, &format!("Trusted certificates ({})", app.trusted.len()));
    hint(ui, app, "Signatures by these certificates (or certificates they issued) show as trusted.");
    let mut remove = None;
    for der in &app.trusted {
        if let Some(subject) = glyphbind_core::sign::certificate_subject(der) {
            crate::ui::row(ui, |ui| {
                ui.label(RichText::new(subject).small());
                if crate::ui::small(ui, "×").on_hover_text("Remove from trusted certificates").clicked() {
                    remove = Some(der.clone());
                }
            });
        }
    }
    if let Some(der) = remove {
        actions::untrust(app, &der);
    }
    if wide(ui, "Import a certificate (.cer / .crt)…").clicked() {
        crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Certificate", &["cer", "crt", "der", "pem"]), move |app, path| {
            let bytes = std::fs::read(&path).unwrap_or_default();
            match glyphbind_core::sign::certificate_der(&bytes) {
                Some(d) => actions::trust(app, d),
                None => app.status_message = "⚠ That file is not a certificate".into(),
            }
        });
    }

    section(ui, "Your digital ID");
    match app.digital_id.clone() {
        Some(id) => {
            ui.label(RichText::new(id.name()).strong());
            hint(ui, app, &format!("Fingerprint {}", id.fingerprint()));
            crate::ui::row(ui, |ui| {
                if crate::ui::small(ui, "Use another ID").on_hover_text("Use another ID").clicked() {
                    app.digital_id = None;
                }
                if crate::ui::small(ui, "Export as .pfx…").on_hover_text("For Acrobat, Windows or another computer; uses the password typed below").clicked() {
                    match id.to_pkcs12(&app.id_password) {
                        Ok(pfx) if app.id_password.len() >= 6 => {
                            if let Some(path) = crate::dialog::FileDialog::new().add_filter("PKCS#12", &["pfx", "p12"]).set_file_name("digital-id.pfx").save_file() {
                                app.status_message = match std::fs::write(&path, pfx) {
                                    Ok(()) => format!("Exported the digital ID to {}", path.display()),
                                    Err(e) => format!("⚠ {e}"),
                                };
                            }
                        }
                        Ok(_) => app.status_message = "Type a password of at least 6 characters to protect the .pfx.".into(),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
            });
            ui.add(egui::TextEdit::singleline(&mut app.id_password).password(true).hint_text("Password for export"));
            crate::ui::row(ui, |ui| {
                if crate::ui::small(ui, "Export certificate…").on_hover_text("Public certificate only, for others to add to their trusted list").clicked() {
                    if let Some(path) = crate::dialog::FileDialog::new().add_filter("Certificate", &["cer"]).set_file_name("certificate.cer").save_file() {
                        let der = id.certificate_der();
                        app.status_message = match std::fs::write(&path, der) {
                            Ok(()) => format!("Saved {}", path.display()),
                            Err(e) => format!("⚠ {e}"),
                        };
                    }
                }
                if crate::ui::small(ui, "Trust my ID").on_hover_text("Trust my ID").clicked() {
                    actions::trust(app, id.certificate_der());
                }
            });
            crate::ui::row(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut app.issue_name).hint_text("Colleague's name").desired_width(130.0));
                if crate::ui::small(ui, "Issue an ID…").on_hover_text("Creates an ID certified by yours (saved as .pfx with the password above); people who trust your certificate will trust theirs").clicked() {
                    let issued = id.issue(&app.issue_name, None).and_then(|child| child.to_pkcs12(&app.id_password).map(|p| (child, p)));
                    match issued {
                        Ok((child, pfx)) if app.id_password.len() >= 6 => {
                            if let Some(path) = crate::dialog::FileDialog::new().add_filter("PKCS#12", &["pfx"]).set_file_name(format!("{}.pfx", child.name())).save_file() {
                                app.status_message = match std::fs::write(&path, pfx) {
                                    Ok(()) => format!("Issued an ID for {} — give them {} and the password separately", child.name(), path.display()),
                                    Err(e) => format!("⚠ {e}"),
                                };
                            }
                        }
                        Ok(_) => app.status_message = "Type a password of at least 6 characters to protect the issued ID.".into(),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
            });
        }
        None => {
            egui::Grid::new("id").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut app.id_name);
                ui.end_row();
                ui.label("E-mail");
                ui.text_edit_singleline(&mut app.id_email);
                ui.end_row();
                ui.label("Organisation");
                ui.text_edit_singleline(&mut app.id_org);
                ui.end_row();
                ui.label("Password");
                ui.add(egui::TextEdit::singleline(&mut app.id_password).password(true));
                ui.end_row();
            });
            ui.columns(2, |c| {
                if wide(&mut c[0], "Create new ID…").on_hover_text("Self-signed RSA-2048 certificate, saved encrypted with the password").clicked() {
                    let created = glyphbind_core::sign::DigitalId::create(&app.id_name, &app.id_email, &app.id_org)
                        .and_then(|id| id.to_pem(&app.id_password).map(|pem| (id, pem)));
                    match created {
                        Ok((id, pem)) => {
                            if let Some(path) = crate::dialog::FileDialog::new().add_filter("Glyphbind digital ID", &["pem"]).set_file_name("digital-id.pem").save_file() {
                                match std::fs::write(&path, pem) {
                                    Ok(()) => {
                                        app.status_message = format!("Created digital ID for {} — keep {} and its password safe", id.name(), path.display());
                                        app.digital_id = Some(Arc::new(id));
                                    }
                                    Err(e) => app.status_message = format!("⚠ {e}"),
                                }
                            }
                        }
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
                if wide(&mut c[1], "Load ID…").clicked() {
                    load_digital_id(app, |app, r| {
                        if let Err(e) = r {
                            app.status_message = format!("⚠ {e}");
                        }
                    });
                }
            });
        }
    }

    section(ui, "Sign");
    egui::Grid::new("sig").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label("Reason");
        ui.text_edit_singleline(&mut app.sig_reason);
        ui.end_row();
        ui.label("Location");
        ui.text_edit_singleline(&mut app.sig_location);
        ui.end_row();
    });
    ui.checkbox(&mut app.sig_visible, "Show the signature on the page");
    let mut certify = app.certify.is_some();
    if ui.checkbox(&mut certify, "Certify as the author").on_hover_text("A certification signature (the first signature only) states which later changes are allowed; anything else shows the certification as broken").changed() {
        app.certify = certify.then_some(2);
    }
    if let Some(p) = &mut app.certify {
        crate::ui::row(ui, |ui| {
            ui.label("Allow after certifying");
            egui::ComboBox::from_id_salt("certify_level").selected_text(glyphbind_core::sign::certify_level_label(*p)).show_ui(ui, |ui| {
                for level in 1..=3u8 {
                    ui.selectable_value(p, level, glyphbind_core::sign::certify_level_label(level));
                }
            });
        });
    }
    ui.checkbox(&mut app.use_tsa, "Add a trusted timestamp").on_hover_text("Sends only a hash of the signature to the timestamp server");
    if app.use_tsa {
        ui.add(egui::TextEdit::singleline(&mut app.tsa_url).desired_width(f32::INFINITY).hint_text("Timestamp server URL"));
    }
    hint(ui, app, "The signed copy is saved as a new file. Unchanged files are signed by appending, so earlier signatures stay valid. Any later edit breaks the signature.");
    ui.add_enabled_ui(app.digital_id.is_some(), |ui| {
        if primary(ui, app, "🔏 Sign document").clicked() {
            if app.sig_visible {
                app.click_tool = ClickTool::DigitalSign;
                app.tool = Tool::Certificates;
            } else {
                let page = app.selected_page;
                actions::sign_digitally(app, page, None);
            }
        }
    });
    super::more::certificates(ui, app);
}

/// Press-condition (CMYK ICC) chooser; FOGRA39 is preselected when installed.
fn profile_picker(ui: &mut Ui, app: &mut GlyphbindApp, id: &str) -> Vec<(String, std::path::PathBuf)> {
    let profiles = app.profiles.get_or_insert_with(glyphbind_core::standards::system_profiles).clone();
    if profiles.is_empty() {
        hint(ui, app, "No CMYK profiles found on this device; choose an .icc file.");
    } else {
        app.profile_index = app.profile_index.min(profiles.len() - 1);
        if let Some(i) = profiles.iter().position(|p| p.0.contains("FOGRA39")) {
            if app.profile_index == 0 && i != 0 && !ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("profile_picked")).unwrap_or(false)) {
                app.profile_index = i;
            }
        }
        egui::ComboBox::from_id_salt(id).selected_text(profiles[app.profile_index].0.clone()).width(ui.available_width() - 10.0).show_ui(ui, |ui| {
            for (i, p) in profiles.iter().enumerate() {
                if ui.selectable_label(i == app.profile_index, &p.0).clicked() {
                    app.profile_index = i;
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("profile_picked"), true));
                }
            }
        });
    }
    profiles
}

/// Runs `then` with the chosen profile and its bytes, asking for an .icc file when none is
/// installed.
fn chosen_profile(app: &mut GlyphbindApp, profiles: &[(String, std::path::PathBuf)], then: impl FnOnce(&mut GlyphbindApp, std::path::PathBuf, Vec<u8>) + 'static) {
    let read = move |app: &mut GlyphbindApp, path: std::path::PathBuf| match std::fs::read(&path) {
        Ok(icc) => then(app, path, icc),
        Err(e) => app.status_message = format!("⚠ {e}"),
    };
    match profiles.get(app.profile_index) {
        Some(p) => read(app, p.1.clone()),
        None => crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("ICC profile", &["icc", "icm"]), read),
    }
}

fn production(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    use glyphbind_core::pixels::{ink_coverage, separation, Plate};
    if wide(ui, "◑ Convert document to grayscale").on_hover_text("Text, drawings and images become shades of gray (e.g. for black-only printing)").clicked() {
        app.edit(|d| glyphbind_core::colour::convert_to_grayscale(d).map(|r| format!("Converted to grayscale: {} content stream(s), {} image(s), {} gradient(s)", r.streams, r.images, r.gradients)));
    }
    egui::CollapsingHeader::new(RichText::new("Set page boxes").strong()).id_salt("page_boxes").show(ui, |ui| {
        hint(ui, app, "Trim (finished size), bleed (artwork beyond the trim), art and crop boxes, as margins inside the media box. All zero removes the box.");
        ui.checkbox(&mut app.show_boxes, "Show page boxes on the page").on_hover_text("Trim green, bleed blue, art red, crop black");
        crate::ui::row(ui, |ui| {
            for b in glyphbind_core::production::PAGE_BOXES {
                ui.selectable_value(&mut app.box_name, b.to_string(), b.trim_end_matches("Box"));
            }
        });
        crate::ui::row(ui, |ui| {
            for (i, l) in ["Left", "Bottom", "Right", "Top"].iter().enumerate() {
                ui.add(egui::DragValue::new(&mut app.box_margins[i]).range(0.0..=2000.0).speed(0.5).prefix(format!("{l} ")).suffix(" pt"));
            }
        });
        scope_picker(ui, "box_scope", &mut app.box_scope, &mut app.box_range);
        if ui.button("Apply").clicked() {
            match app.scope_pages(app.box_scope, &app.box_range) {
                Ok(p) => {
                    let pages = if p.is_empty() { (1..=app.page_count()).collect() } else { p };
                    let (name, m) = (app.box_name.clone(), app.box_margins);
                    app.edit(|d| glyphbind_core::production::set_page_box(d, &pages, &name, m).map(|n| format!("{name} set on {n} page(s)")));
                }
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        }
    });
    egui::CollapsingHeader::new(RichText::new("Convert colours to CMYK").strong()).show(ui, |ui| {
        hint(ui, app, "RGB text, drawings and images are converted for the chosen press condition (relative colorimetric). Gray and CMYK colours stay as they are; spot colours and gradients are not converted.");
        let profiles = profile_picker(ui, app, "cmyk_profile");
        if wide(ui, "🎨 Convert to CMYK").clicked() {
            chosen_profile(app, &profiles, |app, path, icc| {
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                app.edit(|d| glyphbind_core::colour::convert_to_cmyk(d, &icc).map(|r| format!("Converted to CMYK ({name}): {} content stream(s), {} image(s), {} gradient(s)", r.streams, r.images, r.gradients)));
            });
        }
    });
    egui::CollapsingHeader::new(RichText::new("Embed fonts").strong()).show(ui, |ui| {
        let missing = app.session.as_ref().map(|s| glyphbind_core::standards::unembedded_fonts(&s.document)).unwrap_or_default();
        if missing.is_empty() {
            hint(ui, app, "All fonts are embedded.");
        } else {
            hint(ui, app, &format!("Not embedded: {}. Matching fonts of this device are embedded (on Windows Helvetica → Arial, Times → Times New Roman, Courier → Courier New).", missing.join(", ")));
            if wide(ui, "🔤 Embed missing fonts").clicked() {
                app.edit(|d| {
                    let r = glyphbind_core::fonts::embed_missing_fonts(d);
                    let mut msg = format!("Embedded {} font(s)", r.embedded.len());
                    if !r.skipped.is_empty() {
                        msg.push_str(&format!("; not embedded: {}", r.skipped.join(", ")));
                    }
                    Ok(msg)
                });
            }
        }
    });
    egui::CollapsingHeader::new(RichText::new("Ink manager").strong()).show(ui, |ui| {
        let inks = app.session.as_ref().map(|s| glyphbind_core::colour::spot_inks(&s.document)).unwrap_or_default();
        if inks.is_empty() {
            hint(ui, app, "Only process inks (cyan, magenta, yellow, black): no spot colours.");
        }
        egui::Grid::new("inks").num_columns(3).spacing([10.0, 3.0]).show(ui, |ui| {
            for i in &inks {
                ui.label(RichText::new(&i.name).strong());
                ui.label(RichText::new(&i.alternate).small());
                let pages: Vec<String> = i.pages.iter().take(8).map(u32::to_string).collect();
                ui.label(RichText::new(format!("p. {}{}", pages.join(", "), if i.pages.len() > 8 { " …" } else { "" })).small());
                ui.end_row();
            }
        });
        if !inks.is_empty() && wide(ui, "Convert all spot colours to process").on_hover_text("Each spot colour is printed with the process inks its own definition gives (text and drawings; images and gradients in spot colours keep them)").clicked() {
            app.edit(|d| glyphbind_core::colour::spots_to_process(d).map(|r| format!("Converted {} spot colour(s) to process in {} content stream(s)", r.inks.len(), r.streams)));
        }
    });
    egui::CollapsingHeader::new(RichText::new("Printer marks").strong()).show(ui, |ui| {
        hint(ui, app, "Crop, bleed and registration marks, colour bars and page information around each page's trim box. The pages grow to make room; artwork beyond the bleed is hidden.");
        let o = &mut app.printer_marks;
        ui.checkbox(&mut o.crop, "Crop marks");
        ui.checkbox(&mut o.bleed, "Bleed marks");
        ui.checkbox(&mut o.registration, "Registration marks");
        ui.checkbox(&mut o.colour_bars, "Colour bars");
        ui.checkbox(&mut o.page_info, "Page information");
        let mut mm = o.bleed_pt / 72.0 * 25.4;
        if ui.add(egui::Slider::new(&mut mm, 0.0..=10.0).suffix(" mm").text("Bleed")).changed() {
            o.bleed_pt = mm / 25.4 * 72.0;
        }
        if wide(ui, "✚ Add printer marks").on_hover_text("To the selected pages, or every page when none is selected").clicked() {
            let (opts, name, pages) = (app.printer_marks.clone(), app.file_name(), app.selection.iter().copied().collect::<Vec<u32>>());
            app.edit(|d| glyphbind_core::production::add_printer_marks(d, &pages, &opts, &name).map(|n| format!("Added printer marks to {n} page(s)")));
        }
    });
    egui::CollapsingHeader::new(RichText::new("Fix hairlines").strong()).show(ui, |ui| {
        hint(ui, app, "Lines thinner than this (and zero-width lines, which print as thin as the device can) may vanish on a press; they are thickened to it.");
        ui.add(egui::Slider::new(&mut app.hairline_min, 0.1..=1.0).suffix(" pt").text("Thinnest line"));
        if wide(ui, "— Fix hairlines").clicked() {
            let min = app.hairline_min;
            app.edit(|d| glyphbind_core::production::fix_hairlines(d, min).map(|n| if n == 0 { format!("No line is thinner than {min:.2} pt") } else { format!("Thickened {n} line width(s) to {min:.2} pt") }));
        }
    });
    section(ui, "Separations and ink coverage");
    let profiles = profile_picker(ui, app, "sep_profile");
    let profile = profiles.get(app.profile_index).map(|p| p.1.clone());
    hint(ui, app, if profile.is_some() { "Separated through the press profile above, as the press would print the page." } else { "No press profile installed: estimated from screen colours (spot heavy ink areas and colour on black-only pages)." });
    ui.horizontal_wrapped(|ui| {
        for (p, label) in [(Plate::TotalInk, "Total ink"), (Plate::Cyan, "Cyan"), (Plate::Magenta, "Magenta"), (Plate::Yellow, "Yellow"), (Plate::Black, "Black")] {
            ui.selectable_value(&mut app.plate, p, label);
        }
    });
    ui.add(egui::Slider::new(&mut app.ink_limit, 200.0..=400.0).suffix(" %").text("Ink limit"));
    let Some(snapshot) = app.render.clone() else {
        ui.spinner();
        return;
    };
    let key = (app.selected_page, app.plate as u8 | ((app.profile_index as u8) << 4), app.ink_limit as i32, app.edit_gen);
    if app.prod_cache.as_ref().map(|c| c.0) != Some(key) {
        match snapshot.render_page(app.selected_page, 1.0) {
            Ok(img) => {
                let icc = profile.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| glyphbind_core::pixels::icc_cmyk(&b).ok());
                let (cov, sep) = match &icc {
                    Some(f) => (glyphbind_core::pixels::ink_coverage_with(&img, app.ink_limit, f), glyphbind_core::pixels::separation_with(&img, app.plate, app.ink_limit, f)),
                    None => (ink_coverage(&img, app.ink_limit), separation(&img, app.plate, app.ink_limit)),
                };
                let tex = ctx.load_texture("separation", egui::ColorImage::from_rgba_unmultiplied([sep.width as usize, sep.height as usize], &sep.rgba), egui::TextureOptions::LINEAR);
                app.prod_cache = Some((key, tex, cov));
            }
            Err(e) => {
                app.status_message = format!("⚠ {e}");
                return;
            }
        }
    }
    let Some((_, tex, cov)) = &app.prod_cache else { return };
    section(ui, &format!("Page {}", app.selected_page));
    egui::Grid::new("ink").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
        for (name, v) in ["Cyan", "Magenta", "Yellow", "Black"].iter().zip(cov.cmyk) {
            ui.label(*name);
            ui.label(format!("{v:.1} %"));
            ui.end_row();
        }
        ui.label("Max total ink");
        ui.label(format!("{:.0} %", cov.max_total));
        ui.end_row();
        ui.label(format!("Above {:.0} %", app.ink_limit));
        ui.colored_label(if cov.over_limit > 0.0 { theme::danger(ui) } else { theme::ok(ui) }, format!("{:.2} % of the page", cov.over_limit * 100.0));
        ui.end_row();
    });
    let w = ui.available_width();
    let size = tex.resolution_vec2() * (w / tex.resolution_vec2().x);
    ui.image((tex.id(), size));
    super::more::production(ui, app);
}

fn batch(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    use glyphbind_core::batch::Step;
    hint(ui, app, "Pick files and steps; each file is saved as <name>_processed.pdf in the output folder. Originals are not changed.");
    section(ui, &format!("Files ({})", app.batch_files.len()));
    crate::ui::row(ui, |ui| {
        if ui.button("➕ Add PDFs…").on_hover_text("Add PDFs").clicked() {
            crate::dialog::pick_files(app, crate::dialog::FileDialog::new().add_filter("PDF documents", &["pdf"]), move |app, paths| {
                app.batch_files.extend(paths);
            });
        }
        if ui.button("Clear").on_hover_text("Clear").clicked() {
            app.batch_files.clear();
            app.batch_result.clear();
        }
    });
    for f in app.batch_files.iter().take(12) {
        ui.label(RichText::new(f.file_name().unwrap_or_default().to_string_lossy()).small());
    }
    if app.batch_files.len() > 12 {
        hint(ui, app, &format!("… and {} more", app.batch_files.len() - 12));
    }

    section(ui, "Steps (in order)");
    egui::ComboBox::from_id_salt("builtin_actions").selected_text("Ready-made actions…").width(ui.available_width() - 8.0).show_ui(ui, |ui| {
        for (name, what, recipe) in glyphbind_core::batch::BUILTIN_RECIPES {
            if ui.selectable_label(false, name).on_hover_text(what).clicked() {
                if let Ok(steps) = glyphbind_core::batch::parse_recipe(recipe) {
                    app.batch_steps = steps;
                    app.status_message = format!("\"{name}\": {what}");
                }
            }
        }
    });
    let mut remove = None;
    for (i, s) in app.batch_steps.iter().enumerate() {
        crate::ui::row(ui, |ui| {
            ui.label(format!("{}. {}", i + 1, s.label()));
            if crate::ui::small(ui, "×").on_hover_text("Remove this step").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        app.batch_steps.remove(i);
    }
    crate::ui::row(ui, |ui| {
        ui.add(egui::TextEdit::singleline(&mut app.batch_watermark).desired_width(90.0));
        ui.add(egui::TextEdit::singleline(&mut app.batch_password).password(true).hint_text("password").desired_width(90.0));
    });
    let candidates = [
        Step::RemoveHidden,
        Step::Optimize,
        Step::Downsample { dpi: app.ds_dpi, quality: app.ds_quality },
        Step::Watermark(app.batch_watermark.clone()),
        Step::PageNumbers,
        Step::FlattenComments,
        Step::EmbedFonts,
        Step::ConvertPdfa,
        Step::Protect { user: app.batch_password.clone(), owner: String::new() },
        Step::FastWebView,
        Step::Ocr { lang: app.ocr_lang.clone() },
        Step::AutoTag { lang: "en".into() },
        Step::DetectFields,
        Step::RedactPattern("email".into()),
        Step::RedactPattern("phone".into()),
        Step::Monochrome,
    ];
    // Saved security policies that need no typed password.
    let policies: Vec<Step> = glyphbind_core::policy::load_policies(&app.policies_file).into_iter().filter(|p| !p.asks_for_passwords()).map(|p| Step::Policy(p.name)).collect();
    let candidates = candidates.into_iter().chain(policies);
    egui::ComboBox::from_id_salt("add_step").selected_text("➕ Add a step").width(ui.available_width() - 8.0).show_ui(ui, |ui| {
        for c in candidates {
            if ui.selectable_label(false, c.label()).clicked() {
                if matches!(&c, Step::Protect { user, .. } if user.is_empty()) {
                    app.status_message = "Type the password first.".into();
                } else {
                    app.batch_steps.push(c);
                }
            }
        }
    });
    ui.add_enabled_ui(!app.batch_files.is_empty() && !app.batch_steps.is_empty(), |ui| {
        if primary(ui, app, "▶ Run").clicked() {
            if let Some(out) = crate::dialog::FileDialog::new().set_title("Output folder").pick_folder() {
                let (files, steps) = (app.batch_files.clone(), app.batch_steps.clone());
                app.spawn_cancellable(ctx, "Processing files", move |stop| JobResult::Batch(glyphbind_core::batch::run_batch_until(&files, &steps, &out, stop)));
            }
        }
    });
    crate::ui::row(ui, |ui| {
        if ui.add_enabled(!app.batch_steps.is_empty(), egui::Button::new("💾 Save recipe…")).on_hover_text("Save these steps to reuse them here or with `glyphbind batch --recipe` (passwords are not saved)").clicked() {
            if let Some(p) = crate::dialog::FileDialog::new().add_filter("Glyphbind recipe", &["txt"]).set_file_name("recipe.txt").save_file() {
                app.status_message = match std::fs::write(&p, glyphbind_core::batch::write_recipe(&app.batch_steps)) {
                    Ok(()) => format!("Recipe saved: {}", p.display()),
                    Err(e) => format!("⚠ {e}"),
                };
            }
        }
        if ui.button("📂 Load recipe…").on_hover_text("Replace the steps with a saved recipe").clicked() {
            crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Glyphbind recipe", &["txt"]), move |app, p| {
                match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| glyphbind_core::batch::parse_recipe(&t)) {
                    Ok(steps) => {
                        app.status_message = format!("{} step(s) loaded", steps.len());
                        app.batch_steps = steps;
                    }
                    Err(e) => app.status_message = format!("⚠ {}: {e}", p.display()),
                }
            });
        }
    });
    if !app.batch_result.is_empty() {
        section(ui, "Results");
        for r in &app.batch_result {
            let name = r.input.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match &r.error {
                Some(e) => ui.colored_label(theme::danger(ui), format!("✖ {name}: {e}")),
                None => ui.colored_label(theme::ok(ui), format!("✔ {name}")),
            };
        }
    }
    super::more::batch(ui, app);
}

fn export_png(ctx: &Context, app: &mut GlyphbindApp) {
    let Some(snapshot) = app.render.clone() else {
        app.status_message = "Still preparing the document — try again in a moment.".into();
        return;
    };
    let pages = match app.scope_pages(app.export_scope, &app.export_range) {
        Ok(p) if p.is_empty() => (1..=app.page_count()).collect::<Vec<_>>(),
        Ok(p) => p,
        Err(e) => {
            app.status_message = format!("⚠ {e}");
            return;
        }
    };
    let Some(dir) = crate::dialog::FileDialog::new().set_title("Folder for the images").pick_folder() else { return };
    let (stem, scale) = (actions::stem(app), app.export_dpi / 72.0);
    let snapshot = Arc::clone(&snapshot);
    app.spawn_job(ctx, "Exporting images", move || {
        let mut painter = snapshot.painter();
        for p in &pages {
            let result = painter.page(*p, scale).and_then(|img| img.to_png());
            match result {
                Ok(png) => {
                    if let Err(e) = std::fs::write(dir.join(format!("{stem}_p{p:03}.png")), png) {
                        return JobResult::Status(format!("⚠ {e}"));
                    }
                }
                Err(e) => return JobResult::Status(format!("⚠ Page {p}: {e}")),
            }
        }
        JobResult::Status(format!("Exported {} image(s) to {}", pages.len(), dir.display()))
    });
}

fn badge(ui: &mut Ui, sev: Severity) {
    let (text, color) = match sev {
        Severity::Pass => ("PASS", theme::ok(ui)),
        Severity::Warning => ("WARN", theme::warn(ui)),
        Severity::Error => ("FAIL", theme::danger(ui)),
    };
    egui::Frame::NONE.fill(color.gamma_multiply(0.18)).corner_radius(4.0).inner_margin(egui::Margin::symmetric(5, 1)).show(ui, |ui| {
        ui.label(RichText::new(text).small().strong().color(color));
    });
}

/// Whether a saved file starts with a linearization dictionary (first kilobyte only).
fn is_linearized(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 1024];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head[..n].windows(11).any(|w| w == b"/Linearized")
}

fn inspect(ui: &mut Ui, app: &mut GlyphbindApp) {
    accessibility_full_check(ui, app);
    tags_panel(ui, app);
    initial_view_section(ui, app);
    if let Some(ov) = app.overview.clone() {
        egui::CollapsingHeader::new(RichText::new("Document").strong()).default_open(true).show(ui, |ui| {
            egui::Grid::new("props").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                let path = app.session.as_ref().and_then(|s| s.path.clone());
                let size = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| human_size(m.len() as usize));
                let rows = [
                    ("File", app.file_name()),
                    ("Size on disk", size.unwrap_or_else(|| "not saved".into())),
                    ("PDF version", ov.pdf_version.clone()),
                    ("Pages", ov.page_count.to_string()),
                    ("Objects", ov.object_count.to_string()),
                    ("Producer", ov.metadata.producer.clone()),
                    ("Fast Web View", path.as_ref().map_or("—".into(), |p| if is_linearized(p) { "yes".into() } else { "no".into() })),
                    ("Creator", ov.metadata.creator.clone()),
                    ("JavaScript", if ov.has_javascript { "present".into() } else { "none".into() }),
                    ("Bookmarks", app.bookmarks.len().to_string()),
                    ("Attachments", app.attachments.len().to_string()),
                    ("Comments", app.annotations.len().to_string()),
                    ("Form fields", app.fields.len().to_string()),
                ];
                for (k, v) in rows {
                    ui.label(RichText::new(k).color(theme::muted(app.dark)));
                    ui.label(if v.is_empty() { "—".to_string() } else { v });
                    ui.end_row();
                }
            });
        });
    }
    let ctx = ui.ctx().clone();
    reference_section(ui, &ctx, app);
    egui::CollapsingHeader::new(RichText::new("Video, sound & 3D").strong()).show(ui, |ui| {
        let items = app.session.as_ref().map(|s| glyphbind_core::multimedia::list_media(&s.document)).unwrap_or_default();
        if items.is_empty() {
            hint(ui, app, "This document contains no video, sound or 3D models.");
        }
        for item in items {
            crate::ui::row(ui, |ui| {
                if ui.link(format!("p.{}", item.page)).clicked() {
                    app.select_page(item.page);
                }
                let size = if item.embedded() { human_size(item.size) } else { "external file".into() };
                ui.label(format!("{} · {} · {size}", item.kind, item.file_name())).on_hover_text(&item.mime);
                if item.embedded() {
                    let data = || app.session.as_ref().map(|s| glyphbind_core::multimedia::media_data(&s.document, &item));
                    if crate::ui::small(ui, "▶").on_hover_text("Play / view with the program Windows uses for this file type").clicked() {
                        match data() {
                            Some(Ok(bytes)) => {
                                let dir = std::env::temp_dir().join("glyphbind-media");
                                let path = dir.join(item.file_name());
                                let opened = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, bytes)).and_then(|_| actions::open_external(&path));
                                app.status_message = match opened {
                                    Ok(()) => format!("Opened {}", item.file_name()),
                                    Err(e) => format!("⚠ {e}"),
                                };
                            }
                            Some(Err(e)) => app.status_message = format!("⚠ {e}"),
                            None => {}
                        }
                    }
                    if crate::ui::small(ui, "💾").on_hover_text("Save the file").clicked() {
                        if let Some(path) = crate::dialog::FileDialog::new().set_file_name(item.file_name()).save_file() {
                            app.status_message = match data() {
                                Some(Ok(bytes)) => match std::fs::write(&path, bytes) {
                                    Ok(()) => format!("Saved {}", path.display()),
                                    Err(e) => format!("⚠ {e}"),
                                },
                                Some(Err(e)) => format!("⚠ {e}"),
                                None => String::new(),
                            };
                        }
                    }
                }
            });
        }
    });
    egui::CollapsingHeader::new(RichText::new("Metadata").strong()).default_open(true).show(ui, |ui| {
        egui::Grid::new("meta").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            let m = &mut app.editable_meta;
            for (label, field) in [("Title", &mut m.title), ("Author", &mut m.author), ("Subject", &mut m.subject), ("Keywords", &mut m.keywords)] {
                ui.label(label);
                ui.add(egui::TextEdit::singleline(field).desired_width(190.0));
                ui.end_row();
            }
        });
        if primary(ui, app, "Apply metadata").clicked() {
            let meta = app.editable_meta.clone();
            app.edit(|d| {
                update_metadata(d, &meta);
                Ok("Updated document metadata".into())
            });
        }
    });
    egui::CollapsingHeader::new(RichText::new("Make accessible (tags)").strong()).show(ui, |ui| {
        hint(ui, app, "Adds a structure tree (headings, paragraphs, lists, tables, figures) so screen readers can follow the document.");
        crate::ui::row(ui, |ui| {
            ui.label("Language");
            ui.add(egui::TextEdit::singleline(&mut app.tag_lang).desired_width(70.0));
            if ui.button("Auto-tag").on_hover_text("Auto-tag").clicked() {
                let lang = app.tag_lang.clone();
                app.edit(|d| {
                    let r = glyphbind_core::accessibility::auto_tag(d, &lang)?;
                    Ok(format!("Tagged {} heading(s), {} paragraph(s), {} list(s) with {} item(s), {} table(s) with {} cell(s), {} figure(s)", r.headings, r.paragraphs, r.lists, r.list_items, r.tables, r.table_cells, r.figures))
                });
            }
        });
        if !app.figures.is_empty() {
            ui.label(RichText::new("Alternative text for figures").strong());
            let mut save = None;
            for (i, (id, page, alt)) in app.figures.iter().enumerate() {
                crate::ui::row(ui, |ui| {
                    if ui.link(format!("p.{page}")).clicked() {
                        save = Some((usize::MAX, *page as usize, *id));
                    }
                    let resp = ui.add(egui::TextEdit::singleline(&mut app.figure_alts[i]).hint_text("Describe the figure").desired_width(170.0));
                    if resp.lost_focus() && app.figure_alts[i] != *alt {
                        save = Some((i, 0, *id));
                    }
                });
            }
            match save {
                Some((usize::MAX, page, _)) => app.select_page(page as u32),
                Some((i, _, id)) => {
                    let text = app.figure_alts[i].clone();
                    app.edit(|d| glyphbind_core::accessibility::set_figure_alt(d, id, &text).map(|_| "Updated figure description".to_string()));
                }
                None => {}
            }
        }
    });
    egui::CollapsingHeader::new(RichText::new(format!("Document JavaScript ({})", app.scripts.len())).strong()).show(ui, |ui| {
        hint(ui, app, "Scripts run by other viewers when the file opens. Glyphbind never runs them.");
        let mut change = None;
        for (i, (name, code)) in app.scripts.iter().enumerate() {
            ui.label(RichText::new(name).strong());
            ui.add(egui::TextEdit::multiline(&mut app.script_edits[i]).code_editor().desired_rows(3).desired_width(f32::INFINITY));
            crate::ui::row(ui, |ui| {
                if app.script_edits[i] != *code && crate::ui::small(ui, "Save").on_hover_text("Save").clicked() {
                    change = Some((name.clone(), app.script_edits[i].clone()));
                }
                if crate::ui::small(ui, "Delete").on_hover_text("Delete").clicked() {
                    change = Some((name.clone(), String::new()));
                }
            });
        }
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.new_script).hint_text("New script name").desired_width(150.0));
            if crate::ui::small(ui, "➕ Add").on_hover_text("Add").clicked() && !app.new_script.trim().is_empty() {
                change = Some((app.new_script.trim().to_string(), "// script\n".to_string()));
                app.new_script.clear();
            }
        });
        if let Some((name, code)) = change {
            app.edit(|d| glyphbind_core::outline::set_javascript(d, &name, &code).map(|_| format!("Updated script {name}")));
        }
    });
    egui::CollapsingHeader::new(RichText::new("PDF/X-4 (print) and PDF/E-1 (engineering)").strong()).show(ui, |ui| {
        let profiles = profile_picker(ui, app, "profile");
        ui.columns(2, |c| {
            if wide(&mut c[0], "Convert to PDF/X-4").clicked() {
                chosen_profile(app, &profiles, |app, path, icc| {
                    let condition = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let mut report = None;
                    app.edit(|d| {
                        let r = glyphbind_core::standards::convert_to(d, glyphbind_core::standards::Target::PdfX4 { icc: &icc, condition: &condition })?;
                        let msg = if r.problems.is_empty() { "Converted to PDF/X-4".to_string() } else { format!("PDF/X-4: {} issue(s) remain", r.problems.len()) };
                        report = Some(r);
                        Ok(msg)
                    });
                    if report.is_some() {
                        app.pdfa_report = report;
                    }
                });
            }
            if wide(&mut c[1], "Convert to PDF/E-1").clicked() {
                let mut report = None;
                app.edit(|d| {
                    let r = glyphbind_core::standards::convert_to(d, glyphbind_core::standards::Target::PdfE1)?;
                    let msg = if r.problems.is_empty() { "Converted to PDF/E-1".to_string() } else { format!("PDF/E-1: {} issue(s) remain", r.problems.len()) };
                    report = Some(r);
                    Ok(msg)
                });
                if report.is_some() {
                    app.pdfa_report = report;
                }
            }
        });
        hint(ui, app, "The conversion report appears under PDF/A archiving below.");
    });
    egui::CollapsingHeader::new(RichText::new("PDF/A archiving").strong()).show(ui, |ui| {
        hint(ui, app, "Converts to PDF/A-2b for long-term archiving: output intent, XMP identification, no scripts or attachments. Fonts must already be embedded.");
        if wide(ui, "Convert to PDF/A-2b").clicked() {
            let mut report = None;
            app.edit(|d| {
                let r = glyphbind_core::standards::convert_to_pdfa2b(d)?;
                let msg = if r.problems.is_empty() { "Converted to PDF/A-2b".to_string() } else { format!("PDF/A-2b: {} issue(s) remain", r.problems.len()) };
                report = Some(r);
                Ok(msg)
            });
            if report.is_some() {
                app.pdfa_report = report;
            }
        }
        if let Some(r) = &app.pdfa_report {
            for f in &r.fixed {
                ui.colored_label(theme::ok(ui), format!("✔ {f}"));
            }
            for p in &r.problems {
                ui.colored_label(theme::danger(ui), format!("✖ {p}"));
            }
        }
    });
    let fails = app.preflight_issues.iter().filter(|i| i.severity != Severity::Pass).count();
    egui::CollapsingHeader::new(RichText::new(format!("Preflight ({fails} to review)")).strong()).id_salt("preflight").show(ui, |ui| {
        preflight_profiles(ui, app);
        for issue in &app.preflight_issues {
            crate::ui::row(ui, |ui| {
                badge(ui, issue.severity);
                ui.label(RichText::new(format!("{} — {}", issue.code, issue.title)).strong());
            });
            ui.label(RichText::new(&issue.detail).small());
            ui.add_space(4.0);
        }
    });

    super::more::plugin_checks(ui, app);
}

/// Document Properties → Initial View: how the file opens in any PDF viewer.
fn initial_view_section(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::pages::{initial_view, set_initial_view, LAYOUTS, MODES};
    let Some(s) = &app.session else { return };
    if app.initial_view.as_ref().map(|v| (v.0, v.1)) != Some((app.doc_serial, app.edits)) {
        app.initial_view = Some((app.doc_serial, app.edits, initial_view(&s.document)));
    }
    let pages = app.page_count().max(1);
    let mut apply = false;
    egui::CollapsingHeader::new(RichText::new("Initial view").strong()).show(ui, |ui| {
        hint(ui, app, "How this file opens in Acrobat and other PDF viewers (saved in the file).");
        let Some((_, _, v)) = &mut app.initial_view else { return };
        let layout_name = |l: &str| match l {
            "" => "Viewer default",
            "SinglePage" => "Single page",
            "OneColumn" => "Single page continuous",
            "TwoColumnLeft" => "Two-up continuous",
            "TwoColumnRight" => "Two-up continuous, cover page",
            "TwoPageLeft" => "Two-up",
            "TwoPageRight" => "Two-up, cover page",
            _ => "Other",
        };
        let mode_name = |m: &str| match m {
            "" | "UseNone" => if m.is_empty() { "Viewer default" } else { "Page only" },
            "UseOutlines" => "Bookmarks panel and page",
            "UseThumbs" => "Pages panel and page",
            "UseAttachments" => "Attachments panel and page",
            "FullScreen" => "Full screen",
            _ => "Other",
        };
        egui::Grid::new("initial_view").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Navigation");
            egui::ComboBox::from_id_salt("iv_mode").selected_text(mode_name(&v.mode)).show_ui(ui, |ui| {
                for m in MODES {
                    ui.selectable_value(&mut v.mode, m.to_string(), mode_name(m));
                }
            });
            ui.end_row();
            ui.label("Page layout");
            egui::ComboBox::from_id_salt("iv_layout").selected_text(layout_name(&v.layout)).show_ui(ui, |ui| {
                for l in LAYOUTS {
                    ui.selectable_value(&mut v.layout, l.to_string(), layout_name(l));
                }
            });
            ui.end_row();
            ui.label("Magnification");
            egui::ComboBox::from_id_salt("iv_zoom").selected_text(match v.zoom.as_str() { "" => "Viewer default".to_string(), "Fit" => "Fit page".into(), "FitH" => "Fit width".into(), z => format!("{z} %") }).show_ui(ui, |ui| {
                for (z, l) in [("", "Viewer default"), ("Fit", "Fit page"), ("FitH", "Fit width"), ("50", "50 %"), ("75", "75 %"), ("100", "100 %"), ("125", "125 %"), ("150", "150 %"), ("200", "200 %")] {
                    ui.selectable_value(&mut v.zoom, z.to_string(), l);
                }
            });
            ui.end_row();
            ui.label("Open at page");
            ui.add(egui::DragValue::new(&mut v.page).range(1..=pages));
            ui.end_row();
        });
        ui.checkbox(&mut v.display_title, "Show the document title (not the file name) in the window");
        ui.checkbox(&mut v.fit_window, "Resize the window to the first page");
        ui.checkbox(&mut v.center_window, "Centre the window on screen");
        ui.checkbox(&mut v.hide_toolbar, "Hide the toolbar");
        ui.checkbox(&mut v.hide_menubar, "Hide the menu bar");
        ui.checkbox(&mut v.hide_window_ui, "Hide window controls (panels, scroll bars)");
        apply = wide(ui, "Apply").clicked();
    });
    if apply {
        if let Some((_, _, v)) = app.initial_view.clone() {
            app.edit(|d| set_initial_view(d, &v).map(|_| "Initial view set — it takes effect when the saved file is opened".to_string()));
        }
    }
}

/// Asks for a digital ID file (.pfx / .p12 / .pem), loads it with `app.id_password`, then runs
/// `then` with the outcome (not at all when the dialog is cancelled).
pub fn load_digital_id(app: &mut GlyphbindApp, then: impl FnOnce(&mut GlyphbindApp, Result<(), String>) + 'static) {
    crate::dialog::pick_file(app, crate::dialog::FileDialog::new().add_filter("Digital ID", &["pfx", "p12", "pem"]), |app, path| {
        let r = read_digital_id(app, &path);
        then(app, r);
    });
}

fn read_digital_id(app: &mut GlyphbindApp, path: &std::path::Path) -> Result<(), String> {
    let is_pem = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pem"));
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let id = if is_pem {
        glyphbind_core::sign::DigitalId::from_pem(&String::from_utf8_lossy(&bytes), &app.id_password)
    } else {
        glyphbind_core::sign::DigitalId::from_pkcs12(&bytes, &app.id_password)
    }
    .map_err(|e| e.to_string())?;
    app.status_message = format!("Loaded digital ID for {}", id.name());
    app.digital_id = Some(Arc::new(id));
    Ok(())
}

/// Spelling check: comments, form fields and (optionally) the page text, with the
/// Windows spelling dictionaries or Glyphbind's own.
fn spelling(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::spell::{self, Place};
    if app.spell_lang.is_empty() {
        app.spell_lang = spell::default_language();
    }
    crate::ui::row(ui, |ui| {
        egui::ComboBox::from_id_salt("spell_lang").selected_text(app.spell_lang.clone()).show_ui(ui, |ui| {
            for l in spell::languages() {
                ui.selectable_value(&mut app.spell_lang, l.clone(), l);
            }
        });
        if ui.button("Check spelling").on_hover_text("Comments and form fields, and the page text if ticked below").clicked() {
            if let Some(s) = &app.session {
                let (doc, lang) = (s.document.clone(), app.spell_lang.clone());
                let opts = spell::PageCheck { page_text: app.spell_page_text, capitalised: app.spell_names };
                app.spell_results.clear();
                app.spawn_job(&ui.ctx().clone(), "Checking spelling", move || JobResult::Spelling(spell::check_document(&doc, &lang, opts).map_err(|e| e.to_string())));
            }
        }
    });
    ui.checkbox(&mut app.spell_page_text, "Also the page text");
    if app.spell_page_text {
        ui.checkbox(&mut app.spell_names, "Include capitalised words (names, places)");
    }
    let mut action: Option<(usize, u8, String)> = None; // (result, 0 = go / 1 = correct / 2 = add / 3 = ignore, text)
    for (i, m) in app.spell_results.iter().enumerate().take(200) {
        egui::Frame::group(ui.style()).corner_radius(6.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            crate::ui::row(ui, |ui| {
                let place = match &m.place {
                    Place::Comment { page, .. } => format!("comment, page {page}"),
                    Place::Field { name } => format!("field {name}"),
                    Place::Page { page } => format!("page {page}"),
                };
                if ui.link(RichText::new(&m.word).strong().color(theme::danger(ui))).on_hover_text("Show it").clicked() {
                    action = Some((i, 0, String::new()));
                }
                ui.label(RichText::new(place).small());
            });
            ui.horizontal_wrapped(|ui| {
                let fixable = !matches!(m.place, Place::Page { .. });
                for s in &m.suggestions {
                    if fixable {
                        if crate::ui::small(ui, s).on_hover_text("Replace with this").clicked() {
                            action = Some((i, 1, s.clone()));
                        }
                    } else {
                        ui.label(RichText::new(s).small());
                    }
                }
                if crate::ui::small(ui, "Add").on_hover_text("Add to your Windows dictionary (also used by Word and Edge)").clicked() {
                    action = Some((i, 2, String::new()));
                }
                if crate::ui::small(ui, "Ignore").on_hover_text("Ignore this word in this list").clicked() {
                    action = Some((i, 3, String::new()));
                }
            });
        });
    }
    if app.spell_results.len() > 200 {
        hint(ui, app, &format!("… and {} more", app.spell_results.len() - 200));
    }
    let Some((i, what, text)) = action else { return };
    let m = app.spell_results[i].clone();
    match what {
        0 => {
            let page = match &m.place {
                Place::Comment { page, .. } | Place::Page { page } => Some(*page),
                // The field's widget names its page (/P), on the field or its first kid.
                Place::Field { name } => app.session.as_ref().and_then(|s| {
                    let d = &s.document;
                    let f = app.fields.iter().find(|f| &f.name == name)?;
                    let dict = d.get_dictionary(f.id).ok()?;
                    let widget = match dict.get(b"Kids").and_then(lopdf::Object::as_array) {
                        Ok(kids) => d.get_dictionary(kids.first()?.as_reference().ok()?).ok()?,
                        Err(_) => dict,
                    };
                    let pid = widget.get(b"P").and_then(lopdf::Object::as_reference).ok()?;
                    d.get_pages().into_iter().find(|(_, id)| *id == pid).map(|(n, _)| n)
                }),
            };
            if let Some(p) = page {
                app.select_page(p);
                if let Some(r) = m.rects.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) {
                    app.show_place(p, r);
                }
            }
        }
        1 => {
            let (word, place) = (m.word.clone(), m.place.clone());
            app.edit(|d| spell::correct(d, &place, &word, &text).map(|_| format!("Replaced \"{word}\" with \"{text}\"")));
            app.spell_results.remove(i);
        }
        2 => match spell::add_to_dictionary(&app.spell_lang, &m.word) {
            Ok(()) => {
                app.spell_results.retain(|r| r.word != m.word);
                app.status_message = format!("Added \"{}\" to your dictionary", m.word);
            }
            Err(e) => app.status_message = format!("⚠ {e}"),
        },
        _ => app.spell_results.retain(|r| r.word != m.word),
    }
}

/// Pages as one TIFF, PostScript or EPS file (images at the export resolution).
fn export_raster(ctx: &Context, app: &mut GlyphbindApp, ext: &'static str) {
    let Some(snapshot) = app.render.clone() else {
        app.status_message = "Still preparing the document — try again in a moment.".into();
        return;
    };
    let pages = if ext == "eps" {
        vec![app.selected_page]
    } else {
        match app.scope_pages(app.export_scope, &app.export_range) {
            Ok(p) if p.is_empty() => (1..=app.page_count()).collect::<Vec<_>>(),
            Ok(p) => p,
            Err(e) => {
                app.status_message = format!("⚠ {e}");
                return;
            }
        }
    };
    let name = if ext == "eps" { format!("{}_p{}.eps", actions::stem(app), app.selected_page) } else { format!("{}.{ext}", actions::stem(app)) };
    let Some(path) = crate::dialog::FileDialog::new().add_filter(ext.to_uppercase(), &[ext]).set_file_name(name).save_file() else { return };
    let dpi = app.export_dpi;
    app.spawn_job(ctx, "Exporting", move || {
        let bytes = match ext {
            "tif" => glyphbind_core::rasterfile::to_tiff(&snapshot, &pages, dpi),
            // JPEG 2000 holds one image: the first chosen page (Acrobat writes one file per page).
            "jp2" => glyphbind_core::rasterfile::to_jp2(&snapshot, pages[0], dpi, Some(20.0)),
            _ => glyphbind_core::rasterfile::to_postscript(&snapshot, &pages, dpi, ext == "eps"),
        };
        JobResult::Status(match bytes.map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
            Ok(()) => format!("Saved {} page(s) to {} at {dpi:.0} dpi", pages.len(), path.display()),
            Err(e) => format!("⚠ {e}"),
        })
    });
}

/// Words the reader was unsure of: listed for checking, corrected in the text layer.
fn ocr_suspects_section(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new(RichText::new("Check recognised text").strong()).show(ui, |ui| {
        hint(ui, app, "Reads the pages again and lists the words the reader was unsure of. Correct a word and press ✔: the hidden text layer changes, the scan stays as it is.");
        ui.add(egui::Slider::new(&mut app.suspect_below, 30.0..=95.0).suffix(" %").text("Below confidence"));
        if ui.button("Find doubtful words").clicked() {
            match (glyphbind_core::ocr::engine_for(&app.ocr_lang), app.render.clone(), &app.session) {
                (Err(e), ..) => app.status_message = format!("⚠ {e}"),
                (_, None, _) | (_, _, None) => app.status_message = "Still preparing the document — try again in a moment.".into(),
                (Ok(tess), Some(snap), Some(s)) => {
                    let (doc, lang, below) = (s.document.clone(), app.ocr_lang.clone(), app.suspect_below);
                    // ponytail: every page, about 3 s each; a page range can be added if books need it.
                    let pages: Vec<u32> = (1..=app.page_count()).collect();
                    app.suspects.clear();
                    app.spawn_job(ctx, "Checking recognised text", move || JobResult::Suspects(glyphbind_core::ocr::ocr_suspects(&doc, &snap, &tess, &pages, &lang, below).map_err(|e| e.to_string())));
                }
            }
        }
        let mut act: Option<(usize, bool)> = None; // (index, true = fix / false = show)
        for (i, (s, fix)) in app.suspects.iter_mut().enumerate().take(300) {
            crate::ui::row(ui, |ui| {
                if ui.link(format!("p.{} {:.0}%", s.page, s.confidence)).on_hover_text("Show it").clicked() {
                    act = Some((i, false));
                }
                ui.add(egui::TextEdit::singleline(fix).desired_width(120.0));
                if crate::ui::small(ui, "✔").on_hover_text("Use this text").clicked() {
                    act = Some((i, true));
                }
            });
        }
        match act {
            Some((i, false)) => {
                let s = app.suspects[i].0.clone();
                app.show_place(s.page, s.rect);
            }
            Some((i, true)) => {
                let (s, fix) = app.suspects.remove(i);
                if fix != s.text {
                    app.edit(|d| glyphbind_core::ocr::correct_ocr_word(d, s.page, s.rect, &fix).map(|_| format!("Corrected \"{}\" to \"{fix}\"", s.text)));
                }
            }
            None => {}
        }
    });
}

/// Protect → Security policies: saved sets of protection settings, applied in one click.
fn policies_section(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::policy::{load_policies, remove_policy, save_policy, Policy};
    let path = app.policies_file.clone();
    let policies = load_policies(&path);
    egui::CollapsingHeader::new(RichText::new("🛡 Security policies").strong()).default_open(!policies.is_empty()).show(ui, |ui| {
        if policies.is_empty() {
            hint(ui, app, "Save the settings below as a policy to protect documents the same way in one click (also in Batch and from the command line).");
        }
        let mut act: Option<(Policy, bool)> = None; // (policy, true = apply / false = delete)
        for p in &policies {
            egui::Frame::group(ui.style()).corner_radius(6.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.name).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::ui::small(ui, "×").on_hover_text("Delete this policy").clicked() {
                            act = Some((p.clone(), false));
                        }
                        if crate::ui::small(ui, "Apply").on_hover_text(if p.asks_for_passwords() { "Uses the passwords typed below" } else { "Protect this document with it when you save" }).clicked() {
                            act = Some((p.clone(), true));
                        }
                    });
                });
                ui.label(RichText::new(p.summary()).small());
            });
        }
        match act {
            Some((p, true)) => {
                let typed = (app.protection.user_password.clone(), app.protection.owner_password.clone());
                match p.protection(Some((&typed.0, &typed.1))) {
                    Ok(prot) => {
                        if let Some(s) = &mut app.session {
                            s.protection = Some(prot);
                            s.dirty = true;
                            app.status_message = format!("Policy \"{}\" set. Save to write the protected file.", p.name);
                        }
                    }
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            }
            Some((p, false)) => {
                app.status_message = match remove_policy(&path, &p.name) {
                    Ok(()) => format!("Deleted policy \"{}\"", p.name),
                    Err(e) => format!("⚠ {e}"),
                };
            }
            None => {}
        }
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.policy_name).hint_text("New policy name").desired_width(150.0));
            ui.checkbox(&mut app.policy_remember, "Save passwords").on_hover_text("Encrypted by Windows for your account only; untick to type them each time");
        });
        ui.columns(2, |c| {
            if wide(&mut c[0], "Save password settings").on_hover_text("The passwords and permissions typed below").clicked() {
                let p = &app.protection;
                let made = Policy::password(&app.policy_name, &p.user_password, &p.owner_password, p.permissions, app.policy_remember);
                app.status_message = match made.and_then(|pol| save_policy(&path, pol)) {
                    Ok(()) => format!("Saved policy \"{}\"", app.policy_name.trim()),
                    Err(e) => format!("⚠ {e}"),
                };
            }
            if wide(&mut c[1], "Save certificate settings").on_hover_text("The recipients under Encrypt with certificates, with the permissions below").clicked() {
                let made = Policy::certificates(&app.policy_name, &app.cert_recipients, app.protection.permissions);
                app.status_message = match made.and_then(|pol| save_policy(&path, pol)) {
                    Ok(()) => format!("Saved policy \"{}\"", app.policy_name.trim()),
                    Err(e) => format!("⚠ {e}"),
                };
            }
        });
    });
}

/// Preflight profile chooser and editor.
fn preflight_profiles(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::preflight::{all_profiles, remove_profile, run_profile, save_profile, Check, Severity};
    let profiles = all_profiles(&app.profiles_file);
    let mut run = false;
    crate::ui::row(ui, |ui| {
        egui::ComboBox::from_id_salt("pf_profile").selected_text(app.preflight_profile.clone()).width(170.0).show_ui(ui, |ui| {
            for p in &profiles {
                if ui.selectable_label(app.preflight_profile == p.name, &p.name).on_hover_text(&p.description).clicked() {
                    app.preflight_profile = p.name.clone();
                    run = true;
                }
            }
        });
        if ui.button("Run").clicked() {
            run = true;
        }
        if ui.button("Edit…").on_hover_text("Change this profile's checks, or make a new profile from it").clicked() {
            app.profile_edit = profiles.iter().find(|p| p.name == app.preflight_profile).cloned().map(|mut p| {
                if p.builtin {
                    p.name = format!("{} (mine)", p.name);
                    p.builtin = false;
                }
                p
            });
        }
    });
    if let Some(p) = profiles.iter().find(|p| p.name == app.preflight_profile) {
        hint(ui, app, &p.description);
    }
    if run {
        if let (Some(s), Some(p)) = (&app.session, profiles.iter().find(|p| p.name == app.preflight_profile)) {
            app.preflight_issues = run_profile(&s.document, p);
        }
    }
    let Some(mut edit) = app.profile_edit.take() else { return };
    let mut keep = true;
    egui::Frame::group(ui.style()).corner_radius(6.0).show(ui, |ui| {
        crate::ui::row(ui, |ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut edit.name);
        });
        ui.add(egui::TextEdit::singleline(&mut edit.description).hint_text("What it is for").desired_width(f32::INFINITY));
        for kind in Check::ALL {
            let pos = edit.checks.iter().position(|(c, _)| c.same_kind(&kind));
            let mut on = pos.is_some();
            crate::ui::row(ui, |ui| {
                if ui.checkbox(&mut on, kind.name()).changed() {
                    if on {
                        edit.checks.push((kind, Severity::Warning));
                    } else if let Some(i) = pos {
                        edit.checks.remove(i);
                    }
                }
                if let Some(i) = edit.checks.iter().position(|(c, _)| c.same_kind(&kind)) {
                    let (check, sev) = &mut edit.checks[i];
                    if let Some(mut v) = check.limit() {
                        let speed = if v < 5.0 { 0.05 } else { 5.0 };
                        if ui.add(egui::DragValue::new(&mut v).speed(speed)).changed() {
                            *check = check.with_limit(v);
                        }
                    }
                    ui.selectable_value(sev, Severity::Warning, "warning");
                    ui.selectable_value(sev, Severity::Error, "error");
                }
            });
        }
        crate::ui::row(ui, |ui| {
            if ui.button("Save profile").clicked() {
                match save_profile(&app.profiles_file, &edit) {
                    Ok(()) => {
                        app.preflight_profile = edit.name.trim().to_string();
                        app.status_message = format!("Saved preflight profile \"{}\"", edit.name.trim());
                        keep = false;
                    }
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            }
            if ui.button("Delete").on_hover_text("Delete this profile of yours").clicked() {
                app.status_message = match remove_profile(&app.profiles_file, &edit.name) {
                    Ok(()) => {
                        app.preflight_profile = "Basic".into();
                        keep = false;
                        format!("Deleted \"{}\"", edit.name)
                    }
                    Err(e) => format!("⚠ {e}"),
                };
            }
            if ui.button("Close").clicked() {
                keep = false;
            }
        });
    });
    if keep {
        app.profile_edit = Some(edit);
    }
}

/// Inspect → Accessibility: Acrobat's Full Check, its fixes and the HTML report.
fn accessibility_full_check(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::acccheck::{fix, full_check, report_html, Status};
    let failed = app.full_check.iter().filter(|r| r.status == Status::Failed).count();
    let title = if app.full_check.is_empty() { "Accessibility full check".to_string() } else { format!("Accessibility full check ({failed} failed)") };
    egui::CollapsingHeader::new(RichText::new(title).strong()).id_salt("full_check").show(ui, |ui| {
        crate::ui::row(ui, |ui| {
            if ui.button("Run the check").clicked() {
                if let Some(s) = &app.session {
                    app.full_check = full_check(&s.document);
                }
            }
            if !app.full_check.is_empty() && ui.button("Save report…").on_hover_text("HTML report").clicked() {
                if let Some(path) = crate::dialog::FileDialog::new().add_filter("HTML", &["html"]).set_file_name(format!("{} accessibility.html", actions::stem(app))).save_file() {
                    app.status_message = match std::fs::write(&path, report_html(&app.file_name(), &app.full_check)) {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => format!("⚠ {e}"),
                    };
                }
            }
        });
        // Figures without alt text: click to see each one on its page.
        if app.full_check.iter().any(|r| r.status == Status::Failed && r.rule == "Figures alternate text") {
            let figs = app.session.as_ref().map(|s| glyphbind_core::acccheck::figures_without_alt(&s.document)).unwrap_or_default();
            if !figs.is_empty() {
                ui.label(RichText::new("Figures without alt text (click to show)").small());
                let mut go = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, (p, area)) in figs.iter().enumerate() {
                        if crate::ui::small(ui, format!("{} · p. {p}", i + 1)).clicked() {
                            go = Some((*p, *area));
                        }
                    }
                });
                if let Some((p, area)) = go {
                    app.select_page(p);
                    match area {
                        Some(b) => app.show_place(p, b),
                        None => app.status_message = format!("A figure on page {p} has no alt text (drawn with lines, so it cannot be outlined)"),
                    }
                }
            }
        }
        let mut group = "";
        let mut apply = None;
        for r in &app.full_check {
            if r.group != group {
                group = r.group;
                ui.label(RichText::new(group).strong());
            }
            crate::ui::row(ui, |ui| {
                let (colour, mark) = match r.status {
                    Status::Passed => (theme::ok(ui), "✔"),
                    Status::Failed => (theme::danger(ui), "✖"),
                    Status::NeedsManualCheck => (theme::warn(ui), "?"),
                    Status::NotApplicable => (theme::muted(app.dark), "–"),
                };
                ui.colored_label(colour, mark).on_hover_text(r.status.label());
                ui.label(r.rule).on_hover_text(&r.detail);
                if let Some(f) = r.fix {
                    if crate::ui::small(ui, "Fix").on_hover_text(&r.detail).clicked() {
                        apply = Some(f);
                    }
                }
            });
        }
        if let Some(f) = apply {
            let lang = app.ocr_lang.clone();
            let lang = match lang.as_str() {
                "deu" => "de-DE",
                "fra" => "fr-FR",
                _ => "en-US",
            };
            app.edit(|d| fix(d, f, lang));
            if let Some(s) = &app.session {
                app.full_check = full_check(&s.document);
            }
        }
    });
}

/// Inspect → Tags: the structure tree, with type, alternate text and removal.
fn tags_panel(ui: &mut Ui, app: &mut GlyphbindApp) {
    {
        let ctx = ui.ctx().clone();
        super::more::ai_alt_text(ui, &ctx, app);
    }
    use glyphbind_core::acccheck::{remove_tag, set_tag_alt, set_tag_type, tag_tree};
    egui::CollapsingHeader::new(RichText::new("Tags").strong()).show(ui, |ui| {
        let Some(s) = &app.session else { return };
        let tree = tag_tree(&s.document);
        if tree.is_empty() {
            hint(ui, app, "Not tagged. Use Make accessible (auto-tag) above to create the tags.");
            return;
        }
        crate::ui::row(ui, |ui| {
            ui.label("Reading order:");
            egui::ComboBox::from_id_salt("ro_type").selected_text(app.ro_type.clone()).width(80.0).show_ui(ui, |ui| {
                for t in ["P", "H1", "H2", "H3", "Figure", "Table", "Caption", "Formula", "Note", "Artifact"] {
                    ui.selectable_value(&mut app.ro_type, t.to_string(), t);
                }
            });
        });
        let on = app.click_tool == ClickTool::ReadingOrder;
        if ui.selectable_label(on, "□ Draw boxes in reading order").on_hover_text("Each box's content becomes one tag of that type, after the existing ones (Artifact: decoration screen readers skip)").clicked() {
            app.click_tool = if on { ClickTool::None } else { ClickTool::ReadingOrder };
        }
        let Some(s) = &app.session else { return };
        let tree = tag_tree(&s.document);
        if tree.is_empty() {
            return;
        }
        let mut pick = None;
        egui::ScrollArea::vertical().max_height(260.0).id_salt("tags").show(ui, |ui| {
            for t in tree.iter().take(3000) {
                crate::ui::row(ui, |ui| {
                    ui.add_space(t.depth as f32 * 12.0);
                    let selected = app.tag_sel.as_ref().is_some_and(|s| s.0 == t.id);
                    let label = format!("<{}>{}{}", t.typ, t.page.map(|p| format!("  p.{p}")).unwrap_or_default(), if t.alt.is_some() { "  (alt)" } else { "" });
                    if ui.selectable_label(selected, RichText::new(label).monospace().small()).clicked() {
                        pick = Some(t.clone());
                    }
                });
            }
        });
        if let Some(t) = pick {
            if let Some(p) = t.page {
                app.select_page(p);
            }
            app.tag_sel = Some((t.id, t.typ.clone(), t.alt.clone().unwrap_or_default()));
        }
        let Some((id, mut typ, mut alt)) = app.tag_sel.clone() else { return };
        let mut action = 0;
        egui::Grid::new("tag_edit").num_columns(2).show(ui, |ui| {
            ui.label("Type");
            crate::ui::row(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut typ).desired_width(70.0));
                egui::ComboBox::from_id_salt("tag_types").selected_text("…").width(30.0).show_ui(ui, |ui| {
                    for t in ["P", "H1", "H2", "H3", "H4", "Figure", "Caption", "Table", "TR", "TH", "TD", "L", "LI", "Lbl", "LBody", "Note", "Reference", "Formula", "Span", "Sect", "Art"] {
                        if ui.selectable_label(false, t).clicked() {
                            typ = t.to_string();
                        }
                    }
                });
            });
            ui.end_row();
            ui.label("Alt text");
            ui.add(egui::TextEdit::singleline(&mut alt).desired_width(160.0));
            ui.end_row();
        });
        crate::ui::row(ui, |ui| {
            if ui.button("Apply").clicked() {
                action = 1;
            }
            if ui.button("Remove tag").on_hover_text("Removes the tag; what it holds moves up to its parent").clicked() {
                action = 2;
            }
            if ui.button("To artifact").on_hover_text("Change tag to artifact: the content stays but screen readers skip it (page numbers, running heads, decoration)").clicked() {
                action = 3;
            }
        });
        app.tag_sel = Some((id, typ.clone(), alt.clone()));
        match action {
            1 => app.edit(|d| {
                set_tag_type(d, id, &typ)?;
                set_tag_alt(d, id, &alt)?;
                Ok(format!("Tag set to <{typ}>"))
            }),
            2 => {
                app.edit(|d| remove_tag(d, id).map(|_| "Tag removed; its content moved to the parent".to_string()));
                app.tag_sel = None;
            }
            3 => {
                app.edit(|d| glyphbind_core::acccheck::tag_to_artifact(d, id).map(|n| format!("Tag changed to an artifact ({n} piece(s) of content)")));
                app.tag_sel = None;
            }
            _ => {}
        }
    });
}

/// Puts the measurements in the PDF as measurement comments.
fn save_measurements(app: &mut GlyphbindApp) {
    let author = app.author.clone();
    let items: Vec<(u32, Vec<(f64, f64)>, f64, String, String)> = app
        .measurements
        .iter()
        .map(|m| {
            let (v, unit, _) = app.measured(m);
            // The scale as units per point (for areas, per point of length).
            let per_pt = if m.area { (v / m.size_pt.max(1e-9)).sqrt() } else { v / m.size_pt.max(1e-9) };
            let unit_len = unit.trim_end_matches('²').to_string();
            (m.page, m.points.clone(), per_pt, unit_len, format!("{} {unit}", glyphbind_core::measure::fmt(v)))
        })
        .collect();
    let edits = app.edits;
    app.edit(|d| {
        for (page, pts, per_pt, unit, label) in &items {
            let user: Vec<(f64, f64)> = pts.iter().filter_map(|p| glyphbind_core::stamp::page_frac_to_user(d, *page, p.0, p.1).ok()).collect();
            glyphbind_core::annotations::add_measurement(d, *page, &user, *per_pt, unit, label, &author)?;
        }
        Ok(format!("Saved {} measurement(s) as comments", items.len()))
    });
    // Only when they are in the PDF: a failed save must not lose them.
    if app.edits != edits {
        app.cleared_measurements = std::mem::take(&mut app.measurements);
    }
}
