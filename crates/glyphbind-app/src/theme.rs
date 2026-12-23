//! Light and dark visual themes. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Color32, FontFamily, FontId, CornerRadius, Stroke, TextStyle, Visuals};

pub const ACCENT: Color32 = Color32::from_rgb(79, 70, 229); // indigo-600
pub const ACCENT_DARK: Color32 = Color32::from_rgb(129, 140, 248); // indigo-400
/// Marks drawn over a page; for text use [`danger`].
pub const DANGER: Color32 = Color32::from_rgb(220, 38, 38);

/// Text in the colours of an error, a success and a caution: light tones on the dark theme and
/// dark tones on the light one, so each is readable on the panels (see the contrast test).
pub fn danger(ui: &egui::Ui) -> Color32 {
    status_colours(ui.visuals().dark_mode)[0]
}

pub fn ok(ui: &egui::Ui) -> Color32 {
    status_colours(ui.visuals().dark_mode)[1]
}

pub fn warn(ui: &egui::Ui) -> Color32 {
    status_colours(ui.visuals().dark_mode)[2]
}

fn status_colours(dark: bool) -> [Color32; 3] {
    if dark {
        [Color32::from_rgb(252, 129, 129), Color32::from_rgb(74, 222, 128), Color32::from_rgb(251, 191, 36)]
    } else {
        [Color32::from_rgb(185, 28, 28), Color32::from_rgb(22, 101, 52), Color32::from_rgb(146, 64, 14)]
    }
}

pub fn accent(dark: bool) -> Color32 {
    if dark { ACCENT_DARK } else { ACCENT }
}

/// The canvas colour behind the page in the viewer.
pub fn canvas(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(24, 25, 30) } else { Color32::from_rgb(229, 231, 235) }
}

pub fn muted(dark: bool) -> Color32 {
    if dark { Color32::from_gray(172) } else { Color32::from_rgb(82, 96, 118) }
}

/// Inter (SIL Open Font License, see assets/fonts/LICENSE-Inter.txt) for the interface text;
/// egui's own fonts stay behind it for symbols and emoji, and Hack last: it alone has "∼" and
/// other signs that papers use.
const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");

/// Installs the interface font once.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("Inter".into(), std::sync::Arc::new(egui::FontData::from_static(INTER)));
    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        list.insert(0, "Inter".into());
        list.push("Hack".into());
    }
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    let accent = accent(dark);
    let (panel, window, faint, border, text) = if dark {
        (Color32::from_rgb(32, 33, 39), Color32::from_rgb(38, 40, 47), Color32::from_rgb(45, 47, 56), Color32::from_rgb(58, 61, 72), Color32::from_gray(225))
    } else {
        (Color32::from_rgb(248, 249, 251), Color32::WHITE, Color32::from_rgb(241, 243, 246), Color32::from_rgb(222, 226, 232), Color32::from_rgb(30, 41, 59))
    };
    v.panel_fill = panel;
    v.window_fill = window;
    v.extreme_bg_color = if dark { Color32::from_rgb(26, 27, 32) } else { Color32::WHITE };
    v.faint_bg_color = faint;
    v.window_stroke = Stroke::new(1.0_f32, border);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow.blur = 24;
    v.popup_shadow.blur = 12;
    v.selection.bg_fill = accent.gamma_multiply(if dark { 0.45 } else { 0.22 });
    v.selection.stroke = Stroke::new(1.5_f32, accent);
    v.hyperlink_color = accent;
    v.override_text_color = Some(text);
    v.slider_trailing_fill = true;

    let r = CornerRadius::same(6);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, border);
    v.widgets.inactive.bg_fill = faint;
    v.widgets.inactive.weak_bg_fill = faint;
    // A thin border: text fields, check boxes and buttons stand out from the panel.
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, border);
    v.widgets.hovered.bg_fill = accent.gamma_multiply(0.15);
    v.widgets.hovered.weak_bg_fill = accent.gamma_multiply(0.15);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, accent.gamma_multiply(0.6));
    v.widgets.active.bg_fill = accent.gamma_multiply(0.3);
    v.widgets.active.weak_bg_fill = accent.gamma_multiply(0.3);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, accent);
    ctx.set_visuals(v);

    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(14);
        s.text_styles = [
            (TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        // Touch screens (Android): controls about a fingertip high, a little more space between
        // them, and slightly larger text.
        if crate::ui::touch() {
            s.spacing.interact_size.y = 40.0;
            s.spacing.button_padding = egui::vec2(12.0, 9.0);
            s.spacing.item_spacing = egui::vec2(10.0, 9.0);
            // The edge of the tool sheet, with its handle, is caught by a finger.
            s.interaction.resize_grab_radius_side = 14.0;
            s.spacing.icon_width = 20.0;
            s.spacing.icon_width_inner = 12.0;
            for (style, size) in [(TextStyle::Body, 15.5), (TextStyle::Button, 15.5), (TextStyle::Small, 13.0), (TextStyle::Heading, 21.0)] {
                s.text_styles.insert(style, FontId::new(size, FontFamily::Proportional));
            }
        }
    });
}

#[cfg(test)]
#[test]
fn signs_of_papers_are_in_the_fonts() {
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
    let has = |c| ctx.fonts_mut(|f| f.has_glyph(&FontId::proportional(14.0), c));
    let missing: String = "∼≈≤≥±×−°µμ∗·⋅≡∝∞∂∆√∑∫→←⇒′″‰ÅöüéαβγδεζηθκλνξπρστφχψωΓΔΘΛΣΦΨΩ₀₁₂₃₄²³⁺⁻".chars().filter(|c| !has(*c)).collect();
    assert_eq!(missing, "");
}

/// The app logo (assets/logo/glyphbind-icon.svg rendered to PNG).
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo/glyphbind-icon-128.png");
const ICON_PNG: &[u8] = include_bytes!("../../../assets/logo/glyphbind-icon-256.png");

/// The logo as a texture, created once.
pub fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("glyphbind_logo");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let img = image::load_from_memory(LOGO_PNG).map(|i| i.to_rgba8()).unwrap_or_default();
    let c = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img);
    let t = ctx.load_texture("glyphbind_logo", c, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// The window / taskbar icon.
pub fn window_icon() -> egui::IconData {
    let img = image::load_from_memory(ICON_PNG).map(|i| i.to_rgba8()).unwrap_or_default();
    egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_text_is_readable_on_both_themes() {
        let lum = |c: Color32| {
            let f = |v: u8| {
                let v = v as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        for dark in [true, false] {
            let ctx = egui::Context::default();
            apply(&ctx, dark);
            let v = ctx.global_style().visuals.clone();
            for c in status_colours(dark).into_iter().chain([muted(dark)]) {
                for back in [v.panel_fill, v.window_fill, v.faint_bg_color] {
                    let (a, b) = (lum(c), lum(back));
                    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(ratio >= 4.5, "dark {dark}: {c:?} on {back:?} is only {ratio:.2}:1");
                }
            }
        }
    }
}
