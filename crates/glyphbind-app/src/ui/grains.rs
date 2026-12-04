//! Measure → Grain sizes of a folder: every micrograph in a folder, scaled from the microscope's
//! metadata or scale bar, with a preview of what counts as grain and a summary per image.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, RichText};
use glyphbind_core::grains::{self, Options};
use glyphbind_core::measure::fmt;

use crate::state::{GlyphbindApp, JobResult};

fn options(app: &GlyphbindApp, tesseract: bool) -> Options {
    let b = &app.grain_batch;
    Options {
        threshold: b.fixed_threshold.then_some(app.grain_threshold),
        bright: app.grain_bright,
        min_px: app.grain_min,
        um_per_px: b.um_per_px.trim().replace(',', ".").parse().ok().filter(|v: &f64| *v > 0.0),
        bottom_rows: None,
        tesseract: if tesseract { glyphbind_core::ocr::find_tesseract() } else { None },
    }
}

fn save_csv(app: &mut GlyphbindApp, name: &str, csv: String) {
    if let Some(path) = crate::dialog::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(name).save_file() {
        app.status_message = match std::fs::write(&path, csv) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("⚠ {e}"),
        };
    }
}

pub fn window(ctx: &Context, app: &mut GlyphbindApp) {
    if !app.grain_batch.open {
        return;
    }
    let mut open = true;
    let (mut run, mut preview) = (false, false);
    egui::Window::new("Grain sizes of a folder").open(&mut open).default_width(560.0).default_height(620.0).show(ctx, |ui| {
        ui.label(RichText::new("Every micrograph in a folder (TIFF, PNG, JPEG, BMP). The scale comes from the microscope's metadata (Zeiss, FEI / Thermo Fisher, Tescan), else from the scale bar (needs Tesseract), else the value below. The data bar at the bottom is left out.").small());
        ui.horizontal(|ui| {
            if ui.button("📁 Choose folder…").clicked() {
                if let Some(dir) = crate::dialog::FileDialog::new().set_title("Folder of micrographs").pick_folder() {
                    match grains::list_images(&dir) {
                        Ok(files) => {
                            let b = &mut app.grain_batch;
                            b.files = files;
                            b.dir = Some(dir);
                            b.results = None;
                            b.preview_file = 0;
                            preview = true;
                        }
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
            }
            if let Some(d) = &app.grain_batch.dir {
                ui.label(RichText::new(format!("{} · {} image(s)", d.display(), app.grain_batch.files.len())).small());
            }
        });
        ui.separator();
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut app.grain_bright, "Grains are lighter").on_hover_text("e.g. metal and sulfide in a BSE image").changed();
            changed |= ui.checkbox(&mut app.grain_batch.fixed_threshold, "Same threshold for all").on_hover_text("Otherwise each image gets its own threshold (Otsu's method)").changed();
            if app.grain_batch.fixed_threshold {
                changed |= ui.add(egui::Slider::new(&mut app.grain_threshold, 1..=254)).drag_stopped();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Smallest grain");
            changed |= ui.add(egui::DragValue::new(&mut app.grain_min).range(1..=100_000).suffix(" px")).changed();
            ui.label("Scale if none in the file");
            ui.add(egui::TextEdit::singleline(&mut app.grain_batch.um_per_px).hint_text("µm per pixel").desired_width(80.0));
        });
        let n = app.grain_batch.files.len();
        if n == 0 {
            return;
        }
        // Preview: one image with what counts as grain in orange.
        ui.horizontal(|ui| {
            ui.label("Preview");
            let b = &mut app.grain_batch;
            let name = b.files.get(b.preview_file).and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            if ui.add_enabled(b.preview_file > 0, egui::Button::new("◀")).clicked() {
                b.preview_file -= 1;
                preview = true;
            }
            ui.label(RichText::new(format!("{name} ({}/{n})", b.preview_file + 1)).small());
            if ui.add_enabled(b.preview_file + 1 < n, egui::Button::new("▶")).clicked() {
                b.preview_file += 1;
                preview = true;
            }
            if let Some((_, _, _, t)) = &b.preview {
                ui.label(RichText::new(format!("threshold {t}")).small());
            }
        });
        preview |= changed;
        if let Some((w, h, rgba)) = app.grain_batch.preview.as_ref().map(|p| (p.0, p.1, &p.2)) {
            let tex = app.grain_batch.preview_tex.get_or_insert_with(|| ctx.load_texture("grain_preview", egui::ColorImage::from_rgba_unmultiplied([w, h], rgba), egui::TextureOptions::LINEAR)).clone();
            let width = ui.available_width().min(w as f32);
            ui.image((tex.id(), egui::vec2(width, width * h as f32 / w as f32))).on_hover_text("Orange: counted as grain. Dark: left out (data bar).");
        }
        if ui.add(egui::Button::new(format!("🔬 Measure all {n} image(s)")).min_size(egui::vec2(ui.available_width(), 0.0))).clicked() {
            run = true;
        }
        let Some(results) = app.grain_batch.results.clone() else { return };
        ui.separator();
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            egui::Grid::new("grain_batch").striped(true).num_columns(6).spacing([10.0, 3.0]).show(ui, |ui| {
                for h in ["Image", "Scale", "Grains", "Median", "D90", "Phase"] {
                    ui.label(RichText::new(h).small().strong());
                }
                ui.end_row();
                for r in &results {
                    let s = grains::summary(&r.diameters());
                    ui.label(r.file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
                    ui.label(RichText::new(r.um_per_px.map_or("—".into(), |u| format!("{} µm/px", fmt(u)))).small()).on_hover_text(&r.scale_source);
                    ui.label(s.stats.n.to_string());
                    ui.label(format!("{} {}", fmt(s.stats.median), r.unit()));
                    ui.label(format!("{} {}", fmt(s.d90), r.unit()));
                    ui.label(format!("{:.1} %", r.phase_fraction * 100.0)).on_hover_text("Share of the image that is grain (above the data bar)");
                    ui.end_row();
                }
            });
        });
        let (unit, all) = grains::pooled(&results);
        let s = grains::summary(&all);
        ui.label(RichText::new(format!(
            "All images: n = {}, equivalent diameter {} ± {} {unit} (1σ), median {}, D10 {}, D90 {}, range {}–{}",
            s.stats.n, fmt(s.stats.mean), fmt(s.stats.sd), fmt(s.stats.median), fmt(s.d10), fmt(s.d90), fmt(s.stats.min), fmt(s.stats.max)
        )).strong());
        super::more::histogram(ui, &all, unit);
        if results.iter().any(|r| r.um_per_px.is_none()) && unit == "µm" {
            ui.label(RichText::new("Images without a scale are left out of the totals: type µm per pixel above and measure again.").small().color(crate::theme::DANGER));
        }
        ui.horizontal(|ui| {
            if ui.button("💾 Save summary CSV…").on_hover_text("One line per image and one for all").clicked() {
                save_csv(app, "grain-sizes-summary.csv", grains::summary_csv(&results));
            }
            if ui.button("💾 Save every grain CSV…").on_hover_text("Area, equivalent diameter and position of each grain").clicked() {
                save_csv(app, "grain-sizes.csv", grains::grains_csv(&results));
            }
            if ui.button("📋 Copy summary").clicked() {
                ui.ctx().copy_text(grains::summary_csv(&results));
                app.status_message = "Copied the grain-size summary as CSV".into();
            }
        });
        ui.label(RichText::new("Touching grains count as one: if many merge, raise the threshold (or lower it for darker grains).").small());
    });
    if !open {
        app.grain_batch.open = false;
        app.grain_batch.preview_tex = None;
    }
    if preview {
        if let Some(f) = app.grain_batch.files.get(app.grain_batch.preview_file).cloned() {
            let o = options(app, false);
            app.spawn_job(ctx, "Preview", move || JobResult::GrainPreview(grains::preview(&f, &o).map_err(|e| e.to_string())));
        }
    }
    if run {
        let files = app.grain_batch.files.clone();
        let o = options(app, true);
        app.spawn_cancellable(ctx, "Measuring grains", move |cancel| {
            let (mut out, mut skipped) = (Vec::new(), Vec::new());
            for f in &files {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                match grains::analyse_file(f, &o) {
                    Ok(r) => out.push(r),
                    Err(e) => skipped.push(format!("{}: {e}", f.file_name().unwrap_or_default().to_string_lossy())),
                }
            }
            JobResult::GrainBatch(Ok((out, skipped)))
        });
    }
}
