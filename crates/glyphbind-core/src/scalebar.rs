//! Finds scale bars on a page (SEM / BSE micrographs, maps, figures): a label such as
//! "50 µm" — in the page's text, or burned into an image and read with Tesseract —
//! and the thin straight bar next to it. The bar's length on the page then calibrates
//! measurements, with no dragging by hand.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::Path;

use lopdf::Document;

use crate::error::Result;
use crate::measure::{parse_length, Scale};
use crate::render::{RenderSnapshot, RenderedPage};

/// Pixels per point the page is searched at (a 25 pt bar is 100 px, so ±1 px is ±1 %).
const PX_PER_PT: f32 = 4.0;

/// A scale bar found on a page.
#[derive(Debug, Clone)]
pub struct ScaleBar {
    /// The label as found, e.g. "50 µm".
    pub label: String,
    pub value: f64,
    pub unit: String,
    /// The bar's two ends in page (user) space.
    pub start: (f64, f64),
    pub end: (f64, f64),
    pub length_pt: f64,
    pub scale: Scale,
    /// The label was read from an image (OCR) rather than the page's text.
    pub from_image: bool,
}


/// A label candidate: value, unit, text and box in pixels `[x0, y0, x1, y1]` (y down).
struct Label {
    value: f64,
    unit: String,
    text: String,
    bbox: [f64; 4],
    from_image: bool,
    /// Enlargement a crop was read at (0 = the page's text, or the whole-image pass,
    /// which only locates bars).
    zoom: u32,
}

/// Scale-bar values are round numbers: 1, 2, 2.5, 3, 4, 5 or 6 times a power of ten.
/// A value read from an image that is not ("7100", "710", "90") is a misreading.
fn round_value(v: f64) -> bool {
    if v <= 0.0 || !v.is_finite() {
        return false;
    }
    let m = v / 10f64.powf(v.log10().floor());
    [1.0, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 10.0].iter().any(|n| (m - n).abs() < 1e-6)
}

/// "12 µm", "15 µm", "350 µm": rarer, and one digit away from a round value. They count when every
/// reading of the label says so.
fn rare_value(v: f64) -> bool {
    if v <= 0.0 || !v.is_finite() {
        return false;
    }
    let m = v / 10f64.powf(v.log10().floor());
    [1.2, 1.5, 3.5].iter().any(|n| (m - n).abs() < 1e-6)
}

/// "25 µM", "5 nM", "2 M" are concentrations, written over the panels of an experiment, not lengths.
fn is_molar(text: &str) -> bool {
    let unit = text.trim_start_matches(|c: char| !c.is_alphabetic() && c != 'µ').trim_end_matches(|c: char| !c.is_alphabetic());
    matches!(unit, "M" | "µM" | "μM" | "uM" | "nM" | "mM" | "pM")
}

/// Scale-bar labels read by OCR often have µ read as u, p, j or y, and 0 as O.
fn parse_ocr_length(text: &str) -> Option<(f64, String)> {
    // ".2mm": a digit was lost before the point (0.2 mm), or the point is a speck (2 mm).
    // Ten times too long or too short is worse than no reading.
    if text.trim_start().strip_prefix(['.', ',']).is_some_and(|t| t.starts_with(|c: char| c.is_ascii_digit())) {
        return None;
    }
    // (In brackets it stands in a sentence: "source side (120 cm)".)
    if is_molar(text) || text.starts_with('(') && text.ends_with(')') {
        return None;
    }
    // Stray marks next to the label ("$10 um", "50 µm.") are dropped.
    let text = text.trim_matches(|c: char| !(c.is_alphanumeric() || c == 'µ' || c == 'μ'));
    // Microscope data bars (JEOL, Hitachi) print a slashed zero, which OCR reads as
    // B, D, P or Ø after a digit ("1Bµm" for 10 µm).
    let mut t = String::new();
    let mut slashed = false;
    for (i, c) in text.char_indices() {
        let after_digit = t.chars().last().is_some_and(|p: char| p.is_ascii_digit());
        // ("100Pm": there P is the µ.)
        let zero = after_digit && matches!(c, 'B' | 'D' | 'P' | 'Q' | '@' | 'Ø' | 'ø' | 'θ' | 'Θ') && &text[i..] != "Pm";
        slashed |= zero;
        t.push(if zero || c == 'O' || c == 'o' { '0' } else { c });
    }
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    // ... or as 8: no round label has an 8 in it, so a non-leading 8 is a slashed zero.
    let num = if num.len() > 1 && num[1..].contains('8') && parse_length(&format!("{num} µm")).is_some_and(|(v, _)| !round_value(v)) {
        slashed = true;
        format!("{}{}", &num[..1], num[1..].replace('8', "0"))
    } else {
        num.to_string()
    };
    // "05 nm" is no label: a digit was misread.
    if num.len() > 1 && num.starts_with('0') && num[1..].starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // "rn" is a misread "m".
    // "1 Mm": its first letter does not look like the second, so it is the µ of a microscope's font.
    let unit = if matches!(unit.trim(), "Mm" | "Nm") { "µm".to_string() } else { unit.trim().to_lowercase().replace("rn", "m") };
    // 60 µm is rare, and a likely misreading of garbled print: only with a clean unit.
    let doubtful = slashed || !matches!(unit.as_str(), "um" | "µm" | "μm" | "pm" | "nm" | "mm" | "cm" | "km");
    let unit = match unit.as_str() {
        "pm" | "jm" | "ym" | "um" | "wm" | "jum" | "pum" | "µm" | "μm" | "hm" => "µm".to_string(),
        "a" => return None, // a stray "A" (panel letter) is not Ångström
        // A microscope's data bar never prints metres: the µ was lost.
        "m" if slashed => "µm".to_string(),
        u => u.replace('0', "o"),
    };
    parse_length(&format!("{num} {unit}")).filter(|(v, _)| (round_value(*v) || rare_value(*v) && !doubtful) && !(doubtful && num.trim_start_matches(['0', '.', ',']).starts_with('6')))
}

/// Labels in the page's own text: a number followed by a length unit.
fn text_labels(doc: &Document, page: u32, to_px: &dyn Fn(f64, f64) -> (f64, f64)) -> Vec<Label> {
    let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { return vec![] };
    let mut out = Vec::new();
    for line in crate::text::glyph_lines(&glyphs) {
        // Split the line into words at spaces and wide gaps.
        let mut words: Vec<(String, [f64; 4])> = Vec::new();
        let mut prev: Option<[f64; 4]> = None;
        for g in line {
            let gap = prev.is_some_and(|p| g.bbox[0] - p[2] > 0.25 * g.size.max(1.0));
            if g.text.trim().is_empty() {
                prev = None;
                continue;
            }
            match words.last_mut() {
                Some((t, b)) if prev.is_some() && !gap => {
                    t.push_str(&g.text);
                    *b = [b[0].min(g.bbox[0]), b[1].min(g.bbox[1]), b[2].max(g.bbox[2]), b[3].max(g.bbox[3])];
                }
                _ => words.push((g.text.clone(), g.bbox)),
            }
            prev = Some(g.bbox);
        }
        for i in 0..words.len() {
            // A scale-bar label stands alone (a short line), not inside running text. The labels of
            // panels side by side are on one line too, far apart.
            let apart = |k: &usize| words[*k].1[0] - words[*k - 1].1[2] > 2.0 * (words[*k].1[3] - words[*k].1[1]);
            if (i + 1..words.len()).find(apart).unwrap_or(words.len()) - (1..=i).rev().find(apart).unwrap_or(0) > 4 {
                continue;
            }
            let one = parse_length(&words[i].0).map(|l| (l, words[i].0.clone(), words[i].1));
            let two = words.get(i + 1).and_then(|n| {
                let t = format!("{} {}", words[i].0, n.0);
                let b = [words[i].1[0].min(n.1[0]), words[i].1[1].min(n.1[1]), words[i].1[2].max(n.1[2]), words[i].1[3].max(n.1[3])];
                parse_length(&t).map(|l| (l, t, b))
            });
            if let Some(((value, unit), text, b)) = one.or(two).filter(|((_, u), t, _)| (u != "Å" || t.contains('Å')) && !is_molar(t)) {
                let (a, c) = (to_px(b[0], b[3]), to_px(b[2], b[1]));
                out.push(Label { value, unit, text, bbox: [a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)], from_image: false, zoom: 0 });
            }
        }
    }
    // Depths written at the lines of a plot: "3.4 km", "12.7 km", "23.5 km" close together.
    let depth = |l: &Label| l.unit == "km" && out.iter().filter(|o: &&Label| o.unit == "km" && o.value != l.value && (o.bbox[0] - l.bbox[0]).hypot(o.bbox[1] - l.bbox[1]) < 120.0 * PX_PER_PT as f64).count() >= 2;
    let depths: Vec<bool> = out.iter().map(depth).collect();
    out.into_iter().zip(depths).filter(|(_, d)| !d).map(|(l, _)| l).collect()
}

/// Labels burned into an area of the rendered page. Without `ink`, the area is read
/// twice — as is and inverted — since SEM labels are often white on black. With `ink`
/// (the luminance of the bar), pixels of that colour become black text on white and
/// everything else white: a label over mixed backgrounds (gray image, black data bar,
/// white page) otherwise misreads ("50" as "90"). `zoom` enlarges the area first.
/// `thick` thickens the strokes first: dot-matrix data-bar fonts read as noise otherwise.
/// `clear` blanks what runs off the edge of the area (see `clear_border`).
fn ocr_labels(img: &RenderedPage, r: [f64; 4], tesseract: &Path, zoom: u32, ink: Option<(u8, bool)>, thick: bool, clear: bool) -> Vec<Label> {
    ocr_area(img, r, tesseract, zoom, ink, thick, clear).0
}

/// [`ocr_labels`], and the boxes of the ordinary words (four letters and more) read there.
fn ocr_area(img: &RenderedPage, r: [f64; 4], tesseract: &Path, zoom: u32, ink: Option<(u8, bool)>, thick: bool, clear: bool) -> (Vec<Label>, Vec<[f64; 4]>) {
    let mut out = (Vec::new(), Vec::new());
    let (x0, y0) = (r[0].max(0.0) as u32, r[1].max(0.0) as u32);
    let (x1, y1) = ((r[2].max(0.0) as u32).min(img.width), (r[3].max(0.0) as u32).min(img.height));
    if x1 <= x0 + 20 || y1 <= y0 + 10 {
        return out;
    }
    let (w, h) = ((x1 - x0) * zoom, (y1 - y0) * zoom);
    let mut gray = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = (((y0 + y / zoom) * img.width + x0 + x / zoom) * 4) as usize;
            gray.push(((img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10) as u8);
        }
    }
    let z = zoom as f64;
    let passes: Vec<Vec<u8>> = match ink {
        // Hard black/white, or graded by closeness to the ink colour (keeps smooth edges).
        Some((ink, false)) => vec![gray.iter().map(|v| if v.abs_diff(ink) < 70 { 0 } else { 255 }).collect()],
        Some((ink, true)) => vec![gray.iter().map(|v| (v.abs_diff(ink) as u32 * 2).min(255) as u8).collect()],
        None => vec![gray.clone(), gray.iter().map(|v| 255 - v).collect()],
    };
    let read = |mut px: Vec<u8>| {
        if clear {
            clear_border(&mut px, w as usize, h as usize);
        }
        let px = if thick { darkest_around(&px, w, h, zoom.max(1)) } else { px };
        ocr_words(tesseract, &px, w, h)
    };
    // (Side by side: both readings of a scanned page take seconds.)
    let words: Vec<_> = std::thread::scope(|s| {
        let runs: Vec<_> = passes.into_iter().map(|px| s.spawn(|| read(px))).collect();
        runs.into_iter().map(|r| r.join().unwrap_or_default()).collect()
    });
    let place = |b: &[f64; 4]| [b[0] / z + x0 as f64, b[1] / z + y0 as f64, b[2] / z + x0 as f64, b[3] / z + y0 as f64];
    for found in words {
        out.1.extend(found.iter().filter(|(t, _, _)| t.chars().filter(|c| c.is_alphabetic()).count() >= 4 && parse_ocr_length(t).is_none()).map(|(_, b, _)| place(b)));
        for i in 0..found.len() {
            let (t, b, line) = &found[i];
            // The microscope's data bar also prints the working distance ("WD 10.0 mm").
            if i > 0 && found[i - 1].2 == *line && found[i - 1].0.to_uppercase().ends_with("WD") {
                continue;
            }
            let one = parse_ocr_length(t).map(|l| (l, t.clone(), *b));
            let two = found.get(i + 1).filter(|n| n.2 == *line).and_then(|n| {
                let t2 = format!("{t} {}", n.0);
                parse_ocr_length(&t2).map(|l| (l, t2, [b[0].min(n.1[0]), b[1].min(n.1[1]), b[2].max(n.1[2]), b[3].max(n.1[3])]))
            });
            // "Distance, 1 mm from the vein" is the title of an axis: a word follows at once.
            let after = found.get(i + if one.is_some() { 1 } else { 2 }).filter(|n| n.2 == *line);
            if let Some(((value, unit), text, b)) = one.or(two) {
                if after.is_some_and(|n| n.0.len() >= 3 && n.0.chars().all(|c| c.is_ascii_lowercase()) && n.1[0] - b[2] < b[3] - b[1]) {
                    continue;
                }
                out.0.push(Label { value, unit, text, bbox: place(&b), from_image: true, zoom });
            }
        }
    }
    out
}

/// Blanks the dark shapes that run off the edge of a crop: a bright crack or the white page beside
/// a label has the label's colour, but a label lies inside the crop whole.
fn clear_border(px: &mut [u8], w: usize, h: usize) {
    let edge = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1]));
    let mut todo: Vec<usize> = edge.collect();
    while let Some(i) = todo.pop() {
        // (The faint rim of a shape goes with it.)
        if px[i] >= 200 {
            continue;
        }
        px[i] = 255;
        let (x, y) = (i % w, i / w);
        todo.extend([(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)].into_iter().flatten());
    }
}

/// Each pixel becomes the darkest within `r` pixels (a min filter): thickens dark text.
fn darkest_around(px: &[u8], w: u32, h: u32, r: u32) -> Vec<u8> {
    let (w, h, r) = (w as usize, h as usize, r as usize);
    // Rows, then columns (the filter is separable).
    let mut rows = vec![0u8; px.len()];
    for y in 0..h {
        for x in 0..w {
            rows[y * w + x] = (x.saturating_sub(r)..(x + r + 1).min(w)).map(|i| px[y * w + i]).min().unwrap_or(255);
        }
    }
    let mut out = vec![0u8; px.len()];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = (y.saturating_sub(r)..(y + r + 1).min(h)).map(|j| rows[j * w + x]).min().unwrap_or(255);
        }
    }
    out
}

/// Words Tesseract finds in a gray image: text, box in pixels and a line key.
pub(crate) fn ocr_words(tesseract: &Path, gray: &[u8], w: u32, h: u32) -> Vec<(String, [f64; 4], (u32, u32, u32))> {
    let mut png = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png, w, h);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        let Ok(mut wr) = e.write_header() else { return vec![] };
        if wr.write_image_data(gray).is_err() {
            return vec![];
        }
    }
    let Ok(tsv) = crate::ocr::recognize_tsv(tesseract, &png) else { return vec![] };
    tsv.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 12 || f[0] != "5" || f[11].trim().is_empty() {
                return None;
            }
            let n = |i: usize| f[i].parse::<f64>().ok();
            let (x, y, ww, hh) = (n(6)?, n(7)?, n(8)?, n(9)?);
            let key = (f[2].parse().ok()?, f[3].parse().ok()?, f[4].parse().ok()?);
            Some((f[11].trim().to_string(), [x, y, x + ww, y + hh], key))
        })
        .collect()
}

/// A straight horizontal bar: row range and column range in pixels.
#[derive(Debug, Clone, Copy)]
struct Bar {
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
}

/// Thin horizontal bars of light or dark pixels inside `win` (pixels).
fn bars_in(img: &RenderedPage, win: [u32; 4], min_len: u32, max_thick: u32, max_len: u32) -> Vec<Bar> {
    strokes_in(img, win, min_len, max_thick, max_len, 90, 170)
}

/// [`bars_in`], where what is darker than `black` counts as dark, and lighter than `light` as light.
fn strokes_in(img: &RenderedPage, win: [u32; 4], min_len: u32, max_thick: u32, max_len: u32, black: u32, light: u32) -> Vec<Bar> {
    let lum = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10
    };
    // (Shorter ones are looked at too: the ground beside them is no bar.)
    let (least, min_len) = (min_len, min_len.min(12));
    let mut out = Vec::new();
    for dark in [true, false] {
        let on = |x: u32, y: u32| if dark { lum(x, y) < black } else { lum(x, y) > light };
        // Runs per row.
        let mut rows: Vec<Vec<(u32, u32)>> = Vec::new();
        for y in win[1]..win[3] {
            let mut runs = Vec::new();
            let mut x = win[0];
            while x < win[2] {
                if on(x, y) {
                    let s = x;
                    while x < win[2] && on(x, y) {
                        x += 1;
                    }
                    if x - s >= min_len && x - s <= max_len {
                        runs.push((s, x - 1));
                    }
                } else {
                    x += 1;
                }
            }
            rows.push(runs);
        }
        // Stack rows whose runs share both ends (±2 px: the first and last row can be frayed) into bars.
        let mut used: Vec<Vec<bool>> = rows.iter().map(|r| vec![false; r.len()]).collect();
        for r in 0..rows.len() {
            for k in 0..rows[r].len() {
                if used[r][k] {
                    continue;
                }
                let (a, b) = rows[r][k];
                let mut end = r;
                let mut runs = vec![(a, b)];
                while end + 1 < rows.len() {
                    let Some(j) = rows[end + 1].iter().position(|&(c, d)| c.abs_diff(a) <= 2 && d.abs_diff(b) <= 2) else { break };
                    used[end + 1][j] = true;
                    end += 1;
                    runs.push(rows[end][j]);
                }
                // The length is that of the middle row.
                let (a, b) = runs[runs.len() / 2];
                let thick = (end - r + 1) as u32;
                let len = b - a + 1;
                if thick <= max_thick && len >= 4 * thick {
                    let (y0, y1) = (win[1] + r as u32, win[1] + end as u32);
                    // Not the edge of a larger filled area: the rows just outside must not carry the same run.
                    // (One of the next two: the last row of a bar can be faint and broken.)
                    let open = |y: u32| (a..=b).filter(|&x| on(x, y)).count() < (len as usize) * 3 / 4;
                    // Nor a piece of a longer line: the frayed first or last row of a bar would give
                    // it a wrong length.
                    // (Not the blurred rows next to a thick bar, which run on into dark or light grains there;
                    // it can have rounded corners too.)
                    let rim = (thick / 2).clamp(2, 4);
                    let near = if thick >= 6 { rim } else { 1 };
                    let piece = [y0.checked_sub(near), y0.checked_sub(near + 1), Some(y1 + near), Some(y1 + near + 1)].into_iter().flatten().filter(|y| *y < img.height).any(|y| {
                        let mid = (a + b) / 2;
                        // (Joined to it: not the white page a few rows below.)
                        if !(y.min(y1)..=y.max(y0)).all(|y| on(mid, y)) {
                            return false;
                        }
                        let from = (0..=mid).rev().take_while(|x| on(*x, y)).last();
                        let to = (mid..img.width).take_while(|x| on(*x, y)).last();
                        from.zip(to).is_some_and(|(f, t)| f <= a + 1 && t + 1 >= b && t - f > b - a + 3)
                    });
                    // Nor the side of a box or the margin under a label in one: it turns the same way at both ends.
                    // (Farther than the short end strokes of a bracket-shaped bar.)
                    let turns = |step: i64| {
                        let upright = |x: u32| {
                            // (Thin lines are gray rather than black.)
                            let line = |k: &i64| {
                                let y = if step < 0 { y0 as i64 - k } else { y1 as i64 + k };
                                (0..img.height as i64).contains(&y) && if dark && thick <= 4 { lum(x, y as u32) < 150 } else { on(x, y as u32) }
                            };
                            (1..=40i64).filter(line).count() >= 34
                        };
                        // (A dark picture is not equally dark everywhere.)
                        let under = |x: u32| if dark { (1..=40i64).map(|k| if step < 0 { y0 as i64 - k } else { y1 as i64 + k }).filter(|y| (0..img.height as i64).contains(y) && lum(x, *y as u32) < 130).count() >= 30 } else { upright(x) };
                        // (Under the middle of the bar as well: that is the white page below a figure, or a dark picture around the box of a label.)
                        // (Longer than 80 points one end is enough: the white gap between two panels.)
                        let ends = [a, b].into_iter().filter(|&x| (x.saturating_sub(4)..=(x + 4).min(img.width - 1)).any(upright)).count();
                        (ends == 2 || ends == 1 && !dark && len as f32 > 80.0 * PX_PER_PT) && ![a + len / 3, a + len / 2, b - len / 3].into_iter().all(under)
                    };
                    let side = turns(-1) || turns(1);
                    if !piece && !side && (y0 < rim || (1..=rim).any(|k| open(y0 - k))) && (y1 + rim >= img.height || (1..=rim).any(|k| open(y1 + k))) {
                        // A white bar on light grey ground (or black on dark) ends where its own shade does.
                        let (mid, my) = ((a + b) / 2, (y0 + y1) / 2);
                        let ink = lum(mid, my);
                        let other = |x: u32| lum(x, my).abs_diff(ink) >= 35;
                        let ends = |x: &u32| (*x..*x + 4).all(other);
                        let (mut a, mut b) = (a, b);
                        if thick >= 4 {
                            b = (mid..b.saturating_sub(3)).find(ends).map_or(b, |x| x - 1);
                            a = (a + 3..=mid).rev().find(|x| (*x - 3..=*x).all(other)).map_or(a, |x| x + 1);
                        }
                        out.push((dark, Bar { x0: a, x1: b, y0, y1 }));
                    }
                }
            }
        }
    }
    // The ground around a bar is none: the light strip between a label and its dark bar, or
    // under the bar, when light is on both sides of that bar too (and the other way round).
    let strip = |(ink, b): &(bool, Bar)| {
        out.iter().any(|(other, o)| {
            let shared = (b.x1.min(o.x1) + 1).saturating_sub(b.x0.max(o.x0));
            let (y, len) = ((o.y0 + o.y1) / 2, (b.x1 - b.x0).min(o.x1 - o.x0));
            // (Nine pixels out as well: the end strokes of a bracket-shaped bar are thinner.)
            let flanked = |b: &Bar, y: u32, dark: bool| b.x0 >= 9 && b.x1 + 9 < img.width && [b.x0 - 4, b.x1 + 4, b.x0 - 9, b.x1 + 9].iter().all(|x| if dark { lum(*x, y) < 90 } else { lum(*x, y) > light });
            // (Both on the other's ground: the shorter one is the bar.)
            // (Or it lies in a box of the other ink with a margin of a few pixels all around.)
            let is = |x: u32, y: u32, dark: bool| if dark { lum(x, y) < 90 } else { lum(x, y) > light };
            let (mid, my) = ((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
            let boxed = || b.x0 >= 3 && b.x1 + 3 < img.width && b.y0 >= 3 && b.y1 + 3 < img.height && [(b.x0 - 3, my), (b.x1 + 3, my), (mid, b.y0 - 3), (mid, b.y1 + 3)].iter().all(|p| is(p.0, p.1, *other));
            let bar = b.x1 - b.x0 < o.x1 - o.x0 && (flanked(b, my, *other) || boxed());
            ink != other && (o.y0 > b.y1 && o.y0 - b.y1 <= 12 || b.y0 > o.y1 && b.y0 - o.y1 <= 12) && shared * 10 >= len * 7 && flanked(o, y, *ink) && !bar
        })
    };
    out.iter().filter(|b| b.1.x1 - b.1.x0 + 1 >= least && !strip(b)).map(|b| b.1).collect()
}

/// The bars of a Zeiss data bar in a picture made smaller: a dim gray line with a short upright
/// stroke at each end, on black. It is neither light nor dark enough for [`strokes_in`].
fn dim_in(img: &RenderedPage, win: [u32; 4]) -> Vec<Bar> {
    let lum = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10
    };
    let (dim, black, out) = (45, 35, 5);
    let mut bars: Vec<Bar> = Vec::new();
    for y in win[1] + out..win[3].saturating_sub(out) {
        let mut x = win[0];
        while x < win[2] {
            if lum(x, y) < dim {
                x += 1;
                continue;
            }
            let a = x;
            while x < win[2] && lum(x, y) >= dim {
                x += 1;
            }
            let b = x - 1;
            let mid = (a + b) / 2;
            // The brightest row of the line only; a white one is found as a light stroke.
            if b - a < 30 || a < win[0] + 4 || b + 4 >= win[2] || lum(mid, y) > 170 || lum(mid, y) <= lum(mid, y - 1) || lum(mid, y) < lum(mid, y + 1) {
                continue;
            }
            let clear = |y: u32| (a + 8..b - 7).filter(|&x| lum(x, y) < black).count() * 10 >= (b - a - 15) as usize * 9;
            let stroke = |from: u32, to: u32| (from..=to).filter(|&x| lum(x, y - out) >= dim && lum(x, y + out) >= dim).max_by_key(|&x| lum(x, y - out));
            if let (true, true, true, Some(x0), Some(x1)) = (clear(y - out), clear(y + out), lum(a - 4, y) < black && lum(b + 4, y) < black, stroke(a, a + 7), stroke(b - 7, b)) {
                bars.push(Bar { x0: x0.saturating_sub(1), x1: x1 + 1, y0: y - 1, y1: y + 1 });
            }
        }
    }
    bars
}

/// The scales Hitachi microscopes write into an image: eleven small light dots in a row, equally
/// far apart, on the dark data bar. The label gives the length from the first to the last.
fn dotted_in(img: &RenderedPage, win: [u32; 4]) -> Vec<Bar> {
    let lum = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10
    };
    let on = |x: u32, y: u32| lum(x, y) > 120;
    // The light run around `x` in row `y` (or within a pixel or two of it), if it is a dot's.
    let dot = |x: f64, y: f64, wide: f64| -> Option<(f64, f64)> {
        let y = y.round();
        if y < win[1] as f64 || y >= win[3] as f64 {
            return None;
        }
        let x = [0.0, -1.0, 1.0, -2.0, 2.0].iter().map(|d| (x + d).round()).find(|x| *x >= win[0] as f64 && *x < win[2] as f64 && on(*x as u32, y as u32))? as u32;
        let a = (win[0]..=x).rev().take_while(|x| on(*x, y as u32)).last()?;
        let b = (x..win[2]).take_while(|x| on(*x, y as u32)).last()?;
        let w = (b - a + 1) as f64;
        (w <= wide).then_some(((a + b) as f64 / 2.0, w))
    };
    let mut rows: Vec<(f64, f64, u32, u32)> = Vec::new(); // (first dot, last dot, top, bottom)
    for y in win[1]..win[3] {
        let mut last: Option<(f64, f64)> = None;
        let mut x = win[0];
        while x < win[2] {
            if !on(x, y) {
                x += 1;
                continue;
            }
            let from = x;
            while x < win[2] && on(x, y) {
                x += 1;
            }
            let here = ((from + x - 1) as f64 / 2.0, (x - from) as f64);
            let Some(first) = last.replace(here).filter(|f| f.1 >= 2.0 && f.1 <= 14.0 && here.1 <= 14.0) else { continue };
            let step = here.0 - first.0;
            if !(6.0..=90.0).contains(&step) || first.1.max(here.1) > 0.5 * step {
                continue;
            }
            // Scans are tilted a little: up to six pixels over the row.
            for tilt in [0.0, -0.3, 0.3, -0.6, 0.6] {
                let wide = (0.5 * step).min(14.0);
                let mut at = vec![first.0, here.0];
                while at.len() < 12 {
                    let k = at.len() as f64;
                    // (The step is known better with every dot.)
                    let next = first.0 + (at[at.len() - 1] - first.0) / (k - 1.0) * k;
                    match dot(next, y as f64 + tilt * k, wide) {
                        Some((c, _)) => at.push(c),
                        None => break,
                    }
                }
                let d = (at[at.len() - 1] - first.0) / (at.len() - 1) as f64;
                let even = at.iter().enumerate().all(|(k, x)| (x - first.0 - d * k as f64).abs() <= 1.0 + 0.04 * d);
                // The last one or two are often cut off with the picture's edge, or run into the
                // white page there: ten steps are known from the others.
                let missing = 11 - at.len().min(11);
                let page = |x: f64| x + 1.0 >= win[2] as f64 || (0..12).all(|k| (x + k as f64) as u32 >= win[2] || lum((x + k as f64) as u32, (y as f64 + tilt * 10.0).round().max(0.0) as u32) > 235);
                let cut = || (1..=2).contains(&missing) && page(at[at.len() - 1] + 1.4 * d);
                // Eleven, no more: a dotted line in a drawing goes on. And nothing between them.
                let clear = || (0..at.len() - 1).all(|k| {
                    let (a, b) = ((at[k] + 0.35 * d) as u32, (at[k + 1] - 0.35 * d) as u32);
                    (a..=b).all(|x| !on(x, (y as f64 + tilt * k as f64).round() as u32))
                });
                if (at.len() == 11 || cut()) && even && dot(first.0 - d, y as f64 - tilt, wide).is_none() && clear() {
                    match rows.iter_mut().find(|r| (r.0 - first.0).abs() <= 3.0 && (r.1 - first.0 - 10.0 * d).abs() <= 4.0 && y - r.3 <= 3) {
                        Some(r) => r.3 = y,
                        None => rows.push((first.0, first.0 + 10.0 * d, y, y)),
                    }
                    break;
                }
            }
        }
    }
    rows.into_iter().filter(|r| r.3 > r.2).map(|(a, b, y0, y1)| Bar { x0: a.round() as u32, x1: (b.round() as u32).saturating_sub(1), y0, y1 }).collect()
}

/// The connected patches lighter than `least` inside `win`: their pixels (y * width + x, inside
/// `win`; none kept of patches over 40 pixels wide or high) and box.
fn light_patches(img: &RenderedPage, win: [u32; 4], least: u32) -> Vec<(Vec<usize>, [usize; 4])> {
    let (w, h) = (win[2].saturating_sub(win[0]) as usize, win[3].saturating_sub(win[1]) as usize);
    let light = |x: usize, y: usize| {
        let i = ((y + win[1] as usize) * img.width as usize + x + win[0] as usize) * 4;
        img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32 > least * 10
    };
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    for start in 0..w * h {
        if seen[start] || !light(start % w, start / w) {
            continue;
        }
        seen[start] = true;
        let mut patch = vec![start];
        let mut b = [start % w, start / w, start % w, start / w];
        let mut at = 0;
        while at < patch.len() {
            let (x, y) = (patch[at] % w, patch[at] / w);
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                if nx < w && ny < h && !seen[ny * w + nx] && light(nx, ny) {
                    seen[ny * w + nx] = true;
                    patch.push(ny * w + nx);
                }
            }
            at += 1;
        }
        if b[2] - b[0] < 40 && b[3] - b[1] < 40 {
            out.push((patch, b));
        }
    }
    out
}

/// The label under eleven squares ([`squares_in`]), which ends below the last one. It lies on the
/// micrograph as they do, so only patches of the size of a letter are kept, at four levels of light.
fn label_of_squares(img: &RenderedPage, b: &Bar, dot: f64, tesseract: &Path) -> Vec<Label> {
    let at = |v: f64, most: u32| v.max(0.0).min(most as f64) as u32;
    let win = [at(b.x1 as f64 - 16.0 * dot, img.width), at(b.y0 as f64 + 1.7 * dot, img.height), at(b.x1 as f64 + 2.0 * dot, img.width), at(b.y0 as f64 + 7.0 * dot, img.height)];
    const ZOOM: usize = 3;
    const RIM: usize = 30;
    let (w, h) = (win[2].saturating_sub(win[0]) as usize, win[3].saturating_sub(win[1]) as usize);
    let (pw, ph) = (w * ZOOM + 2 * RIM, h * ZOOM + 2 * RIM);
    let mut out = Vec::new();
    for least in [130, 145, 160, 180] {
        let mut px = vec![255u8; pw * ph];
        for (patch, [x0, y0, x1, y1]) in light_patches(img, win, least) {
            let (lw, lh) = ((x1 - x0 + 1) as f64 / dot, (y1 - y0 + 1) as f64 / dot);
            if !(1.1..=3.0).contains(&lh) || lw > 4.5 {
                continue;
            }
            for p in patch {
                for k in 0..ZOOM * ZOOM {
                    px[(RIM + p / w * ZOOM + k / ZOOM) * pw + RIM + p % w * ZOOM + k % ZOOM] = 0;
                }
            }
        }
        let place = |v: f64, from: u32| (v - RIM as f64) / ZOOM as f64 + from as f64;
        for (text, r, _) in ocr_words(tesseract, &px, pw as u32, ph as u32) {
            // (No unit of a microscope has an "o": it is a zero.)
            let text = text.replace(['O', 'o'], "0");
            if let Some((value, unit)) = parse_ocr_length(&text) {
                out.push(Label { value, unit, text, bbox: [place(r[0], win[0]), place(r[1], win[1]), place(r[2], win[0]), place(r[3], win[1])], from_image: true, zoom: ZOOM as u32 });
            }
        }
    }
    out
}

/// The same eleven dots written over the micrograph itself, without a data bar: small light
/// squares, mostly hollow, each with a dark outline that parts it from the light grains around.
/// With the width of a dot, its dimmer rim included.
fn squares_in(img: &RenderedPage, win: [u32; 4]) -> Vec<(Bar, f64)> {
    // Light patches of the size of a dot, nearly square.
    let h = win[3].saturating_sub(win[1]) as usize;
    let mut dots: Vec<[f64; 4]> = Vec::new(); // middle x, middle y, width, top
    for (_, [x0, y0, x1, y1]) in light_patches(img, win, 150) {
        let (dw, dh) = (x1 - x0 + 1, y1 - y0 + 1);
        if (3..=14).contains(&dw) && dw.abs_diff(dh) <= 2 {
            dots.push([(x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0, dw as f64, y0 as f64]);
        }
    }
    // Row by row, so that a dot's neighbours are looked for in a few rows only.
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); h + 1];
    for (i, d) in dots.iter().enumerate() {
        rows[d[1] as usize].push(i);
    }
    let near = |x: f64, y: f64, dw: f64| {
        let y = y as usize;
        (y.saturating_sub(1)..=(y + 1).min(h)).any(|r| rows[r].iter().any(|i| (dots[*i][0] - x).abs() <= 1.5 && (dots[*i][2] - dw).abs() <= 2.0))
    };
    let mut out: Vec<(Bar, f64)> = Vec::new();
    for a in &dots {
        let y = a[1] as usize;
        for b in (y.saturating_sub(1)..=(y + 1).min(h)).flat_map(|r| &rows[r]).map(|i| &dots[*i]) {
            let step = (b[0] - a[0]) / 10.0;
            if !(6.0..=90.0).contains(&step) || step < 1.8 * a[2] || (a[2] - b[2]).abs() > 2.0 {
                continue;
            }
            // Eleven, no more, of which one may have run into a light grain.
            let there = (1..10).filter(|k| near(a[0] + step * *k as f64, a[1], a[2])).count();
            if there < 8 || near(a[0] - step, a[1], a[2]) || near(b[0] + step, a[1], a[2]) {
                continue;
            }
            let (x0, x1) = (win[0] + a[0].round() as u32, win[0] + b[0].round() as u32);
            if !out.iter().any(|(o, _)| o.x0.abs_diff(x0) <= 3 && o.x1.abs_diff(x1) <= 3 && o.y0.abs_diff(win[1] + a[3] as u32) <= 3) {
                // (The top rim: the middle of a hollow dot is dark, and the bar's tone is the label's.)
                let top = win[1] + a[3] as u32;
                out.push((Bar { x0, x1: x1.saturating_sub(1), y0: top, y1: top + 1 }, a[2] + 2.0));
            }
        }
    }
    out
}

/// The bar that belongs to `label`: close to it, above, below or beside it.
fn bar_for(img: &RenderedPage, l: &Label, region: [f64; 4], text_boxes: &[[f64; 4]]) -> Option<Bar> {
    let h = (l.bbox[3] - l.bbox[1]).max(6.0);
    let lw = (l.bbox[2] - l.bbox[0]).max(h);
    let clip = |v: f64, lo: f64, hi: f64| v.max(lo).min(hi) as u32;
    let win = [
        clip(l.bbox[0] - 8.0 * lw, region[0], region[2]),
        clip(l.bbox[1] - 4.0 * h, region[1], region[3]),
        clip(l.bbox[2] + 8.0 * lw, region[0], region[2]),
        clip(l.bbox[3] + 4.0 * h, region[1], region[3]),
    ];
    if win[2] <= win[0] || win[3] <= win[1] {
        return None;
    }
    let max_len = ((region[2] - region[0]) * 0.8) as u32;
    // A scale bar is at least about half as long as its label ("100 µm" over a 25 µm-wide stub is not one).
    // (A thick one at the middle of a long label, "50 micron", may be shorter.)
    let (cx, cy) = ((l.bbox[0] + l.bbox[2]) / 2.0, (l.bbox[1] + l.bbox[3]) / 2.0);
    let least_for = |f: f64| (0.8 * h).max(f * (l.bbox[2] - l.bbox[0])).max(8.0) as u32;
    let (least, thick) = (least_for(0.5), (1.2 * h).max(3.0) as u32);
    let mut bars = bars_in(img, win, least_for(0.3), thick, max_len);
    bars.retain(|b| b.x1 - b.x0 + 1 >= least || b.y1 - b.y0 >= 3 && ((b.x0 + b.x1) as f64 / 2.0 - cx).abs() < h);
    let lum = |x: u32, y: u32| {
        let i = ((y.min(img.height - 1) * img.width + x.min(img.width - 1)) * 4) as usize;
        (img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10
    };
    let good = |b: &Bar| !is_edge(img, b) && !is_ground(img, &l.bbox, b);
    if !l.from_image || !bars.iter().any(good) {
        // A gray bar on white, over or under a label of the page's text or in the white box of a picture's label.
        let off = if l.from_image { 4 } else { 6 };
        // (One place may lie under the tail of a "µ".)
        let on_white = |b: &Bar| (0..=4).map(|k| b.x0 + (b.x1 - b.x0) * k / 4).filter(|x| lum(*x, b.y0.saturating_sub(off)) > 225 && lum(*x, b.y1 + off) > 225).count() >= 4;
        let gray: Vec<Bar> = strokes_in(img, win, least, thick, max_len, 180, 170).into_iter().filter(|b| on_white(b) && !bars.iter().any(|o| o.y0 <= b.y1 + 1 && o.y1 + 1 >= b.y0 && o.x0 <= b.x1 && o.x1 >= b.x0)).collect();
        bars.extend(gray);
    }
    if !l.from_image {
        // A bar with its label set into it: "———— 100 m ————".
        let beside = |b: &&Bar| b.y0 as f64 <= cy + 0.3 * h && b.y1 as f64 >= cy - 0.3 * h;
        let left = bars.iter().filter(beside).find(|b| (b.x1 as f64) < l.bbox[0] + 2.0 && l.bbox[0] - (b.x1 as f64) < h);
        let right = bars.iter().filter(beside).find(|b| b.x0 as f64 > l.bbox[2] - 2.0 && b.x0 as f64 - l.bbox[2] < h);
        if let Some((a, b)) = left.zip(right).filter(|(a, b)| a.y0.abs_diff(b.y0) <= 1 && a.y1.abs_diff(b.y1) <= 1) {
            // (To its ends, also past the part of the page looked at.)
            let (y, ink) = ((a.y0 + a.y1) / 2, lum((a.x0 + a.x1) / 2, (a.y0 + a.y1) / 2));
            let on = |x: &u32| lum(*x, y).abs_diff(ink) < 60;
            return Some(Bar { x0: (0..=a.x0).rev().take_while(on).last()?, x1: (b.x1..img.width).take_while(on).last()?, ..*a });
        }
    }
    // A bar right under or over its label in a picture touches the boxes of the label's own letters.
    let in_picture = region[2] - region[0] < img.width as f64 - 1.0 || region[3] - region[1] < img.height as f64 - 1.0;
    let touches = |b: &Bar, t: &[f64; 4]| {
        let own = in_picture && t[0] >= l.bbox[0] - 0.5 && t[2] <= l.bbox[2] + 0.5 && t[1] >= l.bbox[1] - 0.5 && t[3] <= l.bbox[3] + 0.5;
        own && (b.y0 as f64 > l.bbox[3] - 0.3 * h || (b.y1 as f64) < l.bbox[1] + 0.2 * h) && (b.x1 - b.x0) as f64 > 0.7 * lw && !is_ground(img, &l.bbox, b)
    };
    // The line of a fraction in the text, "s" over "0.5 µm", or the rule of a table under a cell.
    let rule = |b: &Bar| {
        let (y0, y1) = (b.y0 as f64, b.y1 as f64);
        !l.from_image && !in_picture && ((b.x1 - b.x0) as f64 > 8.0 * lw || text_boxes.iter().any(|t| t[0] < b.x1 as f64 && t[2] > b.x0 as f64 && if y0 < cy { t[3] <= y0 + 0.2 * h && y0 - t[3] < 0.4 * h } else { t[1] >= y1 - 0.2 * h && t[1] - y1 < 0.4 * h }))
    };
    let best = |bars: Vec<Bar>| {
        bars.into_iter()
        // (A bar may lie inside the box read around its label; the ground of the letters may too.)
        .filter(|b| !is_edge(img, b) && (l.from_image || !is_frame(img, b)) && (!l.from_image || !is_ground(img, &l.bbox, b)))
        // Not a dash, underline or rule inside a line of text.
        .filter(|b| !text_boxes.iter().any(|t| (b.x0 as f64) < t[2] && (b.x1 as f64) > t[0] && (b.y0 as f64) < t[3] && (b.y1 as f64) > t[1] && !touches(b, t)) && !rule(b))
        .min_by(|a, b| {
            let d = |b: &Bar| {
                let (bx, by) = ((b.x0 + b.x1) as f64 / 2.0, (b.y0 + b.y1) as f64 / 2.0);
                // A microscope's data bar: a thick bar on the label's own line, a little to its side.
                if b.y1 - b.y0 >= 3 && b.y0 as f64 <= cy && b.y1 as f64 >= cy {
                    return (l.bbox[0] - b.x1 as f64).max(b.x0 as f64 - l.bbox[2]).max(0.0) + 2.0 * (cy - by).abs();
                }
                // Horizontal distance counts from the bar's nearer end when the label is beside it.
                let dx = if cx >= b.x0 as f64 && cx <= b.x1 as f64 { 0.0 } else { (cx - bx).abs().min((cx - b.x0 as f64).abs()).min((cx - b.x1 as f64).abs()) };
                dx + 2.0 * (cy - by).abs()
            };
            d(a).total_cmp(&d(b))
        })
    };
    let found = best(bars);
    if l.from_image || !in_picture || found.is_some_and(|b| sits_at(&l.bbox, &b)) {
        return found;
    }
    // On a ground nearly as light or as dark as the bar only its own white or black is looked for.
    let pure = strokes_in(img, win, least, thick, max_len, 45, 225);
    let Some(bar) = best(pure.clone()) else { return found };
    // The white outline of a bar: that ends at the middle of the outline.
    let twin = pure.iter().any(|o| o.x0.abs_diff(bar.x0) <= 1 && o.x1.abs_diff(bar.x1) <= 1 && (2..=16).contains(&o.y0.saturating_sub(bar.y1).max(bar.y0.saturating_sub(o.y1))));
    let rim = if twin && lum((bar.x0 + bar.x1) / 2, bar.y0) > 225 { (bar.y1 - bar.y0 + 1) / 2 } else { 0 };
    Some(Bar { x0: bar.x0 + rim, x1: bar.x1 - rim, ..bar })
}

/// Whether `b` is the edge of a picture or of a box rather than a bar: it does not stand out, darker
/// or lighter, from both what lies above it and what lies below it.
fn is_edge(img: &RenderedPage, b: &Bar) -> bool {
    let lum = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i] as i32 * 3 + img.rgba[i + 1] as i32 * 6 + img.rgba[i + 2] as i32) / 10
    };
    let stands_out = |x: &u32| {
        let ink = lum(*x, (b.y0 + b.y1) / 2);
        // (The rows next to a bar are blurred.)
        let side = |step: i64, sign: i32| {
            (2..=4i64).any(|k| {
                let y = if step < 0 { b.y0 as i64 - k } else { b.y1 as i64 + k };
                !(0..img.height as i64).contains(&y) || (lum(*x, y as u32) - ink) * sign >= 50
            })
        };
        [1, -1].iter().any(|s| side(-1, *s) && side(1, *s))
    };
    // (A third: every other piece of a checkered bar is white on white.)
    (b.x0..=b.x1).filter(stands_out).count() * 3 < (b.x1 - b.x0 + 1) as usize
}

/// Whether `b` is a side of the frame of a drawing or graph: a line runs up from it near both ends,
/// or down, as far as no end stroke of a bar does. (Its length would include the ticks at the corners.)
fn is_frame(img: &RenderedPage, b: &Bar) -> bool {
    let dark = |x: u32, y: i64| {
        let i = ((y as u32 * img.width + x) * 4) as usize;
        (img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10 < 150
    };
    let (len, tall) = (b.x1 - b.x0 + 1, 30 * PX_PER_PT as i64);
    // (A line, light beside it: a dark picture is dark there too.)
    let line = |x: u32, y: i64| dark(x, y) && [x.checked_sub(6), x.checked_add(6)].into_iter().flatten().any(|o| o < img.width && !dark(o, y));
    let runs = |x: u32, step: i64| {
        let y = |k: i64| if step < 0 { b.y0 as i64 - k } else { b.y1 as i64 + k };
        let (first, last) = (y(1).min(y(tall)), y(1).max(y(tall)));
        first >= 0 && last < img.height as i64 && (first..=last).all(|y| dark(x, y)) && (first..=last).filter(|y| line(x, *y)).count() as i64 * 10 >= tall * 8
    };
    let near = len / 20 + 1;
    [-1, 1].iter().any(|s| (b.x0..=b.x0 + near).any(|x| runs(x, *s)) && (b.x1 - near.min(b.x1)..=b.x1).any(|x| runs(x, *s)))
}

/// Whether `b`, a stroke in the label's box or just off it, is the ground between or under the letters
/// ("µm" with its tail) rather than a bar: its colour fills most of that box, that of letters does not.
fn is_ground(img: &RenderedPage, l: &[f64; 4], b: &Bar) -> bool {
    let near = 0.5 * (l[3] - l[1]);
    if b.y0 as f64 >= l[3] + near || b.y1 as f64 <= l[1] - near || b.x0 as f64 >= l[2] || b.x1 as f64 <= l[0] {
        return false;
    }
    let lum = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        ((img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10) as u8
    };
    let ink = lum((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
    let (xs, ys) = (l[0].max(0.0) as u32..(l[2].max(0.0) as u32).min(img.width), l[1].max(0.0) as u32..(l[3].max(0.0) as u32).min(img.height));
    let all = xs.len() * ys.len();
    ys.flat_map(|y| xs.clone().map(move |x| (x, y))).filter(|&(x, y)| lum(x, y).abs_diff(ink) < 70).count() * 2 > all
}

/// Whether a bar spanning `b` lies where a label would be put for it: the label beside it on the
/// same height, or over or under it. A line much longer than its label is the frame of a panel
/// unless the label stands at its middle, or at its right end ("0 - 1 - 2 km").
fn sits_at(l: &[f64; 4], b: &Bar) -> bool {
    let (x0, x1, y0, y1) = (b.x0 as f64, b.x1 as f64 + 1.0, b.y0 as f64, b.y1 as f64 + 1.0);
    if y0 < l[3] && y1 > l[1] {
        return true;
    }
    let (lw, len, mid) = (l[2] - l[0], x1 - x0, (l[0] + l[2]) / 2.0);
    let at_end = (mid - x1).abs() < 0.75 * lw;
    if len > 3.0 * lw {
        return at_end || (0.3..0.7).contains(&((mid - x0) / len));
    }
    at_end || l[2].min(x1) - l[0].max(x0) >= 0.5 * lw.min(len)
}

/// The whole of a checkered bar of which `b` is one field: black and white by turns, all equally long.
fn checkered(img: &RenderedPage, b: &Bar) -> Bar {
    let (y, len) = ((b.y0 + b.y1) / 2, b.x1 - b.x0 + 1);
    let lum = |x: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10
    };
    if b.y1 - b.y0 < 2 || lum((b.x0 + b.x1) / 2).abs_diff(128) < 60 {
        return *b;
    }
    let light = lum((b.x0 + b.x1) / 2) > 128;
    // From an end of the field on, as long as every next one is as long as this (and the ink changes).
    let far = |from: u32, step: i64| {
        let (mut end, mut fields) = (from as i64, 0u32);
        loop {
            let at = |k: i64| u32::try_from(end + step * k).ok().filter(|x| *x < img.width).map(|x| lum(x) > 128);
            let Some(ink) = at(3) else { break };
            let run = (3..=len as i64 * 6 / 5 + 8).take_while(|k| at(*k) == Some(ink)).last().unwrap_or(3);
            if (ink == light) == (fields % 2 == 1) && (run - len as i64).abs() <= (len as i64 / 10).max(2) {
                end += step * run;
                fields += 1;
            } else {
                break;
            }
        }
        (end as u32, fields)
    };
    let ((x0, left), (x1, right)) = (far(b.x0, -1), far(b.x1, 1));
    if left.max(right) >= 2 || light && left + right >= 2 { Bar { x0, x1, ..*b } } else { *b }
}

/// The whole of a bar with its label set into it, "|---- 20 µm ----|", of which `b` is one half.
fn both_halves(img: &RenderedPage, l: &[f64; 4], b: &Bar) -> Bar {
    let (h, len) = (l[3] - l[1], b.x1 - b.x0 + 1);
    let lum = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10
    };
    let y = (b.y0 + b.y1) / 2;
    let left = l[0] - b.x1 as f64;
    let right = b.x0 as f64 - l[2];
    let on_line = y as f64 > l[1] + 0.2 * h && (y as f64) < l[3] - 0.2 * h;
    if !on_line || !(-0.3 * h..1.5 * h).contains(&left.max(right)) {
        return *b;
    }
    let ink = lum((b.x0 + b.x1) / 2, y);
    // From the label's other side outwards.
    let (from, step) = if left > right { (l[2] - 0.3 * h, 1i64) } else { (l[0] + 0.3 * h, -1i64) };
    let on = |x: i64| u32::try_from(x).ok().filter(|x| *x < img.width).is_some_and(|x| (y.saturating_sub(1)..=(y + 1).min(img.height - 1)).any(|y| lum(x, y).abs_diff(ink) < 60));
    (0..(1.8 * h) as i64)
        .map(|k| from as i64 + step * k)
        .find_map(|x| {
            let run = (0..len as i64 * 2).take_while(|k| on(x + step * k)).count() as u32;
            // (As long and as thin as the first: beside a label may be another bright place, or the white page.)
            let thin = || [run / 4, run / 2, run * 3 / 4].iter().all(|k| [b.y0.saturating_sub(4), (b.y1 + 4).min(img.height - 1)].iter().all(|y| lum((x + step * *k as i64) as u32, *y).abs_diff(ink) >= 60));
            (run * 10 >= len * 8 && run * 10 <= len * 12 && thin()).then(|| (x + step * (run as i64 - 1)) as u32)
        })
        .map_or(*b, |end| Bar { x0: b.x0.min(end), x1: b.x1.max(end), ..*b })
}

/// Whether a label `l` belongs to the row of dots `d`: under or over its right half (the other
/// numbers of the data bar, "WD14.3mm", are farther left), or beside it on the same line.
fn at_dots(l: &[f64; 4], d: &Bar) -> bool {
    let (x0, x1, h) = (d.x0 as f64, d.x1 as f64, l[3] - l[1]);
    let mid = (l[0] + l[2]) / 2.0;
    mid > (x0 + x1) / 2.0 && l[0] < x1 + 3.0 * h || l[2] <= x0 && x0 - l[2] < 3.0 * h && (d.y0 as f64) < l[3] && d.y1 as f64 > l[1]
}

/// Whether `b` is only the dark picture seen as a thin strip along the white box around a label
/// and its bar `o`: that one is clearly thicker and longer.
fn beside_box(l: &[f64; 4], b: &Bar, o: &Bar) -> bool {
    let (tb, to) = (b.y1 - b.y0 + 1, o.y1 - o.y0 + 1);
    let out = |b: &Bar| (b.y0 as f64 - l[3]).max(l[1] - b.y1 as f64);
    let (lb, lo) = (b.x1 - b.x0, o.x1 - o.x0);
    tb <= 4 && (to >= 2 * tb && lo > lb || to > tb && lo >= 2 * lb) && out(b) > -0.25 * (l[3] - l[1]) && out(o) < 0.5 * (l[3] - l[1])
}

/// Of a light and a dark line that touch, whether `a` is the bar: that is in the colour of the
/// letters, which fill less of the label's box than their ground does.
/// (The dark strip between white letters and their white bar is no bar.)
fn in_label_ink(img: &RenderedPage, l: &[f64; 4], a: &Bar, b: &Bar) -> Option<bool> {
    let lum = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        ((img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10) as u8
    };
    let ink = |b: &Bar| lum((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
    let (ia, ib) = (ink(a), ink(b));
    let gap = b.y0.saturating_sub(a.y1).max(a.y0.saturating_sub(b.y1));
    if ia.abs_diff(ib) < 80 || gap > 6 || a.x0.max(b.x0) >= a.x1.min(b.x1) {
        return None;
    }
    // A bar has one tone from end to end, a piece of the picture under the letters mostly not.
    let uneven = |b: &Bar| {
        let (y, end) = ((b.y0 + b.y1) / 2, (b.x1 - b.x0) / 10);
        let tones = (b.x0 + end..=b.x1 - end).map(|x| lum(x, y));
        tones.clone().max().unwrap_or(0) - tones.min().unwrap_or(0)
    };
    let (ua, ub) = (uneven(a), uneven(b));
    if ua.min(ub) <= 12 && ua.max(ub) >= 30 {
        return Some(ua < ub);
    }
    let (xs, ys) = (l[0].max(0.0) as u32..(l[2].max(0.0) as u32).min(img.width), l[1].max(0.0) as u32..(l[3].max(0.0) as u32).min(img.height));
    // (The box may hold the bar itself.)
    let ys = ys.filter(|y| [a, b].iter().all(|k| y + 1 < k.y0 || *y > k.y1 + 1));
    let share = |i: u8, o: u8| ys.clone().flat_map(|y| xs.clone().map(move |x| (x, y))).filter(|&(x, y)| lum(x, y).abs_diff(i) < lum(x, y).abs_diff(o)).count();
    Some(share(ia, ib) < share(ib, ia))
}

/// Of two lines near the same label, whether `a` is rather its bar than `b`: the edge of the box
/// around a label and its bar, or of the panel, reaches past the bar at both ends; else the nearer.
fn rather(l: &[f64; 4], a: &Bar, b: &Bar) -> bool {
    // A scratch in the picture beside the label is no bar when there is a much thicker line.
    let thick = |b: &Bar| b.y1 - b.y0 + 1;
    let scratch = |b: &Bar, o: &Bar| thick(b) <= 2 && thick(o) >= 3 * thick(b) && !(l[0]..=l[2]).contains(&((b.x0 + b.x1) as f64 / 2.0));
    if scratch(a, b) || scratch(b, a) {
        return scratch(b, a);
    }
    let within = |a: &Bar, b: &Bar| a.x0 + 2 >= b.x0 && a.x1 <= b.x1 + 2;
    if within(a, b) != within(b, a) {
        return within(a, b);
    }
    let gap = |b: &Bar| (b.y0 as f64 - l[3]).max(l[1] - b.y1 as f64).max(0.0);
    gap(a) < gap(b)
}

/// Sorts `items` row by row, then from left to right; places less than `row` apart in height
/// from the first of a row are in that row.
fn reading_order<T>(items: &mut [T], at: impl Fn(&T) -> (f64, f64), row: f64) {
    items.sort_by(|a, b| at(a).1.total_cmp(&at(b).1));
    let mut rest = items;
    while !rest.is_empty() {
        let top = at(&rest[0]).1;
        let n = rest.iter().take_while(|i| at(i).1 - top < row).count();
        let (line, below) = rest.split_at_mut(n);
        line.sort_by(|a, b| at(a).0.total_cmp(&at(b).0));
        rest = below;
    }
}

/// Finds scale bars on `page`. Labels come from the page's text, and — when
/// `tesseract` is given — from text burned into the page's images.
// ponytail: horizontal bars only (vertical ones are rare).
pub fn find_scale_bars(doc: &Document, snapshot: &RenderSnapshot, page: u32, tesseract: Option<&Path>) -> Result<Vec<ScaleBar>> {
    find_scale_bars_watched(doc, snapshot, page, tesseract, &std::sync::atomic::AtomicBool::new(false), &crate::library::Progress::default())
}

/// `find_scale_bars` for a caller that shows how far it is and can stop it: `progress` counts
/// the pictures read, and once `stop` is set no further picture is started (what was found
/// until then is still returned).
pub fn find_scale_bars_watched(doc: &Document, snapshot: &RenderSnapshot, page: u32, tesseract: Option<&Path>, stop: &std::sync::atomic::AtomicBool, progress: &crate::library::Progress) -> Result<Vec<ScaleBar>> {
    let img = snapshot.render_page(page, PX_PER_PT)?;
    let (w, h) = (img.width as f64, img.height as f64);
    let to_px = |x: f64, y: f64| crate::stamp::page_user_to_frac(doc, page, x, y).map(|(fx, fy)| (fx * w, fy * h)).unwrap_or((0.0, 0.0));
    let to_user = |px: f64, py: f64| crate::stamp::page_frac_to_user(doc, page, px / w, py / h);
    let mut pictures = crate::text::page_images(doc, page)?;
    pictures.retain(|i| i.width >= 32);
    let regions: Vec<[f64; 4]> = crate::text::picture_areas(&pictures)
        .iter()
        .map(|i| {
            let (a, b) = (to_px(i[0], i[1]), to_px(i[2], i[3]));
            [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
        })
        .filter(|r| r[2] - r[0] > 40.0 && r[3] - r[1] > 40.0)
        .collect();
    let text_boxes: Vec<[f64; 4]> = crate::text::page_glyphs(doc, page)
        .unwrap_or_default()
        .iter()
        .filter(|g| !g.text.trim().is_empty())
        .map(|g| {
            let (a, c) = (to_px(g.bbox[0], g.bbox[3]), to_px(g.bbox[2], g.bbox[1]));
            [a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)]
        })
        .collect();
    let mut labels = text_labels(doc, page, &to_px);
    // A label from the page text stands apart: no other text on its line within one label height.
    labels.retain(|l| {
        let h = l.bbox[3] - l.bbox[1];
        let zone = [l.bbox[0] - h, l.bbox[1] + 0.2 * h, l.bbox[2] + h, l.bbox[3] - 0.2 * h];
        !text_boxes.iter().any(|t| {
            let inside_label = t[0] >= l.bbox[0] - 0.5 && t[2] <= l.bbox[2] + 0.5;
            !inside_label && t[0] < zone[2] && t[2] > zone[0] && t[1] < zone[3] && t[3] > zone[1]
        })
    });
    let mut words: Vec<[f64; 4]> = Vec::new();
    if let Some(t) = tesseract {
        for r in &regions {
            let (found, others) = ocr_area(&img, *r, t, 1, None, false, false);
            labels.extend(found.into_iter().map(|l| Label { zoom: 0, ..l }));
            words.extend(others);
        }
    }
    let whole = [0.0, 0.0, w, h];
    let region_of = |l: &Label| {
        let (cx, cy) = ((l.bbox[0] + l.bbox[2]) / 2.0, (l.bbox[1] + l.bbox[3]) / 2.0);
        regions.iter().find(|r| cx >= r[0] && cx <= r[2] && cy >= r[1] && cy <= r[3]).copied().unwrap_or(whole)
    };
    // Every (label, bar) reading; the same bar is usually read several times.
    let mut found: Vec<(Label, Bar)> = Vec::new();
    let add = |l: Label, b: Bar, found: &mut Vec<(Label, Bar)>| found.push((l, b));
    let same = |a: &Bar, b: &Bar| a.x0.abs_diff(b.x0) <= 2 && a.x1.abs_diff(b.x1) <= 2 && a.y0.abs_diff(b.y0) <= 3;
    for l in labels {
        // A label typeset on the picture's edge can have its bar drawn just outside the picture.
        let (r, pad) = (region_of(&l), if l.from_image { 0.0 } else { 2.0 * (l.bbox[3] - l.bbox[1]) });
        let r = [(r[0] - pad).max(0.0), (r[1] - pad).max(0.0), (r[2] + pad).min(w), (r[3] + pad).min(h)];
        if let Some(b) = bar_for(&img, &l, r, &text_boxes) {
            add(l, b, &mut found);
        }
    }
    // (Only pictures have labels worth this search: it is for data bars.)
    let mut squares: Vec<(Bar, f64)> = Vec::new();
    let dotted: Vec<([f64; 4], Bar)> = if tesseract.is_some() {
        regions
            .iter()
            .flat_map(|r| {
                let win = [r[0].max(0.0) as u32, r[1].max(0.0) as u32, (r[2] as u32).min(img.width), (r[3] as u32).min(img.height)];
                let mut bars = dotted_in(&img, win);
                let more: Vec<(Bar, f64)> = squares_in(&img, win).into_iter().filter(|(m, _)| !bars.iter().any(|b| b.x0.abs_diff(m.x0) <= 6 && b.y0.abs_diff(m.y0) <= 14)).collect();
                bars.extend(more.iter().map(|m| m.0));
                squares.extend(more);
                bars.into_iter().map(|b| (*r, b))
            })
            .collect()
    } else {
        vec![]
    };
    // (Kept apart: such a line is nearly as dark as the ground of its label.)
    let mut dim: Vec<Bar> = Vec::new();
    // Read a small, enlarged crop around each bar found through the whole image (whole
    // figures misread digits: "50" came out as "90") and around other bar-like strokes
    // whose label was not read at all. Only these enlarged readings give the value.
    if let Some(t) = tesseract {
        // Each crop is read on its own, so all crops of the page are collected first and read
        // on several threads (a figure page took a minute with one Tesseract run after another).
        let mut jobs: Vec<([f64; 4], Bar, Option<[f64; 4]>)> = Vec::new();
        jobs.extend(dotted.iter().map(|(r, b)| (*r, *b, None)));
        for r in &regions {
            let win = [r[0].max(0.0) as u32, r[1].max(0.0) as u32, (r[2] as u32).min(img.width), (r[3] as u32).min(img.height)];
            let known = |b: &Bar| found.iter().any(|(_, o)| o.x0.abs_diff(b.x0) <= 6 && o.y0.abs_diff(b.y0) <= 6);
            for b in dim_in(&img, win).into_iter().filter(|b| !known(b)) {
                dim.push(b);
                jobs.push((*r, b, None));
            }
        }
        for r in &regions {
            let win = [r[0].max(0.0) as u32, r[1].max(0.0) as u32, (r[2] as u32).min(img.width), (r[3] as u32).min(img.height)];
            // (On the scan of a whole page of text a longer stroke is the rule under a heading.)
            let text = words.iter().filter(|w| w[0] >= r[0] && w[2] <= r[2] && w[1] >= r[1] && w[3] <= r[3]).count() >= 150;
            let mut cands = bars_in(&img, win, 12, 24, ((r[2] - r[0]) * if text { 0.25 } else { 0.5 }) as u32);
            cands.retain(|b| !text_boxes.iter().any(|t| (b.x0 as f64) < t[2] && (b.x1 as f64) > t[0] && (b.y0 as f64) < t[3] && (b.y1 as f64) > t[1]));
            cands.retain(|b| !found.iter().any(|(_, o)| same(o, b)));
            // Nor a stroke of a letter, in a word that was read.
            cands.retain(|b| !words.iter().any(|w| b.x0 as f64 >= w[0] && b.x1 as f64 <= w[2] && b.y0 as f64 >= w[1] && b.y1 as f64 <= w[3]));
            // ponytail: at most 12 crops per image (each is two Tesseract runs), and 8 more of thick strokes; figures with many line-like strokes may keep a bar unread.
            // Thick strokes first: the thin ones are mostly scratches.
            cands.sort_by_key(|b| std::cmp::Reverse((b.y1 - b.y0 >= 3, b.x1 - b.x0)));
            // Bars located through the whole image come with their label's box: read just that spot.
            let mut located: Vec<(Bar, Option<[f64; 4]>)> = Vec::new();
            for (l, b) in &found {
                let inside = (b.x0 as f64) >= r[0] && (b.x1 as f64) <= r[2] && (b.y0 as f64) >= r[1] && (b.y1 as f64) <= r[3];
                if l.from_image && inside {
                    // Of several readings of a label, the widest: "2 mm" was the end of "0.2 mm".
                    match located.iter_mut().find(|(o, _)| same(o, b)) {
                        Some((_, Some(lb))) if l.bbox[0] <= lb[0] && l.bbox[2] >= lb[2] => *lb = l.bbox,
                        Some(_) => {}
                        None => located.push((*b, Some(l.bbox))),
                    }
                }
            }
            jobs.extend(located.into_iter().chain(cands.into_iter().map(|b| (b, None))).take(20).enumerate().filter(|(n, (b, l))| *n < 12 || l.is_some() || b.y1 - b.y0 >= 3).map(|(_, j)| j).map(|(b, l)| (*r, b, l)));
        }
        let read = |&(r, b, label): &([f64; 4], Bar, Option<[f64; 4]>)| -> Vec<(Label, Bar)> {
            if let Some((_, dot)) = squares.iter().find(|(s, _)| same(s, &b)) {
                let read = label_of_squares(&img, &b, *dot, t);
                if read.len() >= 2 {
                    return read.into_iter().map(|l| (l, b)).collect();
                }
            }
            // (A box that holds the bar too does not tell the label's height: a bar narrower than the
            // label cuts the letters off above or below it, else nothing is known.)
            let label = label.and_then(|lb: [f64; 4]| {
                let (y0, y1) = (b.y0 as f64, b.y1 as f64);
                if !(y0 >= lb[1] && y1 <= lb[3] && b.x0 as f64 >= lb[0] - 1.0 && b.x1 as f64 <= lb[2] + 1.0) {
                    return Some(lb);
                }
                let (above, below) = (y0 - lb[1], lb[3] - y1);
                let part = if below > above { [lb[0], y1 + 2.0, lb[2], lb[3]] } else { [lb[0], lb[1], lb[2], y0 - 2.0] };
                ((b.x1 - b.x0) as f64 * 1.5 < lb[2] - lb[0] && part[3] - part[1] >= 12.0 && above.min(below) * 2.0 < above.max(below)).then_some(part)
            });
            let mut found: Vec<(Label, Bar)> = Vec::new();
            {
                let crop = match label {
                    Some(lb) => {
                        let pad = 0.6 * (lb[3] - lb[1]);
                        [lb[0].min(b.x0 as f64) - pad, lb[1].min(b.y0 as f64) - pad, lb[2].max(b.x1 as f64) + pad, lb[3].max(b.y1 as f64) + pad]
                    }
                    None => {
                        // (A short bar as thick as this has a label much longer than itself.)
                        let thick = if b.y1 - b.y0 >= 6 { 12.0 * (b.y1 - b.y0) as f64 } else { 0.0 };
                        let pad = ((b.x1 - b.x0) as f64 * 0.6).max(30.0).max(thick.min(140.0));
                        // (A label of 12 points over a short bar.)
                        let tall = pad.max(12.0 * PX_PER_PT as f64);
                        [b.x0 as f64 - pad, b.y0 as f64 - tall, b.x1 as f64 + pad, b.y1 as f64 + tall]
                    }
                };
                // Only the image itself: the white page around it would read as ink.
                let mut crop = [crop[0].max(r[0]), crop[1].max(r[1]), crop[2].min(r[2]), crop[3].min(r[3])];
                // The bar's colour is the label's colour. Tesseract reads text about 40 px tall
                // best (enlarging large text turned "50" into "90"), so the label is scaled to
                // that and read twice (hard and smooth edges). The readings must agree.
                let mid = ((b.y0 + b.y1) / 2 * img.width + (b.x0 + b.x1) / 2) as usize * 4;
                let ink = ((img.rgba[mid] as u32 * 3 + img.rgba[mid + 1] as u32 * 6 + img.rgba[mid + 2] as u32) / 10) as u8;
                // Unknown label: a first reading at 1× tells its height.
                // Failing that, the strips below and above the bar alone, with thickened strokes: a
                // white micrograph over a white-on-black data bar reads as one block of "ink".
                let mut clear = false;
                let label = label.or_else(|| ocr_labels(&img, crop, t, 1, Some((ink, true)), false, false).first().map(|l| l.bbox)).or_else(|| {
                    let below = [crop[0], b.y0 as f64 - 1.0, crop[2], crop[3]];
                    let above = [crop[0], crop[1], crop[2], b.y1 as f64 + 1.0];
                    [below, above].into_iter().find_map(|half| {
                        let lb = ocr_labels(&img, half, t, 1, Some((ink, true)), true, false).first().map(|l| l.bbox)?;
                        crop = half;
                        Some(lb)
                    })
                    // ... or the crop as it is (see the data-bar note below).
                    .or_else(|| ocr_labels(&img, crop, t, 1, None, false, false).first().map(|l| l.bbox))
                    // ... or with a bright crack or the page beside the label blanked.
                    // (These two for strokes of a point or more: thin ones are mostly scratches, and reading takes time.)
                    .or_else(|| {
                        if b.y1 - b.y0 < 3 {
                            return None;
                        }
                        let lb = ocr_labels(&img, crop, t, 1, Some((ink, true)), false, true).first().map(|l| l.bbox)?;
                        clear = true;
                        Some(lb)
                    })
                    // ... or a label beside the bar, cut off by the crop: the bar's own strip, 40 points to each side.
                    .or_else(|| {
                        if b.y1 - b.y0 < 3 {
                            return None;
                        }
                        let (side, up) = (40.0 * PX_PER_PT as f64, 5.0 * PX_PER_PT as f64);
                        let strip = [(b.x0 as f64 - side).max(r[0]), (b.y0 as f64 - up).max(r[1]), (b.x1 as f64 + side).min(r[2]), (b.y1 as f64 + up).min(r[3])];
                        let lb = ocr_labels(&img, strip, t, 2, Some((ink, true)), false, false).first().map(|l| l.bbox)?;
                        let (mid, h) = ((b.y0 + b.y1) as f64 / 2.0, lb[3] - lb[1]);
                        if mid < lb[1] + 0.2 * h || mid > lb[3] - 0.2 * h {
                            return None;
                        }
                        crop = strip;
                        Some(lb)
                    })
                });
                let Some(lb) = label else { return found };
                let z = (40.0 / (lb[3] - lb[1]).max(1.0)).round().clamp(1.0, 4.0) as u32;
                let row_of_dots = dotted.iter().any(|(_, d)| same(d, &b));
                let near = |l: &Label, lh: f64| {
                    if row_of_dots && !at_dots(&l.bbox, &b) {
                        return false;
                    }
                    let gap_y = (l.bbox[1] - b.y1 as f64).max(b.y0 as f64 - l.bbox[3]).max(0.0);
                    let gap_x = (l.bbox[0] - b.x1 as f64).max(b.x0 as f64 - l.bbox[2]).max(0.0);
                    // (On the label's own line, as in a microscope's data bar, it may be farther.)
                    gap_y < 3.0 * lh && gap_x < if gap_y == 0.0 { 8.0 * lh } else { 3.0 * lh } && {
                        // (A short bar set at the middle of a long "50 micron".)
                        let middle = ((l.bbox[0] + l.bbox[2]) / 2.0 - (b.x0 + b.x1) as f64 / 2.0).abs() < lh;
                        // (Or a short thick one that starts where its label does.)
                        let flush = (l.bbox[0] - b.x0 as f64).abs() < 0.3 * lh && b.y1 - b.y0 >= 4;
                        (b.x1 - b.x0) as f64 >= if middle || flush { 0.3 } else { 0.5 } * (l.bbox[2] - l.bbox[0])
                    }
                };
                // Thickened strokes only when the plain readings did not agree twice (dot-matrix fonts).
                let before = found.len();
                let mut thin_reads = 0;
                for (zoom, smooth, thick) in [(z, false, false), (z, true, false), (z, false, true), (z, true, true)] {
                    if !thick {
                        thin_reads = found.len() - before;
                    } else if thin_reads >= 2 {
                        break;
                    }
                    // The crop was made around this bar: a label read in it belongs to it, when the
                    // label is within a few label heights of the bar.
                    for l in ocr_labels(&img, crop, t, zoom, Some((ink, smooth)), thick, clear) {
                        let lh = (l.bbox[3] - l.bbox[1]).max(6.0);
                        // A label running to the crop's edge may have lost a digit there: "0.2 mm" was
                        // read as "2 mm". (At the picture's own edge nothing is cut.)
                        let cut = |at: f64, edge: f64, end: f64| (at - edge).abs() < 0.2 * lh && (edge - end).abs() > 1.0;
                        if cut(l.bbox[0], crop[0], r[0]) || cut(l.bbox[2], crop[2], r[2]) {
                            continue;
                        }
                        if near(&l, lh) {
                            found.push((l, b));
                        }
                    }
                }
                // The "µm" of a label read alone ("1m") beside a reading of the whole label.
                let part = |a: &[f64; 4], b: &[f64; 4]| a[2] - a[0] < 0.6 * (b[2] - b[0]) && a[0] >= b[0] - 2.0 && a[2] <= b[2] + 8.0 && a[1] < b[3] && a[3] > b[1];
                let wide: Vec<[f64; 4]> = found.iter().map(|(l, _)| l.bbox).collect();
                found.retain(|(l, _)| !wide.iter().any(|b| part(&l.bbox, b)));
                // "6 mm" once beside "5 mm" three times: 6 is rare in scale bars.
                let six = |l: &Label| (l.value / 10f64.powf(l.value.log10().floor()) - 6.0).abs() < 1e-6;
                if found.iter().filter(|(l, _)| six(l)).count() * 3 < found.len() {
                    found.retain(|(l, _)| !six(l));
                }
                // A microscope's data bar (small light text in a dark strip) reads badly once
                // filtered by colour: "100 µm" came out as "100 cm", "10 µm" as "10 nm". When the
                // readings do not settle it, the label alone is read as it is, at two sizes, both
                // ways round. Three of those must agree, with each other and with the number read
                // before: this settles a unit, it never overrules a number.
                let same = |a: &Label, b: &Label| (a.value, &a.unit) == (b.value, &b.unit);
                let settled = found.len() >= 2 && found.iter().all(|(l, _)| same(l, &found[0].0));
                // (Or one reading saw a speck as a point: "1.00 µm" beside three times "100 µm".)
                let digits = |l: &Label| l.text.chars().filter(|c| c.is_ascii_digit()).collect::<String>();
                let most = found.iter().map(|(l, _)| l.value).max_by_key(|v| found.iter().filter(|(l, _)| l.value == *v).count());
                let point = found.len() >= 4 && found.iter().all(|(l, _)| digits(l) == digits(&found[0].0)) && found.iter().filter(|(l, _)| Some(l.value) != most).count() == 1;
                let number = if point { most } else { found.first().map(|(l, _)| l.value) };
                if !settled && (point || found.iter().all(|(l, _)| Some(l.value) == number)) {
                    let pad = 0.6 * (lb[3] - lb[1]);
                    let alone = [(lb[0] - pad).max(r[0]), (lb[1] - pad).max(r[1]), (lb[2] + pad).min(r[2]), (lb[3] + pad).min(r[3])];
                    let plain: Vec<Label> = [1, 2, 3].into_iter().flat_map(|zoom| ocr_labels(&img, alone, t, zoom, None, false, false)).collect();
                    // (Two are enough where they say the same as those before.)
                    let enough = plain.len() >= 3 || plain.len() == 2 && !found.is_empty() && found.iter().all(|(l, _)| same(l, &plain[0]));
                    if enough && plain.iter().all(|l| same(l, &plain[0]) && near(l, (l.bbox[3] - l.bbox[1]).max(6.0))) && number.is_none_or(|n| n == plain[0].value) {
                        found = plain.into_iter().map(|l| (l, b)).collect();
                    }
                }
            }
            found
        };
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 6).min(jobs.len().max(1));
        let next = std::sync::atomic::AtomicUsize::new(0);
        progress.total.store(jobs.len(), std::sync::atomic::Ordering::Relaxed);
        let done: std::sync::Mutex<Vec<Vec<(Label, Bar)>>> = std::sync::Mutex::new(jobs.iter().map(|_| Vec::new()).collect());
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(job) = jobs.get(i).filter(|_| !stop.load(std::sync::atomic::Ordering::Relaxed)) else { break };
                    let v = read(job);
                    done.lock().unwrap()[i] = v;
                    progress.done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                });
            }
        });
        let mut done = done.into_inner().unwrap();
        // A label read for its row of squares: what was made of it for a stroke nearby does not count.
        let own: Vec<(usize, [f64; 4])> = (0..done.len()).filter(|i| done[*i].len() >= 2 && squares.iter().any(|(s, _)| same(s, &jobs[*i].1))).map(|i| (i, done[i][0].0.bbox)).collect();
        for (i, v) in done.iter_mut().enumerate() {
            v.retain(|(l, _)| {
                let (x, y) = ((l.bbox[0] + l.bbox[2]) / 2.0, (l.bbox[1] + l.bbox[3]) / 2.0);
                !own.iter().any(|(j, o)| i != *j && x > o[0] && x < o[2] && y > o[1] && y < o[3])
            });
        }
        found.extend(done.into_iter().flatten());
    }
    found.retain(|(l, _)| !l.from_image || l.zoom > 0);
    let ground = |l: &[f64; 4], b: &Bar| is_ground(&img, l, b) && !dim.iter().any(|d| same(d, b));
    // A label well read beside a stroke that is not its bar: its own is looked for.
    for (l, b) in &mut found {
        if l.from_image && (is_edge(&img, b) || ground(&l.bbox, b)) {
            *b = bar_for(&img, l, region_of(l), &text_boxes).unwrap_or(*b);
        }
    }
    for (l, b) in found.iter_mut().filter(|(l, b)| l.from_image && b.y1 - b.y0 < 4) {
        let r = region_of(l);
        let (lw, lh) = (l.bbox[2] - l.bbox[0], l.bbox[3] - l.bbox[1]);
        let at = |v: f64, k: usize| v.max(r[k]).min(r[k + 2]) as u32;
        let win = [at(l.bbox[0] - 3.0 * lw, 0), at(l.bbox[1] - lh, 1), at(l.bbox[2] + 3.0 * lw, 0), at(l.bbox[3] + lh, 1)];
        if let Some(o) = bars_in(&img, win, (0.5 * lw) as u32, lh as u32, (6.0 * lw) as u32).into_iter().find(|o| beside_box(&l.bbox, b, o) && sits_at(&l.bbox, o) && !is_edge(&img, o) && !is_ground(&img, &l.bbox, o)) {
            *b = o;
        }
    }
    // A label with a row of dots beside it belongs to the dots, not to the picture's edge above.
    for (l, b) in found.iter_mut().filter(|(l, _)| l.from_image) {
        let lh = l.bbox[3] - l.bbox[1];
        if let Some((_, d)) = dotted.iter().find(|(_, d)| (l.bbox[1] - d.y1 as f64).max(d.y0 as f64 - l.bbox[3]) < 3.0 * lh && at_dots(&l.bbox, d)) {
            *b = *d;
        }
    }
    for (_, b) in &mut found {
        *b = checkered(&img, b);
    }
    // "100 m" burned into a picture, on a page that speaks of µm or of microscopes, is "100 µm" with the µ lost.
    let page_text = crate::text::page_text(doc, page);
    let micro = ["µm", "μm", "micrograph", "microscop", "BSE", "SEM ", "TEM "].iter().any(|w| page_text.contains(w));
    // (Between the dots of a dotted scale there is only ground.)
    let dots = |b: &Bar| dotted.iter().any(|(_, d)| (d.x0, d.x1, d.y0) == (b.x0, b.x1, b.y0));
    found.retain(|(l, b)| if dots(b) { at_dots(&l.bbox, b) } else { sits_at(&l.bbox, b) && !is_edge(&img, b) && !(l.from_image && ground(&l.bbox, b)) } && !(l.from_image && l.unit == "m" && micro));
    // Many times as long as its label it is the axis of a graph ("4 cm⁻¹" over it) or the edge of a panel.
    // (A short label exactly at the middle, "2 µm" under a third of the picture, may have a longer one.)
    let middle = |l: &Label, b: &Bar| ((l.bbox[0] + l.bbox[2]) - (b.x0 + b.x1) as f64).abs() < 0.3 * (l.bbox[3] - l.bbox[1]) && b.y1 < l.bbox[3] as u32;
    found.retain(|(l, b)| !l.from_image || (b.x1 - b.x0) as f64 <= if middle(l, b) { 14.0 } else { 9.0 } * (l.bbox[2] - l.bbox[0]));
    // Under 6.5 points it is a stroke of a letter in small print.
    found.retain(|(l, b)| !l.from_image || (b.x1 - b.x0) as f32 >= 6.5 * PX_PER_PT);
    // Image readings at the same spot that disagree ("710 µm" here, "410 µm" there) cancel out.
    let overlap = |a: &[f64; 4], b: &[f64; 4]| {
        let ix = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
        let iy = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
        ix * iy > 0.3 * ((a[2] - a[0]) * (a[3] - a[1])).min((b[2] - b[0]) * (b[3] - b[1]))
    };
    // (But one reading made for another stroke beside it does not stand against four or more that agree.)
    let alone: Vec<bool> = found
        .iter()
        .map(|(l, b)| {
            let here: Vec<&(Label, Bar)> = found.iter().filter(|(m, _)| m.from_image && overlap(&l.bbox, &m.bbox)).collect();
            let others: Vec<_> = here.iter().filter(|(m, _)| (m.value, &m.unit) != (l.value, &l.unit)).collect();
            l.from_image && here.len() == others.len() + 1 && others.len() >= 4 && others.iter().filter(|(_, c)| !same(c, b)).count() >= 4 && others.iter().all(|(m, _)| (m.value, &m.unit) == (others[0].0.value, &others[0].0.unit))
        })
        .collect();
    let mut alone = alone.into_iter();
    found.retain(|_| !alone.next().unwrap_or(false));
    let conflicted: Vec<bool> = found
        .iter()
        .map(|(l, _)| l.from_image && found.iter().any(|(m, _)| m.from_image && overlap(&l.bbox, &m.bbox) && (m.value, &m.unit) != (l.value, &l.unit)))
        .collect();
    let found: Vec<(Label, Bar)> = found.into_iter().zip(conflicted).filter(|(_, c)| !c).map(|(f, _)| f).collect();
    // One answer per bar. The page's own text is exact; a label read from an image counts
    // only when two readings agree, since a misread digit would silently give a wrong scale.
    let mut chosen: Vec<(Label, Bar)> = Vec::new();
    let mut seen: Vec<Bar> = Vec::new();
    for (i, (_, b)) in found.iter().enumerate() {
        if seen.iter().any(|s| same(s, b)) {
            continue;
        }
        seen.push(*b);
        let group: Vec<usize> = (i..found.len()).filter(|&j| same(&found[j].1, b)).collect();
        let pick = group.iter().copied().find(|&j| !found[j].0.from_image).or_else(|| {
            let key = |j: usize| (found[j].0.value, found[j].0.unit.clone());
            let votes = |j: usize| group.iter().filter(|&&k| key(k) == key(j)).count();
            let first = *group.first()?;
            // Every reading must agree: one misread ("710 µm" next to "410 µm") rejects the bar.
            let least = if rare_value(found[first].0.value) { 4 } else { 2 };
            (votes(first) >= least && votes(first) == group.len()).then_some(first)
        });
        // A short stroke with two or more like it straight above or below is an axis tick
        // of a graph, not a scale bar. (Ticks are thin: panels in a column have equal bars too.)
        let tick = |b: &Bar| {
            let len = b.x1 - b.x0 + 1;
            let col = [b.x0.saturating_sub(2), 0, (b.x1 + 3).min(img.width), img.height];
            // (Nor when those have the same label.)
            let again = |l: &Label| found.iter().any(|(m, o)| (m.value, &m.unit) == (l.value, &l.unit) && o.x0.abs_diff(b.x0) <= 2 && o.x1.abs_diff(b.x1) <= 2 && o.y0.abs_diff(b.y0) as f64 > 2.0 * (l.bbox[3] - l.bbox[1]));
            b.y1 - b.y0 < 6 && !found.iter().any(|(l, o)| same(o, b) && again(l)) && bars_in(&img, col, len.saturating_sub(2).max(2), 4, len + 2).iter().filter(|o| o.x0.abs_diff(b.x0) <= 1 && o.x1.abs_diff(b.x1) <= 1 && o.y0.abs_diff(b.y0) > 3).count() >= 2
        };
        // A scale bar ends cleanly; a stroke that carries on past its ends is a curve of a graph.
        let continues = |b: &Bar| {
            let lum = |x: u32, y: u32| {
                let i = ((y * img.width + x) * 4) as usize;
                ((img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10) as i32
            };
            let ink = lum((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
            // Three pixels out (past the anti-aliased edge), within two rows (a curve slopes).
            let ys = b.y0.saturating_sub(2)..=(b.y1 + 2).min(img.height - 1);
            // Ink just past the end, but clear a few rows above and below: a thin line goes on.
            let on = |x: u32, y: u32| if ink < 128 { lum(x, y) < ink + 60 } else { lum(x, y) > ink - 45 };
            let clear = |x: u32| b.y0 >= 6 && b.y1 + 6 < img.height && !on(x, b.y0 - 6) && !on(x, b.y1 + 6);
            let past = |x: u32| ys.clone().any(|y| on(x, y)) && clear(x);
            // (The white strip between two pictures runs out into the white page.)
            let open = |x: u32| b.y1 - b.y0 >= 8 && ink > 240 && b.y0 >= 6 && b.y1 + 6 < img.height && [b.y0 - 6, (b.y0 + b.y1) / 2, b.y1 + 6].iter().all(|y| on(x, *y));
            b.x0 >= 3 && b.x1 + 3 < img.width && (past(b.x0 - 3) && past(b.x1 + 3) || open(b.x0 - 3) || open(b.x1 + 3))
        };
        let pick = pick.filter(|&j| dotted.iter().any(|(_, d)| same(d, &found[j].1)) || !(found[j].0.from_image && tick(&found[j].1) || continues(&found[j].1)));
        if let Some(j) = pick {
            // A label read from an image is shown as read correctly ("1Bprn" was 10 µm).
            let l = &found[j].0;
            let text = if l.from_image { format!("{} {}", l.value, l.unit) } else { l.text.clone() };
            // (The readings of a label differ in whether the bar's near ends are in its box.)
            let whole = group.iter().filter(|_| l.from_image).map(|&k| both_halves(&img, &found[k].0.bbox, &found[j].1)).max_by_key(|b| b.x1 - b.x0);
            chosen.push((Label { text, unit: found[j].0.unit.clone(), ..found[j].0 }, whole.unwrap_or(found[j].1)));
        }
    }
    // A label belongs to one bar.
    let rather = |l: &[f64; 4], a: &Bar, b: &Bar| in_label_ink(&img, l, a, b).unwrap_or_else(|| rather(l, a, b));
    let spare: Vec<bool> = chosen
        .iter()
        .enumerate()
        .map(|(i, (l, b))| chosen.iter().enumerate().any(|(j, (m, c))| i != j && (l.value, &l.unit) == (m.value, &m.unit) && overlap(&l.bbox, &m.bbox) && (rather(&l.bbox, c, b) || (!rather(&l.bbox, b, c) && j < i))))
        .collect();
    let mut spare = spare.into_iter();
    chosen.retain(|_| !spare.next().unwrap_or(false));
    // Listed as the panels are lettered, a b / c d, so a row of the list is easy to match to its panel.
    reading_order(&mut chosen, |(_, b)| (b.x0 as f64, b.y0 as f64), 20.0 * PX_PER_PT as f64);
    // The scale holds inside the picture the bar is on, not for other pictures of the page.
    let inside = |cx: f64, cy: f64| regions.iter().find(|r| cx >= r[0] && cx <= r[2] && cy >= r[1] && cy <= r[3]).copied();
    let whole: Vec<Option<[f64; 4]>> = chosen.iter().map(|(l, b)| inside((b.x0 + b.x1) as f64 / 2.0, (b.y0 + b.y1) as f64 / 2.0).or_else(|| inside((l.bbox[0] + l.bbox[2]) / 2.0, (l.bbox[1] + l.bbox[3]) / 2.0))).collect();
    // One image file can hold several panels at different magnifications (a figure assembled
    // before it was placed). Bars of different scale then share the picture between them:
    // a bar sits at the foot of its panel, so one above another are cut just under the upper
    // bar's label. Side by side, the panels' border is not known: each keeps only its own
    // side, as far as its bar, and a length drawn in between is not given a scale.
    let mut areas = whole.clone();
    let per_px = |(l, b): &(Label, Bar)| l.value / (b.x1 - b.x0 + 1) as f64;
    for i in 0..chosen.len() {
        for j in 0..chosen.len() {
            let ((li, bi), (lj, bj)) = (&chosen[i], &chosen[j]);
            let same_scale = li.unit == lj.unit && (per_px(&chosen[i]) / per_px(&chosen[j]) - 1.0).abs() < 0.03;
            if i == j || whole[i].is_none() || whole[i] != whole[j] || same_scale {
                continue;
            }
            let (dx, dy) = ((bj.x0 + bj.x1) as f64 / 2.0 - (bi.x0 + bi.x1) as f64 / 2.0, (bj.y0 + bj.y1) as f64 / 2.0 - (bi.y0 + bi.y1) as f64 / 2.0);
            let (hi, hj) = ((li.bbox[3] - li.bbox[1]).max(6.0), (lj.bbox[3] - lj.bbox[1]).max(6.0));
            if dy.abs() >= dx.abs() && dy > 0.0 {
                let cut = (bi.y1 as f64).max(li.bbox[3]) + hi;
                areas[i] = areas[i].map(|r| [r[0], r[1], r[2], r[3].min(cut)]);
                areas[j] = areas[j].map(|r| [r[0], r[1].max(cut), r[2], r[3]]);
            } else if dx.abs() > dy.abs() && dx > 0.0 {
                areas[i] = areas[i].map(|r| [r[0], r[1], r[2].min((bi.x1 as f64).max(li.bbox[2]) + hi), r[3]]);
                areas[j] = areas[j].map(|r| [r[0].max((bj.x0 as f64).min(lj.bbox[0]) - hj), r[1], r[2], r[3]]);
            }
        }
    }
    let mut out = Vec::new();
    for ((l, b), area) in chosen.into_iter().zip(areas) {
        let y = (b.y0 + b.y1) as f64 / 2.0 + 0.5;
        let (start, end) = (to_user(b.x0 as f64, y)?, to_user(b.x1 as f64 + 1.0, y)?);
        let length_pt = crate::measure::distance(start, end);
        let Some(mut scale) = Scale::from_bar(length_pt, l.value, &l.unit) else { continue };
        if let Some(r) = area {
            let (p, q) = (to_user(r[0], r[1])?, to_user(r[2], r[3])?);
            scale.within = Some([p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)]);
        }
        out.push(ScaleBar { label: l.text, value: l.value, unit: l.unit, start, end, length_pt, scale, from_image: l.from_image });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eleven_dots_are_a_scale() {
        let (w, h) = (600u32, 200u32);
        // A light picture over a dark data bar; dots 5 px wide, 30 px apart, tilted a little.
        let page = |dots: u32, wide: u32| {
            let mut rgba = vec![255u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let dot = (0..dots).any(|k| x.abs_diff(150 + 30 * k) <= 2 && y.abs_diff(150 - k * 3 / 10) <= 2);
                    let v = if x >= wide { 255 } else if y < 120 || dot { 230 } else { 20 };
                    rgba[((y * w + x) * 4) as usize..][..3].fill(v);
                }
            }
            RenderedPage { width: w, height: h, rgba, scale: PX_PER_PT }
        };
        let b = dotted_in(&page(11, w), [0, 0, w, h]);
        assert_eq!(b.len(), 1, "{b:?}");
        assert_eq!((b[0].x0, b[0].x1 + 1), (150, 450), "from the first dot to the last");
        assert!(dotted_in(&page(13, w), [0, 0, w, h]).is_empty(), "a dotted line is none");
        // The last dot cut off with the picture's edge.
        let b = dotted_in(&page(10, 440), [0, 0, w, h]);
        assert!(b.len() == 1 && b[0].x0 == 150 && (b[0].x1 + 1).abs_diff(450) <= 1, "{b:?}");
        assert!(dotted_in(&page(10, w), [0, 0, w, h]).is_empty(), "ten alone are none");
    }

    #[test]
    fn eleven_squares_on_a_micrograph_are_a_scale() {
        // Hollow light squares with a dark outline, over light and dark grains; one is lost in a grain.
        let (w, h) = (600u32, 200u32);
        let page = |dots: u32| {
            let mut rgba = vec![255u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let at = (0..dots).filter(|k| *k != 4).map(|k| x.abs_diff(150 + 30 * k).max(y.abs_diff(150))).min().unwrap();
                    let v = match at {
                        0 | 3 | 4 => 30,
                        1 | 2 => 240,
                        _ if (x / 40 + y / 25) % 2 == 0 => 220,
                        _ => 90,
                    };
                    rgba[((y * w + x) * 4) as usize..][..3].fill(v);
                }
            }
            RenderedPage { width: w, height: h, rgba, scale: PX_PER_PT }
        };
        let b = squares_in(&page(11), [0, 0, w, h]);
        assert_eq!(b.len(), 1, "{b:?}");
        assert_eq!((b[0].0.x0, b[0].0.x1 + 1), (150, 450));
        assert!(squares_in(&page(13), [0, 0, w, h]).is_empty(), "a dotted line is none");
    }

    #[test]
    fn bars_are_listed_in_the_order_of_the_panels() {
        // Panels a b / c d whose bars are not quite level.
        let mut v = vec![('c', 10.0, 300.0), ('b', 200.0, 98.0), ('d', 200.0, 296.0), ('a', 10.0, 100.0)];
        reading_order(&mut v, |p| (p.1, p.2), 20.0);
        assert_eq!(v.iter().map(|p| p.0).collect::<String>(), "abcd");
        reading_order(&mut [] as &mut [(char, f64, f64)], |p| (p.1, p.2), 20.0);
    }

    #[test]
    fn frames_are_not_bars() {
        let bar = |x0, x1, y| Bar { x0, x1, y0: y, y1: y + 2 };
        let label = [100.0, 50.0, 140.0, 62.0];
        assert!(sits_at(&label, &bar(90, 150, 66)) && sits_at(&label, &bar(100, 125, 66)), "under it");
        assert!(sits_at(&label, &bar(20, 220, 66)), "long, label at the middle");
        assert!(sits_at(&label, &bar(0, 118, 66)) && sits_at(&label, &bar(150, 190, 56)), "at its end; beside it");
        assert!(!sits_at(&label, &bar(60, 400, 66)) && !sits_at(&label, &bar(150, 240, 66)) && !sits_at(&label, &bar(139, 300, 66)), "frames");
        // The label's box reaches past the bar at both ends, and may be nearer.
        assert!(rather(&label, &bar(95, 145, 70), &bar(90, 150, 64)) && !rather(&label, &bar(90, 150, 64), &bar(95, 145, 70)));
        assert!(rather(&label, &bar(95, 145, 66), &bar(99, 150, 80)));
    }

    #[test]
    fn bars_have_their_whole_length_and_boxes_are_no_bars() {
        // A white page with dark blocks [x0, y0, x1, y1] (the ends are not part of them).
        let bars = |blocks: &[[u32; 4]]| {
            let (width, height) = (300u32, 160u32);
            let mut rgba = vec![255u8; (width * height * 4) as usize];
            for b in blocks {
                for y in b[1]..b[3] {
                    for x in b[0]..b[2] {
                        let i = ((y * width + x) * 4) as usize;
                        rgba[i..i + 3].fill(0);
                    }
                }
            }
            let mut found: Vec<(u32, u32)> = bars_in(&RenderedPage { width, height, rgba, scale: PX_PER_PT }, [0, 0, width, height], 12, 24, 280).iter().map(|b| (b.x0, b.x1)).collect();
            found.sort();
            found
        };
        // The last row of a bar is frayed: not a second, shorter bar.
        assert_eq!(bars(&[[40, 60, 140, 68], [70, 68, 140, 69]]), [(40, 139)]);
        // Both edge rows frayed, two pixels at an end: still one bar, as long as its middle.
        assert_eq!(bars(&[[40, 60, 140, 61], [40, 61, 142, 67], [40, 67, 140, 68]]), [(40, 141)]);
        // A thin box around a label and its bar: only the bar.
        assert_eq!(bars(&[[20, 30, 200, 31], [20, 100, 200, 101], [20, 30, 21, 101], [199, 30, 200, 101], [70, 80, 150, 83]]), [(70, 149)]);
        // End strokes, as on a bracket, do not make a box of it.
        assert_eq!(bars(&[[40, 80, 180, 83], [40, 66, 43, 83], [177, 66, 180, 83]]), [(40, 179)]);
    }

    #[test]
    fn a_thick_bar_ends_where_its_own_shade_does() {
        // White on light grey ground up to the picture's edge, a dark picture above and light grains touching it below.
        let (w, h) = (400u32, 200u32);
        let page = |bar: u8, ground: u8, grain: u8, far: u8| {
            let mut rgba = vec![far; (w * h * 4) as usize];
            for (y, x) in (90..130).flat_map(|y| (0..w).map(move |x| (y, x))) {
                let inside = (100..300).contains(&x);
                let v = match y {
                    100..=115 if inside => bar,
                    100..=115 if (300..330).contains(&x) => ground,
                    // The blurred row under it runs on into a grain.
                    116 if (60..300).contains(&x) => grain,
                    _ => continue,
                };
                rgba[((y * w + x) * 4) as usize..][..3].fill(v);
            }
            RenderedPage { width: w, height: h, rgba, scale: PX_PER_PT }
        };
        for img in [page(255, 195, 180, 120), page(20, 75, 85, 200)] {
            let b = bars_in(&img, [0, 0, w, h], 40, 24, 390);
            assert_eq!(b.iter().filter(|b| b.y1 > b.y0 + 5).map(|b| (b.x0, b.x1)).collect::<Vec<_>>(), [(100, 299)], "{b:?}");
        }
    }

    #[test]
    fn the_fields_of_a_checkered_bar_are_one_bar() {
        let (w, h) = (400u32, 40u32);
        // Black, white, black, ... from 100 on, each `field` long, with a thin frame.
        let page = |field: u32, n: u32| {
            let mut rgba = vec![255u8; (w * h * 4) as usize];
            for (y, x) in (15..25).flat_map(|y| (100..100 + field * n).map(move |x| (y, x))) {
                if (x - 100) / field % 2 == 0 || y == 15 || y == 24 || x == 99 + field * n {
                    rgba[((y * w + x) * 4) as usize..][..3].fill(20);
                }
            }
            RenderedPage { width: w, height: h, rgba, scale: PX_PER_PT }
        };
        let at = |x0, x1| Bar { x0, x1, y0: 16, y1: 23 };
        let ends = |b: Bar| (b.x0, b.x1);
        assert_eq!(ends(checkered(&page(40, 5), &at(180, 219))), (100, 299), "from the middle");
        assert_eq!(ends(checkered(&page(40, 5), &at(100, 139))), (100, 299), "from an end");
        assert!(ends(checkered(&page(40, 4), &at(100, 139))).1 >= 257, "a white field at the end, closed by the frame");
        assert_eq!(ends(checkered(&page(90, 1), &at(100, 189))), (100, 189), "a plain bar");
    }

    #[test]
    fn a_label_belongs_to_the_dots_over_it() {
        let dots = Bar { x0: 768, x1: 1158, y0: 2765, y1: 2770 };
        assert!(at_dots(&[1056.0, 2779.0, 1133.0, 2802.0], &dots), "it ends a little before the last dot");
        assert!(!at_dots(&[790.0, 2779.0, 860.0, 2802.0], &dots), "the working distance beside it");
        assert!(!at_dots(&[1700.0, 2760.0, 1770.0, 2785.0], &dots), "the label of the next panel");
    }

    #[test]
    fn a_bar_in_a_white_box_on_a_dark_picture() {
        // An SEM picture (gray 86) on a white page, a white box in it with the bar; the picture
        // goes on as a strip of 5 px under the box.
        let (width, height) = (300u32, 160u32);
        let mut rgba = vec![255u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let (pic, boxed) = (x < 280 && y < 120, (100..260).contains(&x) && (50..115).contains(&y));
                let v = if boxed && (120..240).contains(&x) && (56..62).contains(&y) { 26 } else if pic && !boxed { 86 } else { 255 };
                rgba[((y * width + x) * 4) as usize..][..3].fill(v);
            }
        }
        let page = RenderedPage { width, height, rgba, scale: PX_PER_PT };
        let found = bars_in(&page, [40, 20, 300, 160], 40, 40, 400);
        assert!(found.iter().any(|b| (b.x0, b.x1) == (120, 239)), "{found:?}");
        // Under the label: the strip gives way to the bar, a bar of its own does not.
        let label = [140.0, 70.0, 220.0, 112.0];
        let bar = |x0, x1, y0, y1| Bar { x0, x1, y0, y1 };
        let real = bar(120, 239, 56, 61);
        assert!(beside_box(&label, &bar(190, 250, 115, 117), &real), "the strip");
        let of = |x0, x1, y0, y1| is_edge(&page, &bar(x0, x1, y0, y1));
        assert!(!of(120, 239, 56, 61) && of(0, 90, 117, 119) && of(0, 90, 20, 22), "edges");
        assert!(!beside_box(&label, &real, &bar(190, 250, 115, 117)) && !beside_box(&label, &bar(120, 239, 115, 117), &bar(150, 200, 56, 61)), "a bar");
    }

    #[test]
    fn a_dim_line_between_two_strokes_is_a_bar() {
        // The black strip of a Zeiss picture made smaller: the line is gray 80, its end strokes 130.
        let (width, height) = (300u32, 60u32);
        let find = |line: u8, strokes: &[u32]| {
            let mut rgba = vec![255u8; (width * height * 4) as usize];
            for y in 0..height {
                for x in 0..width {
                    let v = match y {
                        0..=9 | 50.. => 255,
                        20..=40 if strokes.iter().any(|s| x.abs_diff(*s) <= 1) => 130,
                        30 if (100..=200).contains(&x) => line,
                        29 | 31 if (100..=200).contains(&x) => line / 4 * 3,
                        _ => 0,
                    };
                    rgba[((y * width + x) * 4) as usize..][..3].fill(v);
                }
            }
            dim_in(&RenderedPage { width, height, rgba, scale: PX_PER_PT }, [0, 0, width, height]).iter().map(|b| (b.x0, b.x1, b.y0, b.y1)).collect::<Vec<_>>()
        };
        let bar = find(80, &[100, 200]);
        assert!(matches!(bar[..], [(98..=100, 200..=202, 29, 31)]), "{bar:?}");
        assert!(find(80, &[]).is_empty(), "a line without end strokes");
        assert!(find(80, &[100]).is_empty(), "one end stroke");
        assert!(find(250, &[100, 200]).is_empty(), "a white line is found as any other bar");
    }

    #[test]
    fn the_side_of_a_drawing_is_no_bar() {
        // A line with one running up (or not) from each end, on a white page or a dark picture.
        let (width, height) = (300u32, 300u32);
        let page = |ground: u8, up: u32| {
            let mut rgba = vec![ground; (width * height * 4) as usize];
            for (x, y) in (50..250).flat_map(|x| [(x, 200), (x, 201)]).chain((200 - up..200).flat_map(|y| [(51, y), (52, y), (247, y), (248, y)])) {
                rgba[((y * width + x) * 4) as usize..][..3].fill(0);
            }
            RenderedPage { width, height, rgba, scale: PX_PER_PT }
        };
        let b = Bar { x0: 50, x1: 249, y0: 200, y1: 201 };
        let tall = 30 * PX_PER_PT as u32 + 10;
        assert!(is_frame(&page(255, tall), &b), "a frame");
        assert!(!is_frame(&page(255, 12), &b) && !is_frame(&page(255, 0), &b), "end strokes; a plain bar");
        assert!(!is_frame(&page(40, 0), &b), "a dark picture");
    }

    #[test]
    fn a_bar_has_the_colour_of_its_letters() {
        // White letters and a white bar on a dark ground: the dark strip between them is a "bar" too.
        let (w, h) = (200u32, 80u32);
        let mut rgba = vec![60u8; (w * h * 4) as usize];
        let mut fill = |x0: u32, x1: u32, y0: u32, y1: u32| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&[255; 4]);
                }
            }
        };
        for k in 0..6 {
            fill(42 + k * 18, 47 + k * 18, 20, 36);
        }
        fill(40, 160, 42, 50);
        let img = RenderedPage { width: w, height: h, rgba, scale: PX_PER_PT };
        let (label, strip, bar) = ([40.0, 18.0, 150.0, 37.0], Bar { x0: 90, x1: 158, y0: 38, y1: 41 }, Bar { x0: 40, x1: 159, y0: 42, y1: 49 });
        assert_eq!(in_label_ink(&img, &label, &bar, &strip), Some(true));
        assert_eq!(in_label_ink(&img, &label, &strip, &bar), Some(false));
        assert_eq!(in_label_ink(&img, &[40.0, 18.0, 160.0, 51.0], &bar, &strip), Some(true));
        assert_eq!(in_label_ink(&img, &label, &bar, &Bar { y0: 70, y1: 72, ..strip }), None);
    }

    #[test]
    fn the_ground_of_a_label_is_no_bar() {
        // Dark letters on white: a stroke of the letters' colour is a bar, one of the ground's is not.
        let (width, height) = (120u32, 60u32);
        let mut rgba = vec![255u8; (width * height * 4) as usize];
        for (x, y) in (10..40).step_by(4).flat_map(|x| (10..30).map(move |y| (x, y))).chain((10..60).flat_map(|x| (32..36).map(move |y| (x, y)))) {
            rgba[((y * width + x) * 4) as usize..][..3].fill(0);
        }
        let img = RenderedPage { width, height, rgba, scale: PX_PER_PT };
        let label = [10.0, 10.0, 60.0, 34.0];
        assert!(!is_ground(&img, &label, &Bar { x0: 10, x1: 59, y0: 32, y1: 35 }));
        assert!(is_ground(&img, &label, &Bar { x0: 41, x1: 70, y0: 26, y1: 30 }) && is_ground(&img, &label, &Bar { x0: 41, x1: 70, y0: 37, y1: 39 }), "in the box; just under it");
        assert!(!is_ground(&img, &label, &Bar { x0: 70, x1: 100, y0: 26, y1: 30 }), "beside the label");
        // What runs off the edge of a crop goes, a letter inside stays.
        let mut px = vec![255u8; 100];
        for i in [3, 13, 23, 45, 55] {
            px[i] = 0;
        }
        clear_border(&mut px, 10, 10);
        assert_eq!(px.iter().enumerate().filter(|(_, v)| **v == 0).map(|(i, _)| i).collect::<Vec<_>>(), [45, 55]);
    }

    #[test]
    fn ocr_misreadings_of_units() {
        assert!(parse_ocr_length(".2mm").is_none() && parse_ocr_length("0.2mm").is_some_and(|(v, u)| v == 0.2 && u == "mm"));
        assert_eq!(parse_ocr_length("50 pm"), Some((50.0, "µm".into())));
        assert_eq!(parse_ocr_length("5O um"), Some((50.0, "µm".into())));
        assert_eq!(parse_ocr_length("200nm"), Some((200.0, "nm".into())));
        assert_eq!(parse_ocr_length("1 mm"), Some((1.0, "mm".into())));
        assert_eq!(parse_ocr_length("$10 um"), Some((10.0, "µm".into())));
        assert_eq!(parse_ocr_length("Fig"), None);
        assert_eq!(parse_ocr_length("5A"), None);
        assert_eq!(parse_ocr_length("7100 um"), None);
        assert_eq!(parse_ocr_length("90 um"), None);
        assert_eq!(parse_ocr_length("350 um"), Some((350.0, "µm".into())));
        assert_eq!(parse_ocr_length("05 nm"), None, "\"25 nm\" misread");
        assert_eq!(parse_ocr_length("60 um"), Some((60.0, "µm".into())));
        assert_eq!(parse_ocr_length("250 um"), Some((250.0, "µm".into())));
        assert_eq!(parse_ocr_length("0.5 mm"), Some((0.5, "mm".into())));
        // Slashed zeros of microscope data bars.
        assert_eq!(parse_ocr_length("1Bum"), Some((10.0, "µm".into())));
        assert_eq!(parse_ocr_length("18pm"), Some((10.0, "µm".into())));
        assert_eq!(parse_ocr_length("1Bprn"), Some((10.0, "µm".into())));
        assert_eq!(parse_ocr_length("18.m"), Some((10.0, "µm".into())));
        assert_eq!(parse_ocr_length("10 m"), Some((10.0, "m".into())));
        assert_eq!(parse_ocr_length("188 um"), Some((100.0, "µm".into())));
        assert_eq!(parse_ocr_length("8 um"), None);
        // Concentrations, a label in a sentence, and the µ of microscopes' own fonts.
        for t in ["25μM", "50 µM", "20M", "5 nM", "10mM", "(120 cm)"] {
            assert_eq!(parse_ocr_length(t), None, "{t}");
        }
        for (t, v) in [("1 Mm", 1.0), ("100Nm", 100.0), ("100Pm", 100.0), ("1Pµm", 10.0)] {
            assert_eq!(parse_ocr_length(t), Some((v, "µm".into())), "{t}");
        }
        assert_eq!(parse_ocr_length("10 MM"), Some((10.0, "mm".into())));
    }

    #[test]
    fn a_bar_with_its_label_set_into_it_is_measured_whole() {
        // White on black: 20..60, the label at 65..95, 100..140, all with end ticks.
        let (width, height) = (160u32, 40u32);
        let white = |x: u32, y: u32| (y == 20 && ((20..60).contains(&x) || (100..140).contains(&x))) || (y >= 17 && y <= 23 && (x == 20 || x == 139)) || ((65..95).contains(&x) && (15..26).contains(&y) && x % 4 == 0);
        let rgba = (0..height).flat_map(|y| (0..width).flat_map(move |x| if white(x, y) { [255u8; 4] } else { [0, 0, 0, 255] })).collect();
        let img = RenderedPage { width, height, rgba, scale: PX_PER_PT };
        let label = [64.0, 14.0, 96.0, 27.0];
        for (x0, x1) in [(20, 59), (100, 139)] {
            let whole = both_halves(&img, &label, &Bar { x0, x1, y0: 20, y1: 20 });
            assert_eq!((whole.x0, whole.x1), (20, 139));
        }
        // A bar whose label has the white page at its other side is whole.
        let page = |x: u32, y: u32| if (100..140).contains(&x) { true } else { white(x, y) };
        let rgba = (0..height).flat_map(|y| (0..width).flat_map(move |x| if page(x, y) { [255u8; 4] } else { [0, 0, 0, 255] })).collect();
        let beside = both_halves(&RenderedPage { width, height, rgba, scale: PX_PER_PT }, &label, &Bar { x0: 20, x1: 59, y0: 20, y1: 20 });
        assert_eq!((beside.x0, beside.x1), (20, 59));
        // A bar beside or under its label stays as it is.
        let alone = both_halves(&img, &[64.0, 24.0, 96.0, 37.0], &Bar { x0: 20, x1: 59, y0: 20, y1: 20 });
        assert_eq!((alone.x0, alone.x1), (20, 59));
    }

    /// A vector figure: a dark rectangle "image" area, a label in the page text and a bar under it.
    #[test]
    fn finds_a_vector_scale_bar_under_its_label() {
        let mut doc = crate::pages::blank_document(400.0, 300.0);
        let pid = doc.get_pages()[&1];
        // Gray "micrograph" area, a 60 pt black bar at y = 80 from x = 100, label above it.
        let content = b"0.8 g 50 50 300 200 re f 0 g 100 78 60 4 re f BT /F1 10 Tf 112 88 Td (20 \xb5m) Tj ET 0 g 300 200 m 340 200 l S".to_vec();
        let c = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
        let font = doc.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let p = doc.get_dictionary_mut(pid).unwrap();
        p.set("Contents", c);
        p.set("Resources", lopdf::dictionary! { "Font" => lopdf::dictionary! { "F1" => font } });
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let found = find_scale_bars(&doc, &snap, 1, None).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        let s = &found[0];
        assert_eq!((s.value, s.unit.as_str(), s.from_image), (20.0, "µm", false));
        assert!((s.length_pt - 60.0).abs() < 0.6, "bar measured {} pt", s.length_pt);
        assert!((s.start.0 - 100.0).abs() < 0.6 && (s.start.1 - 80.0).abs() < 1.5, "{:?}", s.start);
        assert!((s.scale.units_per_pt - 20.0 / 60.0).abs() < 0.005);
    }

    /// Adds `content` (with Helvetica as /F1) to the first page.
    fn draw(doc: &mut Document, content: &[u8]) {
        let c = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content.to_vec()));
        let font = doc.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let pid = doc.get_pages()[&1];
        let p = doc.get_dictionary(pid).unwrap().clone();
        let mut res = crate::inspect::deref(doc, p.get(b"Resources").unwrap()).as_dict().unwrap().clone();
        res.set("Font", lopdf::dictionary! { "F1" => font });
        let mut parts = p.get(b"Contents").and_then(lopdf::Object::as_array).cloned().unwrap_or_else(|_| vec![p.get(b"Contents").unwrap().clone()]);
        parts.push(c.into());
        let p = doc.get_dictionary_mut(pid).unwrap();
        p.set("Resources", res);
        p.set("Contents", parts);
    }

    /// Depths at the lines of a plot, the line of a fraction and the rule of a table are no scale bars; the bar of a map is.
    #[test]
    fn depth_lines_fractions_and_rules_are_no_bars() {
        let mut doc = crate::pages::blank_document(400.0, 300.0);
        draw(&mut doc, b"80 207 60 1 re 80 167 60 1 re 80 127 60 1 re 300 250 40 2 re 300 60 34 0.7 re 40 277 320 0.7 re f BT /F1 10 Tf 160 280 Td (20 \xb5m) Tj -70 -70 Td (3.4 km) Tj 0 -40 Td (12.7 km) Tj 0 -40 Td (23.5 km) Tj 215 125 Td (10 km) Tj 7 -192 Td (s) Tj -10 -12 Td (0.5 \xb5m) Tj ET");
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let found = find_scale_bars(&doc, &snap, 1, None).unwrap();
        assert_eq!(found.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["10 km"], "{found:?}");
    }

    /// Three panels in a row, each with a bar tight under a label of the page's text.
    #[test]
    fn labels_of_panels_side_by_side_have_a_bar_each() {
        let mut doc = crate::pages::blank_document(400.0, 300.0);
        let png = RenderedPage { width: 60, height: 60, scale: 1.0, rgba: [90, 90, 90, 255].repeat(3600) }.to_png().unwrap();
        for i in 0..3 {
            let x = 0.05 + 0.3 * i as f64;
            crate::media::add_image(&mut doc, 1, (x, 0.3), (x + 0.28, 0.7), &png).unwrap();
        }
        let content = b"q 1 g 80 107 34 2 re 200 107 34 2 re 320 107 34 2 re f BT /F1 10 Tf 80 110 Td (100 \xb5m) Tj 120 0 Td (100 \xb5m) Tj 120 0 Td (100 \xb5m) Tj ET Q".to_vec();
        draw(&mut doc, &content);
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let found = find_scale_bars(&doc, &snap, 1, None).unwrap();
        assert_eq!(found.iter().map(|s| (s.value, s.start.0.round(), s.length_pt.round())).collect::<Vec<_>>(), [(100.0, 80.0, 34.0), (100.0, 200.0, 34.0), (100.0, 320.0, 34.0)], "{found:?}");
    }

    /// A micrograph-like picture with the label burned in (white on black, as SEM
    /// data bars are): found by OCR, with the bar's length right.
    #[test]
    fn reads_a_label_burned_into_an_image() {
        reads_a_label_burned_into_an_image_with(crate::ocr::built_in());
        if let Some(tess) = crate::ocr::find_tesseract() {
            reads_a_label_burned_into_an_image_with(tess);
        }
    }

    fn reads_a_label_burned_into_an_image_with(tess: std::path::PathBuf) {
        // Draw the "micrograph" as a page, then turn it into a picture.
        let mut art = crate::pages::blank_document(200.0, 100.0);
        let pid = art.get_pages()[&1];
        let content = b"0.45 g 0 0 200 100 re f 0 g 0 0 200 40 re f 1 g 110 14 60 5 re f BT /F1 14 Tf 1 g 118 24 Td (50 \xb5m) Tj ET".to_vec();
        let c = art.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
        let font = art.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let p = art.get_dictionary_mut(pid).unwrap();
        p.set("Contents", c);
        p.set("Resources", lopdf::dictionary! { "Font" => lopdf::dictionary! { "F1" => font } });
        let png = RenderSnapshot::from_document(&art).unwrap().render_page(1, 3.0).unwrap().to_png().unwrap();
        // Place it at the same size on a page: the bar is 60 pt long there too.
        let mut doc = crate::pages::blank_document(400.0, 300.0);
        crate::media::add_image(&mut doc, 1, (0.25, 1.0 / 3.0), (0.75, 2.0 / 3.0), &png).unwrap();
        assert!(crate::text::page_glyphs(&doc, 1).unwrap().is_empty(), "the label exists only as pixels");
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let found = find_scale_bars(&doc, &snap, 1, Some(&tess)).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        let s = &found[0];
        assert!(s.from_image && s.value == 50.0 && s.unit == "µm", "{s:?}");
        assert!((s.length_pt - 60.0).abs() < 1.0, "bar measured {} pt", s.length_pt);
        // The scale belongs to the picture (100..300 x 100..200 pt), not to the rest of the page.
        let r = s.scale.within.expect("the bar's picture");
        assert!((r[0] - 100.0).abs() < 1.0 && (r[2] - 300.0).abs() < 1.0 && (r[1] - 100.0).abs() < 1.0 && (r[3] - 200.0).abs() < 1.0, "{r:?}");
        assert!(s.scale.covers(&[(150.0, 150.0), (250.0, 180.0)]) && !s.scale.covers(&[(150.0, 150.0), (150.0, 250.0)]));
        // Without OCR the label cannot be read, so nothing is claimed.
        assert!(find_scale_bars(&doc, &snap, 1, None).unwrap().is_empty());
    }

    /// One image file with two panels at different magnifications, one above the other
    /// (a figure assembled before it was placed): each bar's scale holds in its own panel.
    #[test]
    fn two_panels_in_one_image_get_a_scale_each() {
        two_panels_in_one_image_get_a_scale_each_with(crate::ocr::built_in());
        if let Some(tess) = crate::ocr::find_tesseract() {
            two_panels_in_one_image_get_a_scale_each_with(tess);
        }
    }

    fn two_panels_in_one_image_get_a_scale_each_with(tess: std::path::PathBuf) {
        let mut art = crate::pages::blank_document(200.0, 200.0);
        let pid = art.get_pages()[&1];
        let panel = |y: i32, bar_x: i32, bar: i32| format!("0.45 g 0 {y} 200 100 re f 0 g 0 {y} 200 40 re f 1 g {bar_x} {} {bar} 5 re f BT /F1 14 Tf 1 g 118 {} Td (50 @m) Tj ET ", y + 14, y + 24);
        let content = format!("{}{}", panel(0, 110, 60), panel(100, 125, 45)).into_bytes().into_iter().map(|c| if c == b'@' { 0xb5 } else { c }).collect::<Vec<u8>>();
        let c = art.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
        let font = art.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let p = art.get_dictionary_mut(pid).unwrap();
        p.set("Contents", c);
        p.set("Resources", lopdf::dictionary! { "Font" => lopdf::dictionary! { "F1" => font } });
        let png = RenderSnapshot::from_document(&art).unwrap().render_page(1, 3.0).unwrap().to_png().unwrap();
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        crate::media::add_image(&mut doc, 1, (0.25, 0.25), (0.75, 0.75), &png).unwrap();
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let mut found = find_scale_bars(&doc, &snap, 1, Some(&tess)).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        found.sort_by(|a, b| a.length_pt.total_cmp(&b.length_pt));
        let (upper, lower) = (&found[0], &found[1]);
        assert!((upper.length_pt - 45.0).abs() < 1.0 && (lower.length_pt - 60.0).abs() < 1.0, "{found:?}");
        // The upper panel is y 200..300 on the page, the lower one 100..200.
        let (u, l) = (upper.scale.within.unwrap(), lower.scale.within.unwrap());
        assert!(u[1] > 190.0 && u[1] < 215.0 && (u[1] - l[3]).abs() < 0.01, "{u:?} {l:?}");
        assert!(upper.scale.covers(&[(150.0, 250.0), (250.0, 280.0)]) && !upper.scale.covers(&[(150.0, 150.0), (250.0, 150.0)]));
        assert!(lower.scale.covers(&[(150.0, 150.0), (250.0, 180.0)]) && !lower.scale.covers(&[(150.0, 250.0), (250.0, 250.0)]));
        // Stopped before it starts: no picture is read, and the count says so.
        use std::sync::atomic::Ordering::Relaxed;
        let (stop, progress) = (std::sync::atomic::AtomicBool::new(true), crate::library::Progress::default());
        assert!(find_scale_bars_watched(&doc, &snap, 1, Some(&tess), &stop, &progress).unwrap().is_empty());
        assert!(progress.total.load(Relaxed) > 0 && progress.done.load(Relaxed) == 0);
    }

    #[test]
    fn no_bar_no_result() {
        let mut doc = crate::pages::blank_document(300.0, 200.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.5, "Grains are 50 µm across", &crate::stamp::TextStyle::default()).unwrap();
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        assert!(find_scale_bars(&doc, &snap, 1, None).unwrap().is_empty());
    }
}
