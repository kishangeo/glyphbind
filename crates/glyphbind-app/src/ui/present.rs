//! Full-screen mode (Acrobat's Ctrl+L): one page at a time on black, with the pages' own
//! transitions and automatic advance. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::time::Instant;

use egui::{pos2, vec2, CentralPanel, Color32, Context, Key, Painter, PointerButton, Rect, TextureHandle, Vec2};
use glyphbind_core::pages::{page_transition, Transition};

use crate::state::GlyphbindApp;

#[derive(Default)]
pub struct Presentation {
    /// What was on screen before the page changed (faded / pushed away by the transition).
    prev: Option<TextureHandle>,
    /// When the current page first appeared.
    since: Option<Instant>,
}

pub fn enter(ctx: &Context, app: &mut GlyphbindApp) {
    if app.session.is_none() {
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
    app.presenting = Some(Presentation::default());
    app.status_message = "Full screen: arrows, space or click for pages; Esc to leave.".into();
}

fn leave(ctx: &Context, app: &mut GlyphbindApp) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    app.presenting = None;
}

fn go(app: &mut GlyphbindApp, page: u32) {
    let page = page.clamp(1, app.page_count().max(1));
    if page == app.selected_page {
        return;
    }
    let shown = app.page_view.current.as_ref().filter(|t| t.page == app.selected_page).map(|t| t.texture.clone());
    if let Some(p) = app.presenting.as_mut() {
        p.prev = shown;
        p.since = None;
    }
    app.selected_page = page;
}

pub fn show(ctx: &Context, root: &mut egui::Ui, app: &mut GlyphbindApp) {
    let total = app.page_count();
    let (next, back, home, end, esc, click) = ctx.input(|i| {
        let k = |keys: &[Key]| keys.iter().any(|k| i.key_pressed(*k));
        (
            k(&[Key::ArrowRight, Key::ArrowDown, Key::PageDown, Key::Space, Key::Enter]),
            k(&[Key::ArrowLeft, Key::ArrowUp, Key::PageUp, Key::Backspace]),
            k(&[Key::Home]),
            k(&[Key::End]),
            k(&[Key::Escape]),
            (i.pointer.button_clicked(PointerButton::Primary), i.pointer.button_clicked(PointerButton::Secondary)),
        )
    });
    if esc || app.session.is_none() || total == 0 {
        leave(ctx, app);
        return;
    }
    let page = app.selected_page;
    if next || click.0 {
        go(app, page + 1);
    } else if back || click.1 {
        go(app, page.saturating_sub(1));
    } else if home {
        go(app, 1);
    } else if end {
        go(app, total);
    }
    let page = app.selected_page;
    let trans = app.session.as_ref().and_then(|s| page_transition(&s.document, page)).unwrap_or_default();
    let frame = egui::Frame::NONE.fill(Color32::BLACK);
    CentralPanel::default().frame(frame).show(root, |ui| {
        let screen = ui.max_rect();
        let (w, h) = app.overview.as_ref().and_then(|o| o.pages.get(page as usize - 1)).map(|p| if p.rotation % 180 == 90 { (p.height_pt, p.width_pt) } else { (p.width_pt, p.height_pt) }).unwrap_or((612.0, 792.0));
        let scale = (screen.width() / w as f32).min(screen.height() / h as f32);
        if let Some(snap) = app.render.clone() {
            app.page_view.update(ctx, &snap, page, scale * ctx.pixels_per_point());
        }
        let current = app.page_view.current.as_ref().filter(|t| t.page == page).map(|t| t.texture.clone());
        let Some(p) = app.presenting.as_mut() else { return };
        let painter = ui.painter();
        let Some(tex) = current else {
            // The page is still rendering: keep the previous one up.
            if let Some(prev) = &p.prev {
                painter.image(prev.id(), fit(prev, screen), uv(), Color32::WHITE);
            }
            return;
        };
        let since = *p.since.get_or_insert_with(Instant::now);
        let t = since.elapsed().as_secs_f32();
        let progress = if p.prev.is_none() || trans.style == "R" || trans.duration <= 0.0 { 1.0 } else { (t / trans.duration).min(1.0) };
        draw(painter, screen, &trans, progress, p.prev.as_ref(), &tex);
        if progress < 1.0 {
            ctx.request_repaint();
        } else {
            p.prev = None;
        }
        if let Some(after) = trans.advance {
            let due = after + if progress < 1.0 { trans.duration } else { 0.0 };
            if t >= due && page < total {
                go(app, page + 1);
                ctx.request_repaint();
            } else if page < total {
                ctx.request_repaint_after(std::time::Duration::from_secs_f32((due - t).max(0.05)));
            }
        }
    });
}

fn uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

fn fit(tex: &TextureHandle, screen: Rect) -> Rect {
    let s = tex.resolution_vec2();
    let k = (screen.width() / s.x).min(screen.height() / s.y);
    Rect::from_center_size(screen.center(), s * k)
}

/// PDF directions: 0 left to right, 90 bottom to top, 180 right to left, 270 top to bottom.
fn direction(deg: u16) -> Vec2 {
    match deg {
        90 => vec2(0.0, -1.0),
        180 => vec2(-1.0, 0.0),
        270 => vec2(0.0, 1.0),
        _ => vec2(1.0, 0.0),
    }
}

fn draw(painter: &Painter, screen: Rect, t: &Transition, p: f32, prev: Option<&TextureHandle>, new: &TextureHandle) {
    let to = fit(new, screen);
    let Some(prev) = prev.filter(|_| p < 1.0) else {
        painter.image(new.id(), to, uv(), Color32::WHITE);
        return;
    };
    let from = fit(prev, screen);
    let d = direction(t.direction);
    let span = vec2(screen.width(), screen.height()) * d;
    let clip = |r: Rect| painter.with_clip_rect(r.intersect(screen));
    match t.style.as_str() {
        "Push" => {
            painter.image(prev.id(), from.translate(span * p), uv(), Color32::WHITE);
            painter.image(new.id(), to.translate(-span * (1.0 - p)), uv(), Color32::WHITE);
        }
        "Cover" | "Fly" => {
            painter.image(prev.id(), from, uv(), Color32::WHITE);
            painter.image(new.id(), to.translate(-span * (1.0 - p)), uv(), Color32::WHITE);
        }
        "Uncover" => {
            painter.image(new.id(), to, uv(), Color32::WHITE);
            painter.image(prev.id(), from.translate(span * p), uv(), Color32::WHITE);
        }
        "Wipe" => {
            painter.image(prev.id(), from, uv(), Color32::WHITE);
            // The edge sweeps across in the direction given.
            let r = match t.direction {
                90 => Rect::from_min_max(pos2(screen.left(), screen.bottom() - screen.height() * p), screen.max),
                180 => Rect::from_min_max(pos2(screen.right() - screen.width() * p, screen.top()), screen.max),
                270 => Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + screen.height() * p)),
                _ => Rect::from_min_max(screen.min, pos2(screen.left() + screen.width() * p, screen.bottom())),
            };
            clip(r).image(new.id(), to, uv(), Color32::WHITE);
        }
        "Split" | "Box" => {
            // Outward: the new page opens from the centre; inward: the old one closes onto it.
            let band = |k: f32| {
                let (sx, sy) = match (t.style.as_str(), t.horizontal) {
                    ("Box", _) => (k, k),
                    (_, true) => (1.0, k),
                    _ => (k, 1.0),
                };
                Rect::from_center_size(screen.center(), vec2(screen.width() * sx, screen.height() * sy))
            };
            if t.inward {
                painter.image(new.id(), to, uv(), Color32::WHITE);
                clip(band(1.0 - p)).image(prev.id(), from, uv(), Color32::WHITE);
            } else {
                painter.image(prev.id(), from, uv(), Color32::WHITE);
                clip(band(p)).image(new.id(), to, uv(), Color32::WHITE);
            }
        }
        "Blinds" => {
            painter.image(prev.id(), from, uv(), Color32::WHITE);
            let n = 8;
            for i in 0..n {
                let f = i as f32 / n as f32;
                let r = if t.horizontal {
                    let h = screen.height() / n as f32;
                    Rect::from_min_size(pos2(screen.left(), screen.top() + f * screen.height()), vec2(screen.width(), h * p))
                } else {
                    let w = screen.width() / n as f32;
                    Rect::from_min_size(pos2(screen.left() + f * screen.width(), screen.top()), vec2(w * p, screen.height()))
                };
                clip(r).image(new.id(), to, uv(), Color32::WHITE);
            }
        }
        // Fade, Dissolve, Glitter: a cross-fade.
        // ponytail: Dissolve and Glitter are drawn as a fade; a pixel mask would match Acrobat.
        _ => {
            painter.image(prev.id(), from, uv(), Color32::WHITE);
            painter.image(new.id(), to, uv(), Color32::WHITE.gamma_multiply(p));
        }
    }
}
