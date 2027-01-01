//! Interface tests: the real app, driven headless frame by frame with mouse and
//! keyboard events; buttons are found by their text in what the app draws.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Vec2};

use crate::state::{ClickTool, GlyphbindApp, Tool};

struct Harness {
    screen: Vec2,
    /// A phone's bars and on-screen keyboard.
    gaps: egui::epaint::MarginF32,
    ctx: egui::Context,
    app: GlyphbindApp,
    last: Option<egui::FullOutput>,
    dir: std::path::PathBuf,
    /// UI tests run one at a time: each app starts background render threads, and several
    /// apps at once starve one another's frames.
    _serial: std::sync::MutexGuard<'static, ()>,
}

const SCREEN: Vec2 = Vec2::new(1400.0, 900.0);

impl Harness {
    /// Writes a small PDF to the test folder without opening it.
    fn write_paper(&self, name: &str) -> std::path::PathBuf {
        let path = self.dir.join(name);
        glyphbind_core::pages::blank_document(595.0, 842.0).save(&path).unwrap();
        path
    }

    /// Every text on screen, with where it is.
    fn texts(&self) -> Vec<(String, Rect)> {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for c in &self.last.as_ref().unwrap().shapes {
            walk(&c.shape, &mut out);
        }
        out
    }

    fn new() -> Self {
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = egui::Context::default();
        let mut app = GlyphbindApp::with_context(&ctx, crate::settings::Settings::default());
        app.set_author("Kishan Tiwari"); // (The question for it has its own test.)
        // The tests click on single pages (continuous scrolling, the default, has its own tests).
        app.view_mode = crate::state::ViewMode::Rendered;
        // Copies that the recovery tests, running at the same time, have just written.
        app.recovery_offer.clear();
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("glyphbind-uitest-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Harness { ctx, app, last: None, dir, screen: SCREEN, gaps: Default::default(), _serial }
    }

    fn frame_with(&mut self, events: Vec<Event>, modifiers: Modifiers) -> &egui::FullOutput {
        let events = std::iter::once(Event::ModifiersChanged(modifiers)).chain(events).collect();
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)), events, time: Some(self.ctx.input(|i| i.time) + 0.1), safe_area_insets: Some(egui::SafeAreaInsets(self.gaps)), ..Default::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.frame(ui));
        // Nothing is drawn here, so the texture updates are dropped on purpose.
        out.textures_delta.clear();
        self.last = Some(out);
        self.last.as_ref().unwrap()
    }

    fn frame(&mut self) -> &egui::FullOutput {
        self.frame_with(vec![], Modifiers::NONE)
    }

    /// Runs frames until the page is rendered on screen (background threads finish).
    fn settle(&mut self) {
        // Idle for several frames in a row: a late render can swap the page under a click.
        let mut quiet = 0;
        for _ in 0..400 {
            self.frame();
            let idle = self.app.page_rect.is_some() && self.app.page_view.current.is_some() && !self.app.page_view.is_pending() && !self.app.snapshots.is_pending() && self.app.jobs.is_empty();
            quiet = if idle { quiet + 1 } else { 0 };
            if quiet >= 4 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        panic!("the page never appeared");
    }

    /// A test PDF with two lines of text, opened in the app.
    fn open_paper(&mut self, name: &str, lines: &[&str]) -> std::path::PathBuf {
        let mut doc = glyphbind_core::pages::blank_document(595.0, 842.0);
        let st = glyphbind_core::stamp::TextStyle { size: 14.0, ..Default::default() };
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        glyphbind_core::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &lines, &st, 24.0).unwrap();
        let path = self.dir.join(name);
        doc.save(&path).unwrap();
        self.app.open_path(path.clone());
        self.settle();
        path
    }

    /// Blank pages of the given sizes, opened in continuous scrolling.
    fn open_blank(&mut self, name: &str, sizes: &[(f64, f64)]) {
        let mut doc = glyphbind_core::pages::blank_document(sizes[0].0, sizes[0].1);
        for (i, s) in sizes.iter().enumerate().skip(1) {
            glyphbind_core::pages::insert_blank_page(&mut doc, i as u32, s.0, s.1).unwrap();
        }
        let path = self.dir.join(name);
        doc.save(&path).unwrap();
        self.app.open_path(path);
        self.app.view_mode = crate::state::ViewMode::Continuous;
        for _ in 0..10 {
            self.frame();
        }
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame();
        }
    }

    fn key(&mut self, key: egui::Key) {
        let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        self.frame_with(vec![ev(true)], Modifiers::NONE);
        self.frame_with(vec![ev(false)], Modifiers::NONE);
        self.frames(4);
    }

    fn wheel(&mut self, dy: f32) {
        self.frame_with(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, dy), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Modifiers::NONE }], Modifiers::NONE);
    }

    fn move_to(&mut self, p: Pos2) {
        self.frame_with(vec![Event::PointerMoved(p)], Modifiers::NONE);
    }

    fn button(&mut self, p: Pos2, button: PointerButton, pressed: bool) {
        self.frame_with(vec![Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE }], Modifiers::NONE);
    }

    fn click(&mut self, p: Pos2) {
        self.move_to(p);
        self.button(p, PointerButton::Primary, true);
        self.button(p, PointerButton::Primary, false);
        self.frame();
    }

    fn right_click(&mut self, p: Pos2) {
        self.move_to(p);
        self.button(p, PointerButton::Secondary, true);
        self.button(p, PointerButton::Secondary, false);
        self.frame();
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.move_to(from);
        self.button(from, PointerButton::Primary, true);
        for k in 1..=8 {
            let p = from + (to - from) * (k as f32 / 8.0);
            self.move_to(p);
        }
        self.button(to, PointerButton::Primary, false);
        self.frame();
    }

    /// Where text containing `needle` was drawn in the last frame (optionally inside `area`).
    fn find_text(&self, needle: &str, area: Option<Rect>) -> Option<Rect> {
        fn walk(s: &egui::Shape, needle: &str, area: Option<Rect>, out: &mut Option<Rect>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, needle, area, out)),
                egui::Shape::Text(t) if out.is_none() && t.galley.text().contains(needle) => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    if area.is_none_or(|a| a.contains(r.center())) {
                        *out = Some(r);
                    }
                }
                _ => {}
            }
        }
        let mut out = None;
        for c in &self.last.as_ref()?.shapes {
            walk(&c.shape, needle, area, &mut out);
        }
        out
    }

    fn click_text(&mut self, needle: &str, area: Option<Rect>) {
        let r = self.find_text(needle, area).unwrap_or_else(|| panic!("\"{needle}\" is not on screen"));
        self.click(r.center());
    }

    /// Screen position of a point given in PDF user space on page 1.
    fn screen_of(&self, x: f64, y: f64) -> Pos2 {
        let (_, img) = self.app.page_rect.unwrap();
        let doc = &self.app.session.as_ref().unwrap().document;
        let (fx, fy) = glyphbind_core::stamp::page_user_to_frac(doc, 1, x, y).unwrap();
        img.min + Vec2::new(fx as f32 * img.width(), fy as f32 * img.height())
    }

    /// Screen centres of the first and last glyph of text line `n` (0-based) on page 1.
    fn line_ends(&self, n: usize) -> (Pos2, Pos2) {
        let doc = &self.app.session.as_ref().unwrap().document;
        let g = glyphbind_core::text::page_glyphs(doc, 1).unwrap();
        let lines = glyphbind_core::text::glyph_lines(&g);
        let line = &lines[n];
        let c = |g: &glyphbind_core::text::Glyph| ((g.bbox[0] + g.bbox[2]) / 2.0, (g.bbox[1] + g.bbox[3]) / 2.0);
        let (a, b) = (c(line[0]), c(line[line.len() - 1]));
        (self.screen_of(a.0, a.1), self.screen_of(b.0, b.1))
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn selected(app: &GlyphbindApp) -> String {
    app.text_selection.as_ref().map(|s| s.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

#[test]
fn dragging_selects_text_ctrl_c_copies_and_the_page_does_not_move() {
    let mut h = Harness::new();
    h.open_paper("a.pdf", &["Seifertite forms from cristobalite", "Stishovite occurs in melt veins"]);
    let before = h.app.page_rect.unwrap().1;
    let (a, b) = h.line_ends(0);
    h.drag(a, b);
    assert_eq!(selected(&h.app), "Seifertite forms from cristobalite");
    // The floating toolbar is shown, and the page stays exactly where it was.
    h.frame();
    assert!(h.find_text("4 words", None).is_some(), "floating selection toolbar missing");
    assert_eq!(h.app.page_rect.unwrap().1, before, "the page moved when text was selected");
    // Ctrl+C (egui turns it into a Copy event) puts the text on the clipboard.
    let out = h.frame_with(vec![Event::Copy], Modifiers::COMMAND);
    let copied: Vec<_> = out.platform_output.commands.iter().filter_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.as_str()),
        _ => None,
    }).collect();
    assert_eq!(copied, ["Seifertite forms from cristobalite"]);
    // A click elsewhere clears the selection (once background rendering has settled,
    // so the page is where the click is aimed).
    h.settle();
    let (a, _) = h.line_ends(1);
    h.click(a + Vec2::new(0.0, 120.0));
    assert!(h.app.text_selection.is_none(), "click at {:?}, page {:?}, tool {:?}, status {:?}", a + Vec2::new(0.0, 120.0), h.app.page_rect, h.app.click_tool, h.app.status_message);
}

#[test]
fn right_click_menu_selects_all_text_and_highlights() {
    // (With a finger the card beside the text is there as well, behind the menu.)
    for touch in [false, true] {
        crate::ui::TOUCH_TEST.set(touch);
        let mut h = Harness::new();
        h.open_paper("b.pdf", &["Seifertite forms from cristobalite", "Stishovite occurs in melt veins"]);
        let (_, img) = h.app.page_rect.unwrap();
        h.right_click(img.center());
        assert!(h.ctx.any_popup_open(), "no menu after right-click");
        h.click_text("Select all text on this page", None);
        assert_eq!(selected(&h.app), "Seifertite forms from cristobalite\nStishovite occurs in melt veins");
        // With a selection the menu offers the text actions: highlight it.
        let (a, _) = h.line_ends(0);
        h.right_click(a);
        h.click_text("🖊  Highlight", None); // (the menu's, not the card's)
        assert_eq!(h.app.annotations.iter().filter(|a| a.subtype == "Highlight").count(), 1, "{:?}", h.app.status_message);
        assert!(h.app.is_dirty());
    }
    crate::ui::TOUCH_TEST.set(false);
}

#[test]
fn thumbnail_menu_copies_and_pastes_a_page() {
    let mut h = Harness::new();
    h.open_paper("t.pdf", &["Seifertite forms from cristobalite"]);
    h.settle();
    let (_, img) = h.app.page_rect.unwrap();
    // The first thumbnail: in the page panel, just left of the page, below the tab row.
    let thumb = Pos2::new(img.left() - 120.0, img.top() + 130.0);
    h.right_click(thumb);
    h.click_text("Copy", None);
    assert!(h.app.page_clipboard.is_some(), "{:?}", h.app.status_message);
    h.right_click(thumb);
    h.click_text("Paste", None);
    assert_eq!(h.app.page_count(), 2, "{:?}", h.app.status_message);
}

#[test]
fn page_strip_opens_at_the_first_page() {
    let mut h = Harness::new();
    h.open_paper("t.pdf", &["One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"]);
    h.settle();
    let (page, from, height) = h.ctx.data(|d| d.get_temp::<(u32, f32, f32)>(egui::Id::unique("thumb_follow"))).expect("the page strip is shown");
    assert!(page == 1 && from == 0.0 && height > 0.0, "page {page}, from {from}, height {height}");
}

#[test]
fn digitizer_turns_clicks_into_values() {
    let mut h = Harness::new();
    h.open_paper("d.pdf", &["Plot"]);
    h.app.click_tool = ClickTool::Digitize;
    h.app.digitize_vals = ["0".into(), "10".into(), "0".into(), "100".into()];
    // Ticks: x 0 at 100 pt, x 10 at 300 pt; y 0 at 650 pt, y 100 at 750 pt. Point (200, 700).
    for (x, y) in [(100.0, 650.0), (300.0, 650.0), (60.0, 650.0), (60.0, 750.0), (200.0, 700.0)] {
        let p = h.screen_of(x, y);
        h.click(p);
        // Half a second (egui advances 1/60 s a frame), so clicks are not double-clicks.
        for _ in 0..30 {
            h.frame();
        }
    }
    assert_eq!(h.app.digitize_pts.len(), 5, "{:?}", h.app.status_message);
    let p = &h.app.digitize_pts;
    let ax = glyphbind_core::measure::Axis { a: (p[0].0, 0.0), b: (p[1].0, 10.0), log: false };
    let ay = glyphbind_core::measure::Axis { a: (p[2].1, 0.0), b: (p[3].1, 100.0), log: false };
    assert!((ax.value(p[4].0) - 5.0).abs() < 0.2 && (ay.value(p[4].1) - 50.0).abs() < 2.0, "{p:?}");
    // The clicks belong to this paper: opening another one clears them.
    h.open_paper("e.pdf", &["Other"]);
    assert!(h.app.digitize_pts.is_empty());
}

#[test]
fn plot_ticks_that_cannot_make_an_axis_say_why() {
    let mut h = Harness::new();
    h.open_paper("t.pdf", &["Plot"]);
    h.app.digitize_pts = vec![(0.2, 0.8), (0.8, 0.8), (0.1, 0.8), (0.1, 0.2), (0.5, 0.5)];
    let axes = |h: &mut Harness, v: [&str; 4], log| {
        h.app.digitize_vals = v.map(String::from);
        h.app.digitize_log = [false, log];
        crate::ui::tools::clicked_axes(&h.app)
    };
    let (x, y) = axes(&mut h, ["0", "1,000", "0,5", "5"], false).unwrap();
    assert_eq!((x.text(0.5), y.text(0.8)), ("500".into(), "0.5".into()));
    assert_eq!(axes(&mut h, ["0", "", "0", "5"], false).unwrap_err(), "Type the value of tick x2");
    assert!(axes(&mut h, ["0", "1", "0", "5"], true).unwrap_err().starts_with("y axis: a log axis"));
    assert!(axes(&mut h, ["3", "3", "0", "5"], false).unwrap_err().starts_with("x axis"));
}

#[test]
fn one_measurement_can_be_removed_and_a_cleared_list_brought_back() {
    let mut h = Harness::new();
    h.open_paper("m.pdf", &["Text"]);
    h.app.tool = Tool::Measure;
    for _ in 0..3 {
        h.frame();
    }
    assert!(h.find_text("Geospatial", None).is_some(), "the map tools need no measurement first");
    for i in 1..=3 {
        h.app.measurements.push(crate::state::Measurement { page: 1, points: vec![(0.2, 0.2), (0.6, 0.2)], area: false, size_pt: i as f64, perimeter_pt: 0.0 });
    }
    h.frame();
    let row = h.find_text("2", h.find_text("Eq. diameter", None).map(|r| Rect::from_min_max(Pos2::new(0.0, r.bottom()), Pos2::new(SCREEN.x, r.bottom() + 60.0)))).expect("row 2");
    h.click_text("✖", Some(Rect::from_min_max(Pos2::new(0.0, row.top() - 2.0), Pos2::new(SCREEN.x, row.bottom() + 2.0))));
    h.frame();
    assert_eq!(h.app.measurements.iter().map(|m| m.size_pt).collect::<Vec<_>>(), vec![1.0, 3.0], "{}", h.app.status_message);
    for b in ["Undo last", "Clear"] {
        assert!(h.find_text(b, None).is_some_and(|r| r.right() < SCREEN.x), "{b} is cut off at the window's edge");
    }
    h.click_text("Clear", None);
    h.frame();
    assert!(h.app.measurements.is_empty(), "{}", h.app.status_message);
    h.click_text("Bring back 2", None);
    h.frame();
    assert_eq!(h.app.measurements.len(), 2);
    // Saved as comments: they leave the list only once they are in the PDF.
    h.click_text("Save as comments", None);
    h.frame();
    assert!(h.app.measurements.is_empty() && h.app.is_dirty(), "{}", h.app.status_message);
}

#[test]
fn grains_are_counted_in_a_dragged_area() {
    let mut h = Harness::new();
    h.open_paper("g.pdf", &["oooo oooo oooo"]);
    h.app.click_tool = ClickTool::Grains;
    h.app.grain_min = 4;
    // The text block starts 10 % from the top-left (14 pt): a box well around it.
    let (a, b) = (h.screen_of(30.0, 800.0), h.screen_of(300.0, 700.0));
    h.drag(a, b);
    let n = h.app.measurements.len();
    assert!(n >= 10, "{n} grains · {:?}", h.app.status_message);
    assert!(h.app.measurements.iter().all(|m| m.area && m.size_pt > 0.0));
    // Each is outlined where it stands, inside the box, so that its picture's scale holds for it.
    let inside = |p: &(f64, f64)| (30.0..300.0).contains(&(p.0 * 595.0)) && (40.0..142.0).contains(&(p.1 * 842.0));
    assert!(h.app.measurements.iter().all(|m| m.points.iter().all(inside)), "{:?}", h.app.measurements[0].points[0]);
}

#[test]
fn a_rail_tool_is_pinned_to_the_toolbar_and_works_from_there() {
    let mut h = Harness::new();
    h.open_paper("c.pdf", &["Text"]);
    let rail = Rect::from_min_max(Pos2::ZERO, Pos2::new(80.0, SCREEN.y));
    let library = h.find_text("Library", Some(rail)).expect("Library not in the rail");
    h.right_click(library.center());
    h.click_text("Add to toolbar", None);
    h.frame();
    assert_eq!(h.app.settings.toolbar, ["tool:Library"]);
    // The pinned button (📚) sits in the toolbar row; clicking it opens the Library tool.
    let toolbar = Rect::from_min_max(Pos2::new(80.0, 0.0), Pos2::new(SCREEN.x, 110.0));
    h.click_text("📚", Some(toolbar));
    assert_eq!(h.app.tool, Tool::Library);
}

#[test]
fn view_menu_opens_the_toolbar_customizer() {
    let mut h = Harness::new();
    h.open_paper("d.pdf", &["Text"]);
    h.click_text("View", Some(Rect::from_min_max(Pos2::ZERO, Pos2::new(SCREEN.x, 50.0))));
    h.click_text("Customize toolbar", None);
    assert!(h.app.show_customize);
    h.frame();
    assert!(h.find_text("All commands", None).is_some());
}

#[test]
fn tabs_switch_and_keep_their_own_page() {
    let mut h = Harness::new();
    h.open_paper("first.pdf", &["First paper"]);
    h.open_paper("second.pdf", &["Second paper"]);
    assert_eq!((h.app.tabs.len(), h.app.active_tab), (2, 1));
    assert_eq!(h.app.file_name(), "second.pdf");
    // The tab bar is above the page (the status bar at the bottom also shows file names).
    // (Tabs leave out ".pdf", as in Acrobat.)
    h.click_text("first", Some(Rect::from_min_max(Pos2::new(80.0, 40.0), Pos2::new(SCREEN.x, 300.0))));
    h.settle();
    assert_eq!((h.app.active_tab, h.app.file_name()), (0, "first.pdf".to_string()));
    // Opening a file that is already open switches to it instead of opening it twice.
    let second = h.dir.join("second.pdf");
    h.app.open_path(second);
    assert_eq!((h.app.tabs.len(), h.app.active_tab), (2, 1));
}

#[test]
fn calibrating_on_a_scale_bar_by_dragging() {
    let mut h = Harness::new();
    h.open_paper("e.pdf", &["Scale"]);
    h.app.tool = Tool::Measure;
    h.app.calib_text = "50 µm".into();
    h.app.click_tool = ClickTool::Calibrate;
    h.frame();
    // A 100-point horizontal bar: drag between its ends on screen.
    let (a, b) = (h.screen_of(100.0, 400.0), h.screen_of(200.0, 400.0));
    h.drag(a, b);
    let s = h.app.calibrations.get(&1).expect("no scale after the drag").clone();
    assert!((s.units_per_pt - 0.5).abs() < 0.02, "{} µm per point", s.units_per_pt);
    assert_eq!(h.app.click_tool, ClickTool::Measure, "measuring follows calibration");
    // Then measure 40 points: 20 µm.
    let (a, b) = (h.screen_of(100.0, 300.0), h.screen_of(140.0, 300.0));
    h.drag(a, b);
    let m = h.app.measurements.last().expect("no measurement");
    let (v, unit, _) = h.app.measured(m);
    assert!((v - 20.0).abs() < 1.0 && unit == "µm", "{v} {unit}");
}

#[test]
fn floating_toolbar_highlights_and_ctrl_z_undoes() {
    let mut h = Harness::new();
    h.open_paper("f.pdf", &["Maskelynite is shocked plagioclase", "Second line"]);
    let (a, b) = h.line_ends(0);
    h.drag(a, b);
    h.frame();
    // The 🖊 button of the floating toolbar (near the top of the page area).
    let bar = h.find_text("4 words", None).expect("no floating toolbar");
    let strip = Rect::from_min_max(Pos2::new(bar.min.x, bar.min.y - 10.0), Pos2::new(bar.min.x + 400.0, bar.max.y + 10.0));
    h.click_text("🖊", Some(strip));
    assert_eq!(h.app.annotations.iter().filter(|a| a.subtype == "Highlight").count(), 1);
    h.frame_with(vec![Event::Key { key: egui::Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }], Modifiers::COMMAND);
    h.frame();
    assert_eq!(h.app.annotations.iter().filter(|a| a.subtype == "Highlight").count(), 0, "Ctrl+Z did not undo");
}

#[test]
fn edits_reuse_the_render_copy_for_undo_and_undo_stays_exact() {
    let mut h = Harness::new();
    h.open_paper("u.pdf", &["Undo me"]);
    let original = h.app.session.as_ref().unwrap().document.objects.clone();
    let mut states = vec![original.clone()];
    for angle in [90, 180, 270] {
        assert!(h.app.spare.is_some(), "after a render the worker's copy is kept for the next edit");
        h.app.edit(move |d| glyphbind_core::pages::rotate_pages(d, &[1], angle).map(|_| "Rotated".to_string()));
        h.settle();
        states.push(h.app.session.as_ref().unwrap().document.objects.clone());
    }
    for want in states.iter().rev().skip(1) {
        h.app.undo();
        assert_eq!(&h.app.session.as_ref().unwrap().document.objects, want, "undo restores the exact earlier document");
        h.settle();
    }
    assert_eq!(h.app.session.as_ref().unwrap().document.objects, original);
}

#[test]
fn every_icon_has_a_glyph() {
    let mut h = Harness::new();
    h.frame();
    let font = egui::FontId::proportional(14.0);
    let mut icons: Vec<String> = Tool::ALL.iter().map(|t| t.icon().to_string()).collect();
    // The toolbar, the phone tabs and the panels.
    icons.extend(["🗐", "🔍", "💾", "⟲", "⟳", "⏴", "⏵", "☀", "🌙", "🖊", "☰", "📘"].map(String::from));
    let mut missing: Vec<String> = icons.into_iter().filter(|i| !h.ctx.fonts_mut(|f| f.has_glyphs(&font, i))).collect();
    // Every symbol in the strings of the interface code (button labels and the like).
    let sources = [include_str!("ui/tools.rs"), include_str!("ui/topbar.rs"), include_str!("ui/rail.rs"), include_str!("ui/sidebar.rs"), include_str!("ui/more.rs"), include_str!("ui/mod.rs"), include_str!("ui/viewer.rs"), include_str!("ui/workspace.rs"), include_str!("ui/commands.rs"), include_str!("ui/dialogs.rs"), include_str!("state.rs")];
    for src in sources {
        for line in src.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for (i, part) in line.split('"').enumerate() {
                if i % 2 == 1 {
                    for c in part.chars().filter(|c| !c.is_alphanumeric() && !c.is_ascii() && !c.is_whitespace()) {
                        if !h.ctx.fonts_mut(|f| f.has_glyph(&font, c)) && !missing.contains(&c.to_string()) {
                            missing.push(c.to_string());
                        }
                    }
                }
            }
        }
    }
    assert!(missing.is_empty(), "drawn as empty boxes: {missing:?}");
}

#[test]
fn page_keys_and_escape() {
    let mut h = Harness::new();
    let path = h.open_paper("g.pdf", &["Page one"]);
    // Make it three pages.
    let mut doc = lopdf::Document::load(&path).unwrap();
    glyphbind_core::pages::insert_blank_page(&mut doc, 1, 595.0, 842.0).unwrap();
    glyphbind_core::pages::insert_blank_page(&mut doc, 2, 595.0, 842.0).unwrap();
    doc.save(&path).unwrap();
    h.app.close_tab();
    h.app.open_path(path);
    h.settle();
    let key = |k: egui::Key| vec![Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
    h.frame_with(key(egui::Key::ArrowRight), Modifiers::NONE);
    assert_eq!(h.app.selected_page, 2);
    h.frame_with(key(egui::Key::End), Modifiers::NONE);
    assert_eq!(h.app.selected_page, 3);
    h.frame_with(key(egui::Key::Home), Modifiers::NONE);
    assert_eq!(h.app.selected_page, 1);
    h.app.click_tool = ClickTool::Rectangle;
    h.frame_with(key(egui::Key::Escape), Modifiers::NONE);
    assert_eq!(h.app.click_tool, ClickTool::None);
}

#[test]
fn comparison_table_links_values_to_pages() {
    use glyphbind_core::compare::{Cell, Row};
    let mut h = Harness::new();
    let pdf = h.open_paper("paper.pdf", &["Ringwoodite at 20 GPa", "Second line"]);
    let c = &mut h.app.comparison;
    c.open = true;
    c.columns = vec!["Pressure".into(), "Phases".into()];
    c.total = 1;
    *c.rows.lock().unwrap() = vec![Row {
        path: pdf.clone(),
        cells: vec![Cell { value: "20 GPa".into(), page: Some(1), checked: true }, Cell { value: "majorite".into(), page: Some(1), checked: false }],
        error: None,
    }];
    h.frame();
    h.frame(); // a new window is sized on its first frame and drawn on the next
    assert!(h.find_text("20 GPa", None).is_some());
    assert!(h.find_text("p. 1 ⚠", None).is_some(), "an unchecked value is marked");
    h.click_text("p. 1 ⚠", None);
    h.frame();
    assert_eq!(h.app.selected_page, 1);
}

#[test]
fn a_change_between_two_versions_is_shown_on_the_page() {
    let mut h = Harness::new();
    let old = h.open_paper("old.pdf", &["The grains are 12 wide and lie in", "a vein of the meteorite found there."]);
    h.open_paper("new.pdf", &["The grains are 14 wide and", "lie in a vein of the meteorite found there."]);
    let old = glyphbind_core::DocumentSession::open(&old).unwrap().document;
    h.app.compare_result = Some(glyphbind_core::convert::compare_documents(&old, &h.app.session.as_ref().unwrap().document));
    h.app.tool = crate::state::Tool::Compare;
    h.frames(4);
    h.click_text("The grains are 12 14 wide and lie in a", None);
    h.frames(2);
    assert!(h.app.cite_flash.as_ref().is_some_and(|f| f.0 == 1), "{}", h.app.status_message);
}

#[test]
fn grain_sizes_of_a_folder() {
    let mut h = Harness::new();
    // Two micrographs: dark grains of radius 8 px on grey, 0.5 µm per pixel typed in.
    let (w, ht) = (120u32, 90u32);
    let img = image::GrayImage::from_fn(w, ht, |x, y| {
        let grain = [(30, 30), (80, 50)].iter().any(|&(cx, cy): &(i64, i64)| (x as i64 - cx).pow(2) + (y as i64 - cy).pow(2) <= 64);
        image::Luma([if grain { 40 } else { 180 + ((x + y) % 5) as u8 }])
    });
    let files: Vec<_> = ["a.png", "b.png"].iter().map(|n| h.dir.join(n)).collect();
    for f in &files {
        img.save(f).unwrap();
    }
    crate::ui::commands::run(&h.ctx.clone(), &mut h.app, "grain_batch");
    h.app.grain_batch.files = files;
    h.app.grain_batch.um_per_px = "0.5".into();
    h.frame();
    h.click_text("Measure all 2 image(s)", None);
    for _ in 0..400 {
        h.frame();
        if h.app.grain_batch.results.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let r = h.app.grain_batch.results.as_ref().expect("the folder was measured");
    assert_eq!(r.iter().map(|r| r.grains.len()).sum::<usize>(), 4);
    assert_eq!(r[0].scale_source, "typed in");
    h.frame();
    assert!(h.find_text("All images: n = 4", None).is_some(), "the summary is shown");
}

#[test]
fn reflow_turns_off_when_chosen_again() {
    let mut h = Harness::new();
    h.open_paper("reflow.pdf", &["Reflow test"]);
    let ctx = h.ctx.clone();
    crate::ui::commands::run(&ctx, &mut h.app, "view_text");
    assert_eq!(h.app.view_mode, crate::state::ViewMode::Text);
    h.frame();
    crate::ui::commands::run(&ctx, &mut h.app, "view_text");
    assert_eq!(h.app.view_mode, crate::state::ViewMode::Continuous, "back to the default, continuous scrolling");
    crate::ui::commands::run(&ctx, &mut h.app, "view_continuous");
    assert_eq!(h.app.view_mode, crate::state::ViewMode::Rendered, "continuous chosen again: single pages");
}

#[test]
fn continuous_by_default_and_zoom_keeps_the_page() {
    let fresh = GlyphbindApp::with_context(&egui::Context::default(), crate::settings::Settings::default());
    assert_eq!(fresh.view_mode, crate::state::ViewMode::Continuous, "continuous scrolling is the default");
    let single = GlyphbindApp::with_context(&egui::Context::default(), crate::settings::Settings { single_page: true, ..Default::default() });
    assert_eq!(single.view_mode, crate::state::ViewMode::Rendered, "single pages when that was the last choice");
    let mut h = Harness::new();
    h.app.view_mode = crate::state::ViewMode::Continuous;
    let mut doc = glyphbind_core::pages::blank_document(595.0, 842.0);
    for p in 1..12 {
        glyphbind_core::pages::insert_blank_page(&mut doc, p, 595.0, 842.0).unwrap();
    }
    let path = h.dir.join("zoom.pdf");
    doc.save(&path).unwrap();
    h.app.open_path(path);
    for _ in 0..10 {
        h.frame();
    }
    h.app.select_page(6);
    for _ in 0..5 {
        h.frame();
    }
    assert_eq!(h.app.selected_page, 6);
    // The presets of the zoom list, as in the report: fit width, fit page, 50 %, 75 %, 125 %.
    let presets: [(bool, bool, f32); 5] = [(true, false, 1.0), (false, true, 1.0), (false, false, 0.5), (false, false, 0.75), (false, false, 1.25)];
    for (fw, fp, z) in presets {
        h.app.fit_width = fw;
        h.app.fit_page = fp;
        h.app.zoom = z;
        for _ in 0..5 {
            h.frame();
        }
        assert_eq!(h.app.selected_page, 6, "zoom {z} (fit width {fw}, fit page {fp}) moved away from page 6");
    }
}

#[test]
fn zoomed_in_pages_scroll_sideways_and_the_hand_drags_them() {
    let mut h = Harness::new();
    h.open_paper("hand.pdf", &["Olivine to ringwoodite", "Shock veins"]);
    for mode in [crate::state::ViewMode::Continuous, crate::state::ViewMode::Rendered] {
        h.app.view_mode = mode;
        h.app.click_tool = ClickTool::None;
        h.app.fit_width = true;
        for _ in 0..4 {
            h.frame();
        }
        // Zoom in from fit width, as with the zoom list or Ctrl+wheel.
        h.app.fit_width = false;
        h.app.fit_page = false;
        h.app.zoom = 4.0;
        for _ in 0..6 {
            h.frame();
        }
        let offset = |h: &Harness| if mode == crate::state::ViewMode::Continuous { Vec2::new(h.app.cont_offset_x, h.app.cont_offset) } else { h.app.view_scroll.0 };
        let before = offset(&h);
        if mode == crate::state::ViewMode::Continuous {
            // Wider than the window: there is a sideways scroll position, kept at the middle.
            assert!(before.x > 50.0, "no sideways scrolling in continuous view: {before:?}");
        }
        // The hand: dragging the page left and up shows more to the right and below.
        h.app.click_tool = ClickTool::Hand;
        h.frame();
        h.drag(Pos2::new(500.0, 450.0), Pos2::new(380.0, 350.0));
        h.frame();
        let after = offset(&h);
        assert!(after.x - before.x > 60.0 && after.y - before.y > 50.0, "{mode:?}: hand moved the view from {before:?} to {after:?}");
        assert!(h.app.text_selection.is_none(), "the hand selected text");
        assert_eq!(h.app.view_mode, mode);
        if mode == crate::state::ViewMode::Continuous {
            // Zooming in from fit width stayed in the middle sideways: drag to the right end
            // and compare.
            for _ in 0..4 {
                h.drag(Pos2::new(900.0, 450.0), Pos2::new(300.0, 450.0));
            }
            h.frame();
            let end = offset(&h).x;
            assert!((before.x - end / 2.0).abs() < end * 0.1, "zoomed to {} of 0..{end}, not the middle", before.x);
        }
    }
}

#[test]
fn holding_space_drags_the_page_like_the_hand() {
    let mut h = Harness::new();
    h.open_paper("space.pdf", &["Olivine to ringwoodite", "Shock veins"]);
    h.app.fit_width = false;
    h.app.zoom = 4.0;
    for _ in 0..6 {
        h.frame();
    }
    let key = |pressed| Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let before = h.app.view_scroll.0;
    h.frame_with(vec![key(true)], Modifiers::NONE);
    h.drag(Pos2::new(500.0, 450.0), Pos2::new(380.0, 350.0));
    h.frame_with(vec![key(false)], Modifiers::NONE);
    h.frame();
    let after = h.app.view_scroll.0;
    assert!(after.x - before.x > 60.0 && after.y - before.y > 50.0, "Space + drag moved the view from {before:?} to {after:?}");
    assert!(h.app.text_selection.is_none(), "Space + drag selected text");
    assert_eq!(h.app.click_tool, ClickTool::None, "the tool chosen is kept");
    // Space let go: dragging selects text again instead of moving the page.
    h.drag(Pos2::new(500.0, 450.0), Pos2::new(380.0, 350.0));
    h.frame();
    assert_eq!(h.app.view_scroll.0, after, "the page moved without Space");
}

#[test]
fn side_panels_keep_their_width() {
    // The Search tab's box + button asked for a little more than the panel had, and the
    // panel grew every frame until it covered the window.
    let mut h = Harness::new();
    h.open_paper("panel.pdf", &["Olivine to ringwoodite"]);
    h.app.view_mode = crate::state::ViewMode::Rendered;
    h.app.show_left = true;
    use crate::state::LeftTab::*;
    // Every page-panel tab, then every tool panel (with the Search tab open on the left).
    let mut cases: Vec<(String, Box<dyn Fn(&mut GlyphbindApp)>)> = Vec::new();
    for tab in [Pages, Bookmarks, Attachments, Layers, Comments, Search] {
        cases.push((format!("{tab:?} tab"), Box::new(move |a: &mut GlyphbindApp| a.left_tab = tab)));
    }
    for tool in Tool::ALL {
        cases.push((format!("{tool:?} tool"), Box::new(move |a: &mut GlyphbindApp| a.tool = tool)));
    }
    for (name, set) in cases {
        set(&mut h.app);
        for _ in 0..8 {
            h.frame();
        }
        // The page drawn again at the new width may still be on its way: when it lands, its
        // whole-pixel size moves the page by a fraction of a pixel, which is not a panel growing.
        for _ in 0..400 {
            if !h.app.page_view.is_pending() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
            h.frame();
        }
        h.frame();
        h.frame();
        let Some((_, before)) = h.app.page_rect else { continue }; // Organize shows a grid, not the page
        for i in 0..120 {
            h.move_to(Pos2::new(700.0 + (i % 40) as f32, 400.0));
        }
        let after = h.app.page_rect.unwrap().1;
       assert!((after.left() - before.left()).abs() < 0.5 && (after.width() - before.width()).abs() < 0.5, "{name}: a side panel grew and moved the page from {before:?} to {after:?}");
    }
}

#[test]
fn organize_pages_stay_put_under_the_pointer() {
    let mut h = Harness::new();
    h.open_paper("grid.pdf", &["One"]);
    for p in 1..4 {
        h.app.edit(|d| glyphbind_core::pages::insert_blank_page(d, p, 595.0, 842.0).map(|_| String::new()));
    }
    h.settle();
    assert_eq!(h.app.page_count(), 4);
    h.app.tool = Tool::Organize;
    for _ in 0..4 {
        h.frame();
    }
    // Where the page numbers 1-4 are drawn (labels are exactly the number).
    let labels = |h: &Harness| {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                // In the grid (other "1"s are elsewhere on screen).
                egui::Shape::Text(t) if ["1", "2", "3", "4"].contains(&t.galley.text()) && t.pos.y > 100.0 && t.pos.y < 600.0 && t.pos.x < 1000.0 => out.push((t.galley.text().to_string(), t.pos)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for c in &h.last.as_ref().unwrap().shapes {
            walk(&c.shape, &mut out);
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let before = labels(&h);
    assert_eq!(before.len(), 4, "{before:?}");
    assert!((before[0].1.y - before[1].1.y).abs() < 1.0, "pages 1 and 2 are not in one row: {before:?}");
    // The pointer over page 1 shows its rotate / delete buttons; the pages after it stay put.
    h.move_to(before[0].1 + Vec2::new(0.0, -60.0));
    h.frame();
    assert!(h.find_text("🗑", None).is_some(), "no buttons on the page under the pointer");
    assert_eq!(labels(&h), before, "the pages moved while the pointer was over page 1");
}

#[test]
fn zoom_centres_on_the_pointer_or_the_last_click() {
    let mut h = Harness::new();
    h.open_paper("zoomat.pdf", &["Olivine to ringwoodite", "Shock veins"]);
    for mode in [crate::state::ViewMode::Continuous, crate::state::ViewMode::Rendered] {
        h.app.view_mode = mode;
        h.app.fit_width = false;
        h.app.fit_page = false;
        h.app.zoom = 3.0;
        for _ in 0..6 {
            h.frame();
        }
        // `zoom_click_seen` is where the last clicked spot is on screen now.
        let c = Pos2::new(760.0, 480.0);
        let (a, b) = (c + Vec2::new(-60.0, -40.0), c + Vec2::new(80.0, 60.0));
        h.click(a);
        assert!(h.app.zoom_click.is_some(), "{mode:?}: the click missed the page");
        let near = |p: Pos2, q: Pos2| (p - q).length() < 3.0;
        // A zoom button: the clicked spot stays where it is.
        super::ui::zoom_by(&mut h.app, 1.25);
        h.frame();
        h.frame();
        let seen = h.app.zoom_click_seen.expect("the clicked spot went out of view");
        assert!(near(seen, a), "{mode:?}: button zoom moved the clicked spot from {a:?} to {seen:?}");
        // Ctrl+wheel: the spot under the pointer stays; the clicked one moves away from it.
        h.move_to(b);
        h.frame_with(vec![Event::Zoom(1.25)], Modifiers::NONE);
        h.frame();
        let seen = h.app.zoom_click_seen.unwrap();
        let want = b + (a - b) * 1.25;
        assert!(near(seen, want), "{mode:?}: wheel zoom put the clicked spot at {seen:?}, not {want:?}");
    }
    // Single page wider than the window: scrolled fully left, its left edge is in view.
    h.app.pan_to = Some(Vec2::new(0.0, 0.0));
    h.frame();
    h.frame();
    assert!(h.app.page_rect.unwrap().1.left() > 0.0, "the page's left part is out of reach");
    // A click outside the page forgets the spot: the buttons zoom about the middle again.
    h.app.zoom = 0.6;
    for _ in 0..4 {
        h.frame();
    }
    let img = h.app.page_rect.unwrap().1;
    h.click(Pos2::new(img.left() - 12.0, img.center().y));
    assert!(h.app.zoom_click.is_none());
}

#[test]
fn area_outline_closes_on_the_first_point_double_click_or_enter() {
    let mut h = Harness::new();
    h.open_paper("area.pdf", &["Olivine to ringwoodite"]);
    let press = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    h.app.click_tool = ClickTool::MeasureArea;
    h.frame();
    let img = h.app.page_rect.unwrap().1;
    let at = |fx: f32, fy: f32| img.min + img.size() * Vec2::new(fx, fy);
    let outline = |h: &mut Harness| {
        for (x, y) in [(0.2, 0.2), (0.6, 0.2), (0.6, 0.4)] {
            h.click(at(x, y));
        }
        assert_eq!(h.app.poly_points.len(), 3);
    };
    // Clicking the first point again closes it and gives the area at once.
    outline(&mut h);
    h.click(at(0.2, 0.2) + Vec2::new(4.0, -3.0));
    assert_eq!(h.app.measurements.len(), 1, "{}", h.app.status_message);
    assert_eq!(h.app.measurements[0].points.len(), 3);
    assert!(h.app.poly_points.is_empty() && h.app.status_message.starts_with("Area #1"), "{}", h.app.status_message);
    // The next click starts a new outline, not joined to the old one.
    // Enter closes it.
    outline(&mut h);
    h.frame_with(vec![press(egui::Key::Enter)], Modifiers::NONE);
    assert_eq!(h.app.measurements.len(), 2);
    // A double-click sets the last point and closes it.
    outline(&mut h);
    let p = at(0.2, 0.4);
    h.move_to(p);
    for pressed in [true, false, true, false] {
        h.button(p, PointerButton::Primary, pressed);
    }
    h.frame();
    assert_eq!(h.app.measurements.len(), 3);
    assert_eq!(h.app.measurements[2].points.len(), 4, "the double-click added one point, not two");
    // Backspace takes back a point; Esc drops an unfinished outline.
    outline(&mut h);
    h.frame_with(vec![press(egui::Key::Backspace)], Modifiers::NONE);
    assert_eq!(h.app.poly_points.len(), 2);
    h.frame_with(vec![press(egui::Key::Escape)], Modifiers::NONE);
    assert!(h.app.poly_points.is_empty());
}

#[test]
fn opening_an_open_file_again_shows_its_tab() {
    let mut h = Harness::new();
    let path = h.open_paper("same.pdf", &["Same file"]);
    let tabs = h.app.tabs.len();
    h.app.open_path(path.clone());
    // The same file written another way: through `..`, and on Windows in upper case (Linux
    // names are case-sensitive, so SAME.PDF would be another file there).
    let name = if cfg!(windows) { "SAME.PDF" } else { "same.pdf" };
    let other = path.parent().unwrap().join("..").join(path.parent().unwrap().file_name().unwrap()).join(name);
    h.app.open_path(other);
    h.frame();
    assert_eq!(h.app.tabs.len(), tabs, "no second tab for the same file");
    assert!(h.app.status_message.contains("already open"), "{}", h.app.status_message);
}

#[test]
fn command_palette_finds_and_runs_commands() {
    let mut h = Harness::new();
    h.open_paper("palette.pdf", &["Command palette test"]);
    let key = |k: egui::Key, m: Modifiers| vec![Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m }];
    h.frame_with(key(egui::Key::K, Modifiers::COMMAND), Modifiers::COMMAND);
    assert!(h.app.palette.is_some(), "Ctrl+K opens the palette");
    h.frame(); // the text box takes focus
    h.frame_with(vec![Event::Text("two pag".into())], Modifiers::NONE);
    assert_eq!(h.app.palette.as_ref().unwrap().0, "two pag");
    h.frame_with(key(egui::Key::Enter, Modifiers::NONE), Modifiers::NONE);
    assert!(h.app.palette.is_none(), "running a command closes the palette");
    assert_eq!(h.app.view_mode, crate::state::ViewMode::TwoPage);
    // Typing in the palette does not trigger page shortcuts; Esc closes it.
    h.frame_with(key(egui::Key::K, Modifiers::COMMAND), Modifiers::COMMAND);
    h.frame_with(key(egui::Key::ArrowDown, Modifiers::NONE), Modifiers::NONE);
    assert_eq!(h.app.palette.as_ref().unwrap().1, 1);
    h.frame_with(key(egui::Key::Escape, Modifiers::NONE), Modifiers::NONE);
    assert!(h.app.palette.is_none());
    assert!(super::ui::commands::fuzzy_for_test("msr len", "Measure length").is_some());
    assert!(super::ui::commands::fuzzy_for_test("zzz", "Measure length").is_none());
}

#[test]
fn scale_bar_is_found_and_calibrates_the_page() {
    let mut h = Harness::new();
    // A figure with a 60 pt bar and its "20 µm" label in the page text.
    let mut doc = glyphbind_core::pages::blank_document(400.0, 300.0);
    let pid = doc.get_pages()[&1];
    let content = b"0.8 g 50 50 300 200 re f 0 g 100 78 60 4 re f BT /F1 10 Tf 112 88 Td (20 \xb5m) Tj ET".to_vec();
    let c = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
    let font = doc.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let p = doc.get_dictionary_mut(pid).unwrap();
    p.set("Contents", c);
    p.set("Resources", lopdf::dictionary! { "Font" => lopdf::dictionary! { "F1" => font } });
    let path = h.dir.join("scalebar.pdf");
    doc.save(&path).unwrap();
    h.app.open_path(path);
    h.settle();
    h.app.tool = Tool::Measure;
    h.frame();
    h.click_text("Find scale bar", None);
    for _ in 0..400 {
        h.frame();
        if !h.app.scale_bars.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    assert_eq!(h.app.scale_bars.len(), 1, "{}", h.app.status_message);
    assert_eq!(h.app.scale_bars[0].2, "20 µm");
    // Pointing at its row lights the bar up on the page.
    h.frame();
    let side = Rect::from_min_max(Pos2::new(SCREEN.x - 420.0, 0.0), Pos2::new(SCREEN.x, SCREEN.y - 40.0));
    let row = h.find_text("pt bar", Some(side)).expect("the found bar is listed");
    h.frame_with(vec![Event::PointerMoved(row.center())], Modifiers::NONE);
    h.frame();
    assert_eq!(h.app.scale_bar_hover, Some(0));
    h.frame_with(vec![Event::PointerMoved(Pos2::new(5.0, 5.0))], Modifiers::NONE);
    h.frame();
    assert_eq!(h.app.scale_bar_hover, None);
    h.frame();
    // The button in the tool panel (the status bar also says "press Use").
    let panel = Rect::from_min_max(Pos2::new(SCREEN.x - 420.0, 0.0), Pos2::new(SCREEN.x, SCREEN.y - 40.0));
    // A real click spans several frames: Use must not move once it is shown, or the press
    // and the release land on different spots and the click is lost.
    let first = h.find_text("Use", Some(panel)).expect("Use shown");
    for _ in 0..6 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    assert_eq!(h.find_text("Use", Some(panel)), Some(first), "Use moved after it appeared");
    h.click_text("Use", Some(panel));
    let s = h.app.calibrations.get(&1).expect("page calibrated");
    assert_eq!(s.unit, "µm");
    assert!((s.units_per_pt - 20.0 / 60.0).abs() < 0.005, "{s:?}");
    assert_eq!(h.app.click_tool, ClickTool::Measure, "ready to measure");
    // Remove scale: the status bar must not still say the page is calibrated.
    h.frame();
    h.click_text("Remove scale", Some(panel));
    assert!(h.app.calibrations.get(&1).is_none());
    assert!(!h.app.status_message.contains("calibrated"), "{}", h.app.status_message);
}

/// Choosing a tool that works on the page (sticky note, text box) puts a banner over the
/// page: the page must stay where it was scrolled to, so the click lands where it was aimed.
#[test]
fn choosing_a_page_tool_does_not_move_the_page() {
    let mut h = Harness::new();
    h.open_paper("still.pdf", &["Text"]);
    for p in 1..=3 {
        h.app.edit(|d| glyphbind_core::pages::insert_blank_page(d, p, 595.0, 842.0).map(|_| String::new()));
    }
    h.app.view_mode = crate::state::ViewMode::Continuous;
    h.settle();
    h.app.tool = Tool::Comment;
    h.settle();
    // Partway down page 2, as when reading.
    h.app.scroll_by = 1100.0;
    for _ in 0..6 {
        h.frame();
    }
    let (page, at) = (h.app.selected_page, h.app.cont_offset);
    assert!(at > 100.0, "scrolled to {at}");
    h.click_text("Sticky note", None);
    for _ in 0..4 {
        h.frame();
    }
    assert_eq!(h.app.click_tool, ClickTool::Note);
    // The view stays the scrolling one (it was swapped for the single page, at its top), and
    // scrolls on by the banner's height, which leaves the page where it was on screen.
    let by = h.app.cont_offset - at;
    assert!(h.app.selected_page == page && by > 10.0 && by < 80.0, "the page moved when the tool was chosen: page {} by {by}", h.app.selected_page);
}

/// Page tools are used where the page is read: in the scrolling and two-page views too
/// (they were swapped for the single page, which moved the page under the pointer).
#[test]
fn page_tools_work_in_the_scrolling_views() {
    for mode in [crate::state::ViewMode::Rendered, crate::state::ViewMode::Continuous, crate::state::ViewMode::TwoPage] {
        let mut h = Harness::new();
        h.open_paper("tools.pdf", &["First line of text", "Second line of text"]);
        h.app.view_mode = mode;
        h.settle();
        let count = |h: &Harness| glyphbind_core::annotations::list_annotations(&h.app.session.as_ref().unwrap().document).len();
        let (_, img) = h.app.page_rect.unwrap();
        let at = |fx: f32, fy: f32| img.min + Vec2::new(fx * img.width(), fy * img.height());
        for (i, tool) in [ClickTool::Rectangle, ClickTool::Line, ClickTool::Ellipse, ClickTool::Redact, ClickTool::Ink].into_iter().enumerate() {
            let before = count(&h);
            h.app.click_tool = tool;
            h.settle();
            // Near the top: the foot of the page is below the window.
            let y = 0.10 + 0.04 * i as f32;
            h.drag(at(0.2, y), at(0.5, y + 0.03));
            h.settle();
            // Pencil strokes are gathered until Finish; shapes are added on release.
            let added = match tool {
                ClickTool::Ink => !std::mem::take(&mut h.app.ink_strokes).is_empty(),
                ClickTool::Redact => !std::mem::take(&mut h.app.redaction_marks).is_empty(), // marked, applied later
                _ => count(&h) == before + 1,
            };
            assert!(added, "{tool:?} added nothing in {mode:?}");
        }
        let before = count(&h);
        h.app.click_tool = ClickTool::Note;
        h.app.note_text = "Seen".into();
        h.settle();
        h.click(at(0.7, 0.12));
        h.settle();
        assert_eq!(count(&h), before + 1, "a sticky note was not placed in {mode:?}");
        h.app.click_tool = ClickTool::Measure;
        h.settle();
        h.drag(at(0.6, 0.2), at(0.9, 0.2));
        h.settle();
        assert_eq!(h.app.measurements.len(), 1, "no length measured in {mode:?}");
    }
}

/// At Fit width the page is as wide as the room beside the tool panel. The panel widens to fit
/// its rows (the table of measurements after the first one): not while a page tool is in use,
/// or the page would shrink under the pointer between two measurements.
#[test]
fn the_page_keeps_its_zoom_while_measuring() {
    let mut h = Harness::new();
    h.open_paper("zoom.pdf", &["Text"]);
    h.app.tool = Tool::Measure;
    h.app.click_tool = ClickTool::Measure;
    h.settle();
    let zoom = h.app.zoom;
    for i in 0..3 {
        h.app.measurements.push(crate::state::Measurement { page: 1, points: vec![(0.2, 0.2), (0.6, 0.2 + 0.1 * i as f64)], area: i == 2, size_pt: 123456.789, perimeter_pt: 98765.4321 });
    }
    for _ in 0..6 {
        h.frame();
    }
    assert_eq!(h.app.zoom, zoom, "the page was re-zoomed when the measurements were listed");
    // Ending the tool (Esc) does not shrink the page either.
    h.app.click_tool = ClickTool::None;
    for _ in 0..6 {
        h.frame();
    }
    assert_eq!(h.app.zoom, zoom, "the page was re-zoomed when the tool was put down");
}

/// A page can hold pictures at different magnifications: a scale read from one picture's
/// bar is not applied to a length drawn outside that picture.
#[test]
fn a_pictures_scale_is_not_used_outside_the_picture() {
    let mut h = Harness::new();
    h.open_paper("two-scales.pdf", &["Text"]);
    let doc = &h.app.session.as_ref().unwrap().document;
    let f = |x: f64, y: f64| glyphbind_core::stamp::page_user_to_frac(doc, 1, x, y).unwrap();
    let line = |a: (f64, f64), b: (f64, f64)| crate::state::Measurement { page: 1, points: vec![f(a.0, a.1), f(b.0, b.1)], area: false, size_pt: 100.0, perimeter_pt: 0.0 };
    let (inside, outside, other) = (line((120.0, 150.0), (220.0, 150.0)), line((120.0, 150.0), (120.0, 350.0)), line((120.0, 450.0), (220.0, 450.0)));
    let scale = |k: f64, unit: &str, r: [f64; 4]| glyphbind_core::measure::Scale { units_per_pt: k, unit: unit.into(), within: Some(r) };
    h.app.picture_scales.push((1, scale(0.1, "mm", [100.0, 400.0, 300.0, 500.0])));
    h.app.picture_scales.push((1, scale(11.0, "µm", [100.0, 100.0, 300.0, 200.0])));
    h.app.calibrations.insert(1, scale(11.0, "µm", [100.0, 100.0, 300.0, 200.0]));
    assert_eq!(h.app.measured(&inside), (1100.0, "µm".to_string(), true));
    assert_eq!(h.app.measured(&other), (10.0, "mm".to_string(), true), "the other picture keeps its own scale");
    let (v, unit, calibrated) = h.app.measured(&outside);
    assert!(!calibrated && unit == "mm" && (v - 100.0 * 25.4 / 72.0).abs() < 1e-9, "{v} {unit}");
}

#[test]
fn edit_history_jumps_back_and_forward_several_steps() {
    let mut h = Harness::new();
    h.open_paper("h.pdf", &["Text"]);
    for (i, name) in ["first edit", "second edit", "third edit"].into_iter().enumerate() {
        h.app.edit(|d| {
            d.trailer.set("GlyphbindTest", i as i64);
            Ok(name.into())
        });
    }
    let menu_bar = Some(Rect::from_min_max(Pos2::ZERO, Pos2::new(SCREEN.x, 50.0)));
    h.click_text("Edit", menu_bar);
    h.click_text("History", None);
    h.frame();
    h.click_text("first edit", None);
    assert_eq!((h.app.undo.len(), h.app.redo.len()), (0, 3), "should be back before the first edit");
    h.frame();
    h.click_text("Edit", menu_bar);
    h.click_text("History", None);
    h.frame();
    h.click_text("second edit", None);
    assert_eq!((h.app.undo.len(), h.app.redo.len()), (2, 1), "should be forward to just after the second edit");
    assert_eq!(h.app.redo[0].1, "third edit");
}

#[test]
fn redact_marks_every_email_and_fill_and_sign_places_a_check_mark() {
    let mut h = Harness::new();
    h.open_paper("r.pdf", &["Write to someone@example.org today", "or to other.person@example.com"]);
    h.app.tool = Tool::Redact;
    h.frame();
    h.click_text("Mark all", None);
    assert_eq!(h.app.redaction_marks.len(), 2, "{}", h.app.status_message);

    h.app.tool = Tool::Forms;
    h.frame();
    h.frame(); // the panel fits its width to this tool first
    h.click_text("Click to place the mark", None);
    assert_eq!(h.app.click_tool, ClickTool::Mark);
    let page = h.app.page_rect.expect("page on screen");
    h.click(page.1.center());
    h.frame();
    assert_eq!(h.app.annotations.iter().filter(|a| a.subtype == "Stamp").count(), 1, "{}", h.app.status_message);
}

#[test]
fn certificate_encryption_round_trip_through_the_ui() {
    let mut h = Harness::new();
    let id = std::sync::Arc::new(glyphbind_core::sign::DigitalId::create("UI Tester", "", "").unwrap());
    h.app.digital_id = Some(id.clone());
    let path = h.open_paper("c.pdf", &["Confidential shock-vein data"]);
    h.app.tool = Tool::Protect;
    h.frame();
    h.click_text("Add my ID", None);
    h.frame();
    h.click_text("Encrypt for these people on save", None);
    assert!(h.app.session.as_ref().unwrap().protection.as_ref().is_some_and(|p| p.recipients.len() == 1));
    h.app.session.as_mut().unwrap().save_as(&path).unwrap();
    h.app.close_document();

    // Without an ID the file waits in the Certificates tool.
    h.app.digital_id = None;
    h.app.open_path(path.clone());
    h.frame();
    assert_eq!(h.app.cert_locked.as_deref(), Some(path.as_path()), "{}", h.app.status_message);
    h.frame();
    assert!(h.find_text("Digital ID required", None).is_some(), "the dialog shows with no document open");
    // A wrong ID is refused in the dialog.
    h.app.digital_id = Some(std::sync::Arc::new(glyphbind_core::sign::DigitalId::create("Someone Else", "", "").unwrap()));
    h.frame();
    h.click_text("Open with Someone Else", None);
    h.frame();
    assert!(h.app.cert_error.contains("not encrypted for your digital ID"), "{}", h.app.cert_error);
    h.app.digital_id = Some(id);
    h.frame();
    h.click_text("Open with UI Tester", None);
    h.settle();
    assert!(h.app.cert_locked.is_none(), "{}", h.app.status_message);
    let text = glyphbind_core::text::page_text(&h.app.session.as_ref().unwrap().document, 1);
    assert!(text.contains("Confidential shock-vein data"), "{text}");
}

#[test]
fn spelling_check_and_labelled_redaction() {
    let mut h = Harness::new();
    h.open_paper("s.pdf", &["Olivine transfromed under shock", "write to someone@example.org"]);
    if !glyphbind_core::spell::languages().is_empty() {
        // F7 opens the Spelling section of the Comment tool.
        h.frame_with(vec![Event::Key { key: egui::Key::F7, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
        h.frame();
        assert_eq!(h.app.tool, Tool::Comment);
        h.click_text("Check spelling", Some(Rect::from_min_max(Pos2::new(SCREEN.x - 500.0, 0.0), SCREEN.to_pos2())));
        for _ in 0..400 {
            h.frame();
            if !h.app.spell_results.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(h.app.spell_results.iter().any(|m| m.word == "transfromed"), "{}", h.app.status_message);
        h.frame();
        h.click_text("Ignore", None);
        assert!(!h.app.spell_results.iter().any(|m| m.word == "transfromed"));
    }

    h.app.tool = Tool::Redact;
    h.app.redact_label = "(b)(6)".into();
    h.frame();
    h.click_text("Mark all", None);
    h.frame();
    h.click_text("Apply redactions", None);
    let text = glyphbind_core::text::page_text(&h.app.session.as_ref().unwrap().document, 1);
    assert!(text.contains("(b)(6)") && !text.contains("someone@"), "{text}");
}

#[test]
fn barcode_field_is_dragged_out_and_follows_the_form() {
    let mut h = Harness::new();
    h.open_paper("q.pdf", &["Sample sheet"]);
    h.app.edit(|d| glyphbind_core::forms::add_field(d, 1, (0.1, 0.3), (0.5, 0.35), glyphbind_core::forms::NewField::Text, "Sample").map(|_| String::new()));
    h.app.tool = Tool::Forms;
    h.frame();
    // The tool panel takes a frame to reach its width: click where the button is now.
    h.frame();
    h.click_text("Barcode field", None);
    assert_eq!(h.app.click_tool, ClickTool::Barcode);
    let page = h.app.page_rect.expect("page on screen").1;
    h.drag(page.lerp_inside(egui::vec2(0.55, 0.5)), page.lerp_inside(egui::vec2(0.85, 0.7)));
    h.frame();
    let code = h.app.fields.iter().find(|f| f.name.starts_with("barcode")).cloned().unwrap_or_else(|| panic!("no barcode: {}", h.app.status_message));
    assert_eq!(code.value, "Sample\n");
    // Filling the form in the panel redraws the code.
    let sample = h.app.fields.iter().find(|f| f.name == "Sample").cloned().unwrap();
    h.app.edit(|d| {
        glyphbind_core::forms::set_field_value(d, &sample, "Katol")?;
        glyphbind_core::barcode::update_form_barcodes(d).map(|_| String::new())
    });
    let code = h.app.fields.iter().find(|f| f.name.starts_with("barcode")).unwrap();
    assert_eq!(code.value, "Sample\nKatol");
}

/// Saved passwords use Windows' data protection, so this runs on Windows only.
#[cfg(windows)]
#[test]
fn security_policy_is_saved_and_applied_from_the_protect_panel() {
    let mut h = Harness::new();
    // Keep the user's real policy file out of it.
    h.app.policies_file = h.dir.join("policies.json");
    h.open_paper("p.pdf", &["Draft results"]);
    h.app.tool = Tool::Protect;
    h.frame();
    h.click_text("Security policies", None);
    h.app.protection.user_password = "Katol-2026".into();
    h.app.policy_name = "Group drafts".into();
    h.frame();
    h.click_text("Save password settings", None);
    assert!(h.app.status_message.contains("Saved policy"), "{}", h.app.status_message);
    h.app.protection.user_password.clear();
    h.frame();
    h.click_text("Apply", None);
    let p = h.app.session.as_ref().unwrap().protection.clone().expect("policy applied");
    assert_eq!(p.user_password, "Katol-2026");
}

#[test]
fn accessibility_full_check_and_tags_panel() {
    let mut h = Harness::new();
    h.open_paper("a.pdf", &["Shock metamorphism", "Olivine turned to ringwoodite."]);
    h.app.edit(|d| glyphbind_core::accessibility::auto_tag(d, "en").map(|_| String::new()));
    h.app.tool = Tool::Inspect;
    h.frame();
    h.click_text("Accessibility full check", None);
    h.frame();
    h.click_text("Run the check", None);
    assert_eq!(h.app.full_check.len(), 32);
    h.frame();
    h.click_text("Accessibility full check", None); // close it again to make room
    for _ in 0..30 {
        h.frame(); // let the fold animation finish
    }
    h.click_text("Tags", None);
    h.frame();
    h.click_text("<P>", None);
    let (id, typ, _) = h.app.tag_sel.clone().expect("a tag selected");
    assert_eq!(typ, "P");
    h.app.tag_sel = Some((id, "H2".into(), "A heading".into()));
    h.frame();
    h.click_text("Apply", None);
    let tree = glyphbind_core::acccheck::tag_tree(&h.app.session.as_ref().unwrap().document);
    assert!(tree.iter().any(|t| t.id == id && t.typ == "H2" && t.alt.as_deref() == Some("A heading")));
}

#[test]
fn date_field_calculation_and_full_screen_with_transitions() {
    let mut h = Harness::new();
    h.open_paper("t.pdf", &["Order form"]);
    h.app.edit(|d| {
        glyphbind_core::pages::insert_blank_page(d, 1, 595.0, 842.0)?;
        let t = glyphbind_core::pages::Transition { style: "Push".into(), duration: 0.2, ..Default::default() };
        glyphbind_core::pages::set_transition(d, &[1, 2], Some(&t)).map(|_| String::new())
    });
    // A date field dragged out in Fill & Sign takes dates in its own format.
    h.app.tool = Tool::Forms;
    h.settle();
    h.click_text("Date field", None);
    assert_eq!(h.app.click_tool, ClickTool::DateField);
    let page = h.app.page_rect.expect("page on screen").1;
    h.drag(page.lerp_inside(egui::vec2(0.1, 0.3)), page.lerp_inside(egui::vec2(0.4, 0.34)));
    h.frame();
    let f = h.app.fields.iter().find(|f| f.name.starts_with("date")).cloned().unwrap_or_else(|| panic!("no date field: {}", h.app.status_message));
    h.app.edit(|d| glyphbind_core::forms::set_field_value(d, &f, "2025-11-30").map(|_| String::new()));
    assert_eq!(h.app.fields.iter().find(|g| g.name == f.name).unwrap().value, "30/11/2025");
    // Full screen: Ctrl+L, pages move on with the arrow keys, Esc leaves.
    let key = |k: egui::Key, m: Modifiers| vec![Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m }];
    h.app.tool = Tool::Organize;
    h.frame_with(key(egui::Key::L, Modifiers::COMMAND), Modifiers::COMMAND);
    assert!(h.app.presenting.is_some());
    for _ in 0..50 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.frame_with(key(egui::Key::ArrowRight, Modifiers::NONE), Modifiers::NONE);
    assert_eq!(h.app.selected_page, 2);
    for _ in 0..50 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.page_view.current.as_ref().is_some_and(|t| t.page == 2));
    h.frame_with(key(egui::Key::Escape, Modifiers::NONE), Modifiers::NONE);
    assert!(h.app.presenting.is_none());
    h.frame();
    assert_eq!(glyphbind_core::pages::page_transition(&h.app.session.as_ref().unwrap().document, 2).map(|t| t.style), Some("Push".to_string()));
}

#[test]
fn an_xps_file_opens_as_a_new_unsaved_pdf() {
    let mut h = Harness::new();
    // The smallest XPS package: one page with a red square.
    let page = br##"<FixedPage xmlns="http://schemas.microsoft.com/xps/2005/06" Width="200" Height="200"><Path Data="M 20,20 L 120,20 120,120 20,120 Z" Fill="#FFFF0000" /></FixedPage>"##;
    let mut zip = Vec::new();
    {
        // Stored (uncompressed) entries are enough for the reader.
        let mut central = Vec::new();
        let entries: [(&str, &[u8]); 1] = [("Documents/1/Pages/1.fpage", page)];
        for (name, data) in entries {
            let off = zip.len() as u32;
            let crc = 0u32; // the reader does not check it
            zip.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            zip.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
            for v in [crc, data.len() as u32, data.len() as u32] {
                zip.extend_from_slice(&v.to_le_bytes());
            }
            zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
            zip.extend_from_slice(&[0, 0]);
            zip.extend_from_slice(name.as_bytes());
            zip.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
            for v in [crc, data.len() as u32, data.len() as u32] {
                central.extend_from_slice(&v.to_le_bytes());
            }
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd = zip.len() as u32;
        zip.extend_from_slice(&central);
        zip.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        zip.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        zip.extend_from_slice(&(central.len() as u32).to_le_bytes());
        zip.extend_from_slice(&cd.to_le_bytes());
        zip.extend_from_slice(&[0, 0]);
    }
    let path = h.dir.join("square.xps");
    std::fs::write(&path, zip).unwrap();
    h.app.open_path(path);
    assert!(h.app.session.is_some(), "{}", h.app.status_message);
    assert_eq!(h.app.page_count(), 1);
    assert!(h.app.is_dirty(), "a converted document is new and unsaved");
}

#[test]
fn pencil_eraser_cuts_a_drawing_and_grid_shows_position() {
    let mut h = Harness::new();
    h.open_paper("ink.pdf", &["Sketch"]);
    h.settle();
    h.app.click_tool = ClickTool::Ink;
    h.settle();
    let page = h.app.page_rect.expect("page on screen").1;
    h.drag(page.lerp_inside(egui::vec2(0.2, 0.3)), page.lerp_inside(egui::vec2(0.8, 0.3)));
    h.frame();
    assert_eq!(h.app.ink_strokes.len(), 1, "stroke not recorded: tool {:?} page {:?} status {} drag_from {:?}", h.app.click_tool, h.app.page_rect, h.app.status_message, h.app.drag_from);
    h.click_text("✔ Finish", None);
    let ink = |h: &Harness| glyphbind_core::annotations::list_annotations(&h.app.session.as_ref().unwrap().document).into_iter().filter(|a| a.subtype == "Ink").count();
    assert_eq!(ink(&h), 1, "{}", h.app.status_message);
    // A vertical swipe through the middle of the line.
    h.app.click_tool = ClickTool::EraseInk;
    h.drag(page.lerp_inside(egui::vec2(0.5, 0.25)), page.lerp_inside(egui::vec2(0.5, 0.35)));
    h.frame();
    assert!(h.app.status_message.contains("Erased from 1"), "{}", h.app.status_message);
    let doc = &h.app.session.as_ref().unwrap().document;
    let id = doc.get_pages()[&1];
    let annots = doc.get_dictionary(id).unwrap().get(b"Annots").unwrap().as_array().unwrap().clone();
    let a = doc.get_dictionary(annots[0].as_reference().unwrap()).unwrap();
    assert_eq!(a.get(b"InkList").unwrap().as_array().unwrap().len(), 2, "cut in two");
    // The grid labels the pointer's position in millimetres.
    h.app.click_tool = ClickTool::None;
    h.app.show_grid = true;
    h.move_to(page.lerp_inside(egui::vec2(0.5, 0.2)));
    h.frame();
    assert!(h.find_text(" mm", None).is_some(), "pointer position missing");
}

#[test]
fn article_tool_draws_a_two_column_thread() {
    let mut h = Harness::new();
    h.open_paper("art.pdf", &["Two columns"]);
    h.app.article_title = "Shock veins".into();
    h.app.click_tool = ClickTool::Article;
    h.settle();
    let page = h.app.page_rect.expect("page on screen").1;
    h.drag(page.lerp_inside(egui::vec2(0.05, 0.1)), page.lerp_inside(egui::vec2(0.45, 0.3)));
    h.drag(page.lerp_inside(egui::vec2(0.55, 0.1)), page.lerp_inside(egui::vec2(0.95, 0.3)));
    assert_eq!(h.app.article_boxes.len(), 2, "{}", h.app.status_message);
    h.frame();
    h.click_text("✔ Finish", None);
    let a = glyphbind_core::articles::list_articles(&h.app.session.as_ref().unwrap().document);
    assert_eq!(a.len(), 1, "{}", h.app.status_message);
    assert_eq!((a[0].title.as_str(), a[0].beads.len()), ("Shock veins", 2));
    assert!(a[0].beads[0].1[0] < a[0].beads[1].1[0], "left column first");
}

#[test]
fn loupe_pan_zoom_and_automatic_scrolling() {
    let mut h = Harness::new();
    h.open_paper("loupe.pdf", &["Ringwoodite lamellae in olivine"]);
    h.app.click_tool = ClickTool::Loupe;
    h.settle();
    let (a, _) = h.line_ends(0);
    h.click(a + Vec2::new(30.0, 0.0));
    for _ in 0..400 {
        h.frame();
        if h.app.loupe_img.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let (w, hgt, rgb) = h.app.loupe_img.clone().unwrap_or_else(|| panic!("no loupe picture: {}", h.app.status_message));
    assert_eq!((w, hgt), (300, 300));
    assert!(rgb.iter().any(|v| *v < 100), "the text shows in the loupe");
    h.frame();
    assert!(h.find_text("Loupe", None).is_some());

    h.app.click_tool = ClickTool::None;
    h.app.show_pan_zoom = true;
    h.frame();
    h.frame();
    assert!(h.find_text("Pan & Zoom", None).is_some());

    // Several pages in the continuous view glide down on their own.
    let mut doc = glyphbind_core::pages::blank_document(595.0, 842.0);
    for p in 1..4 {
        glyphbind_core::pages::insert_blank_page(&mut doc, p, 595.0, 842.0).unwrap();
    }
    let path = h.dir.join("long.pdf");
    doc.save(&path).unwrap();
    h.app.open_path(path);
    h.app.view_mode = crate::state::ViewMode::Continuous;
    for _ in 0..10 {
        h.frame();
    }
    h.app.auto_scroll = Some(400.0);
    for _ in 0..20 {
        h.frame();
    }
    assert!(h.app.cont_offset > 20.0, "scrolled to {}", h.app.cont_offset);
    h.frame_with(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    assert!(h.app.auto_scroll.is_none(), "Esc stops it");
}

#[test]
fn marquee_zoom_split_view_and_new_panel_sections() {
    let mut h = Harness::new();
    h.open_paper("zoom.pdf", &["Olivine to ringwoodite", "Shock veins"]);
    h.settle();
    let before = h.app.zoom;
    h.app.click_tool = ClickTool::ZoomBox;
    h.frame();
    h.settle();
    let page = h.app.page_rect.expect("page on screen").1;
    h.drag(page.lerp_inside(egui::vec2(0.1, 0.1)), page.lerp_inside(egui::vec2(0.3, 0.2)));
    assert!(h.app.zoom > before * 2.0, "zoomed from {before} to {}", h.app.zoom);
    assert_eq!(h.app.click_tool, ClickTool::None);

    h.app.split_page = Some(1);
    for _ in 0..3 {
        h.frame();
    }
    assert!(h.find_text("Second view", None).is_some());

    for (tool, section) in [(Tool::Organize, "Clean up pages"), (Tool::Edit, "Overlay, colours, pictures"), (Tool::Batch, "Watched folder"), (Tool::Certificates, "Document timestamp"), (Tool::Production, "Flattener preview")] {
        h.app.tool = tool;
        h.frame();
        h.frame();
        // Long panels: scroll the tool panel down until the section shows.
        let mut found = h.find_text(section, None).is_some();
        for _ in 0..30 {
            if found {
                break;
            }
            let at = Pos2::new(SCREEN.x - 120.0, 450.0);
            h.move_to(at);
            h.frame_with(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, -400.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE }], Modifiers::NONE);
            h.frame();
            found = h.find_text(section, None).is_some();
        }
        assert!(found, "{section} missing in {tool:?}");
    }
}

#[test]
fn reloads_a_recompiled_pdf_and_forward_search_finds_the_line() {
    let mut h = Harness::new();
    let mut doc = glyphbind_core::pages::blank_document(612.0, 792.0);
    glyphbind_core::pages::insert_blank_page(&mut doc, 1, 612.0, 792.0).unwrap();
    let path = h.dir.join("paper.pdf");
    doc.save(&path).unwrap();
    // pdfLaTeX-style SyncTeX: line 12 of paper.tex on page 2.
    std::fs::write(h.dir.join("paper.synctex"), "SyncTeX Version:1\nInput:1:./paper.tex\nOutput:pdf\nMagnification:1000\nUnit:1\nX Offset:0\nY Offset:0\nContent:\n{1\n[1,3:4736286,4736286:22609920,655360,196608\n]\n}1\n{2\n[1,12:4736286,9472572:22609920,655360,196608\n]\n}2\nPostamble:\n").unwrap();
    h.app.open_path(path.clone());
    h.settle();
    crate::texsync::forward_search(&mut h.app, &h.dir.join("paper.tex"), 12);
    assert_eq!(h.app.selected_page, 2, "{}", h.app.status_message);
    assert!(h.app.cite_flash.is_some());

    // The "compiler" writes a three-page version; the page and zoom are kept.
    h.app.zoom = 1.5;
    h.app.fit_width = false;
    h.app.fit_page = false;
    let poll = |h: &mut Harness| {
        h.app.tex_poll = std::time::Instant::now() - std::time::Duration::from_secs(2);
        crate::texsync::poll(&mut h.app);
    };
    poll(&mut h);
    std::thread::sleep(std::time::Duration::from_millis(50));
    glyphbind_core::pages::insert_blank_page(&mut doc, 2, 612.0, 792.0).unwrap();
    doc.save(&path).unwrap();
    poll(&mut h); // sees the change
    poll(&mut h); // unchanged since: reload
    assert_eq!(h.app.page_count(), 3, "{}", h.app.status_message);
    assert_eq!(h.app.selected_page, 2);
    assert!((h.app.zoom - 1.5).abs() < 1e-6);
    // Half of the next version, while the compiler is still writing: the last whole one stays.
    glyphbind_core::pages::insert_blank_page(&mut doc, 3, 612.0, 792.0).unwrap();
    doc.save(&path).unwrap();
    let whole = std::fs::read(&path).unwrap();
    std::fs::write(&path, &whole[..whole.len() * 6 / 10]).unwrap();
    for _ in 0..3 {
        poll(&mut h);
    }
    assert_eq!(h.app.page_count(), 3, "{}", h.app.status_message);
    std::fs::write(&path, &whole).unwrap();
    for _ in 0..3 {
        poll(&mut h);
    }
    assert_eq!(h.app.page_count(), 4, "{}", h.app.status_message);
    // Opened by the reader, a cut file shows what is left of it and says so.
    let cut = h.dir.join("half.pdf");
    std::fs::write(&cut, &whole[..whole.windows(9).rposition(|w| w == b"startxref").unwrap()]).unwrap();
    h.app.open_path(cut);
    h.settle();
    assert!(h.app.session.as_ref().unwrap().repaired);
    assert!(h.app.status_message.starts_with("⚠ half.pdf was damaged and has been repaired: 4 pages."), "{}", h.app.status_message);
}

#[test]
fn review_results_stay_with_their_document() {
    let mut h = Harness::new();
    h.open_paper("a.pdf", &["First document"]);
    h.settle();
    let issue = glyphbind_core::peerreview::RefIssue { what: "zhang 2010".into(), problem: "never cited in the text".into(), page: 1 };
    h.app.ref_issues = Some(vec![issue.clone()]);
    h.app.ms_issues = Some(vec![issue]);
    // Another document (a new tab, then back): the findings of a.pdf are not shown for b.pdf.
    h.open_paper("b.pdf", &["Second document"]);
    h.settle();
    assert!(h.app.ref_issues.is_none() && h.app.ms_issues.is_none());
}

#[test]
fn presets_copy_pages_between_tabs_and_preview() {
    let mut h = Harness::new();
    h.open_paper("a.pdf", &["First document"]);
    h.open_paper("b.pdf", &["Second document"]);
    h.settle();
    assert_eq!(h.app.tabs.len(), 2);
    // b.pdf is active; copy its page 1 to the end of a.pdf (tab 0).
    let msg = h.app.copy_pages_to_tab(0, &[1]).unwrap();
    assert!(msg.contains("Copied 1 page"), "{msg}");
    h.app.switch_tab(0);
    h.frame();
    assert_eq!(h.app.page_count(), 2);
    assert!(h.app.is_dirty());

    // A workspace preset trims the rail; "Everything" brings all tools back.
    h.app.settings.workspace = Some("Reading".into());
    h.frame();
    assert!(h.find_text("Library", None).is_some() && h.find_text("Redact", None).is_none());
    h.app.settings.workspace = None;
    h.frame();
    assert!(h.find_text("Redact", None).is_some());

    // Before / after preview of a watermark, without changing the document.
    h.app.tool = Tool::Edit;
    h.frame();
    let edits = h.app.edits;
    let mut found = false;
    for _ in 0..30 {
        if let Some(r) = h.find_text("👁 Preview", None).filter(|r| r.center().y > 60.0 && r.center().y < SCREEN.y - 60.0) {
            h.click(r.center());
            found = true;
            break;
        }
        h.move_to(Pos2::new(SCREEN.x - 120.0, 450.0));
        h.frame_with(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, -300.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE }], Modifiers::NONE);
        // Let the smooth scroll come to rest before aiming.
        for _ in 0..20 {
            h.frame();
        }
    }
    assert!(found, "no preview button");
    h.frame();
    assert!(h.app.preview.is_some(), "{}", h.app.status_message);
    assert!(h.find_text("Preview:", None).is_some());
    assert_eq!(h.app.edits, edits, "the document was not changed");
}

/// Colours of line segments drawn within 12 px of `at` (the self-drawn pointer).
fn pointer_colours(out: &egui::FullOutput, at: Pos2) -> Vec<egui::Color32> {
    fn walk(s: &egui::Shape, at: Pos2, out: &mut Vec<egui::Color32>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, at, out)),
            egui::Shape::LineSegment { points, stroke } if points.iter().all(|p| p.distance(at) < 12.0) => {
                out.push(stroke.color);
            }
            _ => {}
        }
    }
    let mut v = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, at, &mut v);
    }
    v
}

#[test]
fn pointer_and_selection_stand_out_on_light_and_dark_pages() {
    let mut h = Harness::new();
    h.open_paper("white.pdf", &["Olivine to ringwoodite in shock veins"]);
    // The dark app theme used to make both pale: test with it on.
    h.app.dark = true;
    h.settle();
    let page = h.app.page_rect.expect("page").1;
    let at = page.lerp_inside(egui::vec2(0.6, 0.3));
    h.move_to(at);
    let out = h.frame().clone();
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::None, "the system pointer is hidden over the page");
    let cols = pointer_colours(&out, at);
    // The thick outline is light, the pointer itself black.
    assert!(cols.iter().any(|c| c.r() < 30 && c.g() < 30 && c.b() < 30 && c.a() == 255), "black pointer on white paper: {cols:?}");

    // A selection on white paper is a strong blue, whatever the app theme.
    let (a, b) = h.line_ends(0);
    h.drag(a, b);
    assert!(h.app.text_selection.is_some());
    let out = h.frame().clone();
    let want = super::ui::viewer::mark_fill(true);
    let [_, _, blue, alpha] = want.to_srgba_unmultiplied();
    assert!(alpha >= 80 && blue > 200, "a strong blue");
    fn fills(s: &egui::Shape, v: &mut Vec<egui::Color32>) {
        match s {
            egui::Shape::Vec(x) => x.iter().for_each(|s| fills(s, v)),
            egui::Shape::Rect(r) => v.push(r.fill),
            _ => {}
        }
    }
    let mut v = Vec::new();
    out.shapes.iter().for_each(|c| fills(&c.shape, &mut v));
    assert!(v.contains(&want), "the selection is painted in it");

    // Night reading: the page turns dark, the pointer white.
    h.app.text_selection = None;
    crate::render_worker::NIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
    h.app.page_view.clear();
    h.settle();
    let page = h.app.page_rect.expect("page").1;
    let at = page.lerp_inside(egui::vec2(0.6, 0.3));
    h.move_to(at);
    let out = h.frame().clone();
    crate::render_worker::NIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
    let cols = pointer_colours(&out, at);
    assert!(cols.contains(&egui::Color32::WHITE), "white pointer on dark paper: {cols:?}");
}

/// The welcome screen's sections share one centre line, a very long recent file name stays
/// inside its column, and every tool-rail label fits inside the rail (nothing spills past it).
#[test]
fn welcome_is_centred_and_the_rail_holds_its_labels() {
    let mut h = Harness::new();
    let long = "Acosta Maeda_2013_AM_The pressures and temperatures of meteorite impact_ Evidence from micro-Raman mapping of mineral phases in the strongly shocked Taiban ordinary chondrite.pdf";
    h.app.settings.recent.push(crate::settings::Recent { path: h.dir.join(long), page: 1, zoom: 1.0, fit_width: false, fit_page: true, spot: 0.0 });
    for _ in 0..4 {
        h.frame();
    }
    // Below the menu and toolbar, which carry the name too.
    let title = h.find_text("Glyphbind", Some(Rect::from_min_max(Pos2::new(100.0, 120.0), Pos2::new(SCREEN.x, SCREEN.y)))).expect("welcome title");
    let cards = h.find_text("Combine files", None).expect("cards");
    let recent = h.find_text("Recent files", None).expect("recent heading");
    let what = h.find_text("What you can do", None).expect("what you can do");
    let workspace = h.find_text("Workspace", None).expect("workspace row");
    let name = h.find_text("Acosta Maeda_2013", None).expect("recent name");
    let cx = title.center().x;
    for (what_, r) in [("Recent files", recent), ("What you can do", what)] {
        assert!((r.center().x - cx).abs() < 2.0, "{what_} is off centre: {} vs {cx}", r.center().x);
    }
    // The cards' column (3 × 210 + 2 × 16 wide) is centred on the title too.
    let col_left = cx - (3.0 * 210.0 + 2.0 * 16.0) / 2.0;
    assert!((cards.left() - 20.0 - (col_left + 210.0 + 16.0)).abs() < 3.0, "cards off centre");
    assert!(name.right() <= cx + 331.0 + 1.0, "the long file name runs out of its column: {name:?}");
    assert!(workspace.left() > col_left - 120.0, "workspace row not centred: {workspace:?}");
    // Tool rail labels.
    for label in ["Certificates", "Production", "Scan & OCR", "Fill & Sign"] {
        let r = h.find_text(label, Some(egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(120.0, 2000.0)))).unwrap_or_else(|| panic!("{label} not in the rail"));
        assert!(r.left() >= 0.0 && r.right() <= 86.0, "{label} spills out of the rail: {r:?}");
    }
}

/// The built-in manual: Ctrl+K lists its sections and opens one at its page; the search
/// window finds text in it and opens the manual with the search run.
#[test]
fn manual_opens_from_the_palette_and_the_search_window() {
    let mut h = Harness::new();
    h.app.palette = Some(("installing".into(), 0));
    h.frame();
    h.frame();
    h.click_text("Manual: 19. Installing Glyphbind", None);
    let name = |h: &Harness| h.app.session.as_ref().and_then(|s| s.path.as_ref()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    assert_eq!(name(&h).as_deref(), Some("Glyphbind User Manual.pdf"));
    let want = crate::manual::sections().iter().find(|s| s.title.starts_with("19. Installing")).unwrap().page;
    assert_eq!(h.app.selected_page, want);
    h.app.manual_search = Some("Bates".into());
    h.frame();
    h.frame();
    let hit = crate::manual::search("Bates", 60).into_iter().find(|x| !x.heading).unwrap();
    h.click_text(&format!("Page {} · ", hit.page), None);
    assert_eq!(h.app.selected_page, hit.page);
    assert_eq!(h.app.search_query, "Bates");
    assert!(h.app.manual_search.is_none(), "the search window closes after opening a result");
}

/// A highlight in the comment list must not make the tool panel grow frame after frame.
#[test]
fn comment_panel_keeps_its_width_with_comments() {
    let mut h = Harness::new();
    h.open_paper("w.pdf", &["Ringwoodite forms polycrystalline aggregates up to 40 um across along the vein and more words here"]);
    h.app.edit(|d| {
        let g = glyphbind_core::text::page_glyphs(d, 1)?;
        let lines = glyphbind_core::text::glyph_lines(&g);
        let b = lines[0].iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, g| [a[0].min(g.bbox[0]), a[1].min(g.bbox[1]), a[2].max(g.bbox[2]), a[3].max(g.bbox[3])]);
        glyphbind_core::annotations::add_text_markup(d, 1, &[b], glyphbind_core::annotations::TextMarkup::Highlight, [1.0, 0.9, 0.2], "Check against the Raman map", "K").map(|_| String::new())
    });
    h.app.tool = Tool::Comment;
    // The panel settles to its contents' width over the first frames; after that it must stay.
    for _ in 0..10 {
        h.frame();
    }
    let start = h.find_text("Comment", Some(egui::Rect::from_min_max(egui::pos2(300.0, 90.0), egui::pos2(1400.0, 140.0)))).expect("panel title").left();
    for _ in 0..30 {
        h.frame();
    }
    let end = h.find_text("Comment", Some(egui::Rect::from_min_max(egui::pos2(300.0, 90.0), egui::pos2(1400.0, 140.0)))).expect("panel title").left();
    assert!((start - end).abs() < 2.0, "the tool panel grew from x = {start} to x = {end}");
    // And it settles near its normal width (about 320 px of a 1400 px window), not at the cap.
    assert!(end > 1400.0 - 480.0, "the tool panel is {} px wide", 1400.0 - end);
}

/// A long comment wraps inside its card. (It once ran on one line 3000 px wide, which pushed
/// the whole Comment panel off the window: the Comment button seemed to do nothing.)
#[test]
fn a_long_comment_wraps_and_the_comment_panel_stays_in_the_window() {
    let mut h = Harness::new();
    h.open_paper("w.pdf", &["Ringwoodite forms polycrystalline aggregates"]);
    let long = "The transformation sequence needs a reference here, and the pressure estimate is not supported by the Raman data. ".repeat(6);
    h.app.edit(|d| glyphbind_core::annotations::add_note(d, 1, 0.5, 0.5, &long, "Reviewer 2").map(|_| String::new()));
    h.app.tool = Tool::Comment;
    for _ in 0..20 {
        h.frame();
    }
    // Its place on the page is known, for the pop-up shown when the pointer is over it.
    assert!(h.app.annotations[0].rect[2] > h.app.annotations[0].rect[0], "{:?}", h.app.annotations[0].rect);
    let title = h.find_text("Notes, highlights", None).expect("the Comment panel is not shown");
    assert!(title.left() > 1400.0 - 480.0 && title.right() <= 1400.0, "the Comment panel is at {title:?}");
    // The same list in the sidebar, where it is at the top and in sight.
    h.app.show_left = true;
    h.app.left_tab = crate::state::LeftTab::Comments;
    for _ in 0..5 {
        h.frame();
    }
    let card = h.find_text("pressure estimate", None).expect("the comment is not listed");
    assert!(card.right() < title.left() && card.height() > 60.0, "the comment's text is at {card:?}");
}

/// macOS and Linux have no Windows data protection: saving a password in a policy is refused
/// with a message that says what to do instead, and nothing is saved.
#[cfg(not(windows))]
#[test]
fn security_policy_with_passwords_is_refused_clearly_off_windows() {
    let mut h = Harness::new();
    h.app.policies_file = h.dir.join("policies.json");
    h.open_paper("p.pdf", &["Draft results"]);
    h.app.tool = Tool::Protect;
    h.frame();
    h.click_text("Security policies", None);
    h.app.protection.user_password = "Katol-2026".into();
    h.app.policy_name = "Group drafts".into();
    h.frame();
    h.click_text("Save password settings", None);
    assert!(h.app.status_message.contains("only possible on Windows") && h.app.status_message.contains("ask for them"), "{}", h.app.status_message);
    assert!(!h.app.policies_file.exists() || !std::fs::read_to_string(&h.app.policies_file).unwrap_or_default().contains("Katol-2026"));
}

/// The page panel folds away with « and comes back with » from the thin strip it leaves.
#[test]
fn page_panel_collapses_and_reopens() {
    for touch in [false, true] {
        crate::ui::TOUCH_TEST.set(touch);
        page_panel_folds();
    }
    crate::ui::TOUCH_TEST.set(false);
}

fn page_panel_folds() {
    let mut h = Harness::new();
    h.open_paper("c.pdf", &["Collapsible panel"]);
    h.frame();
    assert!(h.app.show_left);
    let left = egui::Rect::from_min_max(egui::pos2(0.0, 80.0), egui::pos2(500.0, 200.0));
    let (close, last) = (h.find_text("«", Some(left)).unwrap(), h.find_text("🔍", Some(left)).unwrap());
    assert!(close.left() - last.right() > 8.0, "the Search tab lies over the button: {last:?} {close:?}");
    h.click_text("«", Some(left));
    assert!(!h.app.show_left, "« collapses the panel");
    h.frame();
    h.click_text("»", Some(left));
    assert!(h.app.show_left, "» opens it again");
    // Also at its narrowest.
    let edge = h.find_text("«", Some(left)).unwrap().right() + 8.0;
    h.drag(Pos2::new(edge, 500.0), Pos2::new(100.0, 500.0));
    h.frames(3);
    h.click_text("«", Some(left));
    assert!(!h.app.show_left, "« collapses the narrowest panel");
}

/// As in Acrobat: tabs narrow to share the bar as more files open, at most 14 at a time; past
/// that, arrows move along them (no scroll bar), and every tab stays within the window.
#[test]
fn a_long_file_name_ends_before_the_menus() {
    let mut h = Harness::new();
    let p = h.write_paper(&format!("Title {}.pdf", "of a long paper ".repeat(12).trim()));
    h.app.open_path(p);
    h.settle();
    h.frame();
    let help = h.find_text("Help", None).expect("menus shown");
    let title = h.texts().into_iter().find(|(t, r)| t.contains("of a long paper") && (r.center().y - help.center().y).abs() < 8.0).expect("title shown").1;
    assert!(title.min.x > help.max.x && title.max.x <= SCREEN.x, "{title:?} beside {help:?}");
}

#[test]
fn tabs_share_the_bar_and_arrows_reach_the_rest() {
    let mut h = Harness::new();
    for i in 1..=3 {
        let p = h.write_paper(&format!("tab-{i:02}.pdf"));
        h.app.open_path(p);
    }
    h.settle();
    for _ in 0..4 {
        h.frame();
    }
    // A few tabs: full names, side by side.
    let y = h.find_text("tab-01", None).expect("first tab shown").center().y;
    let row = |h: &Harness, y: f32| -> Vec<(String, Rect)> {
        let mut v: Vec<_> = h.texts().into_iter().filter(|(t, r)| t.contains("tab-") && (r.center().y - y).abs() < 6.0).collect();
        v.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
        v
    };
    assert_eq!(row(&h, y).len(), 3);
    for i in 4..=20 {
        let p = h.write_paper(&format!("tab-{i:02}.pdf"));
        h.app.open_path(p);
    }
    h.settle();
    for _ in 0..4 {
        h.frame();
    }
    let tabs = row(&h, y);
    let names: Vec<&str> = tabs.iter().map(|(t, _)| t.as_str()).collect();
    assert!((8..=14).contains(&tabs.len()), "as many as fit, at most 14: {names:?}");
    let shown = tabs.len();
    let first: usize = names[0].trim_start_matches("tab-")[..2].parse().unwrap();
    assert!(tabs.iter().all(|(_, r)| r.max.x <= SCREEN.x), "every tab inside the window: {tabs:?}");
    assert!(tabs.windows(2).all(|w| w[0].1.max.x <= w[1].1.min.x + 0.5), "tabs do not overlap: {tabs:?}");
    // The newest (active) tab is in view; the oldest are reached with the left arrow.
    assert!(names.iter().any(|n| n.contains("tab-20")), "{names:?}");
    assert_eq!(first, 21 - shown, "the newest tabs are shown: {names:?}");
    let left = h.texts().into_iter().find(|(t, r)| t == "◀" && (r.center().y - y).abs() < 8.0).expect("left arrow").1;
    h.click(left.center());
    h.frame();
    let names: Vec<String> = row(&h, y).into_iter().map(|(t, _)| t).collect();
    let prev = format!("tab-{:02}", first - 1);
    assert!(names.iter().any(|n| n.contains(&prev)), "the left arrow shows one more tab on the left: {names:?}");
    assert_eq!(names.len(), shown);
    // Choosing a tab out of view (Ctrl+Tab wraps round to the first) brings it into view.
    h.app.switch_tab(0);
    h.frame();
    h.frame();
    let names: Vec<String> = row(&h, y).into_iter().map(|(t, _)| t).collect();
    assert!(names.iter().any(|n| n.contains("tab-01")), "{names:?}");
}

/// As in Acrobat's Recent list: tick several recent files and open them together.
#[test]
fn several_recent_files_open_together() {
    let mut h = Harness::new();
    let files: Vec<_> = (1..=4).map(|i| h.write_paper(&format!("recent-{i}.pdf"))).collect();
    for f in files.iter().rev() {
        h.app.settings.remember(crate::settings::Recent { path: f.clone(), page: 1, zoom: 1.0, fit_width: true, fit_page: false, spot: 0.0 });
    }
    h.frame();
    h.frame();
    // The start screen: tick two with their boxes, then open them.
    let boxes: Vec<Rect> = {
        let rows: Vec<Rect> = ["recent-1.pdf", "recent-3.pdf"].iter().map(|n| h.find_text(n, None).unwrap_or_else(|| panic!("{n} listed"))).collect();
        // The tick box is just left of the 📄 before the name.
        rows.iter().map(|r| Rect::from_center_size(Pos2::new(r.min.x - 34.0, r.center().y), Vec2::splat(4.0))).collect()
    };
    for b in &boxes {
        h.click(b.center());
    }
    h.frame();
    assert!(h.find_text("Open 2 ticked", None).is_some(), "two ticked");
    h.click_text("Open 2 ticked", None);
    h.frame();
    assert_eq!(h.app.tabs.len(), 2, "both opened, each in a tab");
    assert_eq!(h.app.file_name(), "recent-3.pdf");
    // The window (File → Open recent → Choose several…): Select all opens the rest too.
    crate::ui::topbar::open_recent_window(&h.ctx);
    h.frame();
    h.frame();
    for i in 1..=4 {
        assert!(h.find_text(&format!("recent-{i}.pdf"), None).is_some(), "the window lists recent-{i}.pdf");
    }
    // Shift-click ticks the run from the last one ticked.
    let name = |h: &Harness, i: usize| crate::actions::display_name(&h.app.settings.recent[i].path);
    let (top, bottom) = (name(&h, 0), name(&h, 3));
    // In the window (the status bar also shows a file's path).
    let title = h.find_text("Open recent files", None).unwrap();
    let window = Rect::from_min_max(Pos2::new(title.center().x - 300.0, title.min.y), Pos2::new(title.center().x + 300.0, title.min.y + 500.0));
    h.click_text(&top, Some(window));
    let p = h.find_text(&bottom, Some(window)).unwrap().center();
    h.move_to(p);
    h.frame_with(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT }], Modifiers::SHIFT);
    h.frame_with(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::SHIFT }], Modifiers::SHIFT);
    h.frame();
    assert!(h.find_text("Open 4 files", None).is_some(), "Shift-click ticks the run: {:?}", h.texts().into_iter().map(|t| t.0).filter(|t| t.starts_with("Open ")).collect::<Vec<_>>());
    h.click_text("Select all", None);
    h.click_text("Select all", None);
    h.frame();
    h.click_text("Open 4 files", None);
    h.frame();
    assert_eq!(h.app.tabs.len(), 4, "the two already open just show their tabs");
    assert!(h.find_text("Open recent files", None).is_none(), "the window closes");
}

#[test]
fn clicking_a_citation_goes_to_its_reference_in_every_view() {
    // Reported: hovering "Bosak et al., 2021" showed the reference, but the click did nothing in
    // continuous scrolling (the page in view took the jump back the same frame).
    let mut h = Harness::new();
    let mut doc = glyphbind_core::pages::blank_document(595.0, 842.0);
    for p in 1..6 {
        glyphbind_core::pages::insert_blank_page(&mut doc, p, 595.0, 842.0).unwrap();
    }
    let st = glyphbind_core::stamp::TextStyle { size: 14.0, ..Default::default() };
    // The citation is broken over two lines; its second half is clicked.
    let body = vec!["as was shown before by Sharp et".to_string(), "al. (1999) in shock veins.".to_string()];
    glyphbind_core::stamp::add_text_block(&mut doc, 1, 0.1, 0.6, &body, &st, 24.0).unwrap();
    let refs: Vec<String> = ["References", "Chen M, Sharp TG (2004) Shock vein minerals. Nature 375:1-3", "Sharp TG, El Goresy A, Wopenka B (1999) A post-stishovite", "   SiO2 polymorph. Science 284:1511-1513"].iter().map(|s| s.to_string()).collect();
    glyphbind_core::stamp::add_text_block(&mut doc, 6, 0.1, 0.1, &refs, &st, 20.0).unwrap();
    let path = h.dir.join("cites.pdf");
    doc.save(&path).unwrap();
    h.app.open_path(path);
    h.settle();
    for _ in 0..200 {
        if h.app.cites.is_some() {
            break;
        }
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.cites.is_some(), "the reference list was never found");
    let spot = h.app.page_citations(1).into_iter().nth(1).expect("no broken citation found on page 1");
    let (s, doc) = (&h.app.session, &h.app.session.as_ref().unwrap().document);
    let _ = s;
    let a = glyphbind_core::stamp::page_user_to_frac(doc, 1, spot.bbox[0], spot.bbox[1]).unwrap();
    let b = glyphbind_core::stamp::page_user_to_frac(doc, 1, spot.bbox[2], spot.bbox[3]).unwrap();
    let cite = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    for mode in [crate::state::ViewMode::Continuous, crate::state::ViewMode::Rendered] {
        h.app.view_mode = mode;
        h.app.select_page(1);
        h.app.cite_back = None;
        for _ in 0..8 {
            h.frame();
        }
        if mode == crate::state::ViewMode::Continuous {
            // Read on a little way down, as a reader would before meeting the citation.
            h.app.scroll_by = 300.0;
            for _ in 0..4 {
                h.frame();
            }
        } else {
            // A whole page in view, so the citation low on it is on screen.
            h.app.fit_width = false;
            h.app.fit_page = true;
            for _ in 0..4 {
                h.frame();
            }
        }
        let reading_at = h.app.cont_offset;
        // Two clicks on the page give the page-to-screen mapping.
        let (p, q) = (Pos2::new(780.0, 300.0), Pos2::new(900.0, 600.0));
        h.click(p);
        let fp = h.app.zoom_click.filter(|z| z.0 == 1).expect("first click missed page 1").1;
        h.click(q);
        let fq = h.app.zoom_click.filter(|z| z.0 == 1).expect("second click missed page 1").1;
        let at = Pos2::new(
            p.x + ((cite.0 - fp.0) * (q.x - p.x) as f64 / ((fq.0 - fp.0))) as f32,
            p.y + ((cite.1 - fp.1) * (q.y - p.y) as f64 / ((fq.1 - fp.1))) as f32,
        );
        h.click(at);
        for _ in 0..6 {
            h.frame();
        }
        assert_eq!(h.app.selected_page, 6, "{mode:?}: the click on the citation did not stay on the reference page");
        assert_eq!(h.app.cite_back, Some(1), "{mode:?}: no way back to the citation");
        h.click_text("Back to page 1", None);
        for _ in 0..4 {
            h.frame();
        }
        assert_eq!(h.app.selected_page, 1, "{mode:?}: Back did not return to page 1");
        if mode == crate::state::ViewMode::Continuous {
            assert!((h.app.cont_offset - reading_at).abs() < 2.0, "Back went to {} instead of the spot read at {reading_at}", h.app.cont_offset);
        }
    }
}

/// Links of a PDF (made by Word, LaTeX, …): a web address opens in the browser, a link inside the
/// file goes to its page with a way back, and anything else is never opened.
#[test]
fn links_on_the_page_can_be_clicked() {
    use glyphbind_core::annotations::{add_link, LinkTarget};
    let mut h = Harness::new();
    let mut doc = glyphbind_core::pages::blank_document(595.0, 842.0);
    glyphbind_core::pages::insert_blank_page(&mut doc, 1, 595.0, 842.0).unwrap();
    for (top, to) in [(0.05, LinkTarget::Url("https://example.org/a?b=1&c=2".into())), (0.15, LinkTarget::Url("file:///C:/Windows/notepad.exe".into())), (0.25, LinkTarget::Page(2))] {
        add_link(&mut doc, 1, (0.1, top), (0.9, top + 0.05), &to).unwrap();
    }
    let path = h.dir.join("links.pdf");
    doc.save(&path).unwrap();
    h.app.open_path(path);
    h.settle();
    let click_at = |h: &mut Harness, y: f32| {
        let r = h.app.page_rect.unwrap().1;
        let p = Pos2::new(r.center().x, r.top() + y * r.height());
        h.move_to(p);
        h.button(p, PointerButton::Primary, true);
        h.button(p, PointerButton::Primary, false);
        let mut opened = Vec::new();
        for _ in 0..4 {
            opened.extend(h.last.as_ref().unwrap().platform_output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::OpenUrl(u) => Some(u.url.clone()),
                _ => None,
            }));
            h.frame();
        }
        opened
    };
    let opened = click_at(&mut h, 0.075);
    if cfg!(mobile) {
        // Handed to Android itself, which this test program is not connected to as the app is.
        assert!(h.app.status_message.starts_with('⚠'), "{}", h.app.status_message);
    } else {
        assert_eq!(opened, ["https://example.org/a?b=1&c=2"]);
    }
    assert!(click_at(&mut h, 0.175).is_empty());
    assert!(h.app.status_message.contains("Not opened"), "{}", h.app.status_message);
    assert!(click_at(&mut h, 0.275).is_empty());
    assert_eq!((h.app.selected_page, h.app.cite_back), (2, Some(1)));
    // A link or bookmark that names a height brings that height near the top of the view,
    // also with one page at a time, coming from another page.
    h.app.fit_page = false;
    h.app.fit_width = false;
    h.app.zoom = 2.0;
    for (y, page) in [(500.0, 1), (400.0, 2), (450.0, 1)] {
        h.app.show_spot(page, Some(y));
        h.settle();
        let (p, img) = h.app.page_rect.unwrap();
        assert_eq!((p, h.app.jump_to), (page, None));
        let shown = img.top() + (842.0 - y as f32) * 2.0; // where that height is on the screen
        let view = h.app.view_scroll.1.y;
        let from_top = 20.0 + (842.0 - y as f32) * 2.0 - h.app.view_scroll.0.y;
        assert!(shown > 0.0 && (from_top - view * 0.1).abs() < 12.0, "page {page}: {from_top} of {view}");
    }
    h.app.view_mode = crate::state::ViewMode::Continuous;
    h.frame();
    let mut at = |y: f64| {
        h.app.show_spot(1, Some(y));
        for _ in 0..4 {
            h.frame();
        }
        assert_eq!(h.app.selected_page, 1);
        h.app.cont_offset
    };
    let (a, b, c) = (at(600.0), at(500.0), at(400.0));
    assert!(b - a > 50.0 && ((c - b) - (b - a)).abs() < 2.0, "{a} {b} {c}");
}

/// The sidebar search: options and results sit right under the box (a full-height row once
/// centred the box and pushed them out of a short window).
#[test]
fn search_results_sit_under_the_search_box() {
    let mut h = Harness::new();
    h.open_paper("s.pdf", &["olivine and ringwoodite", "more olivine"]);
    h.app.left_tab = crate::state::LeftTab::Search;
    h.app.search_query = "olivine".into();
    let ctx = h.ctx.clone();
    h.app.start_search(&ctx);
    for _ in 0..200 {
        h.frame();
        if h.app.search_done {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.frame();
    h.frame();
    let opts = h.find_text("Whole words", None).expect("search options not shown");
    let hit = h.find_text("Page 1", None).expect("result not shown");
    assert!(opts.top() < 250.0 && hit.top() < 400.0, "options at {opts:?}, result at {hit:?}");
}

/// Find goes to the match itself on a zoomed page, F3 and Enter to the next and back round, and
/// a click on a result to that one.
#[test]
fn find_goes_from_match_to_match() {
    let mut h = Harness::new();
    let mut doc = glyphbind_core::pages::blank_document(595.0, 842.0);
    glyphbind_core::pages::insert_blank_page(&mut doc, 1, 595.0, 842.0).unwrap();
    let style = glyphbind_core::stamp::TextStyle { size: 12.0, ..Default::default() };
    for (page, y, text) in [(1, 0.9, "the last olivine of page one"), (1, 0.2, "Olivine comes first"), (2, 0.8, "olivines and olivine")] {
        glyphbind_core::stamp::add_text_at(&mut doc, page, 0.1, y, text, &style).unwrap();
    }
    let path = h.dir.join("find.pdf");
    doc.save(&path).unwrap();
    h.app.open_path(path);
    h.settle();
    for mode in [crate::state::ViewMode::Rendered, crate::state::ViewMode::Continuous] {
        h.app.view_mode = mode;
        h.app.select_page(1);
        h.app.fit_width = false;
        h.app.fit_page = false;
        h.app.zoom = 2.0;
        h.app.search_opts.whole_words = true;
        h.app.search_query = "olivine".into();
        let ctx = h.ctx.clone();
        h.app.start_search(&ctx);
        for _ in 0..300 {
            h.frame();
            if h.app.search_done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(h.app.search_hits.len(), 3, "\"olivines\" is another word");
        // Every hit in turn, then round to the first: the marked place is the word, and in view.
        let mut seen = Vec::new();
        for _ in 0..4 {
            // (Longer where the page is drawn slowly, as in Android's emulator.)
            for k in 0..400 {
                h.frame();
                if k >= 12 && h.app.jump_to.is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let (page, r, _) = h.app.cite_flash.expect("no place shown");
            assert_eq!(h.app.selected_page, page);
            assert!(h.app.jump_to.is_none());
            assert!(r[2] - r[0] < 60.0 && r[3] - r[1] < 20.0, "{r:?}");
            seen.push((page, r[0] as i32, r[1] as i32));
            h.app.step_hit(false);
        }
        assert_eq!(seen[0], seen[3]);
        assert!(seen[0] != seen[1] && seen[1].0 == 1 && seen[2].0 == 2, "{seen:?}");
        h.app.show_hit(2);
        h.app.step_hit(true);
        assert_eq!(h.app.search_at, Some(1));
        h.app.search_or_next(&ctx);
        assert_eq!(h.app.search_at, Some(2), "Enter again goes on");
    }
}

/// A sticky note placed without text opens for typing in the comment list, and a comment's
/// text can be changed afterwards. (A note placed first and typed second stayed empty.)
#[test]
fn a_new_sticky_note_is_typed_in_its_card_and_can_be_changed_later() {
    let mut h = Harness::new();
    let path = h.open_paper("n.pdf", &["Ringwoodite forms polycrystalline aggregates"]);
    h.app.edit(|d| glyphbind_core::annotations::add_note(d, 1, 0.5, 0.5, "", "K").map(|_| String::new()));
    h.app.start_comment_edit(1, None);
    assert_eq!(h.app.tool, Tool::Comment);
    for _ in 0..6 {
        h.frame();
    }
    let right = Some(Rect::from_min_max(egui::pos2(900.0, 100.0), egui::pos2(1400.0, 900.0)));
    h.app.edit_comment.as_mut().expect("the note's text box is open").2 = "Check the Raman band".into();
    h.click_text("Save", right);
    h.frame();
    assert_eq!(h.app.annotations[0].contents, "Check the Raman band");
    assert!(h.app.edit_comment.is_none());
    // Later: Edit on the card opens the same box with the text in it; Cancel leaves it alone.
    h.click_text("Edit", right);
    h.frame();
    assert_eq!(h.app.edit_comment.as_ref().map(|e| e.2.as_str()), Some("Check the Raman band"));
    h.click_text("Cancel", right);
    h.frame();
    assert_eq!(h.app.annotations[0].contents, "Check the Raman band");
    // A file that is not a PDF, and a PDF cut short, are named plainly.
    let txt = h.dir.join("notes.txt");
    std::fs::write(&txt, "not a pdf").unwrap();
    assert_eq!(glyphbind_core::DocumentSession::open(&txt).err().map(|e| e.to_string()).as_deref(), Some("notes.txt is not a PDF file."));
    let cut = h.dir.join("cut.pdf");
    std::fs::write(&cut, &std::fs::read(&path).unwrap()[..200]).unwrap();
    let e = glyphbind_core::DocumentSession::open(&cut).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.starts_with("cut.pdf is damaged or incomplete"), "{e}");
}

/// A comment's card says where it belongs (the words it marks) and takes you there: its title
/// brings the comment to the middle of the page view and outlines it; a click on the comment
/// on the page picks its card.
#[test]
fn a_comment_card_quotes_its_words_and_shows_the_comment_on_the_page() {
    let mut h = Harness::new();
    h.open_paper("q.pdf", &["Ringwoodite forms polycrystalline aggregates", "and more words on a second line here"]);
    h.app.edit(|d| {
        let g = glyphbind_core::text::page_glyphs(d, 1)?;
        let lines = glyphbind_core::text::glyph_lines(&g);
        let b = lines[0].iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, g| [a[0].min(g.bbox[0]), a[1].min(g.bbox[1]), a[2].max(g.bbox[2]), a[3].max(g.bbox[3])]);
        glyphbind_core::annotations::add_text_markup(d, 1, &[b], glyphbind_core::annotations::TextMarkup::Highlight, [1.0, 0.9, 0.2], "Check against the Raman map", "K").map(|_| String::new())
    });
    h.app.show_left = true;
    h.app.left_tab = crate::state::LeftTab::Comments;
    for _ in 0..8 {
        h.frame();
    }
    let a = h.app.annotations[0].clone();
    assert!(!a.quads.is_empty());
    assert!(h.find_text("\u{201c}Ringwoodite forms", None).is_some(), "the marked words are not on the card: {:?}", h.app.comment_where);
    h.click_text("Highlight \u{b7} page 1", None);
    assert_eq!(h.app.comment_focus.map(|f| (f.0, f.1)), Some((1, a.index)));
    assert_eq!(h.app.cite_flash.map(|f| (f.0, f.1)), Some((1, a.rect)));
    for _ in 0..3 {
        h.frame();
    }
    assert!(h.app.jump_to.is_none(), "the page view did not take the jump");
    // On the page: a click on the highlight picks its card.
    h.app.comment_focus = None;
    let (from, to) = h.line_ends(0);
    h.click(Pos2::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0));
    h.frame();
    assert_eq!(h.app.comment_focus.map(|f| (f.0, f.1)), Some((1, a.index)));
    // Continuous scrolling takes the jump as well.
    h.app.view_mode = crate::state::ViewMode::Continuous;
    h.frame();
    h.app.show_comment(1, a.index);
    h.frame();
    h.frame();
    assert!(h.app.jump_to.is_none());
}

/// The Text box tool with nothing prepared in the panel: a click opens a box on the page, the
/// text is typed there, and it is placed in a colour that can be read. (It used to do nothing
/// but a status-bar warning, and with text it wrote in highlighter yellow.)
#[test]
fn a_text_box_is_typed_on_the_page_where_it_was_clicked() {
    let mut h = Harness::new();
    h.open_paper("t.pdf", &["Ringwoodite forms polycrystalline aggregates"]);
    h.app.click_tool = ClickTool::FreeText;
    let page = h.app.page_rect.expect("page on screen").1;
    h.click(page.center());
    assert!(h.app.type_box.is_some(), "no box to type in: {}", h.app.status_message);
    h.frame(); // the box takes the cursor
    h.frame_with(vec![Event::Text("Check this band".into())], Modifiers::NONE);
    assert!(h.app.annotations.is_empty(), "placed before the typing was finished");
    // A click on the page places it, and does not start another one.
    h.click(page.center() - egui::vec2(0.0, 150.0));
    assert!(h.app.type_box.is_none());
    let boxes: Vec<_> = h.app.annotations.iter().filter(|a| a.subtype == "FreeText").collect();
    assert_eq!(boxes.len(), 1, "{}", h.app.status_message);
    assert_eq!(boxes[0].contents, "Check this band");
    // Esc leaves nothing behind.
    h.click(page.center());
    h.frame();
    h.frame_with(vec![Event::Text("no".into())], Modifiers::NONE);
    h.frame_with(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    assert!(h.app.type_box.is_none());
    assert_eq!(h.app.annotations.len(), 1);
    // The default colour is the highlighter's yellow: the text itself is black.
    let doc = &h.app.session.as_ref().unwrap().document;
    let ap = doc.objects.values().filter_map(|o| o.as_stream().ok()).filter_map(|s| s.decompressed_content().ok().or_else(|| Some(s.content.clone()))).map(|c| String::from_utf8_lossy(&c).into_owned()).find(|c| c.contains("Check this band")).expect("the box's drawing");
    assert!(ap.contains("0 0 0 rg"), "{ap}");
}

/// "Highlight with a note" on selected words makes the highlight and opens its note for typing.
#[test]
fn highlight_with_a_note_opens_the_note_for_typing() {
    let mut h = Harness::new();
    h.open_paper("hn.pdf", &["Ringwoodite forms polycrystalline aggregates"]);
    let lines = glyphbind_core::text::select_between(&h.app.glyphs(1), (0.0, 842.0), (595.0, 0.0));
    assert!(!lines.is_empty());
    h.app.text_selection = crate::state::TextSelection::of_lines(1, lines);
    let ctx = h.ctx.clone();
    crate::ui::viewer::apply_selection(&ctx, &mut h.app, crate::ui::viewer::SelAction::Note);
    let a = &h.app.annotations[0];
    assert_eq!((a.subtype.as_str(), a.contents.as_str()), ("Highlight", ""));
    assert_eq!(h.app.edit_comment.as_ref().map(|e| (e.0, e.1)), Some((1, a.index)));
}

/// Every label in the tool rail fits at its full size (11.5 pt); a shrunk label is hard to read.
#[test]
fn rail_labels_fit_at_full_size() {
    let mut h = Harness::new();
    h.frame();
    let font = egui::FontId::proportional(11.5);
    let too_wide: Vec<(&str, f32)> = Tool::ALL
        .iter()
        .map(|t| (t.rail_label(), h.ctx.fonts_mut(|f| f.layout_no_wrap(t.rail_label().to_string(), font.clone(), egui::Color32::WHITE).size().x)))
        .filter(|(_, w)| *w > 86.0 - 8.0 - 4.0)
        .collect();
    assert!(too_wide.is_empty(), "{too_wide:?}");
}

#[test]
fn a_crashed_job_is_reported() {
    let mut h = Harness::new();
    h.open_paper("job.pdf", &["Text"]);
    let ctx = h.ctx.clone();
    h.app.spawn_job(&ctx, "Exporting images", || panic!("expected by the test"));
    for _ in 0..200 {
        h.frame();
        if h.app.jobs.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.jobs.is_empty(), "the crashed job never ended");
    assert!(h.app.status_message.contains("Exporting images: stopped by an error"), "{}", h.app.status_message);
}

#[test]
fn a_copy_that_cannot_be_recovered_is_kept() {
    let mut h = Harness::new();
    let offer = |name: &str, bytes: &[u8]| {
        let pdf = h.dir.join(name);
        std::fs::write(&pdf, bytes).unwrap();
        crate::recovery::Recovery { pdf, original: None, saved_at: 0, pid: 0, protected: true }
    };
    let bad = offer("bad.pdf", b"%PDF-1.7 cut short");
    h.app.recovery_offer = vec![bad.clone()];
    for _ in 0..3 {
        h.frame();
    }
    let r = h.texts().into_iter().find(|(t, _)| t == "Recover").unwrap().1;
    h.click(r.center());
    for _ in 0..3 {
        h.frame();
    }
    assert!(bad.pdf.is_file(), "the only copy was deleted");
    assert_eq!(h.app.recovery_offer.len(), 1);
    assert!(h.find_text("The copy of the new document is damaged", None).is_some(), "the reason is not shown");
    let r = h.texts().into_iter().find(|(t, _)| t == "Discard").unwrap().1;
    h.click(r.center());
    for _ in 0..3 {
        h.frame();
    }
    assert!(!bad.pdf.exists() && h.app.recovery_offer.is_empty());

    // A good copy opens as unsaved changes, and stays on disk until they are saved.
    let good = crate::recovery::Recovery { pdf: h.write_paper("good.pdf"), ..bad };
    h.app.recovery_offer = vec![good];
    for _ in 0..3 {
        h.frame();
    }
    let r = h.texts().into_iter().find(|(t, _)| t == "Recover").unwrap().1;
    h.click(r.center());
    for _ in 0..3 {
        h.frame();
    }
    assert!(h.app.is_dirty() && h.app.recovery_offer.is_empty());
    assert!(h.app.status_message.contains("password was not kept"), "{}", h.app.status_message);
    let id = h.app.session.as_ref().unwrap().id;
    assert!(crate::recovery::slot(None, id).is_file(), "no copy while the changes are unsaved");
    h.app.close_document();
    assert!(!crate::recovery::slot(None, id).exists());
}

#[test]
fn a_crash_keeps_the_recovery_copy() {
    let copy = |crash: bool| {
        let mut h = Harness::new();
        h.open_paper("job.pdf", &["Text"]);
        let s = h.app.session.as_ref().unwrap();
        let pdf = crate::recovery::slot(s.path.as_deref(), s.id);
        std::fs::create_dir_all(pdf.parent().unwrap()).unwrap();
        std::fs::write(&pdf, b"changes").unwrap();
        let h = std::panic::AssertUnwindSafe(h);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _h = h;
            assert!(!crash, "expected by the test");
        }));
        let kept = pdf.exists();
        std::fs::remove_file(&pdf).ok();
        kept
    };
    assert!(copy(true), "a crash deleted the copy");
    assert!(!copy(false), "a clean exit left the copy");
}

#[test]
fn renaming_can_change_only_the_letter_case() {
    let mut h = Harness::new();
    let path = h.write_paper("paper one.pdf");
    h.app.open_path(path);
    crate::actions::rename_current(&mut h.app, "Paper One.pdf");
    assert_eq!(h.app.status_message, "Renamed to Paper One.pdf");
    h.write_paper("taken.pdf");
    crate::actions::rename_current(&mut h.app, "taken.pdf");
    assert!(h.app.status_message.contains("already exists"));
}

/// Reported: in continuous scrolling the view jumped whenever the next (or previous) page
/// came into view. The wheel must move it steadily, down and up again.
#[test]
fn wheel_scrolling_glides_over_page_boundaries() {
    let mut h = Harness::new();
    h.open_blank("glide.pdf", &[(595.0, 842.0); 6]);
    for dir in [-1.0_f32, 1.0] {
        let mut pages = std::collections::BTreeSet::new();
        h.move_to(Pos2::new(SCREEN.x / 2.0, SCREEN.y / 2.0));
        for _ in 0..400 {
            let before = h.app.cont_offset;
            h.wheel(dir * 30.0);
            let by = h.app.cont_offset - before;
            assert!(by * dir <= 0.5 && by.abs() < 60.0, "jumped by {by} at offset {before}, page {}", h.app.selected_page);
            pages.insert(h.app.selected_page);
        }
        assert_eq!(pages.len(), 6, "pages passed: {pages:?}");
    }
}

/// A page chosen (box, keys, sidebar) is shown from its top and stays the current one, also
/// when the pages are so small, or so near the end, that the middle of the view is another's.
#[test]
fn a_chosen_page_stays_chosen_and_pairs_turn_together() {
    let mut h = Harness::new();
    h.open_blank("small.pdf", &[(595.0, 842.0); 12]);
    h.app.fit_width = false;
    h.app.zoom = 0.2;
    for _ in 0..4 {
        h.frame();
    }
    for p in [3, 12, 7] {
        h.app.select_page(p);
        for _ in 0..8 {
            h.frame();
        }
        assert_eq!(h.app.selected_page, p, "at 20 %");
    }
    // Two pages side by side: → goes to the next pair (it was stuck on the first one).
    h.app.zoom = 0.8;
    h.app.view_mode = crate::state::ViewMode::TwoPage;
    h.app.select_page(1);
    for want in [3, 5] {
        h.key(egui::Key::ArrowRight);
        assert_eq!(h.app.selected_page, want);
    }
    h.key(egui::Key::ArrowLeft);
    assert_eq!(h.app.selected_page, 3);
    // Changing the view stays at the spot being read.
    h.app.scroll_by = 100.0;
    h.frames(20);
    let (page, spot) = (h.app.selected_page, h.app.page_spot);
    h.app.view_mode = crate::state::ViewMode::Continuous;
    h.frames(6);
    assert!(h.app.selected_page == page && (h.app.page_spot - spot).abs() < 0.01, "was on {page} at {spot}, now {} at {}", h.app.selected_page, h.app.page_spot);
}

/// Pages of different sizes: the zoom must not change while scrolling from one to another.
#[test]
fn fit_page_keeps_one_zoom_while_scrolling() {
    let mut h = Harness::new();
    h.open_blank("mixed.pdf", &[(595.0, 842.0), (1190.0, 842.0), (595.0, 842.0), (420.0, 595.0)]);
    h.app.fit_width = false;
    h.app.fit_page = true;
    h.frames(6);
    let zoom = h.app.zoom;
    h.move_to(Pos2::new(SCREEN.x / 2.0, SCREEN.y / 2.0));
    for _ in 0..150 {
        h.wheel(-30.0);
        assert_eq!(h.app.zoom, zoom, "on page {}", h.app.selected_page);
    }
    assert!(h.app.selected_page >= 3);
}

/// Page Down reads on by a screen, the arrows by a little; Home works from partway down page 1.
#[test]
fn keys_scroll_the_text_without_skipping_any() {
    let mut h = Harness::new();
    h.open_blank("keys.pdf", &[(595.0, 842.0); 5]);
    let mut was = h.app.cont_offset;
    for k in 0..6 {
        h.key(egui::Key::PageDown);
        h.frames(25);
        let by = h.app.cont_offset - was;
        assert!(by > 100.0 && by < h.app.view_size.y, "Page Down {k} moved {by} of a {} view", h.app.view_size.y);
        was = h.app.cont_offset;
    }
    h.key(egui::Key::ArrowUp);
    h.frames(25);
    assert!((was - h.app.cont_offset - 60.0).abs() < 1.0);
    h.key(egui::Key::Home);
    h.frames(4);
    assert!(h.app.cont_offset < 1.0 && h.app.selected_page == 1);
    h.key(egui::Key::ArrowDown);
    h.frames(25);
    h.key(egui::Key::Home);
    h.frames(4);
    assert!(h.app.cont_offset < 1.0, "Home from partway down page 1: {}", h.app.cont_offset);
    h.key(egui::Key::End);
    h.frames(6);
    assert_eq!(h.app.selected_page, 5);
}

/// Another tab and back, or the file closed and opened again: at the same spot of the page.
#[test]
fn tabs_and_reopened_files_return_to_the_spot_read() {
    let mut h = Harness::new();
    h.open_blank("one.pdf", &[(595.0, 842.0); 5]);
    h.app.select_page(3);
    h.frames(4);
    h.app.scroll_by = 200.0;
    h.frames(25);
    let (page, at) = (h.app.selected_page, h.app.cont_offset);
    h.open_blank("two.pdf", &[(595.0, 842.0); 5]);
    assert!(h.app.selected_page == 1 && h.app.cont_offset < 1.0, "a new file starts at its top, not at {}", h.app.cont_offset);
    h.app.switch_tab(0);
    h.frames(6);
    assert!(h.app.selected_page == page && (h.app.cont_offset - at).abs() < 2.0, "tab: {} instead of {at}", h.app.cont_offset);
    h.app.close_tab();
    h.app.open_path(h.dir.join("one.pdf"));
    h.frames(6);
    assert!(h.app.selected_page == page && (h.app.cont_offset - at).abs() < 2.0, "reopened: {} instead of {at}", h.app.cont_offset);
}

/// Clicking into the page box and then on the page goes nowhere; Enter goes to the page's top.
#[test]
fn leaving_the_page_box_does_not_move_the_view() {
    let mut h = Harness::new();
    h.open_blank("box.pdf", &[(595.0, 842.0); 5]);
    h.app.select_page(2);
    h.frames(4);
    h.app.scroll_by = 150.0;
    h.frames(25);
    let at = h.app.cont_offset;
    let total = h.find_text("/ 5", None).expect("page count");
    h.click(total.left_center() - Vec2::new(20.0, 0.0));
    assert!(h.ctx.memory(|m| m.focused().is_some()), "the page box was not clicked");
    h.click(Pos2::new(SCREEN.x / 2.0, SCREEN.y / 2.0));
    h.frames(4);
    assert!((h.app.cont_offset - at).abs() < 1.0, "moved from {at} to {}", h.app.cont_offset);
}

/// Reading a long document keeps bitmaps of the pages around the view only.
#[test]
fn scrolling_does_not_pile_up_page_bitmaps() {
    let mut h = Harness::new();
    h.open_blank("long.pdf", &[(595.0, 842.0); 40]);
    for p in 1..=40 {
        h.app.select_page(p);
        h.frames(3);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let kept = h.app.strip.kept();
    assert!((1..=12).contains(&kept), "{kept} pages kept");
}

/// Frame times while wheeling through a real paper, down and up (GLYPHBIND_SCROLL_PDF):
/// cargo test --release -p glyphbind-app scroll_frame_times -- --ignored --nocapture
#[test]
#[ignore]
fn scroll_frame_times() {
    let Ok(path) = std::env::var("GLYPHBIND_SCROLL_PDF") else { return };
    let mut h = Harness::new();
    h.app.open_path(path.into());
    h.app.view_mode = crate::state::ViewMode::Continuous;
    h.ctx.set_pixels_per_point(1.5);
    crate::render_worker::NIGHT.store(std::env::var("GLYPHBIND_NIGHT").is_ok(), std::sync::atomic::Ordering::Relaxed);
    for _ in 0..100 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.move_to(Pos2::new(SCREEN.x / 3.0, SCREEN.y / 3.0));
    for dir in [-1.0_f32, 1.0] {
        let mut times = Vec::new();
        for _ in 0..600 {
            let page = h.app.selected_page;
            let t = std::time::Instant::now();
            h.wheel(dir * 40.0);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            times.push((ms, page, h.app.selected_page));
            std::thread::sleep(std::time::Duration::from_millis(16).saturating_sub(t.elapsed()));
        }
        times.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!("median {:.1} ms; slowest (ms, page before, after): {:.1?}", times[300].0, &times[..12]);
    }
}

/// One page at a time: the next page is shown from its top, not as far down as the last one was.
#[test]
fn single_pages_turn_to_the_top_of_the_next() {
    let mut h = Harness::new();
    h.open_blank("turn.pdf", &[(595.0, 842.0); 4]);
    h.app.view_mode = crate::state::ViewMode::Rendered;
    h.app.fit_width = true;
    h.settle();
    h.app.scroll_by = 300.0;
    h.frames(6);
    assert!(h.app.view_scroll.0.y > 250.0, "scrolled to {}", h.app.view_scroll.0.y);
    h.key(egui::Key::PageDown);
    h.settle();
    assert_eq!(h.app.selected_page, 2);
    assert!(h.app.view_scroll.0.y < 1.0, "page 2 opened {} down", h.app.view_scroll.0.y);
    // The spot read is kept on the way to the scrolling view.
    h.app.scroll_by = 300.0;
    h.frames(6);
    h.app.view_mode = crate::state::ViewMode::Continuous;
    h.frames(6);
    assert!(h.app.selected_page == 2 && h.app.page_spot > 0.1, "page {} at {}", h.app.selected_page, h.app.page_spot);
    let spot = h.app.page_spot;
    h.app.view_mode = crate::state::ViewMode::Rendered;
    h.settle();
    let y = (h.app.view_scroll.0.y - 4.0) / (842.0 * h.app.zoom);
    assert!(h.app.selected_page == 2 && (y - spot).abs() < 0.03, "back in single pages at {y} instead of {spot}");
}

/// Zooming in settles at once, on the spot zoomed at, and the last page does not bounce.
#[test]
fn the_view_rests_after_zooming_and_jumping() {
    for mode in [crate::state::ViewMode::Continuous, crate::state::ViewMode::Rendered] {
        let mut h = Harness::new();
        h.open_blank("rest.pdf", &[(595.0, 842.0); 2]);
        h.app.view_mode = mode;
        if mode == crate::state::ViewMode::Rendered {
            h.settle();
        }
        let offset = |h: &Harness| if mode == crate::state::ViewMode::Continuous { h.app.cont_offset } else { h.app.view_scroll.0.y };
        h.app.scroll_by = 5000.0; // to the end
        h.frames(30);
        h.app.fit_width = false;
        h.app.zoom = 4.0;
        h.frame();
        let at = offset(&h);
        h.frames(10);
        assert!((offset(&h) - at).abs() < 2.0, "{mode:?}: slid from {at} to {} after zooming in", offset(&h));
        h.app.select_page(2);
        if mode == crate::state::ViewMode::Rendered {
            h.settle(); // a page chosen is shown from its top once its picture is there
        }
        h.frames(20);
        let at = offset(&h);
        h.frames(10);
        assert!((offset(&h) - at).abs() < 0.5, "{mode:?}: the page drifted");
    }
}

/// Every tool's panel fits its width: no button or text runs past the window's right edge,
/// where it would be cut off and could not be pressed. Checked while a page tool is in use, when
/// the panel keeps its width (otherwise it widens to its widest row).
#[test]
fn no_panel_is_cut_off_at_the_right_edge() {
    panels_fit(SCREEN);
    panels_fit(Vec2::new(412.0, 9000.0)); // a phone's width, and high enough to draw every row
}

fn panels_fit(screen: Vec2) {
    let mut h = Harness::new();
    h.screen = screen;
    h.open_paper("w.pdf", &["Olivine and ringwoodite"]);
    h.app.measurements.push(crate::state::Measurement { page: 1, points: vec![(0.2, 0.2), (0.6, 0.2)], area: true, size_pt: 123456.789, perimeter_pt: 98.0 });
    let mut cut = Vec::new();
    for tool in Tool::ALL {
        h.app.tool = tool;
        // (On a phone the panel steps aside while a page tool is in use.)
        h.app.click_tool = if screen == SCREEN { ClickTool::Measure } else { ClickTool::None };
        for _ in 0..4 {
            h.frame();
        }
        for s in &h.last.as_ref().unwrap().shapes {
            texts(&s.shape, &mut |t| {
                let r = t.visual_bounding_rect();
                if (r.left() > screen.x * 0.5 || screen != SCREEN) && r.right() > screen.x + 1.0 && !t.galley.text().trim().is_empty() {
                    cut.push(format!("{}: {:?} to {:.0}", tool.label(), t.galley.text(), r.right()));
                }
            });
        }
    }
    assert!(cut.is_empty(), "{cut:#?}");
}

fn texts(s: &egui::Shape, f: &mut impl FnMut(&egui::epaint::TextShape)) {
    match s {
        egui::Shape::Text(t) => f(t),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, f)),
        _ => {}
    }
}

/// Touch screens: no instruction asks for a key or a mouse, and taps pick several pages.
#[test]
fn touch_screens_need_no_keys() {
    use crate::state::ClickTool::*;
    for t in [AddText, Sign, Link, Measure, Calibrate, MeasureArea, Polygon, PolyLine, Cloud, Digitize, SelectImage] {
        let words = crate::ui::for_touch(t.prompt());
        for no in ["lick", "Shift", "Enter", "mouse"] {
            assert!(!words.contains(no), "{t:?}: {words}");
        }
    }
    assert_eq!(crate::ui::for_touch(MeasureArea.prompt()), "Tap around the outline; tap the first point to close it");
    assert_eq!(crate::ui::for_touch(PolyLine.prompt()), "Tap the points; double-tap to finish");

    let mut h = Harness::new();
    let path = h.open_paper("tap.pdf", &["One"]);
    let mut doc = lopdf::Document::load(&path).unwrap();
    for i in 1..=3 {
        glyphbind_core::pages::insert_blank_page(&mut doc, i, 595.0, 842.0).unwrap();
    }
    doc.save(&path).unwrap();
    h.app.close_tab();
    h.app.open_path(path);
    h.settle();
    for p in [2, 4, 3, 4] {
        crate::ui::sidebar::tap_select(&mut h.app, p);
    }
    assert_eq!(h.app.selection.iter().copied().collect::<Vec<u32>>(), vec![2, 3]);
}

/// Touch screens: the page panel's close button is in sight and as big as a fingertip in every
/// layout, closes the panel, and opening the panel does not change the page.
#[test]
fn the_page_panel_closes_on_touch_screens() {
    crate::ui::TOUCH_TEST.set(true);
    for screen in [Vec2::new(340.0, 740.0), Vec2::new(412.0, 892.0), Vec2::new(892.0, 412.0), Vec2::new(800.0, 1200.0), Vec2::new(1280.0, 800.0)] {
        let mut h = Harness::new();
        h.screen = screen;
        let path = h.open_paper("p.pdf", &["One"]);
        let mut doc = lopdf::Document::load(&path).unwrap();
        for i in 1..=9 {
            glyphbind_core::pages::insert_blank_page(&mut doc, i, 595.0, 842.0).unwrap();
        }
        doc.save(&path).unwrap();
        h.app.close_tab();
        h.app.open_path(path);
        h.settle();
        h.app.view_mode = crate::state::ViewMode::Continuous;
        h.app.select_page(3);
        h.frames(20);
        let phone = crate::ui::compact(&h.ctx);
        for _ in 0..2 {
            crate::ui::sidebar::set_phone_pages(&h.ctx, true);
            h.app.show_left = true;
            h.frames(20);
            assert!(!phone || h.app.selected_page == 3, "{screen}: opening the panel changed the page");
            let sign = h.find_text(if phone { "×" } else { "«" }, None).expect("the close button is drawn");
            assert!(sign.right() < screen.x - 4.0 && sign.height() > 14.0, "{screen}: {sign:?}");
            // Its edge is enough: the button is larger than its sign.
            h.click(sign.center() + Vec2::new(-12.0, 10.0));
            h.frames(20);
            let open = if phone { crate::ui::sidebar::phone_pages(&h.ctx) } else { h.app.show_left };
            assert!(!open, "{screen}: still open");
        }
        assert!(!phone || h.app.selected_page == 3, "{screen}");
    }
}

/// Every field of every tool, with all sections open: when the keyboard comes up, the field keeps
/// the focus and is in sight above the keyboard, on a phone held upright and sideways.
#[test]
fn fields_stay_above_the_keyboard() {
    crate::ui::TOUCH_TEST.set(true);
    let mut bad = Vec::new();
    let mut fields = 0;
    for (screen, bars, keyboard) in [(Vec2::new(412.0, 892.0), 20.0, 330.0), (Vec2::new(892.0, 412.0), 0.0, 200.0)] {
        for tool in Tool::ALL.into_iter().filter(|t| t.here()) {
            let mut h = Harness::new();
            h.screen = screen;
            h.gaps = egui::epaint::MarginF32 { left: 0.0, right: 0.0, top: 28.0, bottom: bars };
            h.open_paper("k.pdf", &["Olivine and ringwoodite"]);
            h.app.tool = tool;
            h.ctx.memory_mut(|m| m.set_everything_is_visible(true));
            h.frames(8);
            let mut seen = std::collections::HashSet::new();
            for _ in 0..200 {
                h.key(egui::Key::Tab);
                let Some(id) = h.ctx.memory(|m| m.focused()) else { continue };
                if !seen.insert(id) {
                    break;
                }
                if !h.ctx.text_edit_focused() {
                    continue;
                }
                fields += 1;
                h.gaps.bottom = keyboard;
                h.frames(9);
                let now = h.ctx.memory(|m| m.focused());
                let at = h.ctx.read_response(id).map(|r| (r.rect, r.interact_rect));
                match at {
                    _ if now != Some(id) => bad.push(format!("{screen} {}: a field lost the focus", tool.label())),
                    Some((r, seen)) if seen.height() > r.height().min(60.0) * 0.8 && seen.bottom() <= screen.y - keyboard + 1.0 => {}
                    _ => bad.push(format!("{screen} {}: a field is out of sight: {at:?}", tool.label())),
                }
                h.gaps.bottom = bars;
                h.frames(3);
                h.ctx.memory_mut(|m| m.request_focus(id));
                h.frame();
            }
        }
    }
    assert!(fields > 60, "{fields} fields");
    assert!(bad.is_empty(), "{} of {fields}: {bad:#?}", bad.len());
}

/// The keyboard is asked for while a field is typed in, again when the field is tapped (the user
/// may have put it away), and egui-winit gets no request of its own.
#[test]
fn the_keyboard_comes_with_a_field() {
    let ctx = egui::Context::default();
    let (mut text, mut up, mut t) = (String::new(), false, 0.0);
    let mut pass = |events: Vec<egui::Event>, up: &mut bool| {
        t += 0.1;
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0))), time: Some(t), events, ..Default::default() };
        let (mut field, mut tapped) = (Rect::NOTHING, false);
        let mut out = ctx.run_ui(raw, |ui| {
            field = ui.text_edit_singleline(&mut text).rect;
            let (now, tap) = crate::ui::keyboard_wanted(ui.ctx(), *up);
            (*up, tapped) = (now, tapped || tap);
        });
        out.textures_delta.clear();
        assert!(out.platform_output.ime.is_none(), "egui-winit would hide the keyboard");
        (field, tapped)
    };
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let field = pass(vec![], &mut up).0;
    assert!(!up);
    for again in [false, true] {
        let at = field.center();
        pass(vec![egui::Event::PointerMoved(at), button(at, true)], &mut up);
        let (_, tapped) = pass(vec![button(at, false)], &mut up);
        assert!(tapped || !again);
        assert!(!pass(vec![], &mut up).1 && up);
    }
    let away = Pos2::new(200.0, 250.0);
    pass(vec![egui::Event::PointerMoved(away), button(away, true)], &mut up);
    pass(vec![button(away, false)], &mut up);
    pass(vec![], &mut up);
    assert!(!up, "tapping elsewhere puts it away");
}

/// Phones: the tool sheet is pulled up by its handle, and its main button is in sight.
#[test]
fn the_tool_sheet_follows_a_finger() {
    crate::ui::TOUCH_TEST.set(true);
    let mut h = Harness::new();
    h.screen = Vec2::new(411.0, 860.0);
    h.open_paper("s.pdf", &["One"]);
    h.app.tool = Tool::Ocr;
    h.frames(6);
    let title = |h: &Harness| h.find_text("Show page", None).unwrap().top();
    let before = title(&h);
    let handle = Pos2::new(205.0, before - 11.0);
    h.drag(handle, handle - Vec2::new(0.0, 150.0));
    h.frames(4);
    assert!(title(&h) < before - 100.0, "{before} {}", title(&h));
    // The keyboard squeezes it; without the keyboard it is as high as before.
    let high = title(&h);
    h.gaps.bottom = 330.0;
    h.frames(4);
    h.gaps.bottom = 0.0;
    h.frames(4);
    assert!((title(&h) - high).abs() < 2.0, "{high} before the keyboard, {} after", title(&h));
    crate::ui::TOUCH_TEST.set(false);
}

/// Touch screens: a finger drawn up the page scrolls it (the page took the drag for itself, and
/// did nothing with it).
#[test]
fn a_finger_scrolls_the_page() {
    crate::ui::TOUCH_TEST.set(true);
    for mode in [crate::state::ViewMode::Continuous, crate::state::ViewMode::Rendered] {
    let mut h = Harness::new();
    h.open_paper("f.pdf", &["One"]);
    h.app.view_mode = mode;
    h.app.fit_width = true;
    h.settle();
    let top = |h: &Harness| h.app.page_rect.unwrap().1.top();
    let before = top(&h);
    let finger = |phase, y: f32| {
        let pos = Pos2::new(600.0, y);
        let touch = Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(0), phase, pos, force: None };
        let button = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        match phase {
            egui::TouchPhase::Start => vec![touch, Event::PointerMoved(pos), button(true)],
            egui::TouchPhase::Move => vec![touch, Event::PointerMoved(pos)],
            _ => vec![touch, button(false), Event::PointerGone],
        }
    };
    // (A tap first: the app learns from it that there is a touch screen.)
    h.frame_with(finger(egui::TouchPhase::Start, 600.0), Modifiers::NONE);
    h.frame_with(finger(egui::TouchPhase::End, 600.0), Modifiers::NONE);
    for _ in 0..8 { h.frame(); }
    h.frame_with(finger(egui::TouchPhase::Start, 600.0), Modifiers::NONE);
    for i in 1..=10 {
        h.frame_with(finger(egui::TouchPhase::Move, 600.0 - 20.0 * i as f32), Modifiers::NONE);
    }
    h.frame_with(finger(egui::TouchPhase::End, 400.0), Modifiers::NONE);
    h.frame();
    assert!(top(&h) < before - 100.0, "{mode:?}: the page went from {before} to {}", top(&h));
    }
    crate::ui::TOUCH_TEST.set(false);
}

/// Android's Back closes one thing at a time, then leaves the app.
#[test]
fn back_closes_what_is_open() {
    let mut h = Harness::new();
    h.open_blank("back.pdf", &[(595.0, 842.0); 2]);
    h.frames(30);
    h.app.tool = crate::state::Tool::Measure;
    h.app.click_tool = crate::state::ClickTool::Note;
    h.app.show_about = true;
    h.frame();
    let ctx = h.ctx.clone();
    assert!(crate::ui::back(&ctx, &mut h.app) && !h.app.show_about);
    assert!(crate::ui::back(&ctx, &mut h.app) && h.app.click_tool == crate::state::ClickTool::None && h.app.tool == crate::state::Tool::Measure);
    assert!(crate::ui::back(&ctx, &mut h.app) && h.app.tool == crate::state::Tool::View);
    assert!(!crate::ui::back(&ctx, &mut h.app), "nothing left: the app may leave");
}

/// Two fingers moving apart make the page larger.
#[test]
fn pinching_zooms_the_page() {
    crate::ui::TOUCH_TEST.set(true);
    let mut h = Harness::new();
    h.open_blank("pinch.pdf", &[(595.0, 842.0); 2]);
    h.app.view_mode = crate::state::ViewMode::Continuous;
    h.frames(30);
    let before = h.app.zoom;
    let c = h.app.page_rect.unwrap().1.center();
    let touch = |id, phase, dx: f32| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: c + egui::vec2(dx, 0.0), force: None };
    use egui::TouchPhase::*;
    h.frame_with(vec![Event::PointerMoved(c), touch(1, Start, -40.0), touch(2, Start, 40.0)], Modifiers::NONE);
    for k in 1..10 {
        let d = 40.0 + 8.0 * k as f32;
        h.frame_with(vec![touch(1, Move, -d), touch(2, Move, d)], Modifiers::NONE);
    }
    crate::ui::TOUCH_TEST.set(false);
    assert!(h.app.zoom > before * 1.5, "zoom {before} -> {}", h.app.zoom);
}

/// Saving is not "changed on disk": the file is not read in again, which forgot the undo steps.
#[test]
fn saving_does_not_reload_the_file() {
    let mut h = Harness::new();
    h.open_blank("own-save.pdf", &[(595.0, 842.0); 2]);
    h.frames(10);
    let poll = |h: &mut Harness| {
        for _ in 0..4 {
            h.app.tex_poll = std::time::Instant::now() - std::time::Duration::from_secs(2);
            h.frame();
        }
    };
    poll(&mut h);
    h.app.edit(|d| glyphbind_core::pages::rotate_page(d, 1, 90).map(|_| "Rotated".into()));
    poll(&mut h);
    crate::actions::save(&mut h.app);
    let undo = h.app.undo.len();
    assert!(undo > 0 && !h.app.is_dirty());
    poll(&mut h);
    assert!(!h.app.status_message.contains("Reloaded"), "{}", h.app.status_message);
    assert_eq!(h.app.undo.len(), undo, "the undo steps are kept");
}

/// Export tables: finds the tables by itself, shows them, and reads the pages the user names.
#[test]
fn export_tables_finds_shows_and_rereads() {
    let mut h = Harness::new();
    h.open_paper("tables.pdf", &["Table 1. Olivine in the vein", "Oxide          Core          Rim", "SiO2          38.21          39.14", "FeO          21.75          18.32", "MgO          39.94          42.51"]);
    h.settle();
    let ctx = h.ctx.clone();
    crate::ui::commands::run(&ctx, &mut h.app, "export_tables");
    h.settle();
    h.frames(3);
    assert!(h.find_text("1 table(s) found", None).is_some(), "{:?}", h.texts());
    assert!(h.find_text("p. 1   Table 1. Olivine in the vein", None).is_some());
    assert!(h.find_text("1 selected", None).is_some());
    h.click_text("Select none", None);
    h.frames(2);
    assert!(h.find_text("0 selected", None).is_some());
    // Named pages are read again, and take the place of what was found there.
    let field = h.find_text("3, 5-7", None).expect("the page field").center();
    h.click(field);
    h.frame_with(vec![Event::Text("1".into())], Modifiers::NONE);
    h.click_text("Find there", None);
    h.settle();
    h.frames(3);
    assert!(h.find_text("1 table(s) found", None).is_some() && h.find_text("1 selected", None).is_some(), "{:?}", h.texts());
    // Pages the paper does not have.
    h.click(field);
    h.frame_with(vec![Event::Text("99".into())], Modifiers::NONE);
    h.click_text("Find there", None);
    h.frames(3);
    assert!(h.app.status_message.starts_with('⚠'), "{}", h.app.status_message);
}

/// Comments carry the user's own name: asked once, before the first one. The program's author,
/// saved for everyone by versions up to 0.5.1, is only offered.
#[test]
fn the_name_on_comments_is_the_users_own() {
    use crate::settings::Settings;
    let start = |settings| GlyphbindApp::with_context(&egui::Context::default(), settings);
    let old = Settings { author: Some("Kishan Tiwari".into()), ..Default::default() };
    for app in [start(Settings::default()), start(old.clone())] {
        assert!([&app.author, &app.id_name, &app.id_email, &app.new_text].iter().all(|t| t.is_empty()));
    }
    let known = start(Settings { author: Some("A. Researcher".into()), author_asked: true, ..Default::default() });
    assert_eq!((known.author.as_str(), known.id_name.as_str()), ("A. Researcher", "A. Researcher"));

    let mut h = Harness::new();
    h.open_paper("name.pdf", &["One"]);
    h.app.settings = old;
    (h.app.author, h.app.id_name) = (String::new(), String::new());
    let at = h.screen_of(100.0, 700.0);
    // The first note: the question comes, with the saved name in it, and nothing is written yet.
    h.app.click_tool = ClickTool::Note;
    h.frames(3);
    assert!(h.find_text("Kishan Tiwari", None).is_some(), "the saved name is offered");
    h.click(at);
    assert!(h.app.annotations.is_empty());
    // Closed: the tool is put down, and nobody's name is taken for granted.
    let press = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    h.frame_with(vec![press(egui::Key::Escape)], Modifiers::NONE);
    h.frames(3);
    assert!(h.app.name_ask.is_none() && h.app.click_tool == ClickTool::None && !h.app.settings.author_asked);
    // Asked again; the name typed is on the note.
    h.app.click_tool = ClickTool::Note;
    h.frames(3);
    h.frame_with(vec![Event::Text("A. Researcher".into())], Modifiers::NONE);
    h.click_text("Use this name", None);
    h.frames(2);
    assert!(h.app.name_ask.is_none() && h.app.click_tool == ClickTool::Note);
    h.click(at);
    assert_eq!(h.app.annotations.iter().map(|a| a.author.as_str()).collect::<Vec<_>>(), ["A. Researcher"]);
    assert_eq!(h.app.id_name, "A. Researcher");
    // What was begun goes on after the answer, also without a name.
    h.app.settings.author_asked = false;
    h.app.click_tool = ClickTool::None;
    h.app.named(|app| app.status_message = format!("by [{}]", app.author));
    h.frames(3);
    h.click_text("Leave out my name", None);
    assert_eq!(h.app.status_message, "by []");
}

/// An upright tablet: opening a tool leaves room for the page, and the page panel is back after it.
#[test]
fn a_tool_leaves_room_for_the_page_on_a_tablet() {
    crate::ui::TOUCH_TEST.set(true);
    let mut h = Harness::new();
    h.screen = Vec2::new(834.0, 1194.0);
    h.open_paper("t.pdf", &["One"]);
    h.frames(4);
    assert!(h.app.show_left);
    h.app.tool = Tool::Measure;
    h.frames(12);
    let page = h.app.page_rect.unwrap().1;
    assert!(page.width() > 280.0, "the page is {} wide", page.width());
    h.app.tool = Tool::View;
    h.frames(4);
    assert!(h.app.show_left);
    crate::ui::TOUCH_TEST.set(false);
}

/// A tablet turned and turned back, or a tool panel opened and closed, leaves the same line at the
/// top of the view (it ended half a page further down each time).
#[test]
fn a_page_fitted_to_a_new_width_keeps_its_top_line() {
    use crate::state::ViewMode;
    // (The scrolling view has no single picture to wait for.)
    let shown = |h: &mut Harness| if h.app.view_mode == ViewMode::Rendered { h.settle() } else { h.frames(3) };
    let (wide, tall) = (Vec2::new(1280.0, 800.0), Vec2::new(800.0, 1280.0));
    for mode in [ViewMode::Continuous, ViewMode::Rendered] {
        let mut h = Harness::new();
        h.screen = wide;
        h.open_blank("turned.pdf", &[(595.0, 842.0); 4]);
        h.app.view_mode = mode;
        shown(&mut h);
        let top = |h: &Harness| if mode == ViewMode::Continuous { h.app.cont_offset } else { h.app.view_scroll.0.y };
        // (One page at a time, the upright screen shows the whole page: there is no line further down to keep.)
        let places: &[f32] = if mode == ViewMode::Continuous { &[300.0, 0.0] } else { &[0.0] };
        for &down in places {
            h.app.scroll_by = if down > 0.0 { down } else { -5000.0 };
            h.frames(40);
            shown(&mut h);
            let before = top(&h);
            assert_eq!(before > 100.0, down > 0.0, "{before}");
            for _ in 0..3 {
                h.screen = tall;
                h.frames(6);
                shown(&mut h);
                assert!(down > 0.0 || top(&h) < 20.0, "at the top of the page, turned: {}", top(&h));
                h.screen = wide;
                h.frames(6);
                shown(&mut h);
                h.app.tool = Tool::Measure;
                h.frames(6);
                shown(&mut h);
                h.app.tool = Tool::View;
                h.frames(6);
                shown(&mut h);
            }
            assert!((top(&h) - before).abs() < 12.0, "{} pages at a time: {before} became {}", if mode == ViewMode::Continuous { "all" } else { "one" }, top(&h));
        }
    }
}

/// The tool panel is no wider than its tool needs: not on a tablet, where rows go on the next line,
/// and not after a tool that needs a wide one.
#[test]
fn tool_panels_leave_room_for_the_page() {
    let width = |h: &mut Harness, t: Tool| {
        h.app.tool = t;
        h.frames(12);
        let right = Rect::from_min_max(Pos2::new(500.0, 60.0), h.screen.to_pos2());
        h.screen.x - h.find_text(t.label(), Some(right)).unwrap().left()
    };
    crate::ui::TOUCH_TEST.set(true);
    for t in [Tool::Comment, Tool::Forms, Tool::Export, Tool::Redact, Tool::Measure] {
        let mut h = Harness::new();
        h.screen = Vec2::new(1280.0, 800.0);
        h.open_paper("tablet.pdf", &["One"]);
        let w = width(&mut h, t);
        assert!(w < 330.0, "{}: {w}", t.label());
    }
    crate::ui::TOUCH_TEST.set(false);
    let mut h = Harness::new();
    h.open_paper("wide.pdf", &["One"]);
    let first = width(&mut h, Tool::Measure);
    // Wide on a computer only: a phone or tablet always has the narrow one.
    assert!(width(&mut h, Tool::Forms) > first + 50.0 || cfg!(mobile));
    assert!((width(&mut h, Tool::Measure) - first).abs() < 2.0);
}

/// A finger, as the system reports it: a touch and the pointer that goes with it.
fn finger(phase: egui::TouchPhase, pos: Pos2) -> Vec<Event> {
    let touch = Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(0), phase, pos, force: None };
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    match phase {
        egui::TouchPhase::Start => vec![touch, Event::PointerMoved(pos), button(true)],
        egui::TouchPhase::Move => vec![touch, Event::PointerMoved(pos)],
        _ => vec![touch, button(false), Event::PointerGone],
    }
}

/// A finger held on a word selects it (it opened the menu of the page); moved on it selects more,
/// and the two handles change the ends. The card beside the text copies, marks and reads it.
#[test]
fn a_finger_held_on_a_word_selects_it() {
    use egui::TouchPhase::{End, Move, Start};
    crate::ui::TOUCH_TEST.set(true);
    for mode in [crate::state::ViewMode::Continuous, crate::state::ViewMode::Rendered] {
        let mut h = Harness::new();
        h.screen = Vec2::new(411.0, 860.0);
        h.open_paper("touch.pdf", &["Olivine turns into", "ringwoodite, then more", "of the text follows"]);
        h.app.view_mode = mode;
        h.app.fit_width = true;
        h.settle();
        let selected = |h: &Harness| h.app.text_selection.as_ref().map(|s| s.text().replace('\n', " "));
        let touch = |h: &mut Harness, phase, p: Pos2| {
            h.frame_with(finger(phase, p), Modifiers::NONE);
        };
        let at = |h: &Harness, line: usize, last: bool| {
            let (a, b) = h.line_ends(line);
            if last { b } else { a }
        };
        // (A tap first: the app learns from it that there is a touch screen.)
        touch(&mut h, Start, Pos2::new(200.0, 500.0));
        touch(&mut h, End, Pos2::new(200.0, 500.0));
        h.frames(8);
        let word = at(&h, 1, false) + Vec2::new(8.0, 0.0);
        touch(&mut h, Start, word);
        h.frames(8);
        assert_eq!(selected(&h).as_deref(), Some("ringwoodite"), "{mode:?}");
        assert!(h.find_text("Copy", None).is_none(), "no card and no menu while the finger is down");
        // The lens: the page's picture once more, in a strip above the finger.
        let lens = |h: &Harness| h.last.as_ref().unwrap().shapes.iter().map(|s| (s.shape.visual_bounding_rect(), s.shape.texture_id())).find(|(r, t)| *t != egui::TextureId::default() && (r.height() - 56.0).abs() < 1.0).map(|(r, _)| r);
        let seen = lens(&h).unwrap_or_else(|| panic!("{mode:?}: no lens"));
        assert!(seen.bottom() < word.y - 40.0 && h.ctx.content_rect().contains_rect(seen), "{seen:?} for a finger at {word:?}");
        let further = at(&h, 2, false) + Vec2::new(2.0, 0.0);
        touch(&mut h, Move, further);
        assert_eq!(selected(&h).as_deref(), Some("ringwoodite, then more of"));
        touch(&mut h, End, further);
        h.frames(3);
        assert!(lens(&h).is_none());
        // The word count in the status bar tells how much that is.
        assert_eq!(crate::ui::word_label(&h.app).unwrap().split(" of ").next(), Some("4"));
        // The second handle, dragged to the end of the line.
        let knob = {
            let e = h.app.text_selection.as_ref().unwrap().ends[1];
            h.screen_of(e[2], e[1]) + Vec2::new(8.0, 12.0)
        };
        let way = at(&h, 2, true) - further;
        touch(&mut h, Start, knob);
        for k in 1..=6 {
            touch(&mut h, Move, knob + way * (k as f32 / 6.0));
        }
        touch(&mut h, End, knob + way);
        h.frames(3);
        assert_eq!(selected(&h).as_deref(), Some("ringwoodite, then more of the text follows"));
        // The card: everything on it is on the screen, and Copy copies.
        for label in ["Copy", "Highlight", "Underline", "Strike out", "Note", "Select all", "Edit text", "Read aloud", "More"] {
            // (Not the bar at the bottom, which has a "Highlight" of its own.)
            let page = Rect::from_min_max(Pos2::new(0.0, 40.0), Pos2::new(411.0, 800.0));
            let r = h.find_text(label, Some(page)).unwrap_or_else(|| panic!("{label}"));
            assert!(page.contains_rect(r), "{label} at {r:?}");
        }
        h.click_text("Copy", None);
        assert!(h.app.status_message.starts_with("Copied"), "{}", h.app.status_message);
        h.click_text("Select all", None);
        h.frames(2);
        assert_eq!(selected(&h).as_deref(), Some("Olivine turns into ringwoodite, then more of the text follows"));
        // Back lets the text go before anything else; a tap on the page does too.
        let ctx = h.ctx.clone();
        assert!(crate::ui::back(&ctx, &mut h.app) && h.app.text_selection.is_none());
        // Held where there is no text: the menu of the page, with all of its text first.
        let empty = Pos2::new(200.0, 500.0);
        touch(&mut h, Start, empty);
        h.frames(8);
        touch(&mut h, End, empty);
        h.frames(3);
        assert!(h.app.text_selection.is_none() && h.find_text("Select all text on this page", None).is_some());
    }
    crate::ui::TOUCH_TEST.set(false);
}

/// A paper whose pages have hidden text over a scan: nothing needs recognizing, "All scans" reads
/// them again; and pages that could hardly be read open the languages.
#[test]
fn scans_with_hidden_text_can_be_read_again() {
    let mut h = Harness::new();
    h.screen = Vec2::new(1400.0, 1800.0);
    let png = {
        let mut out = vec![];
        image::DynamicImage::new_luma8(600, 800).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    let mut scan = glyphbind_core::media::images_to_pdf(&[png.clone(), png]).unwrap();
    let mut hidden = glyphbind_core::pages::blank_document(300.0, 400.0);
    glyphbind_core::stamp::add_text_at(&mut hidden, 1, 0.2, 0.5, "Ringwoodite in shock veins", &Default::default()).unwrap();
    let page = hidden.get_pages()[&1];
    let content = hidden.get_page_content(page);
    hidden.change_page_content(page, [b"3 Tr\n".to_vec(), content].concat()).unwrap();
    let mut layer = vec![];
    hidden.save_to(&mut layer).unwrap();
    glyphbind_core::ocr::apply_ocr_layer(&mut scan, 1, &layer).unwrap();
    let path = h.dir.join("scan.pdf");
    scan.save(&path).unwrap();
    h.app.open_path(path);
    h.settle();
    h.app.tool = crate::state::Tool::Ocr;
    h.frames(6);
    assert_eq!(h.app.pages_needing_ocr(), (vec![2], vec![1], true));
    assert!(h.find_text("Recognize text (1 page(s))", None).is_some() || h.find_text("🔤 Recognize text (1 page(s))", None).is_some());
    h.click_text("All scans", None);
    h.frames(2);
    assert!(h.find_text("🔤 Recognize text (2 page(s))", None).is_some());
    h.app.ocr_which = crate::state::OcrPages::NoText;
    h.app.hardly_read(2, 2);
    h.frames(8);
    assert!(h.app.status_message.contains("2 of 2 page(s) could hardly be read") && h.app.ocr_which == crate::state::OcrPages::Scans);
    assert!(h.app.open_section.is_none(), "the languages were not opened");
}

/// Phones: the highlighter follows the text from where the finger went down to where it lifts.
#[test]
fn a_finger_highlights_along_the_text() {
    use egui::TouchPhase::{End, Move, Start};
    crate::ui::TOUCH_TEST.set(true);
    let mut h = Harness::new();
    h.screen = Vec2::new(411.0, 860.0);
    h.open_paper("mark.pdf", &["one two three four", "five six seven eight"]);
    h.app.fit_width = true;
    // (Nobody is asked for a name before a plain mark; before a note, yes.)
    h.app.settings.author_asked = false;
    h.app.click_tool = ClickTool::Highlight;
    h.settle();
    let from = h.line_ends(0).1;
    let to = h.line_ends(1).0 + Vec2::new(1.0, 0.0);
    h.frame_with(finger(Start, from), Modifiers::NONE);
    for k in 1..=6 {
        h.frame_with(finger(Move, from + (to - from) * (k as f32 / 6.0)), Modifiers::NONE);
    }
    h.frame_with(finger(End, to), Modifiers::NONE);
    h.settle();
    // The last letter of the first line and the first of the second, not all that is between.
    assert!(h.app.status_message.contains("2 line(s)"), "{}", h.app.status_message);
    let r = h.app.annotations[0].rect;
    assert!(r[3] - r[1] > 20.0, "{r:?}");
    assert!(h.app.name_ask.is_none());
    h.app.click_tool = ClickTool::Note;
    h.frame();
    assert!(h.app.name_ask.is_some());
    crate::ui::TOUCH_TEST.set(false);
}

/// Words of the document, of the page and of the selection: counted beside the app, and again
/// after an edit. A double click selects a word, three select the line, Ctrl+A the page.
#[test]
fn words_are_counted_and_selected() {
    let mut h = Harness::new();
    h.open_paper("count.pdf", &["One two three four", "five six"]);
    let label = |h: &mut Harness| {
        for _ in 0..200 {
            h.frame();
            if let Some(l) = crate::ui::word_label(&h.app) {
                return l;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never counted");
    };
    h.settle();
    assert_eq!(label(&mut h), "6 words");
    let p = h.line_ends(0).0 + Vec2::new(2.0, 0.0);
    h.move_to(p);
    let twice = [true, false, true, false].map(|pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.frame_with(twice[..2].to_vec(), Modifiers::NONE);
    h.frame_with(twice[2..].to_vec(), Modifiers::NONE);
    h.frame();
    assert_eq!(h.app.text_selection.as_ref().map(|s| s.text()).as_deref(), Some("One"));
    assert_eq!(label(&mut h), "1 of 6 words");
    h.frame_with(vec![Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }], Modifiers::COMMAND);
    h.frame();
    assert_eq!(label(&mut h), "6 of 6 words");
    h.click_text("6 of 6 words", None);
    h.frame();
    h.frame();
    for t in ["Word count", "Characters (no spaces)", "Selection", "Pages"] {
        assert!(h.find_text(t, None).is_some(), "{t}");
    }
    h.app.edit(|d| glyphbind_core::stamp::add_text_block(d, 1, 0.1, 0.6, &["seven eight nine".to_string()], &Default::default(), 20.0).map(|_| String::new()));
    h.settle();
    for _ in 0..100 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(label(&mut h), "9 words");
}
