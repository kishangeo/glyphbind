//! Export → Export tables: the tables of the paper, found by themselves or on the pages the user
//! names, looked at one by one and saved to Excel, Word or CSV as they are printed.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, RichText, Ui};
use glyphbind_core::tables::{self, Align, Table};

use crate::state::{GlyphbindApp, JobResult};

const JOB: &str = "Finding tables";

#[derive(Default)]
pub struct TableExport {
    pub open: bool,
    /// The document (`doc_serial`) the tables are of.
    serial: u64,
    /// None until the search has come back.
    found: Option<Vec<(bool, Table)>>,
    /// Captions of tables that are pictures.
    unread: Vec<(u32, String)>,
    pages: String,
    shown: usize,
}

/// What the search found: the document, the pages the user named, the tables, and captions of
/// tables that could not be read.
pub struct Found {
    serial: u64,
    named: Option<Vec<u32>>,
    tables: Vec<Table>,
    unread: Vec<(u32, String)>,
    /// These come on top of the tables found before (read from pictures).
    more: bool,
}

pub fn open(ctx: &Context, app: &mut GlyphbindApp) {
    if app.session.is_none() {
        app.status_message = "Open a PDF first".into();
        return;
    }
    app.table_export.open = true;
    if app.table_export.serial != app.doc_serial || app.table_export.found.is_none() {
        app.table_export = TableExport { open: true, serial: app.doc_serial, ..Default::default() };
        search(ctx, app, None);
    }
}

fn search(ctx: &Context, app: &mut GlyphbindApp, named: Option<Vec<u32>>) {
    let Some(s) = &app.session else { return };
    let doc = s.document.clone();
    let serial = app.doc_serial;
    app.spawn_job(ctx, JOB, move || {
        let pages = named.clone().unwrap_or_else(|| doc.get_pages().keys().copied().collect());
        let tables = tables::find_tables(&doc, &pages, named.is_some());
        let unread = tables::pictured(&doc, &pages, &tables);
        JobResult::Tables(Box::new(Found { serial, named, tables, unread, more: false }))
    });
}

/// Reads the tables printed as pictures.
fn read_pictures(ctx: &Context, app: &mut GlyphbindApp) {
    let Some(s) = &app.session else { return };
    let doc = s.document.clone();
    let serial = app.doc_serial;
    let list = app.table_export.found.iter().flatten();
    let mut pages: Vec<u32> = app.table_export.unread.iter().map(|u| u.0).collect();
    pages.dedup();
    let known: Vec<Table> = list.map(|x| x.1.clone()).collect();
    app.spawn_job(ctx, JOB, move || match tables::read_pictured(&doc, &pages, &known) {
        Ok(tables) => {
            let unread = tables::pictured(&doc, &pages, &known).into_iter().filter(|u| !tables.iter().any(|t| (t.page, &t.label) == (u.0, &u.1))).collect();
            JobResult::Tables(Box::new(Found { serial, named: None, tables, unread, more: true }))
        }
        Err(e) => JobResult::Status(format!("\u{26a0} {e}")),
    });
}

/// Takes in what a search found.
pub fn arrived(app: &mut GlyphbindApp, new: Found) {
    let t = &mut app.table_export;
    if t.serial != new.serial {
        return;
    }
    let n = new.tables.len();
    app.status_message = match (&new.named, n) {
        (_, 0) if new.more => "⚠ The pictures could not be read as tables".into(),
        (Some(_), 0) => "⚠ No table could be read on these pages (scanned pages need text recognition first)".into(),
        (None, 0) if !new.unread.is_empty() => "The tables of this paper are printed as pictures".into(),
        (None, 0) => "No tables found".into(),
        (_, n) => format!("Found {n} table(s)"),
    };
    let mut list = t.found.take().unwrap_or_default();
    list.retain(|x| !new.more || !new.tables.iter().any(|n| (n.page, &n.label) == (x.1.page, &x.1.label)));
    if let Some(pages) = &new.named {
        if n > 0 {
            list.retain(|x| !pages.contains(&x.1.page));
        }
    } else {
        t.unread = new.unread;
    }
    let first = new.tables.first().map(|x| (x.page, x.area));
    list.extend(new.tables.into_iter().map(|x| (true, x)));
    list.sort_by_key(|x| x.1.page);
    t.shown = first.and_then(|f| list.iter().position(|x| (x.1.page, x.1.area) == f)).unwrap_or(0);
    t.found = Some(list);
}

pub fn window(ctx: &Context, app: &mut GlyphbindApp) {
    if !app.table_export.open {
        return;
    }
    if app.table_export.serial != app.doc_serial {
        // Another document is in front: its own tables.
        if app.session.is_none() {
            app.table_export.open = false;
            return;
        }
        open(ctx, app);
    }
    let mut open = true;
    let mut go = None;
    let mut named = None;
    let mut save = None;
    let mut pictures = false;
    let busy = app.jobs.iter().any(|j| j.label == JOB);
    let touch = super::touch();
    let mut t = std::mem::take(&mut app.table_export);
    egui::Window::new("Export tables").open(&mut open).default_width(720.0).default_height(560.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
        let list = t.found.get_or_insert_with(Vec::new);
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Looking for tables…");
            });
        } else if list.is_empty() && !t.unread.is_empty() {
            ui.label("The tables of this paper are printed as pictures.");
        } else if list.is_empty() {
            ui.label("No tables were found by themselves. Name the pages they are on below. Scanned pages need text recognition (OCR) first.");
        } else {
            super::row(ui, |ui| {
                ui.label(RichText::new(format!("{} table(s) found", list.len())).strong());
                let all = list.iter().all(|x| x.0);
                if ui.small_button(if all { "Select none" } else { "Select all" }).clicked() {
                    list.iter_mut().for_each(|x| x.0 = !all);
                }
                ui.label(RichText::new("Click one to see it; its page opens too.").small());
            });
            egui::ScrollArea::vertical().id_salt("table_list").max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, (on, x)) in list.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.checkbox(on, "").on_hover_text("Export this table");
                        let caption = if x.caption.is_empty() { "Table without a caption".to_string() } else { tables::plain(&x.caption) };
                        let line = format!("p. {}   {caption}", x.page);
                        let label = ui.add(egui::Button::selectable(t.shown == i, line).truncate()).on_hover_text(format!("{} rows, {} columns", x.rows.len(), x.columns));
                        if label.clicked() {
                            t.shown = i;
                            go = Some(x.page);
                        }
                    });
                }
            });
        }
        if !t.unread.is_empty() {
            let names: Vec<String> = t.unread.iter().map(|(p, l)| format!("{l} (p. {p})")).collect();
            super::row(ui, |ui| {
                ui.label(RichText::new(format!("⚠ Not read yet (a picture): {}", names.join(", "))).small());
                pictures |= ui.add_enabled(!busy, egui::Button::new("Read from the picture")).on_hover_text("Recognizes the text in the picture. The document stays as it is; check the numbers afterwards").clicked();
            });
        }
        super::row(ui, |ui| {
            let label = ui.label("Table missing or cut? It is on pages");
            let field = ui.add(egui::TextEdit::singleline(&mut t.pages).desired_width(90.0).hint_text("3, 5-7")).labelled_by(label.id);
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !busy && !t.pages.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new("Find there")).on_hover_text("Reads the tables of these pages again, and takes what stands in rows and columns there for a table").clicked() || enter && ready {
                named = Some(t.pages.clone());
            }
        });
        ui.separator();
        super::row(ui, |ui| {
            let chosen = list.iter().filter(|x| x.0).count();
            for (label, ext, hover) in [
                ("📊 Excel…", "xlsx", "One worksheet per table, with its caption, merged heads, bold and italic, small letters, lines and notes; numbers are numbers with the decimals printed"),
                ("📄 Word…", "docx", "Each table with its caption and notes, ruled as in print"),
                ("CSV…", "csv", "Plain values, one table after another"),
            ] {
                if ui.add_enabled(chosen > 0 && !busy, egui::Button::new(label)).on_hover_text(hover).clicked() {
                    save = Some(ext);
                }
            }
            ui.label(RichText::new(format!("{chosen} selected")).small());
        });
        if let Some((_, x)) = list.get(t.shown) {
            ui.separator();
            let height = if touch { 260.0 } else { ui.available_height().max(120.0) };
            egui::ScrollArea::both().id_salt("table_shown").max_height(height).auto_shrink([false, false]).show(ui, |ui| preview(ui, x));
        }
    });
    t.open = open;
    app.table_export = t;
    if let Some(p) = go {
        app.select_page(p);
    }
    if let Some(spec) = named {
        match glyphbind_core::pages::parse_page_ranges(&spec, app.page_count()) {
            Ok(pages) => search(ctx, app, Some(pages)),
            Err(e) => app.status_message = format!("⚠ {e}"),
        }
    }
    if pictures {
        read_pictures(ctx, app);
    }
    if let Some(ext) = save {
        save_as(app, ext);
    }
}

/// The table as it will be exported: cells in their columns, heads over several columns too.
fn preview(ui: &mut Ui, t: &Table) {
    let font = egui::FontId::proportional(12.0);
    let color = ui.visuals().text_color();
    let texts: Vec<Vec<(usize, usize, Align, std::sync::Arc<egui::Galley>)>> = t
        .rows
        .iter()
        .enumerate()
        .map(|(k, row)| row.iter().map(|c| (c.col, c.span, c.align, job(ui, &c.runs, k < t.header, &font, color))).collect())
        .collect();
    let mut wide = vec![16.0f32; t.columns];
    for (col, _, _, g) in texts.iter().flatten().filter(|c| c.1 == 1) {
        wide[*col] = wide[*col].max(g.size().x + 12.0);
    }
    // A head over several columns needs its room too.
    for (col, span, _, g) in texts.iter().flatten().filter(|c| c.1 > 1) {
        let more = g.size().x + 16.0 - wide[*col..col + span].iter().sum::<f32>();
        if more > 0.0 {
            wide[*col..col + span].iter_mut().for_each(|w| *w += more / *span as f32);
        }
    }
    let mut left = vec![0.0f32];
    for w in &wide {
        left.push(left[left.len() - 1] + w);
    }
    let heights: Vec<f32> = texts.iter().map(|r| r.iter().map(|c| c.3.size().y).fold(14.0, f32::max) + 4.0).collect();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(left[t.columns], heights.iter().sum::<f32>() + 2.0), egui::Sense::hover());
    let line = egui::Stroke::new(1.0, color);
    let paint = ui.painter();
    let mut y = rect.top();
    paint.hline(rect.x_range(), y, line);
    for (k, row) in texts.into_iter().enumerate() {
        for (col, span, align, g) in row {
            let (a, b) = (rect.left() + left[col] + 6.0, rect.left() + left[col + span] - 6.0);
            let x = match align {
                Align::Left => a,
                Align::Center => (a + b - g.size().x) / 2.0,
                Align::Right => b - g.size().x,
            };
            if span > 1 && k < t.header {
                paint.hline(a..=b, y + heights[k], line);
            }
            paint.galley(egui::pos2(x.max(a), y + 2.0), g, color);
        }
        y += heights[k];
        if k + 1 == t.header || k + 1 == t.rows.len() {
            paint.hline(rect.x_range(), y, line);
        }
    }
}

fn job(ui: &Ui, runs: &[tables::Run], head: bool, font: &egui::FontId, color: egui::Color32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = 260.0;
    for r in runs {
        let mut f = egui::TextFormat::simple(font.clone(), if r.bold || head { ui.visuals().strong_text_color() } else { color });
        f.italics = r.italic;
        if r.script != 0 {
            f.font_id.size = 9.0;
            f.valign = if r.script > 0 { egui::Align::TOP } else { egui::Align::BOTTOM };
        }
        job.append(&r.text, 0.0, f);
    }
    ui.painter().layout_job(job)
}

fn save_as(app: &mut GlyphbindApp, ext: &str) {
    let chosen: Vec<Table> = app.table_export.found.iter().flatten().filter(|x| x.0).map(|x| x.1.clone()).collect();
    let name = format!("{}_tables.{ext}", crate::actions::stem(app));
    let Some(path) = crate::dialog::FileDialog::new().add_filter(ext.to_uppercase(), &[ext]).set_file_name(name).save_file() else { return };
    let bytes = match ext {
        "docx" => glyphbind_core::office::tables_docx(&chosen),
        "csv" => Ok(glyphbind_core::office::tables_csv(&chosen).into_bytes()),
        _ => glyphbind_core::office::tables_xlsx(&chosen),
    };
    app.status_message = match bytes.map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
        Ok(()) => format!("Exported {} table(s) to {}", chosen.len(), path.display()),
        Err(e) => format!("⚠ {e}"),
    };
}
