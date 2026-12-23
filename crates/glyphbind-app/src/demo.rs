//! Screenshot mode, for the website's gallery only: built with `--features demo` (release
//! builds never have it). `GLYPHBIND_DEMO` sets up one screen once the document is shown, e.g.
//! `tool=Organize;dark=1;page=3;palette=redact`. Keys: size (WxH), tool, dark, page, zoom, left (0/1),
//! grid (thumbnail scale), palette (Ctrl+K query), search (sidebar), manual_search, full_check (1),
//! compare (path of the newer version), highlight (words, comma-separated), status, hand (1),
//! calib ("50 µm@fx0 fy0 fx1 fy1", the scale bar's ends), view ("fx fy" at the top-left),
//! area (outline points "fx fy,fx fy,…", closed), recent ("path:page|…"), tick (recent indices).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use crate::state::{GlyphbindApp, Tool};

/// Frames to wait (the document opens and renders) before setting up the screen.
const WAIT_FRAMES: u32 = 20;

pub fn apply(app: &mut GlyphbindApp, ctx: &egui::Context) {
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
        if let Ok(new) = glyphbind_core::DocumentSession::open(&path) {
            app.compare_with = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            app.compare_result = Some(glyphbind_core::convert::compare_documents(&s.document, &new.document));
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

fn value(key: &str) -> Option<String> {
    let spec = std::env::var("GLYPHBIND_DEMO").ok()?;
    spec.split(';').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_string())
    })
}
