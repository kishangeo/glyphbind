//! Data out of vector plots: the lines and markers a plotting program drew inside an area of
//! a page, read from the page's drawing commands (not from pixels), so the values are as exact
//! as the PDF. Each colour is one data series; small closed shapes (markers) become points.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{GlyphbindError, Result};
use crate::inspect::deref;

type M = [f64; 6];

/// One data series: what was drawn in one colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    /// Stroke (lines) or fill (markers) colour, RGB 0–1.
    pub colour: [f32; 3],
    /// True when the points are marker centres (a scatter plot), false for a line.
    pub markers: bool,
    /// Points in page fractions from the top-left (as the viewer's clicks), in drawing order.
    pub points: Vec<(f64, f64)>,
}

impl Series {
    /// "#1f77b4 line" or "#d62728 markers".
    pub fn name(&self) -> String {
        let [r, g, b] = self.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x} {}", if self.markers { "markers" } else { "line" })
    }
}

fn mul(a: M, b: M) -> M {
    [a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3], a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]]
}

fn apply(m: M, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn nums(ops: &[Object]) -> Vec<f64> {
    ops.iter().filter_map(|o| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64))).collect()
}

fn colour(v: &[f64]) -> Option<[f32; 3]> {
    Some(match v {
        [g] => [*g as f32; 3],
        [r, g, b] => [*r as f32, *g as f32, *b as f32],
        [c, m, y, k] => [((1.0 - c) * (1.0 - k)) as f32, ((1.0 - m) * (1.0 - k)) as f32, ((1.0 - y) * (1.0 - k)) as f32],
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct State {
    ctm: M,
    stroke: [f32; 3],
    fill: [f32; 3],
}

/// A path as drawn: its subpaths in user space (already through the CTM).
struct Walker<'a> {
    doc: &'a Document,
    out: Vec<(bool, [f32; 3], Vec<(f64, f64)>)>, // (filled, colour, points)
}

impl Walker<'_> {
    fn run(&mut self, bytes: &[u8], res: Option<&Dictionary>, start: M, depth: u32) {
        let Ok(content) = Content::decode(bytes) else { return };
        let mut st = State { ctm: start, stroke: [0.0; 3], fill: [0.0; 3] };
        let mut stack = Vec::new();
        let mut subpaths: Vec<Vec<(f64, f64)>> = Vec::new();
        for op in &content.operations {
            let v = nums(&op.operands);
            let pt = |i: usize, st: &State| apply(st.ctm, v[i], v[i + 1]);
            match op.operator.as_str() {
                "q" => stack.push(st),
                "Q" => st = stack.pop().unwrap_or(st),
                "cm" if v.len() == 6 => st.ctm = mul([v[0], v[1], v[2], v[3], v[4], v[5]], st.ctm),
                "RG" | "G" | "K" | "SC" | "SCN" => st.stroke = colour(&v).unwrap_or(st.stroke),
                "rg" | "g" | "k" | "sc" | "scn" => st.fill = colour(&v).unwrap_or(st.fill),
                "m" if v.len() >= 2 => subpaths.push(vec![pt(0, &st)]),
                "l" if v.len() >= 2 => match subpaths.last_mut() {
                    Some(s) => s.push(pt(0, &st)),
                    None => subpaths.push(vec![pt(0, &st)]),
                },
                // Curves: their end point (plotted data are polylines; curves are markers).
                "c" | "v" | "y" if v.len() >= 4 => {
                    let p = pt(v.len() - 2, &st);
                    if let Some(s) = subpaths.last_mut() {
                        s.push(p);
                    }
                }
                "re" if v.len() == 4 => {
                    let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
                    subpaths.push(vec![apply(st.ctm, x, y), apply(st.ctm, x + w, y), apply(st.ctm, x + w, y + h), apply(st.ctm, x, y + h), apply(st.ctm, x, y)]);
                }
                "S" | "s" => {
                    for s in subpaths.drain(..) {
                        self.out.push((false, st.stroke, s));
                    }
                }
                "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                    for s in subpaths.drain(..) {
                        self.out.push((true, st.fill, s));
                    }
                }
                "n" => subpaths.clear(),
                "Do" if depth < 4 => {
                    let Some(name) = op.operands.first().and_then(|o| o.as_name().ok()) else { continue };
                    let Some(xo) = res.and_then(|r| r.get(b"XObject").ok()).map(|o| deref(self.doc, o)).and_then(|o| o.as_dict().ok()) else { continue };
                    let Some(Object::Stream(s)) = xo.get(name).ok().map(|o| deref(self.doc, o)) else { continue };
                    if s.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form".as_slice()) {
                        continue;
                    }
                    let fm = s.dict.get(b"Matrix").ok().and_then(|o| o.as_array().ok()).map(|a| nums(a)).filter(|a| a.len() == 6).map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |a| [a[0], a[1], a[2], a[3], a[4], a[5]]);
                    let inner = s.dict.get(b"Resources").ok().map(|o| deref(self.doc, o)).and_then(|o| o.as_dict().ok()).or(res);
                    let bytes = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
                    self.run(&bytes, inner, mul(fm, st.ctm), depth + 1);
                }
                _ => {}
            }
        }
    }
}

/// The data series drawn inside `area` (page fractions from the top-left: x0, y0, x1, y1) of
/// page `page`. Axis lines, ticks and frames (straight horizontal or vertical strokes) and
/// filled areas larger than a marker are left out.
pub fn series_in(doc: &Document, page: u32, area: [f64; 4]) -> Result<Vec<Series>> {
    let page_id: ObjectId = *doc.get_pages().get(&page).ok_or(GlyphbindError::InvalidPage { page, total: doc.get_pages().len() as u32 })?;
    let res = crate::inspect::inherited_attr(doc, page_id, b"Resources").map(|o| deref(doc, o)).and_then(|o| o.as_dict().ok());
    let mut w = Walker { doc, out: Vec::new() };
    w.run(&doc.get_page_content(page_id), res, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 0);
    let [x0, y0, x1, y1] = [area[0].min(area[2]), area[1].min(area[3]), area[0].max(area[2]), area[1].max(area[3])];
    let inside = |p: &(f64, f64)| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1;
    let marker_max = 0.03 * (x1 - x0).max(y1 - y0);
    let mut series: Vec<Series> = Vec::new();
    let mut add = |colour: [f32; 3], markers: bool, pts: Vec<(f64, f64)>| match series.iter_mut().find(|s| s.markers == markers && s.colour.iter().zip(colour).all(|(a, b)| (a - b).abs() < 0.02)) {
        Some(s) => s.points.extend(pts),
        None => series.push(Series { colour, markers, points: pts }),
    };
    for (filled, col, pts) in w.out {
        let fr: Vec<(f64, f64)> = pts.iter().filter_map(|(x, y)| crate::stamp::page_user_to_frac(doc, page, *x, *y).ok()).collect();
        if fr.is_empty() || !fr.iter().all(inside) {
            continue;
        }
        let (mut bx0, mut by0, mut bx1, mut by1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in &fr {
            (bx0, by0, bx1, by1) = (bx0.min(p.0), by0.min(p.1), bx1.max(p.0), by1.max(p.1));
        }
        let small = (bx1 - bx0).max(by1 - by0) <= marker_max;
        let closed = fr.len() >= 3 && {
            let (a, b) = (fr[0], fr[fr.len() - 1]);
            (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-6
        };
        if small && (filled || closed) {
            add(col, true, vec![((bx0 + bx1) / 2.0, (by0 + by1) / 2.0)]);
            continue;
        }
        // Axis lines, ticks, gridlines and frames are straight horizontal or vertical.
        let straight = (bx1 - bx0) < 1e-4 || (by1 - by0) < 1e-4 || (fr.len() == 5 && closed);
        if filled || straight || fr.len() < 3 {
            continue;
        }
        add(col, false, fr);
    }
    series.retain(|s| s.points.len() >= 2);
    Ok(series)
}

/// The series as CSV values through the two axes: series, x, y.
pub fn series_csv(series: &[Series], x: &crate::measure::Axis, y: &crate::measure::Axis) -> String {
    let mut out = String::from("series,x,y\n");
    for s in series {
        for p in &s.points {
            out.push_str(&format!("{},{},{}\n", s.name(), short(x.value(p.0)), short(y.value(p.1))));
        }
    }
    out
}

/// A value with at most 6 decimals and no trailing zeros ("200", "0.125").
fn short(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_line_and_markers_but_not_the_axes() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let id = *doc.get_pages().get(&1).unwrap();
        // Axes (black), a red line through (100,100) (200,300) (300,200), blue square markers.
        let ops = "0 0 0 RG 100 100 m 500 100 l S 100 100 m 100 500 l S 1 0 0 RG 100 100 m 200 300 l 300 200 l S 0 0 1 rg 198 298 4 4 re f 398 398 4 4 re f";
        let stream = lopdf::Stream::new(lopdf::Dictionary::new(), ops.as_bytes().to_vec());
        let sid = doc.add_object(stream);
        doc.get_object_mut(id).unwrap().as_dict_mut().unwrap().set("Contents", sid);
        let all = series_in(&doc, 1, [0.0, 0.0, 1.0, 1.0]).unwrap();
        assert_eq!(all.len(), 2, "{all:?}");
        let line = all.iter().find(|s| !s.markers).unwrap();
        assert_eq!(line.colour, [1.0, 0.0, 0.0]);
        assert_eq!(line.points.len(), 3);
        let (fx, fy) = line.points[1];
        assert!((fx - 200.0 / 600.0).abs() < 1e-9 && (fy - (1.0 - 300.0 / 800.0)).abs() < 1e-9);
        let dots = all.iter().find(|s| s.markers).unwrap();
        assert_eq!(dots.points.len(), 2);
        // Through axes calibrated in page fractions: x 0..600 → 0..600, y top 0 → 800.
        let x = crate::measure::Axis { a: (0.0, 0.0), b: (1.0, 600.0), log: false };
        let y = crate::measure::Axis { a: (1.0, 0.0), b: (0.0, 800.0), log: false };
        let csv = series_csv(&all, &x, &y);
        assert!(csv.contains("#ff0000 line,200,300"), "{csv}");
        assert!(csv.contains("#0000ff markers,200,300"), "{csv}");
        // An area that leaves out the markers' corner.
        let part = series_in(&doc, 1, [0.0, 0.4, 0.45, 1.0]).unwrap();
        assert!(part.iter().all(|s| s.markers), "{part:?}");
    }
}
