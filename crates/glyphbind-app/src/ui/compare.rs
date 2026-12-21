//! Library → Local AI → Compare papers: the papers your Library search found, one row each, and
//! the columns you choose, filled in by the local model; every value links to its page.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, RichText, Ui};
use glyphbind_core::compare::{self, Paper};

use crate::state::{GlyphbindApp, JobResult};

/// Papers compared at most at once (each takes the model a while).
pub const MAX_PAPERS: usize = 20;

/// The columns and the button, under Ask your library.
pub fn section(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp, ai: glyphbind_core::ai::LocalAi) {
    ui.separator();
    ui.label(RichText::new("Compare papers").strong());
    ui.label(RichText::new("The papers your Library search found, one row each; the model fills in the columns from each paper's own pages, and every value links to its page.").small());
    let mut cols = app.settings.compare_columns.clone().unwrap_or_else(|| compare::DEFAULT_COLUMNS.to_string());
    if ui.add(egui::TextEdit::singleline(&mut cols).desired_width(f32::INFINITY)).on_hover_text("Columns, separated by ;").changed() {
        app.settings.compare_columns = Some(cols.clone());
        app.settings.save();
    }
    let n = app.lib_hits.len().min(MAX_PAPERS);
    let busy = app.jobs.iter().any(|j| j.label == "Comparing papers");
    let label = if n == 0 { "📊 Compare (search the Library first)".to_string() } else { format!("📊 Compare the {n} paper(s) found") };
    if ui.add_enabled(n > 0 && !busy, egui::Button::new(label)).on_hover_text(format!("The first {MAX_PAPERS} search results at most")).clicked() {
        let columns = compare::parse_columns(&cols);
        let Some(lib) = &app.library else { return };
        let papers: Vec<Paper> = app.lib_hits.iter().take(MAX_PAPERS).filter_map(|h| lib.entries.iter().find(|e| e.path == h.path)).map(Paper::from_entry).collect();
        let c = &mut app.comparison;
        c.open = true;
        c.columns = columns.clone();
        c.total = papers.len();
        c.rows.lock().unwrap().clear();
        let rows = c.rows.clone();
        let ctx2 = ctx.clone();
        app.spawn_cancellable(ctx, "Comparing papers", move |cancel| {
            for p in &papers {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let row = compare::compare_paper(&ai, p, &columns);
                rows.lock().unwrap().push(row);
                ctx2.request_repaint();
            }
            let done = rows.lock().unwrap().len();
            JobResult::Status(format!("Compared {done} paper(s)."))
        });
    }
}

pub fn window(ctx: &Context, app: &mut GlyphbindApp) {
    if !app.comparison.open {
        return;
    }
    let rows = app.comparison.rows.lock().unwrap().clone();
    let columns = app.comparison.columns.clone();
    let mut open = true;
    let mut go = None;
    egui::Window::new("Compare papers").open(&mut open).default_width(900.0).default_height(520.0).show(ctx, |ui| {
        let total = app.comparison.total;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} of {total} paper(s)", rows.len())).small());
            if rows.len() < total && app.jobs.iter().any(|j| j.label == "Comparing papers") {
                ui.spinner();
            }
            ui.label(RichText::new("Click a value to open its page. ⚠ = not found on that page: check it.").small());
        });
        ui.horizontal(|ui| {
            if ui.button("💾 Save CSV…").clicked() {
                crate::actions::save_csv(app, "comparison.csv", &compare::table_csv(&rows, &columns));
            }
            if ui.button("💾 Save Markdown…").on_hover_text("Links open each PDF at the page (e.g. from Obsidian)").clicked() {
                save(app, "comparison.md", "Markdown", "md", compare::table_markdown(&rows, &columns));
            }
            if ui.button("📋 Copy Markdown").clicked() {
                ui.ctx().copy_text(compare::table_markdown(&rows, &columns));
                app.status_message = "Copied the comparison as a Markdown table".into();
            }
        });
        ui.separator();
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            egui::Grid::new("comparison").striped(true).num_columns(columns.len() + 1).spacing([14.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("Paper").strong());
                for c in &columns {
                    ui.label(RichText::new(c).strong());
                }
                ui.end_row();
                for r in &rows {
                    let name = crate::actions::display_name(&r.path);
                    ui.add_sized([180.0, 0.0], egui::Label::new(RichText::new(name).small()).wrap()).on_hover_text(r.path.display().to_string());
                    if let Some(e) = &r.error {
                        ui.label(RichText::new(format!("⚠ {e}")).small().color(crate::theme::danger(ui)));
                        for _ in 1..columns.len() {
                            ui.label("");
                        }
                    } else {
                        for c in &r.cells {
                            ui.vertical(|ui| {
                                ui.set_max_width(200.0);
                                if c.value.is_empty() {
                                    ui.label(RichText::new("—").weak());
                                    return;
                                }
                                ui.add(egui::Label::new(RichText::new(&c.value).small()).wrap());
                                let tag = match c.page {
                                    Some(p) => format!("p. {p}{}", if c.checked { "" } else { " ⚠" }),
                                    None => "⚠ page unknown".into(),
                                };
                                let hover = if c.checked { "Found on this page: click to open it" } else { "Not found on this page: open it and check" };
                                if ui.link(RichText::new(tag).small()).on_hover_text(hover).clicked() {
                                    go = Some((r.path.clone(), c.page.unwrap_or(1)));
                                }
                            });
                        }
                    }
                    ui.end_row();
                }
            });
        });
    });
    if !open {
        app.comparison.open = false;
    }
    if let Some((path, page)) = go {
        crate::actions::open_recent(app, ctx, path.clone());
        if app.session.as_ref().and_then(|s| s.path.as_ref()) == Some(&path) {
            app.select_page(page);
        }
    }
}

fn save(app: &mut GlyphbindApp, name: &str, kind: &str, ext: &str, text: String) {
    if let Some(path) = crate::dialog::FileDialog::new().add_filter(kind, &[ext]).set_file_name(name).save_file() {
        app.status_message = match std::fs::write(&path, text) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("⚠ {e}"),
        };
    }
}
