//! Controls for the tools added from Stirling-PDF and the last Acrobat commands, one
//! section per panel (each panel calls its function).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{RichText, Ui};

use crate::state::GlyphbindApp;

/// Opens `doc` as a new, unsaved tab.
fn new_tab(app: &mut GlyphbindApp, doc: glyphbind_core::error::Result<lopdf::Document>, what: &str) {
    match doc {
        Ok(d) => {
            let mut s = glyphbind_core::DocumentSession::from_document(d);
            s.dirty = true;
            app.open_session(s);
            app.status_message = format!("{what}: opened as a new document; save it to keep it.");
        }
        Err(e) => app.status_message = format!("⚠ {e}"),
    }
}

fn doc(app: &GlyphbindApp) -> Option<lopdf::Document> {
    app.session.as_ref().map(|s| s.document.clone())
}

fn pick(app: &mut GlyphbindApp, title: &str, ext: &[&str], then: impl FnOnce(&mut GlyphbindApp, std::path::PathBuf) + 'static) {
    crate::dialog::pick_file(app, crate::dialog::FileDialog::new().set_title(title).add_filter("Files", ext), then);
}

/// Organize: clean-up tools, templates and layer import.
pub fn organize(ui: &mut Ui, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new(RichText::new("Clean up pages").strong()).id_salt("cleanup").show(ui, |ui| {
        if ui.button("Remove blank pages").on_hover_text("Pages with no text and almost no ink").clicked() {
            app.edit(|d| glyphbind_core::pagetools::remove_blank_pages(d, 0.002).map(|g| if g.is_empty() { "No blank pages".to_string() } else { format!("Removed blank page(s) {g:?}") }));
        }
        if ui.button("Turn sideways and upside-down pages").on_hover_text("Reads a few lines of each page to see which way the text runs").clicked() {
            app.edit(|d| glyphbind_core::pagetools::auto_rotate(d).map(|r| if r.is_empty() { "All pages already read upright".to_string() } else { format!("Turned {} page(s)", r.len()) }));
        }
        crate::ui::row(ui, |ui| {
            if ui.button("Split at separator sheets…").on_hover_text("Pages with a QR code saying \"split\", or blank pages, divide the documents").clicked() {
                if let (Some(d), Some(dir)) = (doc(app), crate::dialog::FileDialog::new().set_title("Folder for the documents").pick_folder()) {
                    let stem = crate::actions::stem(app);
                    app.status_message = match glyphbind_core::pagetools::split_at_separators(&d, "split", true) {
                        Ok(parts) => {
                            let n = parts.len();
                            let ok = parts.into_iter().enumerate().all(|(i, mut p)| p.save(dir.join(format!("{stem}_part{:03}.pdf", i + 1))).is_ok());
                            if ok { format!("Wrote {n} document(s) to {}", dir.display()) } else { "⚠ Could not write every part".into() }
                        }
                        Err(e) => format!("⚠ {e}"),
                    };
                }
            }
        });
        crate::ui::row(ui, |ui| {
            ui.label("Cut pages into");
            ui.add(egui::DragValue::new(&mut app.grid_cut.0).range(1..=10).suffix(" across"));
            ui.add(egui::DragValue::new(&mut app.grid_cut.1).range(1..=10).suffix(" down"));
            if ui.button("Cut").on_hover_text("E.g. 2 across for scanned two-page spreads").clicked() {
                if let Some(d) = doc(app) {
                    let (c, r) = app.grid_cut;
                    new_tab(app, glyphbind_core::pagetools::split_grid(&d, c, r), "Pages cut");
                }
            }
        });
        crate::ui::row(ui, |ui| {
            if ui.button("One long page").clicked() {
                if let Some(d) = doc(app) {
                    new_tab(app, glyphbind_core::pagetools::single_long_page(&d), "One long page");
                }
            }
            if ui.button("Fit to A4").clicked() {
                if let Some(d) = doc(app) {
                    new_tab(app, glyphbind_core::pagetools::scale_to_paper(&d, (595.28, 841.89)), "Fitted to A4");
                }
            }
            if ui.button("Fit to Letter").clicked() {
                if let Some(d) = doc(app) {
                    new_tab(app, glyphbind_core::pagetools::scale_to_paper(&d, (612.0, 792.0)), "Fitted to Letter");
                }
            }
        });
    });
    egui::CollapsingHeader::new(RichText::new("Page templates").strong()).id_salt("templates").show(ui, |ui| {
        let list = app.session.as_ref().map(|s| glyphbind_core::acrotools::list_templates(&s.document)).unwrap_or_default();
        let page = app.selected_page;
        let (mut spawn, mut remove) = (None, None);
        for t in &list {
            crate::ui::row(ui, |ui| {
                if crate::ui::small(ui, "🗑").clicked() {
                    remove = Some(t.clone());
                }
                ui.label(t);
                if crate::ui::small(ui, format!("Add after page {page}")).clicked() {
                    spawn = Some(t.clone());
                }
            });
        }
        if let Some(t) = spawn {
            app.edit(|d| glyphbind_core::acrotools::spawn_template(d, &t, page).map(|p| format!("Added page {p} from template {t}")));
        }
        if let Some(t) = remove {
            app.edit(|d| glyphbind_core::acrotools::remove_template(d, &t).map(|_| format!("Removed template {t}")));
        }
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.template_name).hint_text("Template name").desired_width(140.0));
            if ui.button(format!("Make page {page} a template")).on_hover_text("The page is hidden and can be added again any number of times").clicked() {
                let name = app.template_name.trim().to_string();
                app.edit(|d| glyphbind_core::acrotools::make_template(d, page, &name).map(|_| format!("Page {page} is now the template {name}")));
            }
        });
    });
    if ui.button("Import a page as a layer…").on_hover_text("Another PDF's page drawn on this page as a layer you can show or hide").clicked() {
        pick(app, "PDF to import", &["pdf"], |app, path| {
            let page = app.selected_page;
            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            match lopdf::Document::load(&path) {
                Ok(other) => app.edit(|d| glyphbind_core::acrotools::import_as_layer(d, page, &other, 1, &name).map(|_| format!("Added layer {name} on page {page}"))),
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        });
    }
}

/// Edit: overlay, recolouring, removing pictures, a scanned look.
pub fn edit(ui: &mut Ui, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new(RichText::new("Overlay, colours, pictures").strong()).id_salt("edit_more").show(ui, |ui| {
        crate::ui::row(ui, |ui| {
            for (label, fg) in [("Overlay a PDF…", true), ("Underlay a PDF…", false)] {
                if ui.button(label).on_hover_text("Letterhead, form background or a draft layer, on every page").clicked() {
                    pick(app, "PDF to place", &["pdf"], move |app, path| match lopdf::Document::load(&path) {
                        Ok(o) => app.edit(|d| glyphbind_core::edittools::overlay_pdf(d, &o, fg, true).map(|n| format!("Placed it on {n} page(s)"))),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    });
                }
            }
        });
        crate::ui::row(ui, |ui| {
            if ui.button("Invert colours").clicked() {
                app.edit(|d| glyphbind_core::edittools::invert_colours(d).map(|_| "Colours inverted".to_string()));
            }
            ui.color_edit_button_rgb(&mut app.recolour.0);
            ui.label("on");
            ui.color_edit_button_rgb(&mut app.recolour.1);
            if ui.button("Recolour").on_hover_text("All text and drawing in the first colour on the second (high contrast)").clicked() {
                let (fg, bg) = app.recolour;
                app.edit(|d| glyphbind_core::edittools::recolour(d, fg, bg).map(|_| "Recoloured".to_string()));
            }
            let (fg, bg) = app.recolour;
            preview_button(ui, app, "recolour", |d| glyphbind_core::edittools::recolour(d, fg, bg).map(|_| ()));
        });
        crate::ui::row(ui, |ui| {
            if ui.button("Remove all pictures").clicked() {
                app.edit(|d| glyphbind_core::edittools::remove_all_images(d).map(|n| format!("Removed {n} picture(s)")));
            }
            if ui.button("Make it look scanned").on_hover_text("A copy whose pages are slightly turned, grainy pictures").clicked() {
                if let Some(d) = doc(app) {
                    new_tab(app, glyphbind_core::edittools::scanner_effect(&d, 150.0, 7), "Scanned look");
                }
            }
        });
    });
}

/// Fill & Sign: unlock read-only fields.
pub fn forms(ui: &mut Ui, app: &mut GlyphbindApp) {
    if !app.fields.is_empty() && ui.button("🔓 Unlock read-only fields").clicked() {
        app.edit(|d| glyphbind_core::edittools::unlock_fields(d).map(|n| format!("Unlocked {n} field(s)")));
    }
}

/// Optimize: Acrobat's discard options.
pub fn optimize(ui: &mut Ui, app: &mut GlyphbindApp) {
    if ui.button("Discard thumbnails, object data and hidden pictures").on_hover_text("Embedded page thumbnails, alternate images, application data (e.g. Illustrator), pictures hidden under others").clicked() {
        app.edit(|d| {
            let r = glyphbind_core::acrotools::discard_extras(d);
            let n = glyphbind_core::acrotools::remove_covered_images(d)?;
            Ok(format!("Discarded {} thumbnail(s), {} alternate image(s), {} object data, {} hidden picture(s)", r.thumbnails, r.alternate_images, r.object_data, n))
        });
    }
}

/// Export: CBZ, EPUB, video, photos from a scan.
pub fn export(ui: &mut Ui, app: &mut GlyphbindApp) {
    crate::ui::row(ui, |ui| {
        for (label, ext) in [("CBZ comic…", "cbz"), ("EPUB e-book…", "epub"), ("Slide-show video…", "avi")] {
            if ui.button(label).clicked() {
                let Some(d) = doc(app) else { return };
                let Some(path) = crate::dialog::FileDialog::new().add_filter(ext, &[ext]).set_file_name(format!("{}.{ext}", crate::actions::stem(app))).save_file() else { return };
                let pages: Vec<u32> = (1..=d.get_pages().len() as u32).collect();
                let title = crate::actions::stem(app);
                let what = label.trim_end_matches('…');
                app.spawn_job(ui.ctx(), &format!("Making the {what}"), move || {
                    let bytes = match ext {
                        "epub" => glyphbind_core::convertin::pdf_to_epub(&d, &title),
                        _ => glyphbind_core::render::RenderSnapshot::from_document(&d).and_then(|s| if ext == "cbz" { glyphbind_core::convertin::pdf_to_cbz(&s, &pages, 150.0) } else { glyphbind_core::convertin::pdf_to_video(&s, &pages, 5, 1080) }),
                    };
                    crate::state::JobResult::Status(match bytes.map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => format!("⚠ {e}"),
                    })
                });
            }
        }
    });
    if ui.button("Photos on this page as pictures…").on_hover_text("For a scan of several photos at once: each photo saved separately").clicked() {
        if let (Some(d), Some(dir)) = (doc(app), crate::dialog::FileDialog::new().set_title("Folder for the photos").pick_folder()) {
            let page = app.selected_page;
            app.status_message = match glyphbind_core::render::RenderSnapshot::from_document(&d).and_then(|s| glyphbind_core::edittools::extract_photos(&s, page, 300.0)) {
                Ok(p) if p.is_empty() => "No separate photos found on this page".into(),
                Ok(p) => match p.iter().enumerate().try_for_each(|(i, png)| std::fs::write(dir.join(format!("photo{:02}.png", i + 1)), png)) {
                    Ok(()) => format!("Saved {} photo(s) to {}", p.len(), dir.display()),
                    Err(e) => format!("⚠ Could not save the photos: {e}"),
                },
                Err(e) => format!("⚠ {e}"),
            };
        }
    }
}

/// Certificates: document timestamp, signing with a Windows-store ID.
pub fn certificates(ui: &mut Ui, app: &mut GlyphbindApp) {
    ui.add_space(6.0);
    ui.label(RichText::new("Document timestamp").strong());
    crate::ui::row(ui, |ui| {
        ui.add(egui::TextEdit::singleline(&mut app.tsa_url).desired_width(200.0));
        let saved = app.session.as_ref().and_then(|s| s.path.clone()).filter(|_| !app.is_dirty());
        if ui.add_enabled(saved.is_some(), egui::Button::new("Timestamp…")).on_hover_text("Proves the file existed, unchanged, at this time (RFC 3161), without signing it").on_disabled_hover_text("Save the file first").clicked() {
            if let Some(src) = saved {
                if let Some(out) = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{}_timestamped.pdf", crate::actions::stem(app))).save_file() {
                    let r = std::fs::read(&src).map_err(|e| e.to_string()).and_then(|f| glyphbind_core::sign::timestamp_document(&f, &app.tsa_url).map_err(|e| e.to_string())).and_then(|b| glyphbind_core::write_file(&out, &b).map_err(|e| e.to_string()));
                    match r {
                        Ok(()) => app.open_path(out),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
            }
        }
    });
    if !cfg!(windows) {
        return;
    }
    ui.label(RichText::new("Digital IDs in Windows (store, smart card)").strong());
    if app.store_ids.is_none() && ui.button("Show them").clicked() {
        app.store_ids = Some(glyphbind_core::winstore::list_store_ids().unwrap_or_default());
    }
    let ids = app.store_ids.clone().unwrap_or_default();
    let saved = app.session.as_ref().and_then(|s| s.path.clone()).filter(|_| !app.is_dirty());
    for id in ids {
        crate::ui::row(ui, |ui| {
            ui.label(format!("{}  ({}, expires {})", id.name, id.issuer, id.expires.split('T').next().unwrap_or("")));
            if ui.add_enabled(saved.is_some(), egui::Button::new("Sign…")).on_hover_text("Windows asks for the PIN if the card needs one").on_disabled_hover_text("Save the file first").clicked() {
                if let (Some(src), Some(out)) = (saved.clone(), crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{}_signed.pdf", crate::actions::stem(app))).save_file()) {
                    let opts = glyphbind_core::sign::SignOptions { field: None, page: app.selected_page, rect: None, reason: String::new(), location: String::new(), certify: None };
                    let r = glyphbind_core::sign::DigitalId::from_windows_store(&id.der, false)
                        .and_then(|d| std::fs::read(&src).map_err(Into::into).and_then(|f| glyphbind_core::sign::sign_incremental(&f, &d, &opts, None)))
                        .map_err(|e| e.to_string())
                        .and_then(|b| glyphbind_core::write_file(&out, &b).map_err(|e| e.to_string()));
                    match r {
                        Ok(()) => app.open_path(out),
                        Err(e) => app.status_message = format!("⚠ {e}"),
                    }
                }
            }
        });
    }
}

/// Print production: PDF/A check and the flattener preview.
pub fn production(ui: &mut Ui, app: &mut GlyphbindApp) {
    crate::ui::row(ui, |ui| {
        if ui.button("Check PDF/A-2b").clicked() {
            if let Some(s) = &app.session {
                let p = glyphbind_core::standards::check_pdfa(&s.document);
                app.status_message = if p.is_empty() { "Passes the PDF/A-2b checks".into() } else { format!("⚠ PDF/A-2b: {}", p.join("; ")) };
            }
        }
        ui.checkbox(&mut app.show_transparency, "Flattener preview").on_hover_text("Outlines transparent pictures in red; a red frame means other transparency on the page");
    });
}

/// Batch: a watched folder.
pub fn batch(ui: &mut Ui, app: &mut GlyphbindApp) {
    ui.add_space(6.0);
    if cfg!(mobile) {
        return; // phones let no app read a folder
    }
    ui.label(RichText::new("Watched folder").strong());
    match &app.watching {
        Some((folder, out, stop)) => {
            ui.label(format!("Watching {} → {}", folder.display(), out.display()));
            if ui.button("Stop watching").clicked() {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                app.watching = None;
            }
        }
        None => {
            if ui.add_enabled(!app.batch_steps.is_empty(), egui::Button::new("Watch a folder with these steps…")).on_hover_text("Every PDF that lands in the folder is processed into another folder, until you stop").on_disabled_hover_text("Add steps first").clicked() {
                let input = crate::dialog::FileDialog::new().set_title("Folder to watch").pick_folder();
                let output = input.as_ref().and_then(|_| crate::dialog::FileDialog::new().set_title("Folder for the results").pick_folder());
                if let (Some(folder), Some(out)) = (input, output) {
                    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let (f, o, s, steps) = (folder.clone(), out.clone(), stop.clone(), app.batch_steps.clone());
                    std::thread::spawn(move || {
                        let mut w = glyphbind_core::batch::Watch::default();
                        while !s.load(std::sync::atomic::Ordering::Relaxed) {
                            w.scan(&f, &steps, &o);
                            std::thread::sleep(std::time::Duration::from_secs(3));
                        }
                    });
                    app.watching = Some((folder, out, stop));
                }
            }
        }
    }
}

/// View → Split view: a second view of the document beside the first, at its own page.
pub fn split_view(ctx: &egui::Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    let Some(mut page) = app.split_page else { return };
    if super::compact(ctx) {
        return;
    }
    let total = app.page_count().max(1);
    // Following: the second view keeps its distance from the main view's page.
    if let Some(off) = app.split_follow {
        page = (app.selected_page as i64 + off).clamp(1, total as i64) as u32;
    }
    let mut close = false;
    let max_w = (root.ctx().content_rect().width() * 0.5).max(300.0);
    egui::Panel::right("split_view").resizable(true).default_size(420.0).max_size(max_w).show(root, |ui| {
        crate::ui::row(ui, |ui| {
            ui.label(RichText::new("Second view").strong());
            if crate::ui::small(ui, "◀").clicked() && page > 1 {
                page -= 1;
            }
            ui.add(egui::DragValue::new(&mut page).range(1..=total).prefix("page "));
            if crate::ui::small(ui, "▶").clicked() && page < total {
                page += 1;
            }
            let mut follow = app.split_follow.is_some();
            if ui.checkbox(&mut follow, "Follow").on_hover_text("Keep this many pages from the main view as you read (synced); off = stays put").changed() {
                app.split_follow = follow.then_some(page as i64 - app.selected_page as i64);
            }
            if crate::ui::small(ui, "✖").on_hover_text("Close the split view").clicked() {
                close = true;
            }
        });
        let w = ui.available_width();
        if let Some(snap) = app.render.clone() {
            let ppp = ctx.pixels_per_point();
            // Rendered at the panel's width (the renderer caches per page).
            let px = (w * ppp / 612.0).clamp(0.5, 4.0);
            // (Each page from its own top.)
            egui::ScrollArea::vertical().id_salt(("split", page)).show(ui, |ui| match app.split_strip.get(&snap, page, px) {
                Some(t) => {
                    let s = t.resolution_vec2();
                    ui.image((t.id(), egui::vec2(w, w * s.y / s.x.max(1.0))));
                }
                None => {
                    ui.spinner();
                }
            });
        }
    });
    app.split_page = if close { None } else { Some(page.clamp(1, total)) };
}

/// File menu: printing odd / even pages, in grayscale, or an area.
pub fn print_menu(ui: &mut Ui, app: &mut GlyphbindApp) {
    ui.menu_button("🖶  Print with options", |ui| {
        let Some(d) = doc(app) else { return };
        let n = d.get_pages().len() as u32;
        for (label, odd) in [("Odd pages only", true), ("Even pages only", false)] {
            if ui.button(label).clicked() {
                ui.close();
                let pages: Vec<u32> = (1..=n).filter(|p| (p % 2 == 1) == odd).collect();
                match glyphbind_core::pages::extract_pages(&d, &pages) {
                    Ok(x) => crate::actions::print_document(app, x, label),
                    Err(e) => app.status_message = format!("⚠ {e}"),
                }
            }
        }
        if ui.button("In grayscale").clicked() {
            ui.close();
            let mut g = d.clone();
            match glyphbind_core::colour::convert_to_grayscale(&mut g) {
                Ok(_) => crate::actions::print_document(app, g, "grayscale"),
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
        }
        if ui.button("An area (drag over it)").clicked() {
            ui.close();
            app.click_tool = crate::state::ClickTool::PrintArea;
        }
    });
}

/// File menu: other files to PDF, repair, rename from the title.
pub fn file_menu(ui: &mut Ui, app: &mut GlyphbindApp) {
    if ui.button("📄  Create PDF from Markdown, SVG, e-mail, EPUB or CBZ…").clicked() {
        ui.close();
        pick(app, "File to convert", &["md", "markdown", "svg", "eml", "epub", "cbz", "html", "htm"], |app, input| {
            let out = std::env::temp_dir().join(format!("glyphbind-convert-{}.pdf", std::process::id()));
            match glyphbind_core::convertin::file_to_pdf(&input, &out).and_then(|_| lopdf::Document::load(&out).map_err(Into::into)) {
                Ok(d) => new_tab(app, Ok(d), "Converted"),
                Err(e) => app.status_message = format!("⚠ {e}"),
            }
            let _ = std::fs::remove_file(&out);
        });
    }
    if ui.button("🔧  Open and repair a damaged PDF…").clicked() {
        ui.close();
        pick(app, "Damaged PDF", &["pdf"], |app, input| match std::fs::read(&input).map_err(Into::into).and_then(|b| glyphbind_core::edittools::repair(&b)) {
            Ok((d, false)) => new_tab(app, Ok(d), "It was readable"),
            Ok((d, true)) => {
                let note = format!("⚠ {} {}.", crate::actions::display_name(&input), glyphbind_core::edittools::repair_note(&d));
                new_tab(app, Ok(d), "Repaired");
                app.status_message = note;
            }
            Err(e) => app.status_message = format!("⚠ {e}"),
        });
    }
    let path = app.session.as_ref().and_then(|s| s.path.clone());
    if ui.add_enabled(path.is_some() && !app.is_dirty(), egui::Button::new("🏷  Rename the file from its title")).on_disabled_hover_text("Save the file first").clicked() {
        ui.close();
        if let Some(s) = app.session.as_ref() {
            match glyphbind_core::edittools::suggested_name(&s.document) {
                Some(n) => crate::actions::rename_current(app, &format!("{n}.pdf")),
                None => app.status_message = "⚠ No title found on the first page".into(),
            }
        }
    }
}

/// Comment panel: summaries and XFDF.
pub fn comments(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::review::{self, GroupBy};
    ui.add_space(4.0);
    crate::ui::row(ui, |ui| {
        ui.label("Summary as Markdown, by");
        for (g, label) in [(GroupBy::Page, "page"), (GroupBy::Author, "author"), (GroupBy::Colour, "colour")] {
            if crate::ui::small(ui, label).clicked() {
                if let Some(d) = doc(app) {
                    let title = crate::actions::stem(app);
                    if let Some(path) = crate::dialog::FileDialog::new().add_filter("Markdown", &["md"]).set_file_name(format!("{title}_comments.md")).save_file() {
                        let file = app.session.as_ref().and_then(|s| s.path.clone()).filter(|_| app.md_links);
                        app.status_message = match std::fs::write(&path, review::comments_markdown_linked(&d, &title, g, file.as_deref())) {
                            Ok(()) => format!("Saved {}", path.display()),
                            Err(e) => format!("⚠ {e}"),
                        };
                    }
                }
            }
        }
    });
    ui.checkbox(&mut app.md_links, "Links back to the pages (Obsidian, Markdown notes)").on_hover_text("Each comment gets a glyphbind:// link that opens this PDF at its page. Save the PDF first so the link knows where it is.");
    crate::ui::row(ui, |ui| {
        if ui.button("Export comments (XFDF)…").on_hover_text("For Acrobat, PDF-XChange and other readers").clicked() {
            if let Some(d) = doc(app) {
                let name = format!("{}.pdf", crate::actions::stem(app));
                if let Some(path) = crate::dialog::FileDialog::new().add_filter("XFDF", &["xfdf"]).set_file_name(format!("{}_comments.xfdf", crate::actions::stem(app))).save_file() {
                    app.status_message = match std::fs::write(&path, review::export_comments_xfdf(&d, &name)) {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => format!("⚠ {e}"),
                    };
                }
            }
        }
        if ui.button("Import comments (XFDF)…").clicked() {
            pick(app, "XFDF comments", &["xfdf", "xml"], |app, path| match std::fs::read_to_string(&path) {
                Ok(x) => app.edit(|d| review::import_comments_xfdf(d, &x).map(|(a, s)| if s > 0 { format!("Imported {a} comment(s); {s} not imported (replies or kinds Glyphbind does not draw)") } else { format!("Imported {a} comment(s)") })),
                Err(e) => app.status_message = format!("⚠ {e}"),
            });
        }
    });
}

/// Export panel: the tables on this page as Markdown or LaTeX.
pub fn tables(ui: &mut Ui, app: &mut GlyphbindApp) {
    crate::ui::row(ui, |ui| {
        ui.label(format!("Tables on page {}:", app.selected_page));
        for (label, latex) in [("Copy as Markdown", false), ("Copy as LaTeX (booktabs)", true)] {
            if crate::ui::small(ui, label).clicked() {
                if let Some(d) = doc(app) {
                    let t: Vec<_> = glyphbind_core::tables::find_tables(&d, &[app.selected_page], false).iter().map(|t| t.grid()).collect();
                    if t.is_empty() {
                        app.status_message = "No table found on this page".into();
                    } else {
                        let out: Vec<String> = t.iter().map(|t| if latex { glyphbind_core::review::table_latex(t) } else { glyphbind_core::review::table_markdown(t) }).collect();
                        ui.ctx().copy_text(out.join("\n"));
                        app.status_message = format!("Copied {} table(s)", t.len());
                    }
                }
            }
        }
    });
}

/// Redact panel: plugin pattern packs and the audit report.
pub fn redact(ui: &mut Ui, app: &mut GlyphbindApp) {
    let dir = glyphbind_core::plugins::plugins_dir();
    let (pats, broken) = glyphbind_core::plugins::patterns(&dir);
    if !pats.is_empty() {
        ui.label(RichText::new("Your patterns (plugins)").strong());
        for p in pats {
            crate::ui::row(ui, |ui| {
                ui.label(format!("{} ({})", p.label, p.pack));
                if crate::ui::small(ui, "Mark all").clicked() {
                    if let Some(d) = doc(app) {
                        match glyphbind_core::patterns::find_custom(&d, &p.regex) {
                            Ok(hits) => {
                                let n = hits.len();
                                app.redaction_marks.extend(hits.into_iter().flat_map(|h| h.rects.into_iter().map(move |r| (h.page, [r[0] - 0.5, r[1] - 0.5, r[2] + 0.5, r[3] + 0.5]))));
                                app.status_message = format!("{n} match(es) of {} marked", p.label);
                            }
                            Err(e) => app.status_message = format!("⚠ {e}"),
                        }
                    }
                }
            });
        }
    }
    for b in broken {
        ui.label(RichText::new(format!("⚠ {b}")).small());
    }
    if !app.redaction_log.is_empty() && ui.button("Save the redaction audit report…").on_hover_text("One page listing every redacted page, the number of areas, the label, when and by whom").clicked() {
        app.named(save_redaction_report);
    }
}

fn save_redaction_report(app: &mut GlyphbindApp) {
    let title = crate::actions::stem(app);
    let when = glyphbind_core::sign::now_text();
    let r = glyphbind_core::review::redaction_report(&format!("{title}.pdf"), &app.author, &when, &app.redaction_log);
    if let Some(path) = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{title}_redaction_report.pdf")).save_file() {
        app.status_message = match r.and_then(|mut d| d.save(&path).map(|_| ()).map_err(Into::into)) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("⚠ {e}"),
        };
    }
}

/// Export panel: exporter plugins (`exportDoc`).
pub fn plugin_exports(ui: &mut Ui, app: &mut GlyphbindApp) {
    let dir = glyphbind_core::plugins::plugins_dir();
    for (name, src) in glyphbind_core::plugins::scripts_with(&dir, "exportDoc") {
        if ui.button(format!("Export with {name}…")).on_hover_text("Your exporter plugin").clicked() {
            let Some(d) = doc(app) else { return };
            match glyphbind_core::plugins::run_export(&src, &d) {
                Ok((ext, text)) => {
                    if let Some(path) = crate::dialog::FileDialog::new().add_filter(&ext, &[ext.as_str()]).set_file_name(format!("{}.{ext}", crate::actions::stem(app))).save_file() {
                        app.status_message = match std::fs::write(&path, text) {
                            Ok(()) => format!("Saved {}", path.display()),
                            Err(e) => format!("⚠ {e}"),
                        };
                    }
                }
                Err(e) => app.status_message = format!("⚠ {name}: {e}"),
            }
        }
    }
}

/// Inspect / Production: plugin check scripts.
pub fn plugin_checks(ui: &mut Ui, app: &mut GlyphbindApp) {
    let dir = glyphbind_core::plugins::plugins_dir();
    for (name, src) in glyphbind_core::plugins::scripts_with(&dir, "metadata") {
        if ui.button(format!("Set properties with {name}")).on_hover_text("Your metadata plugin fills in title, author, subject, keywords").clicked() {
            app.edit(|d| glyphbind_core::plugins::run_metadata(&src, d).map(|f| format!("{name} set: {}", f.join(", "))));
        }
    }
    crate::ui::row(ui, |ui| {
        if ui.button("Run plugin checks").on_hover_text("Your own check rules (*.js) from the plugin folder").clicked() {
            if let Some(d) = doc(app) {
                let r = glyphbind_core::plugins::run_checks(&glyphbind_core::plugins::plugins_dir(), &d);
                let mut out = Vec::new();
                for (name, res) in r {
                    match res {
                        Ok(p) if p.is_empty() => out.push(format!("{name}: no problems")),
                        Ok(p) => out.push(format!("{name}: {}", p.join("; "))),
                        Err(e) => out.push(format!("{name}: ✖ {e}")),
                    }
                }
                app.status_message = if out.is_empty() { "No check scripts in the plugin folder".into() } else { out.join(" | ") };
            }
        }
        if ui.button("Open plugin folder").clicked() {
            let dir = glyphbind_core::plugins::plugins_dir();
            let _ = glyphbind_core::plugins::write_examples(&dir);
            let _ = crate::actions::open_external(&dir);
        }
    });
}

fn signatures_dir() -> std::path::PathBuf {
    crate::actions::settings_dir().join("signatures")
}

/// Fill & Sign: saved signatures and initials, from a drawing or a photo.
pub fn signature_vault(ui: &mut Ui, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new(RichText::new("My signatures and initials").strong()).id_salt("sig_vault").show(ui, |ui| {
        let dir = signatures_dir();
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect()).unwrap_or_default();
        files.sort();
        let mut remove = None;
        for f in &files {
            let name = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            crate::ui::row(ui, |ui| {
                if ui.button(format!("✏ {name}")).on_hover_text("Click, then click on the page to place it").clicked() {
                    if let Ok(data) = std::fs::read(f) {
                        app.stamp_image = Some((name.clone(), data));
                        app.click_tool = crate::state::ClickTool::ImageStamp;
                    }
                }
                if crate::ui::small(ui, "🗑").clicked() {
                    remove = Some(f.clone());
                }
            });
        }
        if let Some(f) = remove {
            let _ = std::fs::remove_file(f);
        }
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.vault_name).hint_text("Name, e.g. Signature or Initials").desired_width(160.0));
        });
        if ui.button("From a photo of it on paper…").on_hover_text("The paper is removed; only the ink is kept").clicked() {
            let dir = dir.clone();
            pick(app, "Photo of your signature", &["jpg", "jpeg", "png"], move |app, p| {
                let name = if app.vault_name.trim().is_empty() { "Signature".to_string() } else { app.vault_name.trim().to_string() };
                app.status_message = match std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| glyphbind_core::review::signature_from_photo(&b).map_err(|e| e.to_string())).and_then(|png| std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("{name}.png")), png)).map_err(|e| e.to_string())) {
                    Ok(()) => format!("Saved \"{name}\""),
                    Err(e) => format!("⚠ {e}"),
                };
            });
        }
        // Draw one: a small pad.
        ui.label(RichText::new("Or draw it here:").small());
        let (resp, painter) = ui.allocate_painter(egui::vec2(ui.available_width().min(320.0), 90.0), egui::Sense::drag());
        let r = resp.rect;
        painter.rect_filled(r, 4.0, egui::Color32::WHITE);
        painter.rect_stroke(r, 4.0, egui::Stroke::new(1.0_f32, egui::Color32::GRAY), egui::StrokeKind::Middle);
        if resp.drag_started() {
            app.vault_strokes.push(Vec::new());
        }
        if let (true, Some(p), Some(s)) = (resp.dragged(), resp.interact_pointer_pos(), app.vault_strokes.last_mut()) {
            s.push(((p.x - r.left()) / r.width(), (p.y - r.top()) / r.height()));
        }
        for s in &app.vault_strokes {
            let pts: Vec<egui::Pos2> = s.iter().map(|(x, y)| egui::pos2(r.left() + x * r.width(), r.top() + y * r.height())).collect();
            painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(12, 26, 110))));
        }
        crate::ui::row(ui, |ui| {
            if ui.button("Save drawing").clicked() && !app.vault_strokes.is_empty() {
                let name = if app.vault_name.trim().is_empty() { "Signature".to_string() } else { app.vault_name.trim().to_string() };
                let png = draw_png(&app.vault_strokes, 960, 270);
                app.status_message = match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("{name}.png")), png)) {
                    Ok(()) => format!("Saved \"{name}\""),
                    Err(e) => format!("⚠ {e}"),
                };
                app.vault_strokes.clear();
            }
            if ui.button("Clear").clicked() {
                app.vault_strokes.clear();
            }
        });
    });
}

/// Strokes (fractions of the pad) as a transparent PNG with dark-blue ink, cropped.
fn draw_png(strokes: &[Vec<(f32, f32)>], w: u32, h: u32) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    let mut dot = |x: f32, y: f32| {
        for dy in -3i32..=3 {
            for dx in -3i32..=3 {
                if dx * dx + dy * dy <= 9 {
                    let (px, py) = (x as i32 + dx, y as i32 + dy);
                    if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                        img.put_pixel(px as u32, py as u32, image::Rgba([12, 26, 110, 255]));
                    }
                }
            }
        }
    };
    for s in strokes {
        for seg in s.windows(2) {
            let (a, b) = ((seg[0].0 * w as f32, seg[0].1 * h as f32), (seg[1].0 * w as f32, seg[1].1 * h as f32));
            let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) as usize).max(1);
            for i in 0..=n {
                let t = i as f32 / n as f32;
                dot(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
        }
    }
    // Crop to the ink.
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 0 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    let img = if x1 > x0 && y1 > y0 { image::imageops::crop_imm(&img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image() } else { img };
    let mut png = Vec::new();
    let _ = img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
    png
}

/// Measure panel: a small histogram of the values.
pub fn histogram(ui: &mut Ui, values: &[f64], unit: &str) {
    if values.len() < 3 {
        return;
    }
    let bins = ((values.len() as f64).sqrt().ceil() as usize).clamp(4, 20);
    let (edges, counts, width) = glyphbind_core::review::histogram(values, bins);
    let max = counts.iter().copied().max().unwrap_or(1).max(1) as f32;
    let (resp, painter) = ui.allocate_painter(egui::vec2(ui.available_width().min(300.0), 60.0), egui::Sense::hover());
    let r = resp.rect;
    let bw = r.width() / bins as f32;
    for (i, c) in counts.iter().enumerate() {
        let hgt = *c as f32 / max * (r.height() - 12.0);
        let bar = egui::Rect::from_min_max(egui::pos2(r.left() + i as f32 * bw + 1.0, r.bottom() - 12.0 - hgt), egui::pos2(r.left() + (i + 1) as f32 * bw - 1.0, r.bottom() - 12.0));
        painter.rect_filled(bar, 1.0, egui::Color32::from_rgb(79, 70, 229));
    }
    let f = |v: f64| if v.abs() >= 100.0 { format!("{v:.0}") } else { format!("{v:.2}") };
    painter.text(r.left_bottom(), egui::Align2::LEFT_BOTTOM, f(edges[0]), egui::FontId::proportional(9.0), egui::Color32::GRAY);
    painter.text(r.right_bottom(), egui::Align2::RIGHT_BOTTOM, format!("{} {unit}", f(edges[bins - 1] + width)), egui::FontId::proportional(9.0), egui::Color32::GRAY);
}


/// A before / after preview of an edit on the current page, without changing the document:
/// shown in a window with a wipe slider.
pub fn preview_button(ui: &mut Ui, app: &mut GlyphbindApp, what: &str, edit: impl FnOnce(&mut lopdf::Document) -> glyphbind_core::error::Result<()>) {
    if !crate::ui::small(ui, "👁 Preview").on_hover_text("Before and after on this page, nothing is changed yet").clicked() {
        return;
    }
    let Some(before) = doc(app) else { return };
    let page = app.selected_page;
    let mut after = before.clone();
    let r = edit(&mut after).and_then(|_| {
        let scale = 110.0 / 72.0;
        let a = glyphbind_core::render::RenderSnapshot::from_document(&before)?.render_page(page, scale)?;
        let b = glyphbind_core::render::RenderSnapshot::from_document(&after)?.render_page(page.min(after.get_pages().len() as u32), scale)?;
        Ok((a, b))
    });
    match r {
        Ok((a, b)) => {
            let tex = |name: &str, p: &glyphbind_core::render::RenderedPage| ui.ctx().load_texture(name, egui::ColorImage::from_rgba_premultiplied([p.width as usize, p.height as usize], &p.rgba), egui::TextureOptions::LINEAR);
            app.preview = Some((what.to_string(), tex("preview_before", &a), tex("preview_after", &b), 0.5));
        }
        Err(e) => app.status_message = format!("⚠ Preview: {e}"),
    }
}

/// The preview window: drag the slider to wipe between before (left) and after (right).
pub fn preview_window(ctx: &egui::Context, app: &mut GlyphbindApp) {
    let Some((what, before, after, mut split)) = app.preview.clone() else { return };
    let mut open = true;
    egui::Window::new(format!("Preview: {what}")).open(&mut open).resizable(true).default_width(520.0).show(ctx, |ui| {
        ui.add(egui::Slider::new(&mut split, 0.0..=1.0).show_value(false).text("before ← → after"));
        let s = before.resolution_vec2();
        let w = ui.available_width().min(700.0);
        let size = egui::vec2(w, w * s.y / s.x.max(1.0));
        let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let cut = r.left() + r.width() * split;
        let uv = |a: f32, b: f32| egui::Rect::from_min_max(egui::pos2(a, 0.0), egui::pos2(b, 1.0));
        ui.painter().image(before.id(), egui::Rect::from_min_max(r.min, egui::pos2(cut, r.bottom())), uv(0.0, split), egui::Color32::WHITE);
        ui.painter().image(after.id(), egui::Rect::from_min_max(egui::pos2(cut, r.top()), r.max), uv(split, 1.0), egui::Color32::WHITE);
        ui.painter().line_segment([egui::pos2(cut, r.top()), egui::pos2(cut, r.bottom())], egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(220, 38, 38)));
    });
    app.preview = if open { Some((what, before, after, split)) } else { None };
}


/// File menu: reading sessions (the open tabs, where each was left, under a name).
pub fn sessions_menu(ui: &mut Ui, app: &mut GlyphbindApp) {
    ui.menu_button("📁  Reading sessions", |ui| {
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.session_name).hint_text("e.g. Thesis ch. 3").desired_width(150.0));
            let tabs = app.session_snapshot();
            if ui.add_enabled(!tabs.is_empty() && !app.session_name.trim().is_empty(), egui::Button::new("Save open tabs")).on_disabled_hover_text("Open and save some files, and name the session").clicked() {
                let name = app.session_name.trim().to_string();
                app.settings.sessions.retain(|(n, _)| *n != name);
                app.settings.sessions.push((name.clone(), tabs.clone()));
                app.settings.save();
                app.status_message = format!("Saved session \"{name}\" ({} file(s))", tabs.len());
                app.session_name.clear();
                ui.close();
            }
        });
        let list = app.settings.sessions.clone();
        if !list.is_empty() {
            ui.separator();
        }
        let mut remove = None;
        for (name, tabs) in list {
            crate::ui::row(ui, |ui| {
                if ui.button(format!("{name}  ({} file(s))", tabs.len())).on_hover_text(tabs.iter().map(|t| format!("{} — p. {}", t.path.display(), t.page)).collect::<Vec<_>>().join("
")).clicked() {
                    let missing = app.restore_session(&tabs);
                    app.status_message = if missing.is_empty() { format!("Opened session \"{name}\"") } else { format!("⚠ Opened \"{name}\"; not found: {}", missing.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")) };
                    ui.close();
                }
                if crate::ui::small(ui, "🗑").clicked() {
                    remove = Some(name.clone());
                }
            });
        }
        if let Some(n) = remove {
            app.settings.sessions.retain(|(x, _)| *x != n);
            app.settings.save();
        }
    });
}


/// Equation to LaTeX: the next box dragged on the page goes to the local AI.
pub fn start_equation(app: &mut GlyphbindApp) {
    if app.session.is_none() {
        app.status_message = "Open a PDF first, then drag around an equation".into();
    } else if local_ai(app).is_none() {
        app.status_message = "Equation to LaTeX needs a local model: turn it on in Library → Local AI".into();
    } else {
        app.click_tool = crate::state::ClickTool::Equation;
        app.status_message = crate::state::ClickTool::Equation.prompt().into();
    }
}

/// The LaTeX of the last equation read, to edit and copy.
pub fn latex_window(ctx: &egui::Context, app: &mut GlyphbindApp) {
    let Some(mut text) = app.latex.clone() else { return };
    let mut open = true;
    egui::Window::new("Equation as LaTeX").open(&mut open).default_width(460.0).show(ctx, |ui| {
        ui.label(RichText::new("Written by the local model: check it against the page.").small());
        ui.add(egui::TextEdit::multiline(&mut text).code_editor().desired_rows(3).desired_width(f32::INFINITY));
        crate::ui::row(ui, |ui| {
            if ui.button("📋 Copy").clicked() {
                ui.ctx().copy_text(text.clone());
                app.status_message = "Copied the LaTeX".into();
            }
            if ui.button("📋 Copy as display math").on_hover_text("Wrapped in \\[ … \\]").clicked() {
                ui.ctx().copy_text(format!("\\[ {text} \\]"));
                app.status_message = "Copied the LaTeX".into();
            }
            if ui.button("∑ Another equation").clicked() {
                start_equation(app);
            }
        });
    });
    app.latex = open.then_some(text);
}

pub fn local_ai(app: &GlyphbindApp) -> Option<glyphbind_core::ai::LocalAi> {
    let endpoint = app.settings.ai_endpoint.clone()?;
    Some(glyphbind_core::ai::LocalAi { endpoint, model: app.settings.ai_model.clone().unwrap_or_else(|| "llava".into()) })
}

/// Library panel: the optional local AI.
pub fn ai_panel(ui: &mut Ui, ctx: &egui::Context, app: &mut GlyphbindApp) {
    egui::CollapsingHeader::new(RichText::new("Local AI (optional)").strong()).id_salt("local_ai").show(ui, |ui| {
        ui.label(RichText::new("Uses a model server on this computer (e.g. Ollama); nothing is sent anywhere else.").small());
        let mut on = app.settings.ai_endpoint.is_some();
        if ui.checkbox(&mut on, "Use a local model").changed() {
            app.settings.ai_endpoint = on.then(|| "http://localhost:11434".to_string());
            app.settings.save();
        }
        if app.settings.ai_endpoint.is_some() {
            let mut ep = app.settings.ai_endpoint.clone().unwrap_or_default();
            let mut model = app.settings.ai_model.clone().unwrap_or_else(|| "llava".into());
            let mut changed = false;
            crate::ui::row(ui, |ui| {
                changed |= ui.add(egui::TextEdit::singleline(&mut ep).desired_width(170.0)).changed();
                changed |= ui.add(egui::TextEdit::singleline(&mut model).desired_width(90.0)).on_hover_text("A model that reads pictures (llava, llama3.2-vision) also drafts alt text").changed();
            });
            if changed {
                app.settings.ai_endpoint = Some(ep);
                app.settings.ai_model = Some(model);
                app.settings.save();
            }
        }
        let Some(ai) = local_ai(app) else { return };
        if !glyphbind_core::ai::is_local(&ai.endpoint) {
            ui.colored_label(egui::Color32::from_rgb(220, 38, 38), "Only an address on this computer (localhost) is used.");
            return;
        }
        if ui.button("Summarise this document").clicked() {
            if let Some(d) = doc(app) {
                let ai = ai.clone();
                app.spawn_job(ctx, "Summarising (local AI)", move || crate::state::JobResult::AiText(ai.summarise(&d).map_err(|e| e.to_string())));
            }
        }
        if ui.button("∑ Equation to LaTeX…").on_hover_text("Drag a box around an equation on the page; a model that reads pictures (llava, qwen2.5vl) writes it as LaTeX").clicked() {
            start_equation(app);
        }
        crate::ui::row(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.ai_question).hint_text("Ask your library").desired_width(200.0));
            if ui.button("Ask").on_hover_text("Searches your Library, then answers from the passages found, citing them").clicked() {
                let q = app.ai_question.trim().to_string();
                app.ai_sources = app.library.as_ref().map(|lib| lib.passages(&q, 8)).unwrap_or_default();
                let passages: Vec<(String, u32, String)> = app.ai_sources.iter().map(|p| (p.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), p.page, p.text.clone())).collect();
                let ai = ai.clone();
                app.spawn_job(ctx, "Asking (local AI)", move || crate::state::JobResult::AiText(ai.ask(&q, &passages).map_err(|e| e.to_string())));
            }
        });
        if let Some(t) = app.ai_answer.clone() {
            ui.separator();
            ui.add(egui::Label::new(t.clone()).wrap());
            // The passages the answer cites as [n]: click to open the page.
            let mut open = None;
            for (i, p) in app.ai_sources.iter().enumerate() {
                if ui.link(RichText::new(format!("[{}] {}, p. {}", i + 1, crate::actions::display_name(&p.path), p.page)).small()).on_hover_text(&p.text).clicked() {
                    open = Some((p.path.clone(), p.page));
                }
            }
            if let Some((path, page)) = open {
                crate::actions::open_recent(app, ctx, path.clone());
                if app.session.as_ref().and_then(|s| s.path.as_ref()) == Some(&path) {
                    app.select_page(page);
                }
            }
            crate::ui::row(ui, |ui| {
                if crate::ui::small(ui, "📋 Copy").clicked() {
                    ctx.copy_text(t);
                }
                if crate::ui::small(ui, "Clear").clicked() {
                    app.ai_answer = None;
                }
            });
        }
        super::compare::section(ui, ctx, app, ai);
    });
}

/// Inspect: alt text drafted by the local AI for this page's figures.
pub fn ai_alt_text(ui: &mut Ui, ctx: &egui::Context, app: &mut GlyphbindApp) {
    let Some(ai) = local_ai(app) else { return };
    if ui.button("Draft alt text for this page's figures (local AI)").on_hover_text("Figures with no alt text get a draft you can then edit in Tags").clicked() {
        if let Some(d) = doc(app) {
            let page = app.selected_page;
            app.spawn_job(ctx, "Drafting alt text (local AI)", move || crate::state::JobResult::AltDrafts(ai.draft_alt_texts(&d, page).map_err(|e| e.to_string())));
        }
    }
}
