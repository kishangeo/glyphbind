//! Perspective correction of photographed pages (Acrobat's Scan & OCR → Enhance →
//! perspective correction): the sheet's four corners, found automatically or given,
//! are mapped back to a flat rectangle.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Dictionary, Document, Object, Stream};

use crate::error::{GlyphbindError, Result};

fn bad(msg: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

/// Corners in image pixels: top-left, top-right, bottom-right, bottom-left.
pub type Quad = [(f64, f64); 4];

/// Finds the sheet in a photo: the largest bright region against a darker background
/// (Otsu threshold on brightness), its corners taken as the extreme points along the
/// diagonals; the background is the dark area touching the photo's edge. None when no clear sheet stands out.
pub fn detect_corners(rgba: &[u8], w: usize, h: usize) -> Option<Quad> {
    if w < 16 || h < 16 {
        return None;
    }
    // Work on a reduced image for speed.
    let step = (w.max(h) / 400).max(1);
    let (sw, sh) = (w / step, h / step);
    let lum: Vec<u8> = (0..sh).flat_map(|y| (0..sw).map(move |x| (x, y))).map(|(x, y)| {
        let i = ((y * step) * w + x * step) * 4;
        ((rgba[i] as u32 * 299 + rgba[i + 1] as u32 * 587 + rgba[i + 2] as u32 * 114) / 1000) as u8
    }).collect();
    // Otsu threshold.
    let mut hist = [0u64; 256];
    for &l in &lum {
        hist[l as usize] += 1;
    }
    let total = lum.len() as f64;
    let sum: f64 = hist.iter().enumerate().map(|(i, c)| i as f64 * *c as f64).sum();
    let (mut wb, mut sb, mut best, mut thr) = (0.0, 0.0, 0.0, 128u8);
    for t in 0..256 {
        wb += hist[t] as f64;
        if wb == 0.0 || wb == total {
            continue;
        }
        sb += t as f64 * hist[t] as f64;
        let (mb, mf) = (sb / wb, (sum - sb) / (total - wb));
        let between = wb * (total - wb) * (mb - mf).powi(2);
        if between > best {
            best = between;
            thr = t as u8;
        }
    }
    // Background: the dark area connected to the photo's border (flood fill). The sheet
    // is everything else, so dark print on it does not split it.
    let mut bg = vec![false; lum.len()];
    let mut stack: Vec<usize> = (0..sw).flat_map(|x| [x, (sh - 1) * sw + x]).chain((0..sh).flat_map(|y| [y * sw, y * sw + sw - 1])).filter(|&i| lum[i] <= thr).collect();
    for &i in &stack {
        bg[i] = true;
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % sw, i / sw);
        let mut push = |j: usize| {
            if !bg[j] && lum[j] <= thr {
                bg[j] = true;
                stack.push(j);
            }
        };
        if x > 0 { push(i - 1) }
        if x + 1 < sw { push(i + 1) }
        if y > 0 { push(i - sw) }
        if y + 1 < sh { push(i + sw) }
    }
    let sheet = bg.iter().filter(|b| !**b).count();
    // The sheet must be a real part of the photo but not all of it.
    let share = sheet as f64 / total;
    if !(0.1..0.97).contains(&share) || bg.iter().filter(|b| **b).count() == 0 {
        return None;
    }
    let pts = (0..lum.len()).filter(|i| !bg[*i]).map(|i| ((i % sw) as f64, (i / sw) as f64));
    let (mut tl, mut tr, mut br, mut bl) = ((f64::MAX, (0.0, 0.0)), (f64::MIN, (0.0, 0.0)), (f64::MIN, (0.0, 0.0)), (f64::MAX, (0.0, 0.0)));
    for (x, y) in pts {
        if x + y < tl.0 { tl = (x + y, (x, y)) }
        if x - y > tr.0 { tr = (x - y, (x, y)) }
        if x + y > br.0 { br = (x + y, (x, y)) }
        if x - y < bl.0 { bl = (x - y, (x, y)) }
    }
    let s = step as f64;
    let up = |p: (f64, f64)| (p.0 * s + s / 2.0, p.1 * s + s / 2.0);
    Some([up(tl.1), up(tr.1), up(br.1), up(bl.1)])
}

/// The homography taking the unit square (0,0),(1,0),(1,1),(0,1) to `q`.
fn square_to_quad(q: &Quad) -> [f64; 9] {
    let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = *q;
    let (dx1, dx2, dx3) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
    let (dy1, dy2, dy3) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
    let den = dx1 * dy2 - dx2 * dy1;
    let (g, hh) = if den.abs() < 1e-12 { (0.0, 0.0) } else { ((dx3 * dy2 - dx2 * dy3) / den, (dx1 * dy3 - dx3 * dy1) / den) };
    [x1 - x0 + g * x1, x3 - x0 + hh * x3, x0, y1 - y0 + g * y1, y3 - y0 + hh * y3, y0, g, hh, 1.0]
}

/// The sheet inside `q` straightened into an image of `out_w` × `out_h` (RGB, bilinear).
pub fn warp(rgba: &[u8], w: usize, h: usize, q: &Quad, out_w: usize, out_h: usize) -> Vec<u8> {
    let m = square_to_quad(q);
    let px = |x: usize, y: usize, c: usize| rgba[(y.min(h - 1) * w + x.min(w - 1)) * 4 + c] as f64;
    let mut out = Vec::with_capacity(out_w * out_h * 3);
    for oy in 0..out_h {
        for ox in 0..out_w {
            let (u, v) = ((ox as f64 + 0.5) / out_w as f64, (oy as f64 + 0.5) / out_h as f64);
            let z = m[6] * u + m[7] * v + m[8];
            let (sx, sy) = ((m[0] * u + m[1] * v + m[2]) / z - 0.5, (m[3] * u + m[4] * v + m[5]) / z - 0.5);
            let (x0, y0) = (sx.floor().max(0.0), sy.floor().max(0.0));
            let (fx, fy) = ((sx - x0).clamp(0.0, 1.0), (sy - y0).clamp(0.0, 1.0));
            let (x0, y0) = (x0 as usize, y0 as usize);
            for c in 0..3 {
                let top = px(x0, y0, c) * (1.0 - fx) + px(x0 + 1, y0, c) * fx;
                let bottom = px(x0, y0 + 1, c) * (1.0 - fx) + px(x0 + 1, y0 + 1, c) * fx;
                out.push((top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Height over width of the flat rectangle that a camera sees as `q` in a picture of `w` × `h`
/// (Zhang & He's whiteboard method: the lens looks at the picture's middle, square pixels).
/// The sides' lengths alone are wrong: the farther part of the sheet looks shorter. None when
/// the sheet is seen (almost) straight on in one direction, which tells nothing of the lens.
fn proportions(q: &Quad, w: f64, h: f64) -> Option<f64> {
    let c = |p: (f64, f64)| [p.0 - w / 2.0, p.1 - h / 2.0, 1.0];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (tl, tr, br, bl) = (c(q[0]), c(q[1]), c(q[2]), c(q[3]));
    let k2 = dot(cross(tl, br), bl) / dot(cross(tr, br), bl);
    let k3 = dot(cross(tl, br), tr) / dot(cross(bl, br), tr);
    let n2 = [k2 * tr[0] - tl[0], k2 * tr[1] - tl[1], k2 - 1.0];
    let n3 = [k3 * bl[0] - tl[0], k3 * bl[1] - tl[1], k3 - 1.0];
    if n2[2].abs() < 0.01 || n3[2].abs() < 0.01 {
        // Seen straight on: the sides are right. Tilted about one axis only: the lens is unknown.
        return None;
    }
    let f2 = -(n2[0] * n3[0] + n2[1] * n3[1]) / (n2[2] * n3[2]);
    // A lens between a wide angle and a long one (focal length against the picture's size).
    if !(0.25..100.0).contains(&(f2 / (w * w + h * h))) {
        return None;
    }
    let len = |n: [f64; 3]| ((n[0] * n[0] + n[1] * n[1]) / f2 + n[2] * n[2]).sqrt();
    Some(len(n3) / len(n2))
}

/// Replaces a photographed page with its straightened sheet. `corners` are fractions
/// of the displayed page (top-left, top-right, bottom-right, bottom-left); None finds
/// them. The new page keeps the old page's width. Any text layer is dropped (the words
/// moved), so recognise the text again afterwards. Returns the corners used.
pub fn correct_page(doc: &mut Document, page: u32, corners: Option<[(f64, f64); 4]>, dpi: f32) -> Result<[(f64, f64); 4]> {
    let snap = crate::render::RenderSnapshot::from_document(doc)?;
    let img = snap.render_page(page, dpi / 72.0)?;
    let (w, h) = (img.width as usize, img.height as usize);
    let quad: Quad = match corners {
        Some(c) => c.map(|(fx, fy)| (fx * w as f64, fy * h as f64)),
        None => detect_corners(&img.rgba, w, h).ok_or_else(|| bad("No sheet found against a darker background: click its four corners instead"))?,
    };
    let (mean_w, mean_h) = ((dist(quad[0], quad[1]) + dist(quad[3], quad[2])) / 2.0, (dist(quad[0], quad[3]) + dist(quad[1], quad[2])) / 2.0);
    let ratio = proportions(&quad, w as f64, h as f64).filter(|r| (0.67..1.5).contains(&(r / (mean_h / mean_w)))).unwrap_or(mean_h / mean_w);
    let (out_w, out_h) = (mean_w.round().max(16.0) as usize, (mean_w * ratio).round().max(16.0) as usize);
    let rgb = warp(&img.rgba, w, h, &quad, out_w, out_h);
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90).encode(&rgb, out_w as u32, out_h as u32, image::ExtendedColorType::Rgb8).map_err(|e| bad(e.to_string()))?;
    let mut new = crate::media::images_to_pdf(&[jpeg])?;
    // Keep the old page's width; height follows the sheet's proportions.
    let (old_w, _) = crate::stamp::page_display_size(doc, page)?;
    let (pw, ph) = (old_w, old_w * out_h as f64 / out_w as f64);
    let pid = new.get_pages()[&1];
    let content = new.add_object(Stream::new(Dictionary::new(), format!("q {pw:.3} 0 0 {ph:.3} 0 0 cm /Im0 Do Q").into_bytes()));
    let d = new.get_dictionary_mut(pid)?;
    d.set("MediaBox", Object::Array(vec![0.into(), 0.into(), Object::Real(pw as f32), Object::Real(ph as f32)]));
    d.set("Contents", Object::Reference(content));
    crate::pages::replace_pages(doc, page, page, new)?;
    Ok(quad.map(|(x, y)| (x / w as f64, y / h as f64)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey background with a white, tilted quadrilateral "sheet" and a black stripe on it.
    fn photo(w: usize, h: usize, q: Quad) -> Vec<u8> {
        let m = square_to_quad(&q);
        let mut img = vec![60u8; w * h * 4];
        // Fill by sampling the sheet's own coordinates densely.
        for vy in 0..800 {
            for ux in 0..800 {
                let (u, v) = (ux as f64 / 799.0, vy as f64 / 799.0);
                let z = m[6] * u + m[7] * v + m[8];
                let (x, y) = ((m[0] * u + m[1] * v + m[2]) / z, (m[3] * u + m[4] * v + m[5]) / z);
                let (x, y) = (x as usize, y as usize);
                if x < w && y < h {
                    let c = if (0.45..0.55).contains(&v) { 0 } else { 250 };
                    img[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&[c, c, c]);
                }
            }
        }
        img
    }

    #[test]
    fn the_sheet_keeps_its_proportions() {
        // An A4 sheet (297 × 210) seen by a camera tilted about two axes.
        let (w, h, f) = (3000.0, 4000.0, 3600.0);
        let see = |x: f64, y: f64| {
            let ((sa, ca), (sb, cb)) = (0.45f64.sin_cos(), 0.35f64.sin_cos());
            let (y1, z1) = (y * ca, y * sa);
            let (x2, z2) = (x * cb + z1 * sb, -x * sb + z1 * cb + 500.0);
            (w / 2.0 + f * x2 / z2, h / 2.0 + f * y1 / z2)
        };
        let q: Quad = [see(-105.0, -148.5), see(105.0, -148.5), see(105.0, 148.5), see(-105.0, 148.5)];
        let r = proportions(&q, w, h).unwrap();
        assert!((r - 297.0 / 210.0).abs() < 1e-6, "{r}");
        let sides = (dist(q[0], q[3]) + dist(q[1], q[2])) / (dist(q[0], q[1]) + dist(q[3], q[2]));
        assert!((sides - 297.0 / 210.0).abs() > 0.03, "the sides alone are off: {sides}");
        // Straight from above.
        assert_eq!(proportions(&[(100.0, 100.0), (500.0, 100.0), (500.0, 700.0), (100.0, 700.0)], 640.0, 800.0), None);
    }

    #[test]
    fn a_tilted_sheet_is_found_and_flattened() {
        let q: Quad = [(120.0, 80.0), (520.0, 110.0), (560.0, 600.0), (90.0, 560.0)];
        let (w, h) = (640, 700);
        let img = photo(w, h, q);
        let found = detect_corners(&img, w, h).expect("sheet found");
        for (a, b) in found.iter().zip(q.iter()) {
            assert!(dist(*a, *b) < 6.0, "{found:?} vs {q:?}");
        }
        // Straightened, the stripe runs level across the middle.
        let (ow, oh) = (300, 400);
        let flat = warp(&img, w, h, &found, ow, oh);
        let at = |x: usize, y: usize| flat[(y * ow + x) * 3];
        for x in [20, 150, 280] {
            assert!(at(x, oh / 2) < 80, "stripe at x={x}");
            assert!(at(x, oh / 4) > 200 && at(x, 3 * oh / 4) > 200, "paper at x={x}");
        }
        assert!(detect_corners(&vec![200u8; 64 * 64 * 4], 64, 64).is_none(), "a blank photo has no sheet");
    }

    #[test]
    fn a_photographed_page_is_replaced_by_its_flat_sheet() {
        let q: Quad = [(120.0, 80.0), (520.0, 110.0), (560.0, 600.0), (90.0, 560.0)];
        let img = photo(640, 700, q);
        let rgb: Vec<u8> = img.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&rgb, 640, 700, image::ExtendedColorType::Rgb8).unwrap();
        let mut doc = crate::media::images_to_pdf(&[png]).unwrap();
        crate::pages::insert_blank_page(&mut doc, 1, 100.0, 100.0).unwrap();
        let corners = correct_page(&mut doc, 1, None, 72.0).unwrap();
        assert!((corners[0].0 - 120.0 / 640.0).abs() < 0.03, "{corners:?}");
        assert_eq!(doc.get_pages().len(), 2);
        let (w, h) = crate::stamp::page_display_size(&doc, 1).unwrap();
        assert!((w - 480.0).abs() < 0.5 && h > w, "{w} × {h}");
        let page = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 0.5).unwrap();
        let mid = |y: usize| page.rgba[(y * page.width as usize + page.width as usize / 2) * 4];
        assert!(mid(page.height as usize / 2) < 90 && mid(page.height as usize / 5) > 200);
        use image::ImageEncoder;
    }
}
