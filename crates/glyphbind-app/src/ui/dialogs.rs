//! Modal dialogs: unsaved changes, password, shortcuts, about.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Align2, Context, RichText, Window};
use glyphbind_core::DocumentSession;

use super::primary;
use crate::actions;
use crate::state::GlyphbindApp;
use crate::theme;

fn modal(title: &str) -> Window<'_> {
    Window::new(title).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, -40.0]).fixed_size([360.0, 0.0])
}

fn dim(ctx: &Context) {
    let screen = ctx.content_rect();
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("dim"))).rect_filled(screen, 0.0, egui::Color32::from_black_alpha(90));
}

/// Whose name the comments carry, asked once, before the first one.
fn ask_name(ctx: &Context, app: &mut GlyphbindApp) {
    use crate::state::ClickTool as T;
    // Fill & Sign marks and signatures are no comments: nobody is asked for those.
    let comments = matches!(app.click_tool, T::Note | T::FreeText | T::Callout | T::Stamp | T::ImageStamp | T::Highlight | T::Underline | T::StrikeOut | T::Rectangle | T::Ellipse | T::Line | T::Arrow | T::Ink | T::Polygon | T::PolyLine | T::Cloud | T::Caret | T::AttachFile);
    // (On a phone a plain mark is one tap.)
    if comments && !(super::touch() && matches!(app.click_tool, T::Highlight | T::Underline | T::StrikeOut)) {
        app.named(|_| {});
    }
    let Some((mut name, then)) = app.name_ask.take() else { return };
    let mut chosen = None;
    let shown = egui::Modal::new(egui::Id::unique("ask_name")).show(ctx, |ui| {
        ui.set_width(320.0_f32.min(ctx.content_rect().width() - 48.0));
        ui.label(RichText::new("Your name for comments").heading().strong());
        ui.label("Others who open the PDF see it on your comments. You can change it later in the Comment tool.");
        ui.add_space(4.0);
        let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY).hint_text("Your name"));
        let opened = egui::Id::unique("ask_name_opened");
        if !ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<bool>(opened), true)) {
            field.request_focus();
            // An offered name is selected: typing replaces it.
            let mut state = egui::text_edit::TextEditState::load(ctx, field.id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(name.chars().count()))));
            state.store(ctx, field.id);
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(4.0);
        super::row(ui, |ui| {
            let ready = !name.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new("Use this name")).clicked() || enter && ready {
                chosen = Some(name.clone());
            }
            if ui.button("Leave out my name").on_hover_text("Your comments carry no name").clicked() {
                chosen = Some(String::new());
            }
        });
    });
    let gone = || ctx.data_mut(|d| d.insert_temp(egui::Id::unique("ask_name_opened"), false));
    match chosen {
        Some(name) => {
            gone();
            app.set_author(&name);
            app.settings.save();
            then(app);
        }
        // Closed without an answer: nothing is written, and the next comment asks again.
        None if shown.should_close() => {
            gone();
            if comments {
                app.click_tool = T::None;
            }
        }
        None => app.name_ask = Some((name, then)),
    }
}

pub fn show(ctx: &Context, app: &mut GlyphbindApp) {
    ask_name(ctx, app);
    if app.confirm_sig_save {
        let n = app.sig_status.len();
        Window::new("This file is signed").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(format!("Saving your changes into it breaks its {n} digital signature(s): readers will show them as invalid."));
            ui.label("Save a copy under a new name instead, and the signed original stays as it is.");
            ui.horizontal(|ui| {
                if ui.button("Save a copy…").clicked() {
                    app.confirm_sig_save = false;
                    crate::actions::save_as(app);
                }
                if ui.button("Save anyway").clicked() {
                    app.confirm_sig_save = false;
                    app.sig_save_confirmed = true;
                    crate::actions::save(app);
                    app.sig_save_confirmed = false;
                }
                if ui.button("Cancel").clicked() {
                    app.confirm_sig_save = false;
                }
            });
        });
    }
    if !app.recovery_offer.is_empty() && app.pending.is_none() {
        let mut act: Option<(usize, bool)> = None;
        dim(ctx);
        modal("Recover unsaved changes?").fixed_size([460.0, 0.0]).show(ctx, |ui| {
            ui.label("Glyphbind did not close normally last time. These unsaved changes were kept:");
            if let Some(e) = &app.recovery_error {
                ui.colored_label(theme::danger(ui), e);
            }
            ui.add_space(6.0);
            for (i, r) in app.recovery_offer.iter().enumerate() {
                let name = r.original.as_deref().map(actions::display_name).unwrap_or_else(|| "New document (never saved)".into());
                let mins = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()).saturating_sub(r.saved_at) / 60;
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 27.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Discard").on_hover_text("Delete the recovered copy").clicked() {
                        act = Some((i, false));
                    }
                    if ui.button("Recover").on_hover_text("Open it with the changes; nothing is overwritten until you save").clicked() {
                        act = Some((i, true));
                    }
                    ui.label(RichText::new(if mins < 120 { format!("{mins} min ago") } else { format!("{} h ago", mins / 60) }).small().color(theme::muted(app.dark)));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(name).strong()).truncate()).on_hover_text(r.original.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                    });
                });
            }
        });
        if let Some((i, recover)) = act {
            ctx.request_repaint(); // the list, or the reason, changes after it was drawn
            app.recovery_error = None;
            if recover {
                let r = app.recovery_offer[i].clone();
                match glyphbind_core::DocumentSession::open(&r.pdf) {
                    Ok(mut s) => {
                        s.path = r.original.clone();
                        s.dirty = true;
                        crate::recovery::adopt(&r, s.id);
                        app.open_session(s);
                        app.edits = 1; // so the next autosave refreshes the copy
                        app.status_message = if r.protected {
                            "Recovered the unsaved changes. ⚠ The password was not kept: set it again in Protect before you save.".into()
                        } else {
                            "Recovered the unsaved changes — save to keep them.".into()
                        };
                        app.recovery_offer.remove(i);
                    }
                    // The copy is the only one there is: keep it until the user discards it.
                    Err(_) => app.recovery_error = Some(format!("The copy of {} is damaged and cannot be opened. It is kept until you press Discard.", r.original.as_deref().map(actions::display_name).unwrap_or_else(|| "the new document".into()))),
                }
            } else {
                crate::recovery::discard(&app.recovery_offer.remove(i));
            }
        }
        return;
    }
    if let Some(action) = app.pending.clone() {
        dim(ctx);
        let mut close = false;
        modal("Unsaved changes").show(ctx, |ui| {
            ui.label(format!("Save the changes to {} first?", app.file_name()));
            ui.label(RichText::new("Changes you don't save are lost.").small().color(theme::muted(app.dark)));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").on_hover_text("Save").clicked() && actions::save(app) {
                    close = true;
                    actions::run(app, ctx, action.clone());
                }
                if ui.button("Don't save").on_hover_text("Don't save").clicked() {
                    close = true;
                    if let Some(s) = &mut app.session {
                        s.dirty = false;
                    }
                    actions::run(app, ctx, action.clone());
                }
                if ui.button("Cancel").on_hover_text("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if close {
            app.pending = None;
        }
    }

    if app.password_prompt.is_some() {
        dim(ctx);
        let mut done = None;
        modal("Password required").show(ctx, |ui| {
            let prompt = app.password_prompt.as_mut().unwrap();
            ui.label(format!("{} is protected. Enter its password to open it.", prompt.path.file_name().unwrap_or_default().to_string_lossy()));
            let resp = ui.add(egui::TextEdit::singleline(&mut prompt.password).password(true).desired_width(f32::INFINITY));
            resp.request_focus();
            if let Some(e) = &prompt.error {
                ui.colored_label(theme::danger(ui), e);
            }
            ui.horizontal(|ui| {
                if ui.button("Open").on_hover_text("Open").clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    done = Some(true);
                }
                if ui.button("Cancel").on_hover_text("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        match done {
            Some(true) => {
                let prompt = app.password_prompt.as_mut().unwrap();
                match DocumentSession::open_with_password(&prompt.path, &prompt.password) {
                    Ok(session) => {
                        let path = prompt.path.clone();
                        app.password_prompt = None;
                        app.open_session(session);
                        app.status_message = format!("Opened {} (decrypted; saving writes it without a password unless you protect it again)", crate::actions::display_name(&path));
                    }
                    Err(_) => prompt.error = Some("Wrong password.".into()),
                }
            }
            Some(false) => app.password_prompt = None,
            None => {}
        }
    }

    if let Some(path) = app.cert_locked.clone() {
        dim(ctx);
        let mut action = None;
        modal("Digital ID required").show(ctx, |ui| {
            ui.label(format!("{} is encrypted for specific people. Open it with the digital ID it was encrypted for.", path.file_name().unwrap_or_default().to_string_lossy()));
            if !app.cert_error.is_empty() {
                ui.colored_label(theme::danger(ui), &app.cert_error);
            }
            if let Some(id) = &app.digital_id {
                ui.label(RichText::new(format!("Your loaded ID: {}", id.name())).small());
            }
            ui.horizontal(|ui| {
                ui.label("ID password");
                ui.add(egui::TextEdit::singleline(&mut app.id_password).password(true).desired_width(160.0));
            });
            ui.horizontal(|ui| {
                if let Some(id) = &app.digital_id {
                    if ui.button(format!("Open with {}", id.name())).clicked() {
                        action = Some(1);
                    }
                }
                if ui.button("Choose a digital ID (.pfx)…").on_hover_text("Type its password above first").clicked() {
                    action = Some(2);
                }
                if ui.button("Cancel").clicked() {
                    action = Some(0);
                }
            });
        });
        match action {
            Some(0) => {
                app.cert_locked = None;
                app.cert_error.clear();
            }
            Some(1) => {
                if let Some(id) = app.digital_id.clone() {
                    app.open_with_id(path, &id);
                }
            }
            Some(2) => super::tools::load_digital_id(app, move |app, r| match r {
                Ok(()) => {
                    if let Some(id) = app.digital_id.clone() {
                        app.open_with_id(path, &id);
                    }
                }
                Err(e) => app.cert_error = e,
            }),
            _ => {}
        }
    }

    if let Some(checks) = app.doctor.clone() {
        let mut open = true;
        Window::new("Diagnostics").open(&mut open).collapsible(false).resizable(true).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            egui::Grid::new("doctor").num_columns(3).spacing([16.0, 4.0]).striped(true).show(ui, |ui| {
                for c in &checks {
                    ui.label(RichText::new(if c.ok { "✔" } else { "✖" }).color(if c.ok { egui::Color32::from_rgb(22, 163, 74) } else { egui::Color32::from_rgb(220, 38, 38) }));
                    ui.label(RichText::new(&c.name).strong()).on_hover_text(&c.used_for);
                    ui.add(egui::Label::new(&c.detail).wrap());
                    ui.end_row();
                }
            });
            if ui.button("📋 Copy report").clicked() {
                ui.ctx().copy_text(glyphbind_core::doctor::report(&checks));
            }
        });
        if !open {
            app.doctor = None;
        }
    }

    if app.show_shortcuts {
        let mut open = true;
        Window::new("Keyboard shortcuts").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            egui::Grid::new("keys").num_columns(2).spacing([24.0, 4.0]).striped(true).show(ui, |ui| {
                for (k, v) in [
                    ("Ctrl+O", "Open"),
                    ("Ctrl+N", "New blank PDF"),
                    ("Ctrl+S / Ctrl+Shift+S", "Save / Save as"),
                    ("Ctrl+W", "Close the tab"),
                    ("Ctrl+Tab / Ctrl+Shift+Tab", "Next / previous tab"),
                    ("Ctrl+C", "Copy the selected text"),
                    ("Right-click on a page", "All actions for the page and the selected text"),
                    ("F1", "User manual"),
                    ("Shift+F1", "Search the user manual"),
                    ("Ctrl+P", "Print"),
                    ("Ctrl+Z / Ctrl+Y", "Undo / Redo"),
                    ("Ctrl+F", "Find"),
                    ("F3 / Shift+F3", "Next / previous match"),
                    ("Ctrl++ / Ctrl+-", "Zoom in / out"),
                    ("Ctrl+wheel", "Zoom"),
                    ("Ctrl+0 / Ctrl+1", "Fit page / Actual size"),
                    ("← →", "Previous / next page"),
                    ("↑ ↓", "Scroll a little"),
                    ("PgUp PgDn", "Scroll by a screen (single page view: previous / next page)"),
                    ("Home / End", "First / last page"),
                    ("Ctrl+A", "Select all text of the page"),
                    ("Ctrl+A (Organize)", "Select all pages"),
                    ("Delete (Organize)", "Delete selected pages"),
                    ("Esc", "Cancel tool / clear selection"),
                ] {
                    ui.label(RichText::new(super::keys(k)).monospace());
                    ui.label(v);
                    ui.end_row();
                }
            });
        });
        app.show_shortcuts = open;
    }

    if app.show_words {
        let mut open = true;
        Window::new("Word count").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| word_count(ui, app));
        app.show_words = open && app.session.is_some();
    }

    if let Some(mut url) = app.web_url.take() {
        let mut keep = true;
        modal("Create PDF from a web page").show(ctx, |ui| {
            ui.label("Web address, or the path of an HTML file:");
            let resp = ui.add(egui::TextEdit::singleline(&mut url).desired_width(f32::INFINITY));
            resp.request_focus();
            ui.label(RichText::new("Uses Microsoft Edge or Google Chrome in the background.").small().color(theme::muted(app.dark)));
            ui.horizontal(|ui| {
                ui.label("Also capture linked pages:");
                ui.add(egui::DragValue::new(&mut app.web_levels).range(0..=3).suffix(" level(s)"));
                ui.checkbox(&mut app.web_same_site, "Same site only");
            });
            ui.horizontal(|ui| {
                if ui.button("Create").on_hover_text("Create").clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    keep = false;
                    actions::create_from_web(app, ctx, url.trim().to_string());
                }
                if ui.button("Cancel").on_hover_text("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if keep {
            app.web_url = Some(url);
        }
    }

    if app.show_about {
        let mut open = !ctx.input(|i| i.key_pressed(egui::Key::Escape));
        Window::new("About Glyphbind").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add(egui::Image::new(&theme::logo(ctx)).fit_to_exact_size(egui::vec2(64.0, 64.0)));
                ui.label(RichText::new("Glyphbind").heading().strong());
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.hyperlink_to("Kishan Tiwari", "https://kishangeo.github.io/");
                ui.label("kishantiwari@iitkgp.ac.in");
                ui.add_space(4.0);
                ui.label("Free and open source, MIT licence.");
                ui.label("Works offline: no account, no telemetry.");
                ui.hyperlink_to("glyphbind.vercel.app", "https://glyphbind.vercel.app/");
                ui.hyperlink_to("Privacy statement", "https://glyphbind.vercel.app/privacy");
                ui.add_space(4.0);
                ui.label(RichText::new("Pure-Rust PDF toolkit: lopdf + hayro + egui.").small().color(theme::muted(app.dark)));
            });
            ui.add_space(6.0);
            if primary(ui, app, "Close").clicked() {
                app.show_about = false;
            }
        });
        if !open {
            app.show_about = false;
        }
    }
}

/// Words and characters of the document, of the page shown and of the selected text.
fn word_count(ui: &mut egui::Ui, app: &GlyphbindApp) {
    use glyphbind_core::text::Counts;
    let Some(pages) = app.counted() else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Counting…");
        });
        return;
    };
    let all: Counts = pages.iter().copied().sum();
    let mut columns = vec![("Document".to_string(), all), (format!("Page {}", app.page_label(app.selected_page)), pages.get(app.selected_page as usize - 1).copied().unwrap_or_default())];
    columns.extend(app.text_selection.as_ref().map(|s| ("Selection".to_string(), s.counts())));
    egui::Grid::new("word_count").num_columns(columns.len() + 1).spacing([24.0, 6.0]).striped(true).show(ui, |ui| {
        let number = |ui: &mut egui::Ui, text: RichText| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(text));
        ui.label("");
        for (name, _) in &columns {
            number(ui, RichText::new(name).strong());
        }
        ui.end_row();
        let rows: [(&str, fn(&Counts) -> usize); 3] = [("Words", |c| c.words), ("Characters (no spaces)", |c| c.letters), ("Characters (with spaces)", |c| c.chars)];
        for (name, of) in rows {
            ui.label(name);
            for (_, c) in &columns {
                number(ui, RichText::new(super::grouped(of(c))));
            }
            ui.end_row();
        }
        // What journals ask for: the length without the references.
        if let Some(refs) = app.cites.as_ref().filter(|_| app.cites_serial == app.doc_serial) {
            let words = Counts::of(refs.entries.iter().map(|e| e.text.as_str())).words;
            ui.label("Words without the reference list");
            number(ui, RichText::new(super::grouped(all.words.saturating_sub(words))));
            ui.end_row();
        }
        ui.label("Pages");
        number(ui, RichText::new(super::grouped(pages.len())));
        ui.end_row();
    });
    ui.add_space(4.0);
    let note = if all.words == 0 { "No text yet: pages that are pictures are counted once their text is recognized (OCR)." } else { "All text on the pages, with captions, tables, headers and page numbers. Words are counted as in Word." };
    ui.set_max_width(ui.min_rect().width().max(280.0));
    ui.label(RichText::new(note).small().weak());
}
