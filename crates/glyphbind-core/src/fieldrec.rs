//! Form field recognition (Acrobat's Prepare Form auto-detect / "Run Form Field
//! Recognition"): finds fill-in lines, empty boxes and check boxes on flat forms and creates
//! fields there, named after the label beside or above each.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

use crate::error::Result;
use crate::forms::{add_field, list_fields, NewField};

/// A found field, in page fractions (top-left origin) of its page.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub page: u32,
    pub from: (f64, f64),
    pub to: (f64, f64),
    pub check_box: bool,
    /// Digit boxes: a comb field of this many characters (0 = an ordinary field).
    pub comb: u32,
    pub label: String,
}

/// A horizontal or vertical stroke in pixels: (start, end, position across, thickness).
#[derive(Debug, Clone, Copy)]
struct Seg {
    a: usize,
    b: usize,
    at: usize,
    thick: usize,
}

const SCALE: f32 = 2.0;

/// Runs of dark pixels at least `min` long, merged across neighbouring rows (≤ 4 px thick).
fn segments(dark: &dyn Fn(usize, usize) -> bool, rows: usize, cols: usize, min: usize) -> Vec<Seg> {
    let mut open: Vec<Seg> = Vec::new();
    let mut done = Vec::new();
    for r in 0..rows {
        let mut runs = Vec::new();
        let mut c = 0;
        while c < cols {
            if dark(r, c) {
                let s = c;
                while c < cols && dark(r, c) {
                    c += 1;
                }
                if c - s >= min {
                    runs.push((s, c));
                }
            } else {
                c += 1;
            }
        }
        let mut next = Vec::new();
        for (a, b) in runs {
            if let Some(i) = open.iter().position(|s| s.at + s.thick == r && (s.a as i64 - a as i64).abs() <= 3 && (s.b as i64 - b as i64).abs() <= 3) {
                let mut s = open.remove(i);
                s.thick += 1;
                s.a = s.a.min(a);
                s.b = s.b.max(b);
                next.push(s);
            } else {
                next.push(Seg { a, b, at: r, thick: 1 });
            }
        }
        done.append(&mut open);
        open = next;
    }
    done.append(&mut open);
    done.retain(|s| s.thick <= 4);
    done
}

/// Finds field places on one page.
pub fn detect(doc: &Document, snap: &crate::render::RenderSnapshot, page: u32) -> Result<Vec<Candidate>> {
    let img = snap.render_page(page, SCALE)?;
    let (w, h) = (img.width as usize, img.height as usize);
    let luma: Vec<u8> = img.rgba.as_chunks::<4>().0.iter().map(|p| {
        let a = p[3] as u32;
        // Transparent = white paper.
        let l = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
        ((l * a + 255 * (255 - a)) / 255) as u8
    }).collect();
    let dark = |x: usize, y: usize| luma[y * w + x] < 140;
    let pt = SCALE as usize; // pixels per point
    let mut hs = segments(&|r, c| dark(c, r), h, w, 6 * pt);
    let mut vs = segments(&|r, c| dark(r, c), w, h, 6 * pt);
    // Text on the page, in pixels, so fields never cover printed words.
    let glyphs = crate::text::page_glyphs(doc, page).unwrap_or_default();
    let to_px = |x: f64, y: f64| crate::stamp::page_user_to_frac(doc, page, x, y).map(|(fx, fy)| (fx * w as f64, fy * h as f64)).unwrap_or((0.0, 0.0));
    let boxes: Vec<([f64; 4], String, f64)> = glyphs
        .iter()
        .filter(|g| !g.text.trim().is_empty())
        .map(|g| {
            let (a, b) = (to_px(g.bbox[0], g.bbox[1]), to_px(g.bbox[2], g.bbox[3]));
            // Rotated text (side bars, stamps) gets a negative size: never part of a label.
            let size = g.size * SCALE as f64 * if g.dir.0 > 0.9 { 1.0 } else { -1.0 };
            ([a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)], g.text.clone(), size)
        })
        .collect();
    let has_text = |r: [f64; 4]| boxes.iter().any(|(b, t, _)| t != "_" && (b[0] + b[2]) / 2.0 > r[0] && (b[0] + b[2]) / 2.0 < r[2] && (b[1] + b[3]) / 2.0 > r[1] && (b[1] + b[3]) / 2.0 < r[3]);
    // The edge of a photo and the strokes in it are no form (but a scanned form is one picture).
    let photos: Vec<[f64; 4]> = crate::text::page_images(doc, page)
        .unwrap_or_default()
        .iter()
        .map(|i| (to_px(i.bbox[0], i.bbox[1]), to_px(i.bbox[2], i.bbox[3])))
        .map(|(a, b)| [a.0.min(b.0) - 4.0, a.1.min(b.1) - 4.0, a.0.max(b.0) + 4.0, a.1.max(b.1) + 4.0])
        .filter(|b| (b[2] - b[0]).min(b[3] - b[1]) > 40.0 * SCALE as f64 && (b[2] - b[0]) * (b[3] - b[1]) < 0.5 * (w * h) as f64)
        .collect();
    let on_photo = |x: usize, y: usize| photos.iter().any(|b| b[0] <= x as f64 && x as f64 <= b[2] && b[1] <= y as f64 && y as f64 <= b[3]);
    hs.retain(|s| !on_photo((s.a + s.b) / 2, s.at));
    vs.retain(|s| !on_photo(s.at, (s.a + s.b) / 2));
    // Mostly empty inside (ink from text or drawings below 2 %).
    let empty = |x0: usize, y0: usize, x1: usize, y1: usize| {
        if x1 <= x0 + 2 || y1 <= y0 + 2 {
            return false;
        }
        let mut ink = 0;
        for y in y0 + 2..y1 - 1 {
            for x in x0 + 2..x1 - 1 {
                ink += dark(x, y) as usize;
            }
        }
        (ink as f64) < 0.02 * ((x1 - x0 - 3) * (y1 - y0 - 3)) as f64
    };
    let vertical_at = |x: usize, y0: usize, y1: usize| vs.iter().any(|v| (v.at as i64 - x as i64).abs() <= 3 && v.a <= y0 + 3 && v.b + 3 >= y1);
    let mut used = vec![false; hs.len()];
    let mut out = Vec::new();
    let frac = |x: usize, y: usize| (x as f64 / w as f64, y as f64 / h as f64);
    // Cells: a stroke and the nearest stroke below it, split by the verticals between them.
    // An empty cell is a field (a check box when small and square); a cell with its label
    // printed at the top gets a field in the space under the label. Rows of small empty
    // cells side by side (digit boxes) become one comb field.
    let mut order: Vec<usize> = (0..hs.len()).collect();
    order.sort_by_key(|&i| (hs[i].at, hs[i].a));
    // Each stretch of a stroke pairs with the first stroke below it there.
    let mut cells: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (oi, &i) in order.iter().enumerate() {
        let t = hs[i];
        let mut free = vec![(t.a, t.b)];
        for &j in &order[oi + 1..] {
            let b = hs[j];
            if b.at <= t.at + t.thick {
                continue;
            }
            if b.at - (t.at + t.thick) > 120 * pt || free.is_empty() {
                break;
            }
            let mut rest = Vec::new();
            for (fa, fb) in free {
                let (x0, x1) = (fa.max(b.a), fb.min(b.b));
                if x1 < x0 + 6 * pt {
                    rest.push((fa, fb));
                    continue;
                }
                cells.push((i, j, x0, x1));
                if fa + 6 * pt < x0 {
                    rest.push((fa, x0));
                }
                if x1 + 6 * pt < fb {
                    rest.push((x1, fb));
                }
            }
            free = rest;
        }
    }
    for (i, j, x0, x1) in cells {
        let (t, b) = (hs[i], hs[j]);
        let gap = b.at - (t.at + t.thick);
        if gap < 5 * pt {
            continue;
        }
        let vcuts: Vec<usize> = vs.iter().filter(|v| v.at + 3 >= x0 && v.at <= x1 + 3 && v.a <= t.at + 3 && v.b + 3 >= b.at).map(|v| v.at.clamp(x0, x1)).collect();
        let real = |x: usize| vcuts.iter().any(|v| v.abs_diff(x) <= 4);
        let mut cuts = vcuts.clone();
        cuts.push(x0);
        cuts.push(x1);
        cuts.sort();
        cuts.dedup_by(|a, b| a.abs_diff(*b) <= 4);
        let (y0, y1) = (t.at + t.thick, b.at);
        let mut row: Vec<(usize, usize)> = Vec::new(); // empty narrow cells, for combs
        let flush = |row: &mut Vec<(usize, usize)>, out: &mut Vec<Candidate>, used_b: &mut bool| {
            if row.len() >= 2 {
                let (a, z) = (row[0].0, row[row.len() - 1].1);
                out.push(Candidate { page, from: frac(a, y0), to: frac(z, y1), check_box: false, label: String::new(), comb: row.len() as u32 });
                *used_b = true;
            } else if let Some(&(a, z)) = row.first() {
                let square = ((z - a) as f64 / (y1 - y0).max(1) as f64 - 1.0).abs() < 0.35 && z - a <= 20 * pt;
                out.push(Candidate { page, from: frac(a, y0), to: frac(z, y1), check_box: square, label: String::new(), comb: 0 });
                *used_b = true;
            }
            row.clear();
        };
        let mut made = false;
        for w2 in cuts.windows(2) {
            let (a, z) = (w2[0] + 2, w2[1].saturating_sub(2));
            if z < a + 5 * pt {
                continue;
            }
            let inside: Vec<&([f64; 4], String, f64)> = boxes.iter().filter(|(bx, _, _)| (bx[0] + bx[2]) / 2.0 > a as f64 && (bx[0] + bx[2]) / 2.0 < z as f64 && (bx[1] + bx[3]) / 2.0 > y0 as f64 && (bx[1] + bx[3]) / 2.0 < y1 as f64).collect();
            if inside.is_empty() && empty(a, y0, z, y1) {
                // Small boxes need real sides, or the space between two boxes would count.
                if z - a < 30 * pt && !(real(w2[0]) && real(w2[1])) {
                    flush(&mut row, &mut out, &mut made);
                    continue;
                }
                let narrow = z - a <= 24 * pt && (row.is_empty() || ((z - a) as i64 - (row[0].1 - row[0].0) as i64).abs() <= 4);
                if narrow {
                    row.push((a, z));
                    continue;
                }
                flush(&mut row, &mut out, &mut made);
                // A wide cell needs at least one ruled side (two unrelated rules are not a cell).
                if z - a >= 30 * pt && (real(w2[0]) || real(w2[1])) {
                    out.push(Candidate { page, from: frac(a, y0), to: frac(z, y1), check_box: false, label: String::new(), comb: 0 });
                    made = true;
                }
                continue;
            }
            flush(&mut row, &mut out, &mut made);
            // An amount cell: only "$" (or a short prefix) at its left; the field takes the rest,
            // along the bottom of a tall cell.
            let chars: usize = inside.iter().map(|g| g.1.chars().count()).sum();
            let right_of = inside.iter().map(|(bx, _, _)| bx[2]).fold(0.0f64, f64::max) as usize + 2;
            if !inside.is_empty() && chars <= 3 && (real(w2[0]) || real(w2[1])) && right_of < a + (z - a) / 3 && z > right_of + 20 * pt && empty(right_of, y0, z, y1) {
                let top = y1.saturating_sub(16 * pt).max(y0);
                out.push(Candidate { page, from: frac(right_of, top), to: frac(z, y1), check_box: false, label: String::new(), comb: 0 });
                made = true;
                continue;
            }
            // Label at the top, room underneath.
            let bottom = inside.iter().map(|(bx, _, _)| bx[3]).fold(0.0f64, f64::max) as usize + 2;
            if !inside.is_empty() && (real(w2[0]) || real(w2[1])) && y1 > bottom + 9 * pt && z - a >= 30 * pt && empty(a, bottom, z, y1) {
                // Lines top to bottom, words left to right.
                let mut words: Vec<&([f64; 4], String, f64)> = inside.iter().copied().filter(|g| g.2 > 0.0).collect();
                words.sort_by(|p, q| p.0[3].partial_cmp(&q.0[3]).unwrap_or(std::cmp::Ordering::Equal));
                let mut lines: Vec<Vec<&([f64; 4], String, f64)>> = Vec::new();
                for g in words {
                    let mid = (g.0[1] + g.0[3]) / 2.0;
                    match lines.last_mut() {
                        Some(l) if (mid - (l[0].0[1] + l[0].0[3]) / 2.0).abs() < g.2 * 0.5 => l.push(g),
                        _ => lines.push(vec![g]),
                    }
                }
                let mut text = String::new();
                for mut l in lines {
                    l.sort_by(|p, q| p.0[0].partial_cmp(&q.0[0]).unwrap_or(std::cmp::Ordering::Equal));
                    let mut prev: Option<[f64; 4]> = None;
                    for (bx, t, sz) in l {
                        if prev.is_some_and(|p| bx[0] - p[2] > sz * 0.2) {
                            text.push(' ');
                        }
                        text.push_str(t);
                        prev = Some(*bx);
                    }
                    text.push(' ');
                }
                // Drop a leading item number ("5 Address…").
                let text = text.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ');
                let label: String = text.split(['.', '(', ',']).next().unwrap_or("").trim().trim_end_matches(':').chars().take(40).collect();
                out.push(Candidate { page, from: frac(a, bottom), to: frac(z, y1), check_box: false, label, comb: 0 });
                made = true;
            }
        }
        flush(&mut row, &mut out, &mut made);
        // Strokes that bound a cell with a field are not fill-in lines themselves.
        if made {
            used[i] = true;
            used[j] = true;
        }
    }
    // A stroke is a line to fill in when it is written like one: its label left of it, a short
    // one right under or above it, or a stack of such strokes. Any other is a rule of the layout.
    let to_fill = |s: &Seg| {
        let (a, b, y, p) = (s.a as f64, s.b as f64, s.at as f64, SCALE as f64);
        // (With a stroke up or down from both ends it is the edge of a frame.)
        let corner = |x: usize| vs.iter().any(|v| v.at.abs_diff(x) <= 3 && (v.a.abs_diff(s.at) <= 3 || v.b.abs_diff(s.at) <= 3));
        if corner(s.a) && corner(s.b) {
            return false;
        }
        let mid = |g: &[f64; 4]| (g[1] + g[3]) / 2.0;
        let beside = boxes.iter().filter(|(g, t, z)| *z > 0.0 && t != "_" && g[2] <= a + 2.0 * p && mid(g) > y - 12.0 * p && mid(g) < y + 2.0 * p).max_by(|m, n| m.0[2].total_cmp(&n.0[2]));
        // (A bare number is the tick label of a plot whose frame this is.)
        // (A whole line of text left of it is the column beside, not a label.)
        let letters = |of: &[f64; 4], z: f64| boxes.iter().filter(|(g, _, k)| *k > 0.0 && g[2] <= a + 2.0 * p && (mid(g) - mid(of)).abs() < z * 0.4).count();
        if beside.is_some_and(|(g, t, z)| !t.ends_with(|c: char| c.is_ascii_digit()) && a - g[2] <= z * if letters(g, *z) <= 40 { 5.0 } else { 1.5 }) {
            return true;
        }
        // The nearest line of text within `reach` under (or over) the stroke: where it starts and
        // ends, and its letters.
        let text = |under: bool, reach: f64| {
            let near: Vec<&([f64; 4], String, f64)> = boxes.iter().filter(|(g, _, z)| *z > 0.0 && g[2] > a - 60.0 * p && g[0] < b + 60.0 * p && if under { mid(g) > y && g[1] < y + reach } else { mid(g) < y && g[3] > y - reach }).collect();
            let first = near.iter().filter(|(g, _, _)| g[2] > a && g[0] < b).map(|(g, _, _)| mid(g)).reduce(|m, n| if under { m.min(n) } else { m.max(n) })?;
            let line = near.iter().filter(|(g, _, z)| (mid(g) - first).abs() < z * 0.5);
            Some(line.fold((f64::MAX, 0.0f64, 0), |(l, r, n), (g, t, _)| (l.min(g[0]), r.max(g[2]), n + t.chars().count())))
        };
        let under = text(true, 10.0 * p);
        let short = b - a < 0.6 * w as f64;
        if short && under.is_some_and(|(l, r, n)| l > a - 3.0 * p && r < b + 3.0 * p && n <= 40 && r - l < 0.7 * (b - a)) && text(false, 20.0 * p).is_none() {
            return true;
        }
        if short && under.is_none() && text(false, 36.0 * p).is_some_and(|(l, _, n)| (l - a).abs() < 4.0 * p && n <= 40) {
            return true;
        }
        hs.iter().any(|o| {
            let (gap, top) = (o.at.abs_diff(s.at), o.at.min(s.at) as f64);
            o.a.abs_diff(s.a) <= 3 && o.b.abs_diff(s.b) <= 3 && gap >= 14 * pt && gap <= 40 * pt && !has_text([a, top, b, top + gap as f64])
        })
    };
    // Fill-in lines: long strokes with room above and no text on them.
    for (i, s) in hs.iter().enumerate() {
        if used[i] || s.b - s.a < 24 * pt || vertical_at(s.a, s.at.saturating_sub(10 * pt), s.at) {
            continue;
        }
        let top = s.at.saturating_sub(16 * pt);
        // Stop at whatever is drawn above.
        let mut y0 = s.at.saturating_sub(1);
        while y0 > top && (s.a + 2..s.b - 2).step_by(3).all(|x| !dark(x, y0)) {
            y0 -= 1;
        }
        if s.at - y0 < 9 * pt {
            continue;
        }
        let r = [s.a as f64, y0 as f64 + 1.0, s.b as f64, s.at as f64];
        if has_text(r) || !to_fill(s) {
            continue;
        }
        out.push(Candidate { page, from: frac(s.a, y0 + 1), to: frac(s.b, s.at), check_box: false, label: String::new(), comb: 0 });
    }
    // Typed underscores "Name: ________".
    let mut line: Vec<&([f64; 4], String, f64)> = boxes.iter().filter(|(_, t, _)| t == "_").collect();
    line.sort_by(|a, b| (a.0[1] as i64, a.0[0] as i64).cmp(&(b.0[1] as i64, b.0[0] as i64)));
    let mut k = 0;
    while k < line.len() {
        let mut e = k;
        while e + 1 < line.len() && (line[e + 1].0[1] - line[k].0[1]).abs() < 2.0 && line[e + 1].0[0] - line[e].0[2] < 3.0 {
            e += 1;
        }
        if e - k >= 4 {
            let (a, b) = (line[k].0, line[e].0);
            let size = line[k].2;
            let (x0, x1, y1) = (a[0], b[2], a[3].max(b[3]));
            let r0 = (x0.max(0.0) as usize, (y1 - size * 1.1).max(0.0) as usize);
            out.push(Candidate { page, from: frac(r0.0, r0.1), to: frac(x1 as usize, y1 as usize), check_box: false, label: String::new(), comb: 0 });
        }
        k = e + 1;
    }
    // The same place found twice (drawn underscores are also a line): keep the first.
    let mut kept: Vec<Candidate> = Vec::new();
    for c in out {
        let centre = ((c.from.0 + c.to.0) / 2.0, (c.from.1 + c.to.1) / 2.0);
        if !kept.iter().any(|k| centre.0 > k.from.0 && centre.0 < k.to.0 && centre.1 > k.from.1 - 0.01 && centre.1 < k.to.1 + 0.01) {
            kept.push(c);
        }
    }
    let mut out = kept;
    // Labels: words just left of a field on its line (right of a check box first), else just above.
    let same_line = |b: &[f64; 4], y0: f64, y1: f64| (b[1] + b[3]) / 2.0 > y0 - 4.0 && (b[1] + b[3]) / 2.0 < y1 + 2.0;
    let join = |words: Vec<&([f64; 4], String, f64)>| {
        let mut text = String::new();
        let mut prev: Option<[f64; 4]> = None;
        for (b, t, sz) in words {
            if prev.is_some_and(|p| b[0] - p[2] > sz * 0.2) {
                text.push(' ');
            }
            text.push_str(t);
            prev = Some(*b);
        }
        text.trim().trim_end_matches([':', '_', '.', ' ']).trim().chars().take(40).collect::<String>()
    };
    for c in out.iter_mut().filter(|c| c.label.is_empty()) {
        let (x0, x1, y0, y1) = (c.from.0 * w as f64, c.to.0 * w as f64, c.from.1 * h as f64, c.to.1 * h as f64);
        let near: Vec<&([f64; 4], String, f64)> = boxes.iter().filter(|(b, t, sz)| *sz > 0.0 && t != "_" && t != "-" && t != "–" && same_line(b, y0, y1)).collect();
        // Walk outwards from the field until a gap wider than a word space.
        let walk = |mut cands: Vec<&([f64; 4], String, f64)>, rightwards: bool| {
            let key = |b: &[f64; 4]| if rightwards { b[0] } else { -b[2] };
            cands.sort_by(|a, b| key(&a.0).partial_cmp(&key(&b.0)).unwrap_or(std::cmp::Ordering::Equal));
            let mut edge = if rightwards { x1 } else { x0 };
            let mut words = Vec::new();
            // Only the line of the nearest word.
            let mid = |g: &([f64; 4], String, f64)| (g.0[1] + g.0[3]) / 2.0;
            let line = cands.first().map(|g| (mid(g), g.2));
            for g in cands.into_iter().filter(|g| line.is_some_and(|(m, sz)| (mid(g) - m).abs() < sz * 0.5)) {
                let gap = if rightwards { g.0[0] - edge } else { edge - g.0[2] };
                // A label may stand a little apart from its field; its words close together.
                if gap > g.2 * if words.is_empty() { 4.0 } else { 1.5 } {
                    break;
                }
                edge = if rightwards { g.0[2] } else { g.0[0] };
                words.push(g);
            }
            if !rightwards {
                words.reverse();
            }
            join(words)
        };
        let right = || walk(near.iter().copied().filter(|g| g.0[0] >= x1 - 2.0).collect(), true);
        let left = || walk(near.iter().copied().filter(|g| g.0[2] <= x0 + 2.0).collect(), false);
        let above = || {
            // The nearest line above that overlaps the field.
            let cands: Vec<&([f64; 4], String, f64)> = boxes.iter().filter(|(b, t, sz)| *sz > 0.0 && t != "_" && b[3] <= y0 + 2.0 && b[3] > y0 - 24.0 * SCALE as f64 && b[2] > x0 && b[0] < x1).collect();
            let Some(low) = cands.iter().max_by(|a, b| a.0[3].partial_cmp(&b.0[3]).unwrap_or(std::cmp::Ordering::Equal)).map(|g| (g.0[3], g.2)) else { return String::new() };
            // That whole line near the field (a label may be wider than the field).
            let mut line: Vec<&([f64; 4], String, f64)> = boxes.iter().filter(|g| g.2 > 0.0 && (g.0[3] - low.0).abs() < low.1 * 0.5 && g.0[2] > x0 - 150.0 && g.0[0] < x1 + 150.0).collect();
            line.sort_by(|a, b| a.0[0].partial_cmp(&b.0[0]).unwrap_or(std::cmp::Ordering::Equal));
            join(line)
        };
        let mut label = if c.check_box { right() } else if c.comb > 0 { above() } else { String::new() };
        if label.is_empty() {
            label = left();
        }
        if label.is_empty() {
            label = above();
        }
        c.label = label;
    }
    // Reading order: by line, then left to right.
    out.sort_by(|a, b| ((a.from.1 * 200.0) as i64).cmp(&((b.from.1 * 200.0) as i64)).then(a.from.0.partial_cmp(&b.from.0).unwrap_or(std::cmp::Ordering::Equal)));
    Ok(out)
}

/// Finds fields on the pages and creates them. Returns the new fields' names.
pub fn recognize_fields(doc: &mut Document, pages: &[u32]) -> Result<Vec<String>> {
    let snap = crate::render::RenderSnapshot::from_document(doc)?;
    let mut found = Vec::new();
    for &p in pages {
        found.extend(detect(doc, &snap, p)?);
    }
    let mut names: Vec<String> = list_fields(doc).into_iter().map(|f| f.name).collect();
    let mut made = Vec::new();
    for c in found {
        let base = if c.label.is_empty() { if c.check_box { "Check Box".to_string() } else { "Text".to_string() } } else { c.label.replace('.', " ") };
        let mut name = base.clone();
        let mut n = 1;
        while names.contains(&name) || (c.label.is_empty() && n == 1) {
            n += 1;
            name = format!("{base}{}", n - 1);
        }
        // A place too small for a field is skipped, not an error.
        if add_field(doc, c.page, c.from, c.to, if c.check_box { NewField::CheckBox } else { NewField::Text }, &name).is_err() {
            continue;
        }
        if c.comb > 0 {
            // One character per box (Ff bit 25 = comb).
            if let Some(f) = list_fields(doc).into_iter().find(|f| f.name == name) {
                let d = doc.get_dictionary_mut(f.id)?;
                d.set("MaxLen", c.comb as i64);
                d.set("Ff", 1i64 << 24);
            }
        }
        names.push(name.clone());
        made.push(name);
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_plots_and_photos_are_no_fields() {
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        let st = crate::stamp::TextStyle { size: 10.0, ..Default::default() };
        let mut put = |x: f64, y: f64, t: &str| crate::stamp::add_text_block(&mut doc, 1, x / 400.0, y / 400.0, &[t.to_string()], &st, 12.0).unwrap();
        // A rule with body text under it, a plot frame with its axis numbers, a line to sign on.
        put(20.0, 62.0, "Received 12 February 2016; accepted in revised form 26 April 2016; available online");
        put(20.0, 146.0, "600");
        put(120.0, 352.0, "Signature");
        let png = {
            let mut b = std::io::Cursor::new(Vec::new());
            image::RgbImage::from_pixel(60, 60, image::Rgb([20, 20, 20])).write_to(&mut b, image::ImageFormat::Png).unwrap();
            b.into_inner()
        };
        crate::media::add_image(&mut doc, 1, (0.6, 0.4), (0.9, 0.7), &png).unwrap();
        let id = doc.get_pages()[&1];
        let s = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), b"q 0 G 1 w 20 345 m 380 345 l S 45 150 100 140 re S 100 50 m 200 50 l S Q".to_vec()));
        let old = doc.get_dictionary(id).unwrap().get(b"Contents").unwrap().clone();
        let mut parts = old.as_array().cloned().unwrap_or_else(|_| vec![old]);
        parts.push(s.into());
        doc.get_dictionary_mut(id).unwrap().set("Contents", parts);
        assert_eq!(recognize_fields(&mut doc, &[1]).unwrap().len(), 1);
        let f = list_fields(&doc).remove(0);
        let r = crate::inspect::page_box(&doc, f.id, b"Rect").unwrap();
        assert!(r[0] > 95.0 && r[2] < 205.0 && r[1] < 60.0, "{r:?}");
    }

    #[test]
    fn lines_boxes_and_check_boxes_become_named_fields() {
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        let st = crate::stamp::TextStyle { size: 11.0, ..Default::default() };
        // Labels (add_text_block places lines from the top-left fraction).
        crate::stamp::add_text_block(&mut doc, 1, 0.05, 0.1, &["Sample name:".to_string()], &st, 14.0).unwrap();
        crate::stamp::add_text_block(&mut doc, 1, 0.05, 0.25, &["Comments".to_string()], &st, 14.0).unwrap();
        crate::stamp::add_text_block(&mut doc, 1, 0.12, 0.6, &["Shocked".to_string()], &st, 14.0).unwrap();
        crate::stamp::add_text_block(&mut doc, 1, 0.05, 0.75, &["Mass ____________".to_string()], &st, 14.0).unwrap();
        // A fill-in line right of "Sample name:", a box under "Comments", a check box.
        let id = doc.get_pages()[&1];
        let draw = b"0 g 1 w 110 352 m 360 352 l S 20 220 340 60 re S 22 147 10 10 re S".to_vec();
        let s = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), draw));
        let mut contents = match doc.get_dictionary(id).unwrap().get(b"Contents").unwrap().clone() {
            lopdf::Object::Array(a) => a,
            o => vec![o],
        };
        contents.push(lopdf::Object::Reference(s));
        doc.get_dictionary_mut(id).unwrap().set("Contents", lopdf::Object::Array(contents));
        let made = recognize_fields(&mut doc, &[1]).unwrap();
        let fields = list_fields(&doc);
        assert!(made.iter().any(|n| n == "Sample name"), "{made:?}");
        assert!(made.iter().any(|n| n == "Comments"), "{made:?}");
        assert!(made.iter().any(|n| n == "Shocked"), "{made:?}");
        assert!(made.iter().any(|n| n == "Mass"), "{made:?}");
        let cb = fields.iter().find(|f| f.name == "Shocked").unwrap();
        assert_eq!(cb.kind, crate::forms::FieldKind::CheckBox);
        // Running it again finds the same places but names stay unique.
        // Digit boxes become one comb field that draws a character per box.
        let mut d2 = crate::pages::blank_document(300.0, 200.0);
        let id = d2.get_pages()[&1];
        let s = d2.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), b"0 g 1 w 50 100 m 104 100 l S 50 120 m 104 120 l S 50 100 m 50 120 l S 68 100 m 68 120 l S 86 100 m 86 120 l S 104 100 m 104 120 l S".to_vec()));
        d2.get_dictionary_mut(id).unwrap().set("Contents", lopdf::Object::Reference(s));
        let m = recognize_fields(&mut d2, &[1]).unwrap();
        assert_eq!(m.len(), 1, "{m:?}");
        let f = list_fields(&d2).remove(0);
        assert_eq!(d2.get_dictionary(f.id).unwrap().get(b"MaxLen").unwrap().as_i64().unwrap(), 3);
        crate::forms::set_field_value(&mut d2, &f, "472").unwrap();
        let again = recognize_fields(&mut doc, &[1]).unwrap();
        assert!(again.iter().all(|n| !made.contains(n)));
    }
}

