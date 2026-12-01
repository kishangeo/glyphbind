//! Bitmap-based tools: deskewing scanned pages and visual (pixel) comparison.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

use crate::error::{GlyphbindError, Result};
use crate::render::RenderedPage;

fn dark_pixels(img: &RenderedPage, max: usize) -> Vec<(f64, f64)> {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut pts = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let p = &img.rgba[(y * w + x) * 4..][..3];
            if (p[0] as u32 + p[1] as u32 + p[2] as u32) < 3 * 110 {
                pts.push((x as f64, y as f64));
            }
        }
    }
    if pts.len() > max {
        let step = pts.len() / max + 1;
        pts = pts.into_iter().step_by(step).collect();
    }
    pts
}

/// Skew of the text lines on a page image, in degrees (positive = lines rise to
/// the right, as displayed). Searches ±`range` degrees. Returns 0 when the page
/// has too little ink to judge.
pub fn detect_skew(img: &RenderedPage, range: f64) -> f64 {
    let pts = dark_pixels(img, 60_000);
    if pts.len() < 200 {
        return 0.0;
    }
    let (w, h) = (img.width as f64, img.height as f64);
    // Projection profile: text lines line up into sharp rows at the right angle.
    let score = |deg: f64| -> f64 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut rows = vec![0u32; (h + w) as usize + 4];
        for (x, y) in &pts {
            // Row index after rotating the point by `deg` about the origin (screen y down).
            let r = (y * c + x * s + w) as usize;
            if let Some(v) = rows.get_mut(r) {
                *v += 1;
            }
        }
        rows.iter().map(|v| (*v as f64).powi(2)).sum()
    };
    let mut best = (0.0, score(0.0));
    let mut a = -range;
    while a <= range + 1e-9 {
        let sc = score(a);
        if sc > best.1 {
            best = (a, sc);
        }
        a += 0.1;
    }
    // Refine around the best coarse angle.
    let (lo, hi) = (best.0 - 0.1, best.0 + 0.1);
    let mut a = lo;
    while a <= hi {
        let sc = score(a);
        if sc > best.1 {
            best = (a, sc);
        }
        a += 0.02;
    }
    // Rotating by `best` straightens the lines, so the lines rise by `best`.
    (best.0 * 100.0).round() / 100.0
}

/// Rotates everything drawn on a page by `degrees` (counter-clockwise) about the
/// centre of its visible area. Used with `-detect_skew(...)` to straighten scans.
pub fn rotate_page_content(doc: &mut Document, page: u32, degrees: f64) -> Result<()> {
    if degrees.abs() < 1e-6 {
        return Ok(());
    }
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    let page_id = *pages.get(&page).ok_or(GlyphbindError::InvalidPage { page, total })?;
    let (bbox, _, _, _) = crate::stamp::page_frame(doc, page_id);
    let (cx, cy) = ((bbox[0] + bbox[2]) / 2.0, (bbox[1] + bbox[3]) / 2.0);
    // A /Rotate of a multiple of 90° commutes with this rotation, so
    // counter-clockwise on screen is counter-clockwise in user space too.
    let (s, c) = degrees.to_radians().sin_cos();
    // Translate centre to origin, rotate, translate back.
    let m = [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy];
    let (pid, mut ops, _) = crate::text::page_content(doc, page)?;
    let mut new_ops = vec![
        lopdf::content::Operation::new("q", vec![]),
        lopdf::content::Operation::new("cm", m.iter().map(|v| lopdf::Object::Real(*v as f32)).collect()),
    ];
    new_ops.append(&mut ops);
    new_ops.push(lopdf::content::Operation::new("Q", vec![]));
    crate::text::set_page_content(doc, pid, new_ops)
}

/// Pixel comparison of two renders of a page. Returns an overlay (the new page
/// faded, changed pixels in red) and the share of pixels that differ.
pub fn visual_diff(old: &RenderedPage, new: &RenderedPage) -> (RenderedPage, f64) {
    let (w, h) = (old.width.max(new.width), old.height.max(new.height));
    let px = |img: &RenderedPage, x: u32, y: u32| -> [u8; 3] {
        if x < img.width && y < img.height {
            let i = ((y * img.width + x) * 4) as usize;
            [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
        } else {
            [255, 255, 255]
        }
    };
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    let mut changed = 0usize;
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (px(old, x, y), px(new, x, y));
            let d = a.iter().zip(b.iter()).map(|(p, q)| p.abs_diff(*q) as u32).max().unwrap_or(0);
            if d > 48 {
                changed += 1;
                out.extend_from_slice(&[230, 30, 30, 255]);
            } else {
                // Faded copy of the new page for context.
                let g = (b[0] as u32 + b[1] as u32 + b[2] as u32) / 3;
                let v = (200 + g * 55 / 255) as u8;
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
    }
    let share = changed as f64 / (w as f64 * h as f64).max(1.0);
    (RenderedPage { width: w, height: h, rgba: out, scale: new.scale }, share)
}

/// Device-independent CMYK estimate of an sRGB colour (0..=1 each). Uses the
/// simple undercolour model; [`icc_cmyk`] gives a press profile's real separations.
pub fn to_cmyk(r: u8, g: u8, b: u8) -> [f64; 4] {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let k = 1.0 - r.max(g).max(b);
    if k >= 1.0 - 1e-9 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    [(1.0 - r - k) / (1.0 - k), (1.0 - g - k) / (1.0 - k), (1.0 - b - k) / (1.0 - k), k]
}

/// sRGB → CMYK (0..=1 each) through an ICC press profile (e.g. Coated FOGRA39), the
/// way the press would separate the page. Colours are cached, so pages convert quickly.
pub fn icc_cmyk(icc: &[u8]) -> crate::error::Result<impl Fn(u8, u8, u8) -> [f64; 4]> {
    let conv = crate::colour::cmyk_converter(icc)?;
    let cache = std::sync::Mutex::new(std::collections::HashMap::<u32, [f64; 4]>::new());
    Ok(move |r: u8, g: u8, b: u8| {
        let key = (r as u32) << 16 | (g as u32) << 8 | b as u32;
        if let Some(c) = cache.lock().unwrap().get(&key) {
            return *c;
        }
        let c = conv([r, g, b]).map(|v| v as f64 / 255.0);
        cache.lock().unwrap().insert(key, c);
        c
    })
}

/// Ink use of a rendered page.
#[derive(Debug, Clone, Default)]
pub struct InkCoverage {
    /// Average coverage per plate, in percent of the page area.
    pub cmyk: [f64; 4],
    /// Highest total ink (C+M+Y+K) at any pixel, in percent (max 400).
    pub max_total: f64,
    /// Share of the page whose total ink exceeds the limit.
    pub over_limit: f64,
}

pub fn ink_coverage(img: &RenderedPage, limit_pct: f64) -> InkCoverage {
    ink_coverage_with(img, limit_pct, &to_cmyk)
}

/// [`ink_coverage`] with a given RGB → CMYK separation (e.g. [`icc_cmyk`]).
pub fn ink_coverage_with(img: &RenderedPage, limit_pct: f64, to_cmyk: &dyn Fn(u8, u8, u8) -> [f64; 4]) -> InkCoverage {
    let mut sum = [0.0f64; 4];
    let (mut max_total, mut over) = (0.0f64, 0usize);
    let n = (img.width * img.height) as usize;
    for p in img.rgba.chunks(4) {
        let c = to_cmyk(p[0], p[1], p[2]);
        let total: f64 = c.iter().sum::<f64>() * 100.0;
        for i in 0..4 {
            sum[i] += c[i];
        }
        max_total = max_total.max(total);
        if total > limit_pct {
            over += 1;
        }
    }
    let n = n.max(1) as f64;
    InkCoverage { cmyk: sum.map(|s| s / n * 100.0), max_total, over_limit: over as f64 / n }
}

/// Which separation to preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plate {
    Cyan,
    Magenta,
    Yellow,
    Black,
    /// All plates, with areas above the ink limit painted red.
    TotalInk,
}

/// A separation preview: the chosen plate's ink as a tint of its colour.
pub fn separation(img: &RenderedPage, plate: Plate, limit_pct: f64) -> RenderedPage {
    separation_with(img, plate, limit_pct, &to_cmyk)
}

/// [`separation`] with a given RGB → CMYK separation (e.g. [`icc_cmyk`]).
pub fn separation_with(img: &RenderedPage, plate: Plate, limit_pct: f64, to_cmyk: &dyn Fn(u8, u8, u8) -> [f64; 4]) -> RenderedPage {
    let mut out = Vec::with_capacity(img.rgba.len());
    for p in img.rgba.chunks(4) {
        let c = to_cmyk(p[0], p[1], p[2]);
        let px = match plate {
            Plate::TotalInk => {
                if c.iter().sum::<f64>() * 100.0 > limit_pct {
                    [230, 30, 30]
                } else {
                    let g = (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3;
                    let v = (150 + g * 105 / 255) as u8;
                    [v, v, v]
                }
            }
            _ => {
                let (i, tint) = match plate {
                    Plate::Cyan => (0, [0.0, 174.0, 239.0]),
                    Plate::Magenta => (1, [236.0, 0.0, 140.0]),
                    Plate::Yellow => (2, [255.0, 242.0, 0.0]),
                    _ => (3, [0.0, 0.0, 0.0]),
                };
                let a = c[i];
                tint.map(|t: f64| (255.0 - (255.0 - t) * a).round() as u8)
            }
        };
        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    RenderedPage { width: img.width, height: img.height, rgba: out, scale: img.scale }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::RenderSnapshot;

    fn lines_doc(angle: f64) -> Document {
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        for i in 0..12 {
            let t = crate::stamp::TextStyle { size: 12.0, margin: 0.0, angle_deg: angle, ..Default::default() };
            crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.1 + i as f64 * 0.06, "Shergotty maskelynite seifertite olivine", &t).unwrap();
        }
        doc
    }

    #[test]
    fn deskew_finds_and_fixes_the_angle() {
        let doc = lines_doc(2.0);
        let img = RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let skew = detect_skew(&img, 5.0);
        assert!((skew - 2.0).abs() < 0.3, "detected {skew}");
        let mut fixed = doc.clone();
        rotate_page_content(&mut fixed, 1, -skew).unwrap();
        let img2 = RenderSnapshot::from_document(&fixed).unwrap().render_page(1, 1.0).unwrap();
        assert!(detect_skew(&img2, 5.0).abs() < 0.3, "still skewed");
        let straight = RenderSnapshot::from_document(&lines_doc(0.0)).unwrap().render_page(1, 1.0).unwrap();
        assert!(detect_skew(&straight, 5.0).abs() < 0.2);
    }

    #[test]
    fn visual_diff_marks_changes_only() {
        let a = RenderSnapshot::from_document(&lines_doc(0.0)).unwrap().render_page(1, 1.0).unwrap();
        let (_, same) = visual_diff(&a, &a);
        assert_eq!(same, 0.0);
        let mut doc = lines_doc(0.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.9, "NEW", &crate::stamp::TextStyle { size: 30.0, ..Default::default() }).unwrap();
        let b = RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let (overlay, share) = visual_diff(&a, &b);
        assert!(share > 0.001 && share < 0.05, "{share}");
        assert_eq!(overlay.rgba.len(), (overlay.width * overlay.height * 4) as usize);
    }

    #[test]
    fn cmyk_estimates_and_coverage() {
        assert_eq!(to_cmyk(255, 255, 255), [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(to_cmyk(0, 0, 0), [0.0, 0.0, 0.0, 1.0]);
        let red = to_cmyk(255, 0, 0);
        assert!((red[1] - 1.0).abs() < 1e-9 && (red[2] - 1.0).abs() < 1e-9 && red[0].abs() < 1e-9);
        let img = RenderedPage { width: 2, height: 1, rgba: vec![0, 0, 0, 255, 255, 255, 255, 255], scale: 1.0 };
        let cov = ink_coverage(&img, 280.0);
        assert_eq!(cov.cmyk, [0.0, 0.0, 0.0, 50.0]);
        assert_eq!((cov.max_total, cov.over_limit), (100.0, 0.0));
        let k = separation(&img, Plate::Black, 300.0);
        assert_eq!(&k.rgba[..3], &[0, 0, 0]);
        assert_eq!(&k.rgba[4..7], &[255, 255, 255]);
    }
}

#[cfg(test)]
mod icc_tests {
    use super::*;

    #[test]
    fn press_profile_separates_black_with_several_inks() {
        let Some((_, path)) = crate::standards::system_profiles().into_iter().find(|p| p.0.contains("FOGRA39")) else { return };
        let f = icc_cmyk(&std::fs::read(path).unwrap()).unwrap();
        let black = f(0, 0, 0);
        let total: f64 = black.iter().sum::<f64>() * 100.0;
        assert!(total > 250.0 && black[3] > 0.7, "FOGRA39 black {black:?} = {total:.0} %");
        assert_eq!(to_cmyk(0, 0, 0).iter().sum::<f64>(), 1.0, "the simple estimate says 100 %");
        let red = f(255, 0, 0);
        assert!(red[1] > 0.7 && red[2] > 0.7 && red[0] < 0.2, "{red:?}");
        // Coverage of an all-black page through the profile reports the real total ink.
        let img = RenderedPage { width: 2, height: 2, rgba: [0, 0, 0, 255].repeat(4), scale: 1.0 };
        let cov = ink_coverage_with(&img, 300.0, &f);
        assert!((cov.max_total - total).abs() < 0.01 && (cov.over_limit > 0.99) == (total > 300.0));
    }
}
