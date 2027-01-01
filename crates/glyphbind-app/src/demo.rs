//! Screenshot mode, for the website's gallery only: built with `--features demo` (release
//! builds never have it). `GLYPHBIND_DEMO` sets up one screen once the document is shown, e.g.
//! `tool=Organize;dark=1;page=3;palette=redact`. Keys: size (WxH), tool, dark, page, zoom, left (0/1), bars (with touch: "top,bottom"),
//! grid (thumbnail scale), palette (Ctrl+K query), search (sidebar), manual_search, full_check (1),
//! compare (path of the older version), highlight (words, comma-separated), status, hand (1),
//! calib ("50 µm@fx0 fy0 fx1 fy1", the scale bar's ends), view ("fx fy" at the top-left),
//! touch (1: as on a phone, with its bars and its keyboard's room),
//! area (outline points "fx fy,fx fy,…", closed), recent ("path:page|…"), tick (recent indices).
//!
//! `GLYPHBIND_PLAY=script` plays a session and saves its pictures (raw RGBA, `n_WxH.rgba`) into
//! the folder `GLYPHBIND_REC`, for the short films; `packaging/film.py` makes GIF and MP4 of
//! them. One step a line, places in window points: `wait N` (frames, 15 a second), `to X Y N`,
//! `click`, `down`, `up`, `scroll DY N`, `type TEXT`, `key Enter`, `rec`, `cut`, `end`.
//! `shot NAME` (iPhone, iPad): waits until the test script (packaging/ios/screens.sh) has taken a
//! picture of the whole screen, with the system's keyboard and pickers.
//! `keyboard X Y`: waits until the on-screen keyboard is there, and says how long it took. Every 15
//! seconds without it the field at X Y is tapped again, as a person would (a simulator's keyboard
//! service sometimes stops while it opens). The test script fails when it has not come after 90.
//! The mouse and keyboard of the computer are left out meanwhile.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#![cfg_attr(mobile, allow(dead_code))]

use crate::state::{GlyphbindApp, Tool};

/// Frames to wait (the document opens and renders) before setting up the screen.
const WAIT_FRAMES: u32 = 20;

pub fn apply(app: &mut GlyphbindApp, ctx: &egui::Context) {
    film(ctx);
    static FRAME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = FRAME.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n == 2 {
        // The theme first, so the first frames already have it.
        if let Some(d) = value("dark") {
            app.dark = d == "1";
        }
        // size=393x851: the window's inner size in points (a phone is about 393 wide).
        // recent=path:page|path:page|…: the recent files list (start screen, File → Open recent).
        if let Some(list) = value("recent") {
            app.settings.recent = list
                .split('|')
                .filter_map(|e| e.rsplit_once(':').and_then(|(p, n)| Some(crate::settings::Recent { path: p.into(), page: n.parse().ok()?, zoom: 1.0, fit_width: true, fit_page: false, spot: 0.0 })))
                .collect();
        }
        // tick=0,2: those recent files ticked, to open together.
        if let Some(t) = value("tick") {
            let sel = t.split(',').filter_map(|i| app.settings.recent.get(i.trim().parse::<usize>().ok()?).map(|r| r.path.clone())).collect();
            crate::ui::topbar::set_recent_selection(ctx, sel);
        }
        if let Some((w, h)) = value("size").and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)))) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
        }
    }
    if n != WAIT_FRAMES {
        if n < WAIT_FRAMES + 5 {
            ctx.request_repaint();
        }
        return;
    }
    let has = app.session.is_some();
    if let (Some(t), true) = (value("tool"), has) {
        if let Some(tool) = Tool::ALL.into_iter().find(|x| x.label().eq_ignore_ascii_case(&t)) {
            app.tool = tool;
        }
    }
    if value("hand").is_some() {
        app.click_tool = crate::state::ClickTool::Hand;
    }
    if let Some(l) = value("left") {
        app.show_left = l == "1";
    }
    if let Some(g) = value("grid").and_then(|g| g.parse().ok()) {
        app.grid_scale = g;
    }
    if let Some(z) = value("zoom").and_then(|z| z.parse::<f32>().ok()) {
        app.fit_width = false;
        app.fit_page = false;
        app.zoom = z;
    }
    if let Some(words) = value("highlight").filter(|_| has) {
        let page = app.selected_page;
        app.edit(|d| {
            let glyphs = glyphbind_core::text::page_glyphs(d, page)?;
            let lines = glyphbind_core::text::glyph_lines(&glyphs);
            let mut rects = Vec::new();
            for w in words.split(',') {
                let want: String = w.chars().filter(|c| !c.is_whitespace()).collect();
                if let Some(line) = lines.iter().find(|l| l.iter().flat_map(|g| g.text.chars()).filter(|c| !c.is_whitespace()).collect::<String>().contains(&want)) {
                    let b = line.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, g| [a[0].min(g.bbox[0]), a[1].min(g.bbox[1]), a[2].max(g.bbox[2]), a[3].max(g.bbox[3])]);
                    rects.push(b);
                }
            }
            for (i, r) in rects.iter().enumerate() {
                let colour = if i % 2 == 0 { [1.0, 0.86, 0.2] } else { [0.55, 0.85, 1.0] };
                glyphbind_core::annotations::add_text_markup(d, page, &[*r], glyphbind_core::annotations::TextMarkup::Highlight, colour, "Check against the Raman map", "K. Tiwari")?;
            }
            Ok(format!("{} highlight(s)", rects.len()))
        });
    }
    if let Some(p) = value("page").and_then(|p| p.parse().ok()) {
        if has && p >= 1 && p <= app.page_count() {
            app.select_page(p);
        }
    }
    if value("full_check").is_some() {
        if let Some(s) = &app.session {
            app.full_check = glyphbind_core::acccheck::full_check(&s.document);
        }
    }
    if let (Some(path), Some(s)) = (value("compare"), app.session.as_ref()) {
        if let Ok(old) = glyphbind_core::DocumentSession::open(&path) {
            app.compare_with = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            app.compare_result = Some(glyphbind_core::convert::compare_documents(&old.document, &s.document));
        }
    }
    // calib=50 µm@fx0 fy0 fx1 fy1: calibrate the shown page as Calibrate does, the bar's ends as
    // page fractions.
    if let (Some((text, bar)), Some(s)) = (value("calib").and_then(|c| c.split_once('@').map(|(t, b)| (t.to_string(), b.to_string()))), app.session.as_ref()) {
        let page = app.selected_page;
        let f: Vec<f64> = bar.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let user = |x, y| glyphbind_core::stamp::page_frac_to_user(&s.document, page, x, y).ok();
        if let (4, Some(a), Some(b)) = (f.len(), user(f[0], f[1]), user(f.get(2).copied().unwrap_or(0.0), f.get(3).copied().unwrap_or(0.0))) {
            let length = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
            if let Some(scale) = glyphbind_core::measure::parse_length(&text).and_then(|(v, u)| glyphbind_core::measure::Scale::from_bar(length, v, &u)) {
                app.calib_text = text;
                app.calibrations.insert(page, scale);
            }
        }
    }
    // view=fx fy: zoomed in, scroll so this spot of the page is at the top-left (as marquee zoom).
    if let Some((x, y)) = value("view").and_then(|v| v.split_once(' ').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))) {
        app.zoom_to = Some((app.selected_page, (x, y)));
    }
    // area=fx fy,fx fy,…: an area outline on the shown page (page fractions), closed as a click
    // on its first point does.
    if let Some(pts) = value("area") {
        app.click_tool = crate::state::ClickTool::MeasureArea;
        app.poly_page = app.selected_page;
        app.poly_points = pts.split(',').filter_map(|p| p.trim().split_once(' ').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))).collect();
        crate::ui::viewer::finish_polygon(app);
    }
    if let Some(q) = value("palette") {
        app.palette = Some((q, 0));
    }
    if let Some(q) = value("search") {
        app.search_query = q;
        app.start_search(ctx);
    }
    if let Some(q) = value("manual_search") {
        app.manual_search = Some(q);
    }
    if let Some(s) = value("status") {
        app.status_message = s;
    }
    ctx.request_repaint();
}

/// touch=1: as on a phone or tablet.
pub fn touch() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| value("touch").is_some())
}

static KEYBOARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// After each frame: whether a phone's keyboard would now be up.
pub fn keyboard(ctx: &egui::Context) {
    let up = crate::ui::keyboard_wanted(ctx, KEYBOARD.load(std::sync::atomic::Ordering::Relaxed)).0;
    KEYBOARD.store(up, std::sync::atomic::Ordering::Relaxed);
}

/// With touch=1, the room a phone's bars and its on-screen keyboard take, in points.
pub fn insets(ctx: &egui::Context) -> egui::epaint::MarginF32 {
    let up = KEYBOARD.load(std::sync::atomic::Ordering::Relaxed);
    let wide = ctx.viewport_rect().width() > ctx.viewport_rect().height();
    // bars=62,34: another phone's bars at the top and bottom.
    if let Some((top, bottom)) = value("bars").and_then(|b| b.split_once(',').and_then(|(t, b)| Some((t.parse().ok()?, b.parse().ok()?)))) {
        return egui::epaint::MarginF32 { left: 0.0, right: 0.0, top, bottom: if up { 336.0 } else { bottom } };
    }
    egui::epaint::MarginF32 { left: if wide { 30.0 } else { 0.0 }, right: 0.0, top: 28.0, bottom: if up { if wide { 200.0 } else { 330.0 } } else { 20.0 } }
}

fn value(key: &str) -> Option<String> {
    let spec = std::env::var("GLYPHBIND_DEMO").ok()?;
    spec.split(';').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_string())
    })
}

/// Frames a second of a film.
const FPS: f64 = 15.0;

#[derive(Default)]
struct Film {
    /// Steps still to come, one for each frame.
    steps: std::collections::VecDeque<Step>,
    at: egui::Pos2,
    /// The button, or on a phone the finger, is down.
    down: bool,
    n: u64,
    on: bool,
    saved: u32,
    /// Waiting for the picture to be taken.
    shot: bool,
    /// Since when the on-screen keyboard is waited for, and how often the field was tapped again.
    keyboard: Option<(std::time::Instant, u64)>,
    /// Frames since the last click (drawn as a ring).
    clicked: u32,
}

#[derive(Clone)]
enum Step {
    Wait,
    To(egui::Pos2),
    Press(bool),
    Scroll(f32),
    Type(char),
    Key(egui::Key),
    On(bool),
    Shot(String),
    Keyboard(egui::Pos2),
    End,
}

static FILM: std::sync::Mutex<Option<Film>> = std::sync::Mutex::new(None);

fn script() -> Film {
    let text = std::env::var("GLYPHBIND_PLAY").ok().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let mut f = Film { at: egui::pos2(700.0, 450.0), clicked: 99, ..Default::default() };
    let mut at = f.at;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
        let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let num = |i: usize, other: f32| n.get(i).copied().unwrap_or(other);
        match what {
            "wait" => f.steps.extend(std::iter::repeat_n(Step::Wait, num(0, 1.0) as usize)),
            "to" => {
                let (to, count) = (egui::pos2(num(0, at.x), num(1, at.y)), num(2, 12.0).max(1.0));
                for i in 1..=count as usize {
                    let t = i as f32 / count;
                    f.steps.push_back(Step::To(at + (to - at) * (t * t * (3.0 - 2.0 * t))));
                }
                at = to;
            }
            "click" => f.steps.extend([Step::Press(true), Step::Press(false)]),
            "down" => f.steps.push_back(Step::Press(true)),
            "up" => f.steps.push_back(Step::Press(false)),
            "scroll" => f.steps.extend(std::iter::repeat_n(Step::Scroll(num(0, 0.0) / num(1, 1.0).max(1.0)), num(1, 1.0) as usize)),
            "type" => f.steps.extend(rest.chars().flat_map(|c| [Step::Type(c), Step::Wait])),
            "key" => f.steps.extend(egui::Key::from_name(rest).map(Step::Key)),
            "rec" => f.steps.push_back(Step::On(true)),
            "cut" => f.steps.push_back(Step::On(false)),
            "shot" => f.steps.push_back(Step::Shot(rest.into())),
            "keyboard" => f.steps.push_back(Step::Keyboard(egui::pos2(num(0, at.x), num(1, at.y)))),
            "end" => f.steps.push_back(Step::End),
            _ => eprintln!("demo: unknown step {line}"),
        }
    }
    f
}

/// Whether the on-screen keyboard covers the bottom of the window (the bars there are lower).
fn keyboard_up(ctx: &egui::Context) -> bool {
    #[cfg(mobile)]
    let covered = crate::system_bar_gaps(ctx);
    #[cfg(not(mobile))]
    let covered = insets(ctx);
    covered.bottom > 120.0
}

/// A finger on the glass (egui holds a press for a long one only when there is one).
fn finger(phase: egui::TouchPhase, pos: egui::Pos2) -> egui::Event {
    egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None }
}

/// The next step of the film in place of what the mouse and keyboard did.
pub fn play(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if std::env::var_os("GLYPHBIND_PLAY").is_none() {
        return;
    }
    // One frame of the film, whatever the screen's speed; what is drawn in the background has its time.
    std::thread::sleep(std::time::Duration::from_millis(40));
    let mut film = FILM.lock().unwrap();
    let f = film.get_or_insert_with(script);
    f.n += 1;
    f.clicked += 1;
    raw.time = Some(f.n as f64 / FPS);
    raw.predicted_dt = 1.0 / FPS as f32;
    raw.focused = true;
    // A pointer at rest sends nothing, or no hint would ever open.
    raw.events = if f.n == 1 { vec![egui::Event::PointerMoved(f.at)] } else { Vec::new() };
    let mut step = f.steps.pop_front();
    if let (Some(Step::Shot(name)), Some(dir)) = (&step, std::env::var_os("GLYPHBIND_REC")) {
        // The script takes the picture and removes the file.
        let file = std::path::PathBuf::from(dir).join("shot");
        if !f.shot {
            let _ = std::fs::write(&file, name);
        }
        f.shot = file.exists();
        if f.shot {
            f.steps.push_front(step.take().unwrap());
        }
    }
    if let Some(Step::Keyboard(field)) = step {
        let (since, taps) = *f.keyboard.get_or_insert_with(|| (std::time::Instant::now(), 0));
        let t = since.elapsed();
        if keyboard_up(ctx) {
            eprintln!("demo: keyboard up after {:.1} s", t.as_secs_f32());
            f.keyboard = None;
        } else if t.as_secs() >= 90 {
            eprintln!("demo: no keyboard");
            f.keyboard = None;
        } else {
            f.steps.push_front(Step::Keyboard(field));
            if t.as_secs() / 15 > taps {
                eprintln!("demo: field tapped again after {:.1} s", t.as_secs_f32());
                f.keyboard = Some((since, t.as_secs() / 15));
                for s in [Step::Press(false), Step::Press(true), Step::To(field)] {
                    f.steps.push_front(s);
                }
            }
        }
    }
    while let Some(Step::On(on)) = step {
        f.on = on;
        step = f.steps.pop_front();
    }
    let modifiers = egui::Modifiers::NONE;
    match step {
        Some(Step::To(p)) => {
            f.at = p;
            raw.events = vec![egui::Event::PointerMoved(p)];
            if f.down && crate::ui::touch() {
                raw.events.push(finger(egui::TouchPhase::Move, p));
            }
        }
        Some(Step::Press(pressed)) => {
            f.clicked = 0;
            f.down = pressed;
            if crate::ui::touch() {
                raw.events.push(finger(if pressed { egui::TouchPhase::Start } else { egui::TouchPhase::End }, f.at));
            }
            raw.events.push(egui::Event::PointerButton { pos: f.at, button: egui::PointerButton::Primary, pressed, modifiers });
        }
        Some(Step::Scroll(y)) => raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers }),
        Some(Step::Type(c)) => raw.events.push(egui::Event::Text(c.to_string())),
        Some(Step::Key(key)) => raw.events.extend([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers })),
        Some(Step::End) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        _ => {}
    }
    ctx.request_repaint();
}

/// The pointer, and the picture of this frame.
fn film(ctx: &egui::Context) {
    let mut film = FILM.lock().unwrap();
    let Some(f) = film.as_mut() else { return };
    let paint = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("demo_pointer")));
    if f.clicked < 6 {
        let t = f.clicked as f32 / 6.0;
        paint.circle_stroke(f.at, 6.0 + 16.0 * t, egui::Stroke::new(2.5, egui::Color32::from_rgb(99, 102, 241).gamma_multiply(1.0 - t)));
    }
    let shape = [(0.0, 0.0), (0.0, 17.0), (4.0, 13.4), (6.8, 19.6), (9.6, 18.4), (6.9, 12.3), (12.2, 12.0)].map(|(x, y)| f.at + egui::vec2(x, y) * 1.15);
    let middle = shape[0] + (shape[2] - shape[0]) * 0.75;
    // (Drawn as three pieces: egui fills convex shapes only.)
    for piece in [vec![shape[0], shape[1], shape[2], shape[6]], vec![shape[2], shape[3], shape[4], shape[5]], vec![shape[0], middle, shape[5], shape[6]]] {
        paint.add(egui::Shape::convex_polygon(piece, egui::Color32::BLACK, egui::Stroke::NONE));
    }
    paint.add(egui::Shape::closed_line(shape.to_vec(), egui::Stroke::new(1.4, egui::Color32::WHITE)));
    if let (true, Some(dir)) = (f.on, std::env::var_os("GLYPHBIND_REC")) {
        let n = f.saved;
        f.saved += 1;
        let dir = std::path::PathBuf::from(dir);
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
            if let Err(e) = std::fs::write(dir.join(format!("{n:05}_{}x{}.rgba", image.resolution()[0], image.resolution()[1])), bytes) {
                eprintln!("demo: {e}");
            }
        })));
    }
}
