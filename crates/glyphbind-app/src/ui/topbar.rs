//! Menu bar and quick-action toolbar. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Context, RichText, Ui};

use super::{zoom_by, ZOOM_STEP};
use crate::actions;
use crate::state::{ClickTool, GlyphbindApp, LeftTab, Pending, Tool, ViewMode};
use crate::theme;

fn item(ui: &mut Ui, enabled: bool, text: &str, shortcut: &str) -> bool {
    // (No keyboard to press them on a phone, where they only made the menus wider.)
    let b = egui::Button::new(text).shortcut_text(if super::touch() { "".into() } else { super::keys(shortcut) });
    let resp = ui.add_enabled(enabled, b);
    // Right-click a menu entry → "Add to toolbar".
    if let Some(cmd) = super::commands::by_menu_text(text) {
        super::commands::pin_menu(&resp, &cmd.id);
    }
    let clicked = resp.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A menu of the menu bar. On a phone the long ones scroll: their last commands lay below the
/// bottom of the screen.
fn menu(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    let compact = super::compact(ui.ctx());
    let room = ui.ctx().content_rect().height() - 130.0;
    ui.menu_button(name, |ui| {
        if compact {
            egui::ScrollArea::vertical().id_salt(name).max_height(room).show(ui, add);
        } else {
            add(ui);
        }
    });
}

/// Help → Office and printing: Glyphbind in Word, Excel, PowerPoint and LibreOffice, and as a
/// printer. Each job runs in the background: Windows may ask the user for consent meanwhile.
fn office_menu(ui: &mut Ui, app: &mut GlyphbindApp) {
    use glyphbind_core::officeaddin as addin;
    let (dll, oxt) = (addin::addin_dll(), addin::libreoffice_extension());
    if !cfg!(windows) && oxt.is_none() {
        return;
    }
    ui.menu_button("📄  Office and printing", |ui| {
        let mut job = |ui: &mut Ui, label: &'static str, what: Box<dyn FnOnce() -> Result<String, String> + Send>| {
            app.spawn_job(ui.ctx(), label, move || crate::state::JobResult::Status(what().unwrap_or_else(|e| format!("⚠ {e}"))));
            ui.close();
        };
        if let Some(dll) = dll {
            if ui.button("Add the Glyphbind tab to Word, Excel and PowerPoint").on_hover_text("Create PDFs from the ribbon and from File, with links and bookmarks. For your account only").clicked() {
                job(ui, "Adding the Glyphbind tab", Box::new(move || addin::add_to_office(&dll).map(|_| "Added the Glyphbind tab: close and reopen Word, Excel and PowerPoint to see it".into()).map_err(|e| e.to_string())));
            }
            if ui.button("Remove the Glyphbind tab").clicked() {
                job(ui, "Removing the Glyphbind tab", Box::new(|| addin::remove_from_office().map(|_| "Removed the Glyphbind tab from Word, Excel and PowerPoint".into()).map_err(|e| e.to_string())));
            }
            ui.separator();
        }
        if cfg!(windows) {
            if ui.button("Add the \"Glyphbind PDF\" printer…").on_hover_text("Print to it from any program to get a PDF. Windows asks for an administrator's consent").clicked() {
                job(ui, "Adding the Glyphbind PDF printer", Box::new(|| addin::set_printer(true).map(|_| "Added the printer \"Glyphbind PDF\": pick it in any program's Print window".into()).map_err(|e| e.to_string())));
            }
            if ui.button("Remove the \"Glyphbind PDF\" printer…").clicked() {
                job(ui, "Removing the Glyphbind PDF printer", Box::new(|| addin::set_printer(false).map(|_| "Removed the printer \"Glyphbind PDF\"".into()).map_err(|e| e.to_string())));
            }
        }
        if let Some(oxt) = oxt {
            ui.separator();
            if ui.button("Add the Glyphbind menu to LibreOffice…").on_hover_text("LibreOffice opens and asks whether to install the extension").clicked() {
                job(ui, "Opening LibreOffice", Box::new(move || crate::actions::open_external(&oxt).map(|_| "Confirm the extension in LibreOffice, then restart it".into()).map_err(|e| e.to_string())));
            }
        }
    });
}

fn menus(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    let has = app.session.is_some();
    menu(ui, "File", |ui| {
        if item(ui, true, "📄  New blank PDF", "Ctrl+N") {
            actions::request(app, ctx, Pending::New);
        }
        if item(ui, true, "📂  Open…", "Ctrl+O") {
            actions::request(app, ctx, Pending::Open);
        }
        ui.menu_button("🕘  Open recent", |ui| {
            let recent = app.settings.recent.clone();
            if recent.is_empty() {
                ui.label(RichText::new("No recent files yet").italics());
            }
            // The rest are in "Choose several…".
            for r in recent.into_iter().take(15) {
                if ui.button(actions::display_name(&r.path)).on_hover_text(format!("{}\nLast at page {}", r.path.display(), r.page)).clicked() {
                    ui.close();
                    actions::open_recent(app, ctx, r.path);
                }
            }
            if !app.settings.recent.is_empty() {
                ui.separator();
                if ui.button("☑  Choose several…").on_hover_text("Tick several recent files and open them together, each in its own tab").clicked() {
                    open_recent_window(ctx);
                    ui.close();
                }
                if ui.button("Clear list").on_hover_text("Forget all recent files").clicked() {
                    app.settings.recent.clear();
                    app.settings.save();
                    ui.close();
                }
            }
        });
        if item(ui, true, "🗐  Combine files…", "") {
            actions::request(app, ctx, Pending::Merge);
        }
        // Android has no Office, web browser engine, scanner driver, mail program or desktop
        // clipboard for these to use.
        let desktop = !cfg!(mobile);
        if desktop && item(ui, true, "📄  Create PDF from Office file…", "") {
            actions::create_from_office(app, ctx);
        }
        if item(ui, true, "📄  Create PDF from XPS file…", "") {
            actions::create_from_xps(app, ctx);
        }
        if desktop && item(ui, true, "🌐  Create PDF from web page…", "") {
            app.web_url = Some("https://".into());
        }
        if super::CAN_SCAN && item(ui, true, if cfg!(mobile) { "📷  Scan with the camera…" } else { "📠  Scan from scanner…" }, "") {
            actions::scan(app, ctx, false);
        }
        super::more::file_menu(ui, app);
        super::more::print_menu(ui, app);
        super::more::sessions_menu(ui, app);
        if desktop && item(ui, true, "📋  Create PDF from clipboard…", "") {
            actions::create_from_clipboard(app);
        }
        if item(ui, true, "🖼  Create PDF from images…", "") {
            if app.is_dirty() {
                app.status_message = "Save or close the current document first.".into();
            } else {
                actions::images_to_pdf(app);
            }
        }
        ui.separator();
        if item(ui, has, "💾  Save", "Ctrl+S") {
            actions::save(app);
        }
        if item(ui, has, "Save as…", "Ctrl+Shift+S") {
            actions::save_as(app);
        }
        ui.separator();
        if item(ui, has, "🖶  Print…", "Ctrl+P") {
            actions::print(app, ui.ctx());
        }
        #[cfg(target_os = "ios")]
        if item(ui, has, "📤  Share…", "") {
            actions::share(app);
        }
        if item(ui, true, "📁  Create PDF Portfolio…", "") {
            actions::create_portfolio(app);
        }
        if desktop && item(ui, has, "✉  Send by e-mail…", "") {
            actions::send_by_email(app, ui.ctx());
        }
        if item(ui, has, "📤  Export…", "") {
            app.tool = Tool::Export;
        }
        if item(ui, has, "🔒  Protect…", "") {
            app.tool = Tool::Protect;
        }
        if item(ui, has, "ℹ  Properties", "") {
            app.tool = Tool::Inspect;
        }
        ui.separator();
        if item(ui, has, "Close", "Ctrl+W") {
            actions::request(app, ctx, Pending::Close);
        }
        // (Apps on iPhone and iPad have no Exit.)
        if !cfg!(target_os = "ios") && item(ui, true, "Exit", "") {
            actions::request(app, ctx, Pending::Quit);
        }
    });
    menu(ui, "Edit", |ui| {
        let undo = app.undo.last().map(|(_, l)| format!("⟲  Undo {l}"));
        let redo = app.redo.last().map(|(_, l)| format!("⟳  Redo {l}"));
        if item(ui, undo.is_some(), undo.as_deref().unwrap_or("⟲  Undo"), "Ctrl+Z") {
            app.undo();
        }
        if item(ui, redo.is_some(), redo.as_deref().unwrap_or("⟳  Redo"), "Ctrl+Y") {
            app.redo();
        }
        ui.add_enabled_ui(!app.undo.is_empty() || !app.redo.is_empty(), |ui| {
            ui.menu_button("🕘  History", |ui| {
                // Newest at the top; click any step to go back (or forward) to just after it.
                let mut go = None;
                for (i, (_, l)) in app.redo.iter().enumerate() {
                    if ui.button(RichText::new(format!("⟳ {l}")).weak()).on_hover_text("Undone — click to redo up to here").clicked() {
                        go = Some(-(app.redo.len() as isize - i as isize));
                    }
                }
                ui.label(RichText::new("▶ now").strong());
                for (i, (_, l)) in app.undo.iter().enumerate().rev() {
                    if ui.button(l).on_hover_text("Click to undo back to before this edit").clicked() {
                        go = Some((app.undo.len() - i) as isize);
                    }
                }
                if let Some(n) = go {
                    app.travel(n);
                    ui.close();
                }
            });
        });
        ui.separator();
        if item(ui, has, "✓  Check spelling…", "F7") {
            app.tool = Tool::Comment;
            app.spell_open = true;
        }
        if item(ui, has, "🔢  Word count…", "") {
            app.show_words = true;
        }
        if item(ui, has, "🔍  Find…", "Ctrl+F") {
            app.left_tab = LeftTab::Search;
            app.show_left = true;
            app.focus_search = true;
        }
        if item(ui, has, "Select all pages", "") {
            app.selection = (1..=app.page_count()).collect();
            app.tool = Tool::Organize;
        }
        if item(ui, has, "Edit metadata…", "") {
            app.tool = Tool::Inspect;
        }
        ui.separator();
        if item(ui, has, "🔡  Select all text on the page", "Ctrl+A") {
            app.select_all_text(app.selected_page);
        }
        if item(ui, has, "🔡  Select text", "") {
            app.click_tool = ClickTool::SelectText;
        }
        if item(ui, has, "📏  Measure lengths and areas", "") {
            app.click_tool = ClickTool::Measure;
            app.tool = Tool::Measure;
        }
    });
    menu(ui, "View", |ui| {
        if item(ui, true, "⌨  Command palette…", "Ctrl+K") {
            app.palette = Some((String::new(), 0));
        }
        let offline = app.settings.offline;
        if ui
            .button(if offline { "✈  Offline mode ✔" } else { "✈  Offline mode" })
            .on_hover_text("No internet connections at all: reference lookups, timestamps, revocation checks, OCR language downloads and web pages are refused while this is on")
            .clicked()
        {
            app.settings.offline = !offline;
            glyphbind_core::net::set_offline(!offline);
            app.settings.save();
            app.status_message = if offline { "Offline mode off: online features work again.".into() } else { "Offline mode on: Glyphbind will not connect to the internet.".into() };
            ui.close();
        }
        if ui.button("🛠  Customize toolbar…").on_hover_text("Choose which commands appear on the toolbar").clicked() {
            app.show_customize = true;
            ui.close();
        }
        ui.menu_button("🔠  Interface size", |ui| {
            let cur = app.settings.ui_scale.unwrap_or(1.0);
            for (s, label) in [(0.9, "90 %"), (1.0, "100 %"), (1.1, "110 %"), (1.25, "125 %"), (1.5, "150 %")] {
                if ui.selectable_label((cur - s).abs() < 0.01, label).on_hover_text("Size of menus, panels and text (not the page zoom). Larger is also sharper on screens at 100 % scaling.").clicked() {
                    app.settings.ui_scale = (s != 1.0).then_some(s);
                    app.settings.save();
                    ui.close();
                }
            }
        });
        let night = crate::render_worker::NIGHT.load(std::sync::atomic::Ordering::Relaxed);
        if ui.add(egui::Button::new(if night { "🌙  Night reading ✔" } else { "🌙  Night reading" })).on_hover_text("Light text on dark pages for reading in the dark (pictures keep their colours unless you untick that below)").clicked() {
            crate::render_worker::NIGHT.store(!night, std::sync::atomic::Ordering::Relaxed);
            app.page_view.clear();
            app.strip.reset();
            app.settings.night = !night;
            app.settings.save();
            ui.close();
        }
        {
            use std::sync::atomic::Ordering::Relaxed;
            let mut keep = crate::render_worker::KEEP_PICTURES.load(Relaxed);
            if ui.checkbox(&mut keep, "Keep pictures in colour").on_hover_text("Night reading and page colours leave photos, plots and micrographs as they are").changed() {
                crate::render_worker::KEEP_PICTURES.store(keep, Relaxed);
                app.page_view.clear();
                app.strip.reset();
            }
        }
        ui.menu_button("🎨  Page colours", |ui| {
            let current = crate::render_worker::SCHEME.load(std::sync::atomic::Ordering::Relaxed) as usize;
            for (i, (name, _, _)) in crate::render_worker::SCHEMES.iter().enumerate() {
                if ui.selectable_label(current == i, *name).on_hover_text("Text and drawings in these colours, for easier reading (night reading overrides it)").clicked() {
                    crate::render_worker::SCHEME.store(i as u8, std::sync::atomic::Ordering::Relaxed);
                    app.page_view.clear();
                    app.strip.reset();
                    app.settings.page_colours = i as u8;
                    app.settings.save();
                    ui.close();
                }
            }
        });
        ui.separator();
        if item(ui, has, "Zoom in", "Ctrl++") {
            zoom_by(app, ZOOM_STEP);
        }
        if item(ui, has, "Zoom out", "Ctrl+-") {
            zoom_by(app, 1.0 / ZOOM_STEP);
        }
        if item(ui, has, "Actual size", "Ctrl+1") {
            app.fit_width = false;
            app.fit_page = false;
            app.zoom = 1.0;
        }
        if item(ui, has, "Fit page", "Ctrl+0") {
            app.fit_width = false;
            app.fit_page = true;
        }
        if item(ui, has, "Fit width", "") {
            app.fit_page = false;
            app.fit_width = true;
        }
        ui.separator();
        if item(ui, has, "Single page", "") {
            app.view_mode = ViewMode::Rendered;
        }
        if item(ui, has, "Continuous scroll", "") {
            app.view_mode = ViewMode::Continuous;
        }
        if item(ui, has, "Two pages", "") {
            app.view_mode = ViewMode::TwoPage;
        }
        if item(ui, has, "Reflow (text only, wraps to the window)", "") {
            app.view_mode = ViewMode::Text;
        }
        if item(ui, has, "🖵  Full screen", "Ctrl+L") {
            super::present::enter(ui.ctx(), app);
        }
        ui.menu_button("🛠  Reading tools", |ui| {
            if item(ui, has, "▣  Split view", "") {
                app.split_page = if app.split_page.is_some() { None } else { Some(app.selected_page) };
                ui.close();
            }
            if item(ui, has, "✋  Hand (drag the page to move it)", "") {
                app.click_tool = crate::state::ClickTool::Hand;
                ui.close();
            }
            if item(ui, has, "▢  Marquee zoom (drag a box)", "") {
                app.click_tool = crate::state::ClickTool::ZoomBox;
                ui.close();
            }
            if item(ui, has, "🔍  Loupe (magnify a spot)", "") {
                app.click_tool = crate::state::ClickTool::Loupe;
                ui.close();
            }
            ui.checkbox(&mut app.show_pan_zoom, "Pan & Zoom window").on_hover_text("Single-page view: a small picture of the page with the visible part outlined");
            ui.horizontal(|ui| {
                let mut on = app.auto_scroll.is_some();
                if ui.checkbox(&mut on, "Automatically scroll").on_hover_text("Continuous view; Esc stops").changed() {
                    app.auto_scroll = on.then_some(40.0);
                    if on {
                        app.view_mode = ViewMode::Continuous;
                    }
                }
                if let Some(speed) = app.auto_scroll.as_mut() {
                    ui.add(egui::DragValue::new(speed).range(5.0..=400.0).suffix(" pt/s"));
                }
            });
            if item(ui, has, "📷  Snapshot (copy an area as a picture)", "") {
                app.click_tool = crate::state::ClickTool::Snapshot;
                ui.close();
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut app.show_grid, "Grid and pointer position");
                ui.add(egui::DragValue::new(&mut app.grid_mm).range(1.0..=100.0).suffix(" mm"));
            });
        });
        ui.menu_button("⚙  LaTeX, SyncTeX and keys", |ui| {
            {
                let mut on = app.settings.auto_reload.unwrap_or(true);
                if ui.checkbox(&mut on, "Reload when the file changes").on_hover_text("For LaTeX / Typst: the page and zoom are kept; never while you have unsaved edits").changed() {
                    app.settings.auto_reload = Some(on);
                    app.settings.save();
                }
                ui.horizontal(|ui| {
                    ui.label(super::keys("Ctrl+click opens the source in")).on_hover_text("SyncTeX inverse search; %f = file, %l = line. Forward search: glyphbind-app paper.pdf --forward paper.tex:LINE");
                    let mut cmd = app.settings.synctex_editor.clone().unwrap_or_else(|| crate::texsync::DEFAULT_EDITOR.into());
                    if ui.add(egui::TextEdit::singleline(&mut cmd).desired_width(170.0)).changed() {
                        app.settings.synctex_editor = Some(cmd);
                        app.settings.save();
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label("Keys");
                let vim = app.settings.keymap.as_deref() == Some("vim");
                if ui.selectable_label(!vim, "Acrobat").clicked() {
                    app.settings.keymap = None;
                    app.settings.save();
                }
                if ui.selectable_label(vim, "Vim").on_hover_text("j / k scroll, Ctrl+D / Ctrl+U half a page, h / l page, gg / G first / last, / search, n / N next / previous hit").clicked() {
                    app.settings.keymap = Some("vim".into());
                    app.settings.save();
                }
            });
        });
        ui.separator();
        if item(ui, has, if app.speech.is_some() { "⏹  Stop reading" } else { "🔊  Read page aloud" }, "") {
            actions::toggle_read_aloud(app);
        }
        if app.speech.is_some() {
            if !cfg!(mobile) && item(ui, has, if app.speech_paused { "▶  Resume reading" } else { "⏸  Pause reading" }, "") {
                actions::pause_speech(app);
            }
        } else if item(ui, has, "🔊  Read to end of document", "") {
            actions::read_to_end(app);
        }
        if item(ui, true, if app.show_left { "Hide side panel" } else { "Show side panel" }, "") {
            app.show_left = !app.show_left;
        }
        ui.separator();
        if item(ui, true, if app.dark { "☀  Light theme" } else { "🌙  Dark theme" }, "") {
            app.dark = !app.dark;
        }
    });
    menu(ui, "Tools", |ui| {
        for t in Tool::ALL.into_iter().filter(|t| t.here()) {
            if item(ui, has, &format!("{}  {}", t.icon(), t.label()), "") {
                app.tool = t;
            }
        }
    });
    menu(ui, "Help", |ui| {
        if item(ui, true, "📖  User manual", "F1") {
            actions::open_manual(app);
        }
        if item(ui, true, "🔎  Search the user manual…", "Shift+F1") {
            app.manual_search = Some(String::new());
        }
        if item(ui, true, "💾  Save the user manual as PDF…", "") {
            crate::manual::save_copy(app);
        }
        if !cfg!(mobile) && item(ui, true, "⌨  Keyboard shortcuts", "") {
            app.show_shortcuts = true;
        }
        if item(ui, true, "⚕  Diagnostics…", "") {
            app.doctor = Some(glyphbind_core::doctor::run());
        }
        ui.separator();
        if !crate::openwith::packaged() && ui.button("📌  Add Glyphbind to \"Open with\" for PDFs").on_hover_text("For your account only. Windows: right-click a PDF → Open with → Glyphbind; tick \"Always\" to make it the default. Linux: becomes the default PDF program.").clicked() {
            app.status_message = match crate::openwith::register() {
                Ok(()) => "Glyphbind is now in the \"Open with\" menu for PDF files (right-click a PDF → Open with).".into(),
                Err(e) => format!("⚠ Could not register: {e}"),
            };
            ui.close();
        }
        if !crate::openwith::packaged() && ui.button("Remove from \"Open with\"").on_hover_text("Undo the registration").clicked() {
            app.status_message = match crate::openwith::unregister() {
                Ok(()) => "Removed Glyphbind from the \"Open with\" menu.".into(),
                Err(e) => format!("⚠ {e}"),
            };
            ui.close();
        }
        office_menu(ui, app);
        ui.separator();
        if crate::update::offered() {
            if item(ui, true, "⬆  Check for updates", "") {
                crate::update::check(app, ui.ctx(), true);
            }
            if ui.checkbox(&mut app.settings.update_check, "Check for updates at start").on_hover_text("Asks GitHub for the newest version when Glyphbind starts (not in offline mode). Nothing about you is sent.").changed() {
                app.settings.save();
            }
        }
        if item(ui, true, "About Glyphbind", "") {
            app.show_about = true;
        }
    });
}

fn icon(ui: &mut Ui, enabled: bool, glyph: &str, tip: &str) -> bool {
    let size = if super::compact(ui.ctx()) { egui::vec2(36.0, 36.0) } else { egui::vec2(30.0, 28.0) };
    ui.add_enabled(enabled, egui::Button::new(RichText::new(glyph).size(16.0)).frame(false).min_size(size))
        .on_hover_text(super::keys(tip))
        .clicked()
}

fn toolbar(ui: &mut Ui, ctx: &Context, app: &mut GlyphbindApp) {
    let has = app.session.is_some();
    // Right-click on an empty part of the toolbar.
    let bg = ui.interact(ui.available_rect_before_wrap(), egui::Id::unique("toolbar_background"), egui::Sense::click());
    bg.context_menu(|ui| {
        if ui.button("🛠  Customize toolbar…").clicked() {
            app.show_customize = true;
            ui.close();
        }
    });
    if icon(ui, true, "📂", "Open (Ctrl+O)") {
        actions::request(app, ctx, Pending::Open);
    }
    if icon(ui, has, "💾", "Save (Ctrl+S)") {
        actions::save(app);
    }
    ui.separator();
    if icon(ui, !app.undo.is_empty(), "⟲", "Undo (Ctrl+Z)") {
        app.undo();
    }
    let phone = super::compact(ctx);
    if !phone && icon(ui, !app.redo.is_empty(), "⟳", "Redo (Ctrl+Y)") {
        app.redo();
    }
    if !has {
        return;
    }
    if !phone {
        ui.separator();
    }

    let n = app.page_count();
    if icon(ui, app.selected_page > 1, "⏴", "Previous page (←)") {
        app.turn_page(-1);
    }
    let resp = ui.add(egui::TextEdit::singleline(&mut app.page_input).desired_width(34.0).align(egui::Align2::CENTER_CENTER));
    if resp.lost_focus() {
        match app.page_input.trim().parse::<u32>() {
            // Clicking the box and then elsewhere is not a request to go anywhere.
            Ok(p) if (1..=n).contains(&p) && (p != app.selected_page || ui.input(|i| i.key_pressed(egui::Key::Enter))) => app.select_page(p),
            _ => app.page_input = app.selected_page.to_string(),
        }
    }
    ui.label(format!("/ {n}"));
    if icon(ui, app.selected_page < n, "⏵", "Next page (→)") {
        app.turn_page(1);
    }
    if phone {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button(RichText::new("•••").size(14.0), |ui| phone_menu(ui, app));
            if icon(ui, true, "🔍", "Find in document") {
                let on = !phone_search(ctx);
                ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PHONE_SEARCH), on));
                app.focus_search = on;
            }
        });
        return;
    }
    ui.separator();

    if icon(ui, true, "➖", "Zoom out (Ctrl+-)") {
        zoom_by(app, 1.0 / ZOOM_STEP);
    }
    egui::ComboBox::from_id_salt("zoom")
        .width(78.0)
        .selected_text(if app.fit_width { "Fit width".to_string() } else if app.fit_page { "Fit page".to_string() } else { format!("{:.0}%", app.zoom * 100.0) })
        .show_ui(ui, |ui| {
            if ui.selectable_label(app.fit_width, "Fit width").clicked() {
                app.fit_width = true;
                app.fit_page = false;
            }
            if ui.selectable_label(app.fit_page, "Fit page").clicked() {
                app.fit_page = true;
                app.fit_width = false;
            }
            for z in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0] {
                if ui.selectable_label(false, format!("{:.0}%", z * 100.0)).clicked() {
                    app.fit_width = false;
                    app.fit_page = false;
                    app.zoom = z;
                }
            }
        });
    if icon(ui, true, "➕", "Zoom in (Ctrl++)") {
        zoom_by(app, ZOOM_STEP);
    }
    ui.separator();
    let select_on = app.click_tool == ClickTool::SelectText;
    if ui.add(egui::Button::selectable(select_on, RichText::new("🔡").size(16.0))).on_hover_text("Select text").clicked() {
        app.click_tool = if select_on { ClickTool::None } else { ClickTool::SelectText };
    }
    let hand_on = app.click_tool == ClickTool::Hand;
    if ui.add(egui::Button::selectable(hand_on, RichText::new("✋").size(16.0))).on_hover_text("Hand: drag the page to move it after zooming in (or hold Space while dragging)").clicked() {
        app.click_tool = if hand_on { ClickTool::None } else { ClickTool::Hand };
    }
    let measure_on = app.click_tool == ClickTool::Measure;
    if ui.add(egui::Button::selectable(measure_on, RichText::new("📏").size(16.0))).on_hover_text("Measure lengths and areas").clicked() {
        app.click_tool = if measure_on { ClickTool::None } else { ClickTool::Measure };
        if !measure_on {
            app.tool = Tool::Measure;
        }
    }
    let cont = app.view_mode == ViewMode::Continuous;
    if ui.add(egui::Button::selectable(cont, RichText::new("☰").size(16.0))).on_hover_text("Continuous scroll").clicked() {
        app.view_mode = if cont { ViewMode::Rendered } else { ViewMode::Continuous };
    }
    let speaking = app.speech.is_some();
    if ui.add(egui::Button::selectable(speaking, RichText::new("🔊").size(16.0))).on_hover_text("Read page aloud").clicked() {
        actions::toggle_read_aloud(app);
    }
    ui.separator();
    if icon(ui, true, "↺", "Rotate page left") {
        let p = app.target_pages();
        app.edit(|d| glyphbind_core::pages::rotate_pages(d, &p, -90).map(|_| format!("Rotated {} page(s) left", p.len())));
    }
    if icon(ui, true, "↻", "Rotate page right") {
        let p = app.target_pages();
        app.edit(|d| glyphbind_core::pages::rotate_pages(d, &p, 90).map(|_| format!("Rotated {} page(s) right", p.len())));
    }

    super::commands::pinned_buttons(ui, ctx, app);

    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.search_query)
                .hint_text(if super::touch() { "🔍  Find in document".to_string() } else { super::keys("🔍  Find in document (Ctrl+F)").into_owned() })
                .desired_width(240.0),
        );
        if app.focus_search {
            resp.request_focus();
            app.focus_search = false;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            app.search_or_next(ctx);
            keep_typing(app, &resp);
        }
    });
}

/// After Enter in a find box: Enter again goes to the next match; with the vim keys that is "n",
/// typed outside the box.
pub fn keep_typing(app: &GlyphbindApp, find_box: &egui::Response) {
    if app.settings.keymap.is_none() {
        find_box.request_focus();
    }
}

const PHONE_SEARCH: &str = "phone_search_row";

fn phone_search(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(egui::Id::unique(PHONE_SEARCH))).unwrap_or(false)
}

/// Closes the phone's search row; false when it was not open.
pub fn close_phone_search(ctx: &Context) -> bool {
    let open = super::compact(ctx) && phone_search(ctx);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PHONE_SEARCH), false));
    open
}

/// Phones: what the desktop toolbar has that does not fit on the phone's.
fn phone_menu(ui: &mut Ui, app: &mut GlyphbindApp) {
    ui.set_min_width(220.0);
    if ui.add_enabled(!app.redo.is_empty(), egui::Button::new("⟳  Redo")).clicked() {
        app.redo();
        ui.close();
    }
    ui.separator();
    if ui.button("➕  Zoom in").clicked() {
        zoom_by(app, ZOOM_STEP);
    }
    if ui.button("➖  Zoom out").clicked() {
        zoom_by(app, 1.0 / ZOOM_STEP);
    }
    if ui.selectable_label(app.fit_width, "↔  Fit width").clicked() {
        app.fit_width = true;
        app.fit_page = false;
        ui.close();
    }
    if ui.selectable_label(app.fit_page, "⛶  Fit page").clicked() {
        app.fit_page = true;
        app.fit_width = false;
        ui.close();
    }
    let cont = app.view_mode == ViewMode::Continuous;
    if ui.selectable_label(cont, "☰  Continuous scroll").clicked() {
        app.view_mode = if cont { ViewMode::Rendered } else { ViewMode::Continuous };
        ui.close();
    }
    ui.separator();
    let select_on = app.click_tool == ClickTool::SelectText;
    if ui.selectable_label(select_on, "🔡  Select text").clicked() {
        app.click_tool = if select_on { ClickTool::None } else { ClickTool::SelectText };
        ui.close();
    }
    if ui.button("↺  Rotate page left").clicked() {
        let p = app.target_pages();
        app.edit(|d| glyphbind_core::pages::rotate_pages(d, &p, -90).map(|_| format!("Rotated {} page(s) left", p.len())));
        ui.close();
    }
    if ui.button("↻  Rotate page right").clicked() {
        let p = app.target_pages();
        app.edit(|d| glyphbind_core::pages::rotate_pages(d, &p, 90).map(|_| format!("Rotated {} page(s) right", p.len())));
        ui.close();
    }
}

// Several recent files opened together (as in Acrobat's Recent list): the ticked files are kept
// in egui's memory, shared by the start screen's list and the "Choose several" window.
fn selection_id() -> egui::Id {
    egui::Id::unique("recent_selected")
}

/// The recent files ticked so far, in the order they were ticked.
pub(crate) fn recent_selection(ctx: &Context) -> Vec<std::path::PathBuf> {
    ctx.data(|d| d.get_temp(selection_id())).unwrap_or_default()
}

pub(crate) fn set_recent_selection(ctx: &Context, sel: Vec<std::path::PathBuf>) {
    ctx.data_mut(|d| d.insert_temp(selection_id(), sel));
}

/// Opens every ticked file in its own tab (in the recent list's order) and clears the ticks.
pub(crate) fn open_recent_selection(ctx: &Context, app: &mut GlyphbindApp) {
    let sel = recent_selection(ctx);
    let order: Vec<_> = app.settings.recent.iter().map(|r| r.path.clone()).filter(|p| sel.contains(p)).collect();
    for p in order {
        actions::open_recent(app, ctx, p);
    }
    set_recent_selection(ctx, Vec::new());
    ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique("recent_window")));
}

pub(crate) fn open_recent_window(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("recent_window"), true));
}

/// Ticks or unticks one recent file; Shift-click ticks the whole run from the last one clicked.
pub(crate) fn tick_recent(ctx: &Context, app: &GlyphbindApp, index: usize, on: bool) {
    let last_id = egui::Id::unique("recent_last_tick");
    let last: Option<usize> = ctx.data(|d| d.get_temp(last_id));
    let range = match last {
        Some(l) if ctx.input(|i| i.modifiers.shift) => l.min(index)..=l.max(index),
        _ => index..=index,
    };
    let mut sel = recent_selection(ctx);    for r in app.settings.recent.iter().take(*range.end() + 1).skip(*range.start()) {
        sel.retain(|p| p != &r.path);
        if on {
            sel.push(r.path.clone());
        }
    }
    set_recent_selection(ctx, sel);
    ctx.data_mut(|d| d.insert_temp(last_id, index));
}

/// File → Open recent → Choose several: every recent file with a tick box.
pub fn recent_window(ctx: &Context, app: &mut GlyphbindApp) {
    let id = egui::Id::unique("recent_window");
    let mut open = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if !open {
        return;
    }
    let mut go = false;
    let list_h = (ctx.content_rect().height() * 0.6).max(160.0);
    egui::Window::new("Open recent files").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(480.0);
        let recent = app.settings.recent.clone();
        let mut sel = recent_selection(ctx);
        sel.retain(|p| recent.iter().any(|r| &r.path == p));
        ui.horizontal(|ui| {
            let mut all = !recent.is_empty() && sel.len() == recent.len();
            if ui.checkbox(&mut all, "Select all").clicked() {
                sel = if all { recent.iter().map(|r| r.path.clone()).collect() } else { Vec::new() };
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if sel.len() == 1 { "Open 1 file".to_string() } else { format!("Open {} files", sel.len()) };
                go = ui.add_enabled(!sel.is_empty(), egui::Button::new(RichText::new(label).strong())).on_hover_text("Each opens in its own tab").clicked();
            });
        });
        set_recent_selection(ctx, sel);
        ui.label(RichText::new("Tick the files to open; Shift-click ticks a run of them.").small().weak());
        ui.separator();
        egui::ScrollArea::vertical().max_height(list_h).min_scrolled_height(list_h).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (i, r) in recent.iter().enumerate() {
                let mut on = recent_selection(ctx).contains(&r.path);
                let folder = r.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                if ui.checkbox(&mut on, actions::display_name(&r.path)).on_hover_text(format!("{folder}\nLast at page {}", r.page)).clicked() {
                    tick_recent(ctx, app, i, on);
                }
            }
        });
    });
    if go {
        open_recent_selection(ctx, app);
    } else {
        ctx.data_mut(|d| d.insert_temp(id, open));
    }
}

pub fn show(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    super::commands::take_pin_request(ctx, app);
    // (Typing on a phone held sideways leaves no room for it.)
    let menu_bar = !(super::lying(ctx) && super::typing(ctx));
    if menu_bar { egui::Panel::top("menu_bar").show(root, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            // Phones: the five menus fold into one, so the row has room for the file's name.
            let phone = super::compact(ctx);
            if phone {
                ui.menu_button(RichText::new("☰").size(18.0), |ui| menus(ui, ctx, app));
            } else {
                ui.label(RichText::new("📘 Glyphbind").strong().color(theme::accent(app.dark)));
                ui.add_space(6.0);
                menus(ui, ctx, app);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if app.dark { "☀" } else { "🌙" };
                if ui.add(egui::Button::new(label).frame(false)).on_hover_text("Toggle light / dark theme").clicked() {
                    app.dark = !app.dark;
                }
                if app.session.is_some() {
                    let name = app.file_name();
                    let dirty = if app.is_dirty() { "  ●" } else { "" };
                    let text = RichText::new(format!("{name}{dirty}")).strong();
                    if phone {
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            // A phone held sideways has no status bar: its message is here.
                            if super::lying(ctx) {
                                ui.add(egui::Label::new(text));
                                if !app.jobs.is_empty() {
                                    ui.spinner();
                                }
                                ui.add(egui::Label::new(RichText::new(super::readable(&app.status_message)).small()).truncate());
                            } else {
                                ui.add(egui::Label::new(text).truncate());
                            }
                        });
                    } else {
                        // A long name ends in "…" before the menus; the mark of a change stays.
                        if app.is_dirty() {
                            ui.label(RichText::new("●").strong());
                        }
                        ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                    }
                } else if phone {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.label(RichText::new("📘 Glyphbind").strong().color(theme::accent(app.dark))));
                }
            });
        });
    }); } else {
        super::hidden_panel(root, egui::Panel::top("menu_bar"));
    }
    egui::Panel::top("tool_bar")
        .frame(egui::Frame::side_top_panel(&ctx.global_style()).inner_margin(egui::Margin::symmetric(8, 5)))
        .show(root, |ui| {
            ui.horizontal(|ui| {
                if super::compact(ctx) {
                    ui.spacing_mut().item_spacing.x = 2.0;
                }
                toolbar(ui, ctx, app)
            });
        });
    // Phones: the search box gets a row of its own, under the toolbar.
    if super::compact(ctx) && app.session.is_some() && phone_search(ctx) {
        egui::Panel::top("phone_search").show(root, |ui| {
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("×").size(18.0)).frame(false).min_size(egui::vec2(36.0, 36.0))).on_hover_text("Close").clicked() {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PHONE_SEARCH), false));
                }
                let resp = ui.add(egui::TextEdit::singleline(&mut app.search_query).hint_text("Find in document").desired_width(f32::INFINITY));
                if app.focus_search {
                    resp.request_focus();
                    app.focus_search = false;
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !app.search_query.trim().is_empty() {
                    app.start_search(ctx);
                    // The hits are listed in the page panel.
                    super::sidebar::set_phone_pages(ctx, true);
                }
            });
        });
    }
}
