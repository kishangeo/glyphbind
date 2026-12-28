//! Data out of vector plots: the lines and markers a plotting program drew inside an area of
//! a page, read from the page's drawing commands (not from pixels), so the values are as exact
//! as the PDF. Each colour is one data series; small closed shapes (markers) become points.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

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
    /// Where one colour has several: "open circles", "diamonds", "line 2". Empty when it has one.
    pub kind: String,
    /// Points in page fractions from the top-left (as the viewer's clicks), in drawing order.
    pub points: Vec<(f64, f64)>,
}

impl Series {
    /// "#1f77b4 line", "#d62728 markers" or "#000000 open circles".
    pub fn name(&self) -> String {
        let [r, g, b] = self.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        let kind = match self.kind.as_str() {
            "" if self.markers => "markers",
            "" => "line",
            k => k,
        };
        format!("#{r:02x}{g:02x}{b:02x} {kind}")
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

fn white(c: [f32; 3]) -> bool {
    c.iter().all(|c| *c > 0.99)
}

fn bounds(points: &[(f64, f64)]) -> [f64; 4] {
    points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
}

/// A plotting symbol: what tells two kinds apart.
#[derive(Clone, Copy)]
struct Symbol {
    name: &'static str,
    open: bool,
    size: (f64, f64),
    /// Its centre, from the middle of its box (a part of the box): not 0 for a star.
    off: (f64, f64),
}

impl Symbol {
    fn new(name: &'static str, open: bool, points: &[(f64, f64)]) -> Self {
        let b = bounds(points);
        Self { name, open, size: (b[2] - b[0], b[3] - b[1]), off: (0.0, 0.0) }
    }

    /// The symbol a small closed path draws.
    fn of(path: &Path) -> Self {
        let b = bounds(&path.points);
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        let near = |a: f64, b: f64, of: f64| (a - b).abs() < 0.12 * of;
        let mut at: Vec<(f64, f64)> = Vec::new();
        for p in &path.points {
            if !at.iter().any(|q| near(p.0, q.0, w) && near(p.1, q.1, h)) {
                at.push(*p);
            }
        }
        let corner = |p: &(f64, f64)| (near(p.0, b[0], w) || near(p.0, b[2], w)) && (near(p.1, b[1], h) || near(p.1, b[3], h));
        let low = at.iter().filter(|p| near(p.1, b[1], h)).count();
        let name = match at.len() {
            _ if path.curved && (w - h).abs() < 0.16 * h => "circles",
            _ if path.curved => "symbols",
            3 if low == 2 => "triangles",
            3 if low == 1 => "triangles down",
            4 if at.iter().all(corner) => "squares",
            4 => "diamonds",
            10 => "stars",
            _ => "symbols",
        };
        let mut out = Self::new(name, path.open, &path.points);
        if name == "stars" {
            let mid = |f: fn(&(f64, f64)) -> f64| at.iter().map(f).sum::<f64>() / at.len() as f64;
            out.off = ((mid(|p| p.0) - (b[0] + b[2]) / 2.0) / w, (mid(|p| p.1) - (b[1] + b[3]) / 2.0) / h);
        }
        out
    }

    fn like(&self, o: &Self) -> bool {
        // (Excel draws one symbol 4.2 or 4.7 points wide, as it falls on its grid.)
        let near = |a: f64, b: f64| (a - b).abs() <= 0.1 * a.max(b) + 0.3;
        self.name == o.name && self.open == o.open && near(self.size.0, o.size.0) && near(self.size.1, o.size.1)
    }

    fn label(&self) -> String {
        format!("{}{}", if self.open && !matches!(self.name, "crosses" | "pluses") { "open " } else { "" }, self.name)
    }
}

/// Two strokes of one length through one centre: "×" or "+".
fn cross(a: &Path, b: &Path) -> Option<&'static str> {
    let ends = |p: &Path| (!p.filled && p.points.len() == 2).then(|| (p.points[0], p.points[1]));
    let (p, q) = (ends(a)?, ends(b)?);
    let of = |s: ((f64, f64), (f64, f64))| ((s.0 .0 + s.1 .0) / 2.0, (s.0 .1 + s.1 .1) / 2.0, s.1 .0 - s.0 .0, s.1 .1 - s.0 .1);
    let ((ax, ay, ux, uy), (bx, by, vx, vy)) = (of(p), of(q));
    let (la, lb) = (ux.hypot(uy), vx.hypot(vy));
    let same = a.colour == b.colour && la > 0.0 && (la - lb).abs() < 0.05 * la && (ax - bx).hypot(ay - by) < 0.05 * la;
    // (At right angles, or nearly.)
    (same && (ux * vx + uy * vy).abs() < 0.3 * la * lb).then(|| if ux.abs() < 0.1 * la || uy.abs() < 0.1 * la { "pluses" } else { "crosses" })
}

/// The markers of one colour, apart by symbol where three or more are alike (the 8 most common
/// kinds); the others, such as letters drawn as shapes, stay together.
fn by_symbol(colour: [f32; 3], marks: Vec<((f64, f64), Symbol)>) -> Vec<Series> {
    let mut kinds: Vec<(Symbol, Vec<(f64, f64)>)> = Vec::new();
    for (p, s) in &marks {
        match kinds.iter_mut().find(|k| k.0.like(s)) {
            Some(k) => k.1.push(*p),
            None => kinds.push((*s, vec![*p])),
        }
    }
    // Outlines drawn over symbols of the same shape and colour are no symbols of their own.
    let on = |p: &(f64, f64), q: &(f64, f64)| (p.0 - q.0).abs() < 3e-4 && (p.1 - q.1).abs() < 3e-4;
    let outline: Vec<bool> = kinds.iter().map(|(s, at)| s.open && kinds.iter().any(|(o, of)| !o.open && o.name == s.name && at.iter().all(|p| of.iter().any(|q| on(p, q))))).collect();
    let mut keep = outline.iter().map(|o| !o);
    kinds.retain(|_| keep.next().unwrap_or(true));
    let series = |kind: String, points| Series { colour, markers: true, kind, points };
    let own = |k: &(Symbol, Vec<(f64, f64)>)| k.1.len() >= 3 && k.0.name != "symbols";
    let mut sizes: Vec<usize> = kinds.iter().filter(|k| own(k)).map(|k| k.1.len()).collect();
    sizes.sort_by(|a, b| b.cmp(a));
    let least = sizes.get(7).copied().unwrap_or(0);
    if kinds.len() == 1 || sizes.is_empty() {
        return vec![series(String::new(), kinds.into_iter().flat_map(|k| k.1).collect())];
    }
    let (own, rest): (Vec<_>, Vec<_>) = kinds.into_iter().partition(|k| own(k) && k.1.len() >= least);
    let mut out: Vec<Series> = Vec::new();
    for (s, points) in own {
        let label = s.label();
        // Two sizes of one symbol: "circles", "circles 2".
        let n = out.iter().filter(|o| o.kind == label || o.kind.strip_prefix(&label).is_some_and(|r| r.trim().parse::<u32>().is_ok())).count();
        out.push(series(if n == 0 { label } else { format!("{label} {}", n + 1) }, points));
    }
    let rest: Vec<(f64, f64)> = rest.into_iter().flat_map(|k| k.1).collect();
    if !rest.is_empty() {
        out.push(series("other symbols".into(), rest));
    }
    out
}

/// The lines of one colour, numbered when there are several (up to 12; more stay together, as
/// the pieces of a drawing).
fn by_line(colour: [f32; 3], mut lines: Vec<Vec<(f64, f64)>>) -> Vec<Series> {
    let n = lines.len();
    if n > 12 {
        lines = vec![lines.concat()];
    }
    let many = lines.len() > 1;
    lines.into_iter().enumerate().map(|(i, points)| Series { colour, markers: false, kind: if many { format!("line {}", i + 1) } else { String::new() }, points }).collect()
}

/// Closes the last subpath (back to its first point), as "h" and "s" draw it.
fn close(subpaths: &mut [Vec<(f64, f64)>]) {
    if let Some(s) = subpaths.last_mut() {
        if let Some(first) = s.first().copied().filter(|f| s.last() != Some(f)) {
            s.push(first);
        }
    }
}

#[derive(Clone, Copy)]
struct State {
    ctm: M,
    stroke: [f32; 3],
    fill: [f32; 3],
}

/// A subpath as drawn, in user space (already through the CTM).
struct Path {
    filled: bool,
    /// Not filled, or filled with white: an open symbol.
    open: bool,
    /// It has curves (of which only the end points are kept).
    curved: bool,
    colour: [f32; 3],
    points: Vec<(f64, f64)>,
}

struct Walker<'a> {
    doc: &'a Document,
    out: Vec<Path>,
}

impl Walker<'_> {
    fn run(&mut self, bytes: &[u8], res: Option<&Dictionary>, start: State, depth: u32) {
        let Ok(content) = crate::content::decode(bytes) else { return };
        let mut st = start;
        let mut stack = Vec::new();
        let mut subpaths: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut curved = false;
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
                    curved = true;
                    if let Some(s) = subpaths.last_mut() {
                        s.push(p);
                    }
                }
                "re" if v.len() == 4 => {
                    let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
                    subpaths.push(vec![apply(st.ctm, x, y), apply(st.ctm, x + w, y), apply(st.ctm, x + w, y + h), apply(st.ctm, x, y + h), apply(st.ctm, x, y)]);
                }
                "h" => close(&mut subpaths),
                "S" | "s" => {
                    if op.operator == "s" {
                        close(&mut subpaths);
                    }
                    let curved = std::mem::take(&mut curved);
                    self.out.extend(subpaths.drain(..).map(|points| Path { filled: false, open: true, curved, colour: st.stroke, points }));
                }
                "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                    // An open symbol filled with white has the colour of its outline.
                    let outlined = op.operator.starts_with(['B', 'b']) && white(st.fill);
                    let curved = std::mem::take(&mut curved);
                    let stroked = op.operator.starts_with(['B', 'b']);
                    for points in subpaths.drain(..) {
                        if points.len() > 2 {
                            self.out.push(Path { filled: true, open: outlined, curved, colour: if outlined { st.stroke } else { st.fill }, points });
                        } else if stroked {
                            // A single stroke has nothing to fill.
                            self.out.push(Path { filled: false, open: true, curved, colour: st.stroke, points });
                        }
                    }
                }
                "n" => {
                    subpaths.clear();
                    curved = false;
                }
                "Do" if depth < 12 => {
                    let Some(name) = op.operands.first().and_then(|o| o.as_name().ok()) else { continue };
                    let Some(xo) = res.and_then(|r| r.get(b"XObject").ok()).map(|o| deref(self.doc, o)).and_then(|o| o.as_dict().ok()) else { continue };
                    let Some(Object::Stream(s)) = xo.get(name).ok().map(|o| deref(self.doc, o)) else { continue };
                    if s.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form".as_slice()) {
                        continue;
                    }
                    let fm = s.dict.get(b"Matrix").ok().and_then(|o| o.as_array().ok()).map(|a| nums(a)).filter(|a| a.len() == 6).map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |a| [a[0], a[1], a[2], a[3], a[4], a[5]]);
                    let inner = s.dict.get(b"Resources").ok().map(|o| deref(self.doc, o)).and_then(|o| o.as_dict().ok()).or(res);
                    let bytes = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
                    // (A marker drawn as a form takes the colours set before it.)
                    self.run(&bytes, inner, State { ctm: mul(fm, st.ctm), ..st }, depth + 1);
                }
                _ => {}
            }
        }
    }
}

/// The boxes (user space) of everything drawn as lines and shapes on `page`.
pub(crate) fn drawn_boxes(doc: &Document, page: u32) -> Vec<[f64; 4]> {
    let Some(page_id) = doc.get_pages().get(&page).copied() else { return vec![] };
    let res = crate::inspect::inherited_attr(doc, page_id, b"Resources").map(|o| deref(doc, o)).and_then(|o| o.as_dict().ok());
    let mut w = Walker { doc, out: Vec::new() };
    w.run(&doc.get_page_content(page_id), res, State { ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], stroke: [0.0; 3], fill: [0.0; 3] }, 0);
    w.out.iter().map(|p| p.points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])).collect()
}

/// The data series drawn inside `area` (page fractions from the top-left: x0, y0, x1, y1) of
/// page `page`. Axis lines, ticks and frames (straight horizontal or vertical strokes) and
/// filled areas larger than a marker are left out.
pub fn series_in(doc: &Document, page: u32, area: [f64; 4]) -> Result<Vec<Series>> {
    let page_id: ObjectId = *doc.get_pages().get(&page).ok_or(GlyphbindError::InvalidPage { page, total: doc.get_pages().len() as u32 })?;
    let res = crate::inspect::inherited_attr(doc, page_id, b"Resources").map(|o| deref(doc, o)).and_then(|o| o.as_dict().ok());
    let mut w = Walker { doc, out: Vec::new() };
    w.run(&doc.get_page_content(page_id), res, State { ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], stroke: [0.0; 3], fill: [0.0; 3] }, 0);
    let [x0, y0, x1, y1] = [area[0].min(area[2]), area[1].min(area[3]), area[0].max(area[2]), area[1].max(area[3])];
    let inside = |p: &(f64, f64)| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1;
    let marker_max = 0.045 * (x1 - x0).max(y1 - y0);
    // By colour: the markers and the lines.
    type Marks = Vec<((f64, f64), Symbol)>;
    let mut colours: Vec<([f32; 3], bool, Marks, Vec<Vec<(f64, f64)>>)> = Vec::new();
    let mut entry = |colour: [f32; 3], markers: bool| {
        let i = colours.iter().position(|s| s.1 == markers && s.0.iter().zip(colour).all(|(a, b)| (a - b).abs() < 0.02)).unwrap_or(colours.len());
        if i == colours.len() {
            colours.push((colour, markers, vec![], vec![]));
        }
        i
    };
    let mut found: Vec<(usize, Option<Symbol>, Vec<(f64, f64)>)> = Vec::new();
    let mut drawn = w.out.into_iter().peekable();
    while let Some(mut path) = drawn.next() {
        let filled = path.filled;
        let fr: Vec<(f64, f64)> = path.points.iter().filter_map(|(x, y)| crate::stamp::page_user_to_frac(doc, page, *x, *y).ok()).collect();
        if !fr.iter().any(inside) {
            continue;
        }
        let [bx0, by0, bx1, by1] = bounds(&fr);
        let small = (bx1 - bx0).max(by1 - by0) <= marker_max;
        let closed = fr.len() >= 3 && {
            let (a, b) = (fr[0], fr[fr.len() - 1]);
            (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-6
        };
        // "+" and "×": two strokes.
        if let Some((name, other)) = drawn.peek().filter(|_| small).and_then(|n| Some((cross(&path, n)?, n.points.clone()))) {
            drawn.next();
            let all: Vec<(f64, f64)> = path.points.iter().copied().chain(other).collect();
            let centre = ((bx0 + bx1) / 2.0, (by0 + by1) / 2.0);
            if inside(&centre) {
                found.push((entry(path.colour, true), Some(Symbol::new(name, true, &all)), vec![centre]));
            }
            continue;
        }
        if small && (filled || closed) {
            // (A point on the plot's frame is a point, though half its marker is outside.)
            let centre = ((bx0 + bx1) / 2.0, (by0 + by1) / 2.0);
            if (x0 - 1e-3..=x1 + 1e-3).contains(&centre.0) && (y0 - 1e-3..=y1 + 1e-3).contains(&centre.1) {
                // Its fill and its outline drawn one after the other are one symbol; one filled
                // with white has the colour of its outline.
                let whole = bounds(&path.points);
                if let Some(line) = drawn.next_if(|n| n.filled != filled && bounds(&n.points).iter().zip(whole).all(|(a, b)| (a - b).abs() < 0.01)) {
                    path.open = filled && white(path.colour) || !filled && white(line.colour);
                    if filled && path.open {
                        path.colour = line.colour;
                    }
                }
                let symbol = Symbol::of(&path);
                // (Up on the page is down in fractions from the top.)
                let centre = (centre.0 + symbol.off.0 * (bx1 - bx0), centre.1 - symbol.off.1 * (by1 - by0));
                found.push((entry(path.colour, true), Some(symbol), vec![centre]));
            }
            continue;
        }
        // Axis lines, ticks, gridlines and frames are straight horizontal or vertical.
        let straight = (bx1 - bx0) < 1e-4 || (by1 - by0) < 1e-4 || (fr.len() == 5 && closed);
        if filled || straight || fr.len() < 3 {
            continue;
        }
        // A curve that runs out of the area (past the axis limits) keeps its points inside.
        let fr: Vec<(f64, f64)> = fr.into_iter().filter(inside).collect();
        if fr.len() < 3 {
            continue;
        }
        found.push((entry(path.colour, false), None, fr));
    }
    for (i, symbol, points) in found {
        match symbol {
            Some(s) => colours[i].2.push((points[0], s)),
            // A curve drawn in pieces goes on where the last one ended.
            None => match colours[i].3.last_mut().filter(|l| l.last().is_some_and(|e| (e.0 - points[0].0).hypot(e.1 - points[0].1) < 5e-4)) {
                Some(l) => l.extend(points),
                None => colours[i].3.push(points),
            },
        }
    }
    let mut series: Vec<Series> = colours.into_iter().flat_map(|(colour, markers, marks, lines)| if markers { by_symbol(colour, marks) } else { by_line(colour, lines) }).collect();
    series.retain(|s| s.points.len() >= 2);
    Ok(series)
}

/// A number printed on the page: its value, its centre and its right edge (page fractions from
/// the top-left).
#[derive(Debug, Clone, Copy)]
struct Label {
    value: f64,
    x: f64,
    y: f64,
    right: f64,
}

/// Numbers printed on page `page`: glyphs joined into words (same line, small gaps), kept when
/// the word reads as a number ("0", "−2.5", "1e3", and powers such as 10⁴ or 10⁻²).
/// `turned`: those that read up the page (R prints the y axis so).
fn number_labels(doc: &Document, page: u32, drawn: &[[f64; 4]], turned: bool) -> Vec<Label> {
    let Ok(mut glyphs) = crate::text::page_glyphs(doc, page) else { return vec![] };
    glyphs.retain(|g| (if turned { g.dir.1 } else { g.dir.0 }) > 0.9 && !g.text.trim().is_empty());
    // Turned ones are looked at as if they stood upright.
    let upright = |b: &[f64; 4]| if turned { [b[1], -b[2], b[3], -b[0]] } else { *b };
    glyphs.iter_mut().for_each(|g| g.bbox = upright(&g.bbox));
    let drawn: Vec<[f64; 4]> = drawn.iter().map(upright).collect();
    glyphs.sort_by(|a, b| (b.bbox[1] / 2.0).round().partial_cmp(&(a.bbox[1] / 2.0).round()).unwrap_or(std::cmp::Ordering::Equal).then(a.bbox[0].partial_cmp(&b.bbox[0]).unwrap_or(std::cmp::Ordering::Equal)));
    let mut words: Vec<(String, [f64; 4], f64)> = Vec::new();
    for g in glyphs {
        let joined = words.last_mut().is_some_and(|(t, b, _)| {
            let h = (b[3] - b[1]).max(g.size * 0.5).max(1.0);
            let same_line = (g.bbox[1] - b[1]).abs() < h * 0.4;
            let gap = g.bbox[0] - b[2];
            if same_line && gap > -h * 0.3 && gap < g.size * 0.25 {
                t.push_str(&g.text);
                *b = [b[0].min(g.bbox[0]), b[1].min(g.bbox[1]), b[2].max(g.bbox[2]), b[3].max(g.bbox[3])];
                true
            } else {
                false
            }
        });
        if !joined {
            words.push((g.text.clone(), g.bbox, g.size));
        }
    }
    // The left end of a minus sign drawn as a shape in front of a number: matplotlib does so.
    let minus = |b: &[f64; 4], size: f64| {
        drawn.iter().find(|m| {
            let (w, h, gap) = (m[2] - m[0], m[3] - m[1], b[0] - m[2]);
            (0.3..0.95).contains(&(w / size)) && (0.02..0.2).contains(&(h / size)) && (-0.15..0.35).contains(&(gap / size)) && m[1] > b[1] && m[3] < b[3]
        }).map(|m| m[0])
    };
    // The exponent of a "10": a smaller whole number, raised, right behind it.
    let exponent = |t: &str, b: &[f64; 4], size: f64| {
        let h = (b[3] - b[1]).max(1.0);
        words.iter().enumerate().filter(|(_, (e, c, small))| t == "10" && *small < size * 0.9 && c[1] > b[1] + h * 0.1 && c[1] < b[3] && !e.contains(['.', ','])).find_map(|(i, (e, c, small))| {
            let sign = minus(c, *small);
            let near = (sign.unwrap_or(c[0]) - b[2]).abs() < h * 0.3;
            near.then_some(())?;
            Some((crate::measure::parse_number(e)? * if sign.is_some() { -1.0 } else { 1.0 }, c[2], i))
        })
    };
    // (An exponent is no label of its own.)
    let raised: Vec<usize> = words.iter().filter_map(|(t, b, size)| exponent(t, b, *size)).map(|e| e.2).collect();
    words
        .iter()
        .enumerate()
        .filter(|(i, _)| !raised.contains(i))
        .filter_map(|(_, (t, b, size))| {
            let mut value = crate::measure::parse_number(t)?;
            let mut end = b[2];
            if let Some((e, right, _)) = exponent(t, b, *size) {
                (value, end) = (10f64.powf(e), right);
            }
            let sign = minus(b, *size);
            if sign.is_some() {
                value = -value;
            }
            let frac = |x: f64, y: f64| if turned { crate::stamp::page_user_to_frac(doc, page, -y, x) } else { crate::stamp::page_user_to_frac(doc, page, x, y) }.ok();
            let (x, y) = frac((sign.unwrap_or(b[0]) + end) / 2.0, (b[1] + b[3]) / 2.0)?;
            let (right, _) = if turned { (x, y) } else { frac(end, b[1])? };
            Some(Label { value, x, y, right })
        })
        .collect()
}

/// An axis from labels along it (`pos` = the label's position along the axis), by least squares
/// through all of them; it is logarithmic when the values fit a log scale clearly better.
fn axis_from(labels: &[(f64, f64)]) -> Option<crate::measure::Axis> {
    let mut l: Vec<(f64, f64)> = labels.to_vec();
    l.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    l.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4);
    if l.len() < 2 {
        return None;
    }
    let (a, b) = (l[0], l[l.len() - 1]);
    if (b.0 - a.0).abs() < 1e-3 || a.1 == b.1 {
        return None;
    }
    // The line through the labels (its ends), and how far the worst label is from it.
    let line = |f: &dyn Fn(f64) -> f64| -> (f64, f64, f64) {
        let n = l.len() as f64;
        let (mp, mv) = (l.iter().map(|p| p.0).sum::<f64>() / n, l.iter().map(|p| f(p.1)).sum::<f64>() / n);
        let slope = l.iter().map(|p| (p.0 - mp) * (f(p.1) - mv)).sum::<f64>() / l.iter().map(|p| (p.0 - mp).powi(2)).sum::<f64>();
        let at = |p: f64| mv + slope * (p - mp);
        let worst = l.iter().map(|p| ((f(p.1) - at(p.0)) / (f(b.1) - f(a.1))).abs()).fold(0.0, f64::max);
        (at(a.0), at(b.0), worst)
    };
    let lin = line(&|v| v);
    let log = l.iter().all(|(_, v)| *v > 0.0).then(|| line(&|v: f64| v.log10())).filter(|g| (l.len() >= 3 && g.2 < lin.2 * 0.5) || powers(&l));
    let (from, to, worst) = log.unwrap_or(lin);
    // Numbers that are not an evenly spaced scale (e.g. a legend) are not an axis.
    let v = |x: f64| if log.is_some() { 10f64.powf(x) } else { x };
    (worst < 0.05).then_some(crate::measure::Axis { a: (a.0, v(from)), b: (b.0, v(to)), log: log.is_some() })
}

/// Two labels that are powers of ten a hundred times or more apart: a log axis with few labels.
fn powers(l: &[(f64, f64)]) -> bool {
    let whole = |v: f64| (v.log10() - v.log10().round()).abs() < 1e-9;
    l.len() == 2 && l.iter().all(|p| whole(p.1)) && (l[0].1 / l[1].1).log10().abs() > 1.5
}

/// The labels' places moved to the tick marks drawn at them. A label stands only roughly at its
/// tick (a font's box is not centred on its digits), and the points are read against the ticks.
/// `ticks` are places and lengths: the numbers stand at the longer ones, so those are tried first.
fn at_ticks(labels: Vec<(f64, f64)>, ticks: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut lengths: Vec<f64> = ticks.iter().map(|t| t.1).collect();
    lengths.sort_by(|a, b| b.total_cmp(a));
    lengths.dedup_by(|a, b| (*a - *b).abs() < 0.05 * *b);
    let of = |len: f64| ticks.iter().filter(|t| (t.1 - len).abs() < 0.05 * len).map(|t| t.0).collect::<Vec<f64>>();
    lengths.into_iter().find_map(|len| at_marks(&labels, &of(len))).unwrap_or(labels)
}

fn at_marks(labels: &[(f64, f64)], ticks: &[f64]) -> Option<Vec<(f64, f64)>> {
    let near = |p: f64| ticks.iter().copied().min_by(|a, b| (a - p).abs().total_cmp(&(b - p).abs()));
    let spacing = labels.iter().enumerate().flat_map(|(i, a)| labels[i + 1..].iter().map(move |b| (a.0 - b.0).abs())).fold(f64::MAX, f64::min);
    let moved: Vec<(f64, f64)> = labels.iter().filter_map(|(p, v)| near(*p).map(|t| (t, *v))).collect();
    let off: Vec<f64> = moved.iter().zip(labels).map(|(m, l)| m.0 - l.0).collect();
    let (lo, hi) = off.iter().fold((f64::MAX, f64::MIN), |a, o| (a.0.min(*o), a.1.max(*o)));
    // Every label has its tick, all shifted alike.
    (moved.len() == labels.len() && !labels.is_empty() && lo.abs().max(hi.abs()) < 0.2 * spacing && hi - lo < 0.1 * spacing).then_some(moved)
}

/// Finds a plot's axes from the numbers printed along it, for the data area `area` (page
/// fractions x0, y0, x1, y1, as dragged): tick labels under the area are the x axis, labels to
/// its left the y axis. None when either cannot be read (pictures).
pub fn find_axes(doc: &Document, page: u32, area: [f64; 4]) -> Option<(crate::measure::Axis, crate::measure::Axis)> {
    let drawn = drawn_boxes(doc, page);
    let area = on_frame(doc, page, area, &drawn);
    let (x, y) = axes_of(doc, page, area, number_labels(doc, page, &drawn, false), &drawn, false);
    if let (Some(x), Some(y)) = (x, y) {
        return Some((x, y));
    }
    let (tx, ty) = axes_of(doc, page, area, number_labels(doc, page, &drawn, true), &drawn, false);
    Some((x.or(tx)?, y.or(ty)?))
}

/// Like [`find_axes`], for numbers that are shapes or part of a picture: they are read from the
/// page as it looks (`engine`: see `ocr::label_reader`). A misread digit gives a wrong scale, so
/// each axis needs three numbers or more that agree with one another.
pub fn read_axes(doc: &Document, snapshot: &crate::render::RenderSnapshot, page: u32, area: [f64; 4], engine: &std::path::Path) -> Option<(crate::measure::Axis, crate::measure::Axis)> {
    let img = snapshot.render_page(page, 4.0).ok()?;
    let (iw, ih) = (img.width as f64, img.height as f64);
    let drawn = drawn_boxes(doc, page);
    let area = on_frame(doc, page, area, &drawn);
    let [x0, y0, x1, y1] = [area[0].min(area[2]) * iw, area[1].min(area[3]) * ih, area[0].max(area[2]) * iw, area[1].max(area[3]) * ih];
    let (w, h) = (x1 - x0, y1 - y0);
    // Under the area and left of it: at most 60 points, room for the numbers and the title.
    let below = [x0 - 0.08 * w, y1 + 2.0, x1 + 0.08 * w, y1 + (0.25 * h).min(160.0)];
    let left = [x0 - (0.35 * w).min(240.0), y0 - 0.06 * h, x0 - 2.0, y1 + 0.06 * h];
    let mut labels = numbers_seen(&img, below, false, engine);
    labels.extend(numbers_seen(&img, left, false, engine));
    let (x, y) = axes_of(doc, page, area, labels, &drawn, true);
    let x = x?;
    // (Or set to be read up the page, as R does.)
    Some((x, y.or_else(|| axes_of(doc, page, area, numbers_seen(&img, left, true, engine), &drawn, true).1)?))
}

/// The numbers in a part of a rendered page (pixels), read by `engine`; `turned`: those that read
/// up the page.
fn numbers_seen(img: &crate::render::RenderedPage, r: [f64; 4], turned: bool, engine: &std::path::Path) -> Vec<Label> {
    let (x0, y0) = (r[0].max(0.0) as u32, r[1].max(0.0) as u32);
    let (x1, y1) = ((r[2].max(0.0) as u32).min(img.width), (r[3].max(0.0) as u32).min(img.height));
    if x1 <= x0 + 20 || y1 <= y0 + 20 {
        return vec![];
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let mut gray = Vec::with_capacity((w * h) as usize);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * img.width + x) * 4) as usize;
            gray.push(((img.rgba[i] as u32 * 3 + img.rgba[i + 1] as u32 * 6 + img.rgba[i + 2] as u32) / 10) as u8);
        }
    }
    // Turned clockwise, they stand upright.
    let (deep, across) = (h, w);
    let (gray, w, h) = if turned { ((0..across).flat_map(|x| (0..deep).rev().map(move |y| (x, y))).map(|(x, y)| gray[(y * across + x) as usize]).collect(), h, w) } else { (gray, w, h) };
    let mut out = Vec::new();
    for (text, b, _) in crate::scalebar::ocr_words(engine, &gray, w, h) {
        const RAISED: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹";
        let text: String = text.trim().chars().map(|c| match c {
            '−' | '–' | '—' | '⁻' => '-',
            c => RAISED.chars().zip('0'..='9').find(|(r, _)| *r == c).map_or(c, |(_, d)| d),
        }).collect();
        // The signs are taken from the picture. ("00" lost its point.)
        let digits = text.replace('-', "");
        if digits.len() > 1 && digits.starts_with('0') && !digits.starts_with(['.', ',']) && !digits[1..].starts_with(['.', ',']) || !digits.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
            continue;
        }
        let Some(Ink { bbox: ink, dash, points, commas, digits: seen, raised }) = ink_of(&gray, w, h, b) else { continue };
        // The point must be there to see, as read. A comma, which goes below the line, may be read
        // as a point: "10,000" is not 10.
        let marks: String = digits.chars().filter(|c| !c.is_ascii_digit()).collect();
        if points + commas != marks.len() {
            continue;
        }
        let digits = if commas == marks.len() { digits.replace('.', ",") } else { digits };
        let sign = |minus: bool| if minus { -1.0 } else { 1.0 };
        let value = match raised {
            // A power of ten: "10²" is read as "102".
            Some((n, minus)) => digits.strip_prefix("10").filter(|e| n > 0 && e.len() == n).and_then(|e| e.parse::<i32>().ok()).map(|e| 10f64.powi(sign(minus) as i32 * e)),
            // (Where it could be one, every digit must stand by itself.)
            None => crate::measure::parse_number(&digits).filter(|_| !(digits.starts_with("10") && digits.len() < 5) || seen == digits.len() - marks.len()).map(|v| v * sign(dash)),
        };
        let Some(value) = value else { continue };
        let at = |x: f64, whole: u32, from: u32| (x + from as f64) / whole as f64;
        let (x, y) = ((ink[0] + ink[2]) / 2.0, (ink[1] + ink[3]) / 2.0);
        // (Back to where they stand on the page.)
        let (x, y, right) = if turned { (y, deep as f64 - x, y) } else { (x, y, ink[2]) };
        out.push(Label { value, x: at(x, img.width, x0), y: at(y, img.height, y0), right: at(right, img.width, x0) });
    }
    out
}

/// A number as printed, in dark on light.
struct Ink {
    bbox: [f64; 4],
    /// It begins with a minus sign.
    dash: bool,
    /// Decimal points.
    points: usize,
    commas: usize,
    digits: usize,
    /// An exponent: its digits and whether it is negative.
    raised: Option<(usize, bool)>,
}

/// What is printed in the box `b` around a number.
fn ink_of(gray: &[u8], w: u32, h: u32, b: [f64; 4]) -> Option<Ink> {
    let tall = (b[3] - b[1]).max(4.0);
    let clip = |v: f64, max: u32| v.max(0.0).min(max as f64) as usize;
    // (A comma hangs below the line.)
    let (y0, y1) = (clip(b[1], h), clip(b[3] + 0.15 * tall, h));
    let (from, to) = (clip(b[0] - 1.2 * tall, w), clip(b[2] + 0.4 * tall, w));
    let dark = |x: usize, y: usize| gray[y * w as usize + x] < 140;
    // Characters: runs of columns with ink, each with its top and bottom.
    let mut chars: Vec<[usize; 4]> = Vec::new();
    for x in from..to {
        let ink: Vec<usize> = (y0..y1).filter(|y| dark(x, *y)).collect();
        let (Some(a), Some(z)) = (ink.first().copied(), ink.last().copied()) else { continue };
        match chars.last_mut().filter(|c| c[2] == x) {
            Some(c) => *c = [c[0], c[1].min(a), x + 1, c[3].max(z + 1)],
            None => chars.push([x, a, x + 1, z + 1]),
        }
    }
    let size = chars.iter().map(|c| c[3] - c[1]).max()? as f64;
    let (top, bottom) = (chars.iter().filter(|c| (c[3] - c[1]) as f64 > 0.7 * size).map(|c| c[1]).min()?, chars.iter().filter(|c| (c[3] - c[1]) as f64 > 0.7 * size).map(|c| c[3]).max()?);
    // From the character at the middle of the box outwards while the gaps are small.
    let mid = (b[0] + b[2]) / 2.0;
    let k = (0..chars.len()).min_by(|i, j| ((chars[*i][0] + chars[*i][2]) as f64 / 2.0 - mid).abs().total_cmp(&((chars[*j][0] + chars[*j][2]) as f64 / 2.0 - mid).abs()))?;
    let (mut i, mut j) = (k, k);
    while i > 0 && ((chars[i][0] - chars[i - 1][2]) as f64) < 0.4 * size {
        i -= 1;
    }
    while j + 1 < chars.len() && ((chars[j + 1][0] - chars[j][2]) as f64) < 0.4 * size {
        j += 1;
    }
    let flat = |c: &[usize; 4]| (c[3] - c[1]) as f64 <= 0.25 * size;
    // (A tick of the axis behind the number is no part of it.)
    while j > i && flat(&chars[j]) {
        j -= 1;
    }
    let chars = &chars[i..=j];
    // Cut off at the edge of the picture: "0" may be all that is left of "0.5".
    if chars[0][0] == 0 || chars[chars.len() - 1][2] >= w as usize || chars.iter().any(|c| c[1] == 0 || c[3] >= h as usize) {
        return None;
    }
    let middle = |c: &[usize; 4]| ((c[1] + c[3]) as f64 / 2.0 - top as f64) / (bottom - top).max(1) as f64;
    let dash = chars.len() > 1 && flat(&chars[0]) && (0.3..0.8).contains(&middle(&chars[0])) && (chars[0][2] - chars[0][0]) as f64 > 0.25 * size;
    let first = chars.iter().find(|c| !flat(c) && (c[1] as f64) < top as f64 + 0.5 * size)?;
    let (foot, high) = (first[3] as f64, (first[3] - first[1]) as f64);
    let mark = |c: &&[usize; 4]| c[1] as f64 > foot - 0.35 * high && ((c[2] - c[0]) as f64) < 0.35 * high;
    let commas = chars.iter().filter(mark).filter(|c| c[3] as f64 > foot + 0.08 * high).count();
    let points = chars.iter().filter(mark).count() - commas;
    // Beside the first digit, an exponent ends well above the foot of the line.
    let above = |c: &&[usize; 4]| c[3] as f64 + 0.2 * ((first[3] - first[1]) as f64) < first[3] as f64 && c[0] > first[2];
    let (minus, high): (Vec<&[usize; 4]>, Vec<&[usize; 4]>) = chars.iter().filter(above).partition(|c| flat(c));
    let bbox = [chars[0][0] as f64, top as f64, chars[chars.len() - 1][2] as f64, bottom as f64];
    Some(Ink { bbox, dash, points, commas, digits: chars.iter().filter(|c| !flat(c) && !mark(c)).count(), raised: (!minus.is_empty() || !high.is_empty()).then_some((high.len(), !minus.is_empty())) })
}

/// A box dragged by hand, moved onto the plot's own frame: each side goes to the nearest line
/// along it within 8 points.
fn on_frame(doc: &Document, page: u32, area: [f64; 4], drawn: &[[f64; 4]]) -> [f64; 4] {
    let a = [area[0].min(area[2]), area[1].min(area[3]), area[0].max(area[2]), area[1].max(area[3])];
    // Eight points as a part of the page (its size, as it is turned on screen).
    let (Ok(p), Ok(q)) = (crate::stamp::page_user_to_frac(doc, page, 0.0, 0.0), crate::stamp::page_user_to_frac(doc, page, 8.0, 8.0)) else { return a };
    let near = [(p.0 - q.0).abs(), (p.1 - q.1).abs()];
    let mut out = a;
    let mut best = [near[0], near[1], near[0], near[1]];
    for b in drawn {
        let (Ok(p), Ok(q)) = (crate::stamp::page_user_to_frac(doc, page, b[0], b[1]), crate::stamp::page_user_to_frac(doc, page, b[2], b[3])) else { continue };
        let b = [p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)];
        for side in 0..4 {
            // Along the other direction it runs beside most of the box.
            let o = 1 - side % 2;
            let beside = b[o + 2].min(a[o + 2]) - b[o].max(a[o]);
            for at in [b[side % 2], b[side % 2 + 2]] {
                let d = (at - a[side]).abs();
                if beside > 0.7 * (a[o + 2] - a[o]) && d < best[side] {
                    (best[side], out[side]) = (d, at);
                }
            }
        }
    }
    out
}

/// The axes from the numbers around the area and the ticks drawn at it. `strict`: the numbers
/// were read from a picture.
fn axes_of(doc: &Document, page: u32, area: [f64; 4], labels: Vec<Label>, drawn: &[[f64; 4]], strict: bool) -> (Option<crate::measure::Axis>, Option<crate::measure::Axis>) {
    let [x0, y0, x1, y1] = [area[0].min(area[2]), area[1].min(area[3]), area[0].max(area[2]), area[1].max(area[3])];
    let (w, h) = (x1 - x0, y1 - y0);
    // The row of numbers just under the area (or on its bottom edge) with the most labels.
    let below: Vec<Label> = labels.iter().copied().filter(|l| l.x >= x0 - 0.05 * w && l.x <= x1 + 0.05 * w && l.y > y1 - 0.04 * h && l.y < y1 + 0.25 * h).collect();
    let most = |of: &[Label], at: fn(&Label) -> f64, near: f64| of.iter().map(|l| (of.iter().filter(|m| (at(m) - at(l)).abs() < near).count(), at(l))).fold(None, |b: Option<(usize, f64)>, n| if b.is_none_or(|b| n.0 > b.0) { Some(n) } else { b }).map(|b| b.1);
    let row = most(&below, |l| l.y, 0.005);
    let xs: Vec<(f64, f64)> = below.iter().filter(|l| row.is_some_and(|row| (l.y - row).abs() < 0.005)).map(|l| (l.x, l.value)).collect();
    // The column of numbers just left of the area: they end at the same place (or, set from
    // the left, all are taken).
    // (Not those of the row under the x axis: its first number is close to them.)
    let left: Vec<Label> = labels.iter().copied().filter(|l| row.is_none_or(|row| (l.y - row).abs() > 0.005 || row < y1 + 0.02 * h)).filter(|l| l.y >= y0 - 0.05 * h && l.y <= y1 + 0.05 * h && l.x < x0 + 0.04 * w && l.x > x0 - 0.35 * w).collect();
    let column = most(&left, |l| l.right, 0.01);
    let aligned: Vec<&Label> = left.iter().filter(|l| column.is_some_and(|c| (l.right - c).abs() < 0.01)).collect();
    let ys: Vec<(f64, f64)> = if aligned.len() >= 2 { aligned.into_iter().map(|l| (l.y, l.value)).collect() } else { left.iter().map(|l| (l.y, l.value)).collect() };
    // Tick marks (and gridlines) that end at the area's bottom or left edge.
    let (mut tx, mut ty) = (Vec::new(), Vec::new());
    for b in drawn {
        let (Ok(p), Ok(q)) = (crate::stamp::page_user_to_frac(doc, page, b[0], b[1]), crate::stamp::page_user_to_frac(doc, page, b[2], b[3])) else { continue };
        let (bx, by) = ((p.0.min(q.0), p.0.max(q.0)), (p.1.min(q.1), p.1.max(q.1)));
        if bx.1 - bx.0 < 1e-4 && by.1 > by.0 && by.1 > y1 - 0.06 * h && by.0 < y1 + 0.06 * h {
            tx.push((bx.0, by.1 - by.0));
        } else if by.1 - by.0 < 1e-4 && bx.1 > bx.0 && bx.0 < x0 + 0.06 * w && bx.1 > x0 - 0.06 * w {
            ty.push((by.0, bx.1 - bx.0));
        }
    }
    // A number of the other axis or of a legend can stand in line with the labels: one may be
    // left out when the others then fit exactly.
    let axis = |l: Vec<(f64, f64)>, ticks: &[(f64, f64)]| {
        let agree = |at: &[(f64, f64)], a: &crate::measure::Axis| {
            let f = |v: f64| if a.log { v.log10() } else { v };
            at.iter().all(|(p, v)| (f(a.value(*p)) - f(*v)).abs() < 0.01 * (f(a.b.1) - f(a.a.1)).abs())
        };
        // Three different numbers or more.
        let several = |at: &[(f64, f64)]| at.iter().enumerate().filter(|(i, a)| at[..*i].iter().all(|b| a.1 != b.1 && (a.0 - b.0).abs() > 1e-3)).count() >= 3;
        let all = at_ticks(l.clone(), ticks);
        axis_from(&all).filter(|a| !strict || several(&all) && agree(&all, a)).or_else(|| {
            (0..l.len()).filter(|_| l.len() >= 4).find_map(|i| {
                let rest: Vec<(f64, f64)> = l.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| *p).collect();
                let at = at_ticks(rest, ticks);
                axis_from(&at).filter(|a| (!strict || several(&at)) && agree(&at, a))
            })
        })
    };
    (axis(xs, &tx), axis(ys, &ty))
}

/// The series as CSV values through the two axes: series, x, y.
pub fn series_csv(series: &[Series], x: &crate::measure::Axis, y: &crate::measure::Axis) -> String {
    let mut out = String::from("series,x,y\n");
    for s in series {
        for p in &s.points {
            out.push_str(&format!("{},{},{}\n", s.name(), x.text(p.0), y.text(p.1)));
        }
    }
    out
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

    #[test]
    fn curves_past_the_area_and_open_markers_are_read() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let id = *doc.get_pages().get(&1).unwrap();
        // A curve whose last point is above the area, and two triangle outlines closed by h / s.
        let ops = "1 0 0 RG 100 100 m 150 180 l 200 300 l 250 700 l S 0 0 1 RG 300 200 m 306 200 l 303 206 l h S 350 200 m 356 200 l 353 206 l s";
        let sid = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), ops.as_bytes().to_vec()));
        doc.get_object_mut(id).unwrap().as_dict_mut().unwrap().set("Contents", sid);
        let all = series_in(&doc, 1, [0.1, 0.5, 0.9, 0.95]).unwrap();
        assert_eq!(all.iter().map(|s| (s.markers, s.points.len())).collect::<Vec<_>>(), vec![(false, 3), (true, 2)], "{all:?}");
    }

    #[test]
    fn plots_of_matplotlib_keep_colours_and_signs() {
        // Markers as a form painted in the colour set before it; minus signs drawn as shapes;
        // ticks a little beside the middle of their numbers.
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let id = *doc.get_pages().get(&1).unwrap();
        let dot = doc.add_object(lopdf::Stream::new(lopdf::dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![(-5).into(), (-5).into(), 5.into(), 5.into()] }, b"-3 0 m 0 3 l 3 0 l 0 -3 l h B".to_vec()));
        let mut ops = String::new();
        for (c, x, y) in [("1 0 0", 200, 300), ("1 0 0", 300, 400), ("0 0 1", 250, 350), ("0 0 1", 350, 250)] {
            ops += &format!("q {c} RG {c} rg 1 0 0 1 {x} {y} cm /M0 Do Q ");
        }
        for k in 0..3 {
            let (x, y) = (100 + 200 * k, 200 + 100 * k);
            ops += &format!("0 G {x} 200 m {x} 195 l S 100 {y} m 95 {y} l S ");
        }
        // The minus signs of the two lower y labels.
        ops += "0 g 70 201 6 0.8 re f 70 301 6 0.8 re f";
        let sid = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), ops.into_bytes()));
        let page = doc.get_object_mut(id).unwrap().as_dict_mut().unwrap();
        page.set("Contents", sid);
        page.set("Resources", lopdf::dictionary! { "XObject" => lopdf::dictionary! { "M0" => dot } });
        let style = crate::stamp::TextStyle { size: 10.0, ..Default::default() };
        for (x, y, t) in [(96.0, 180.0, "0"), (296.0, 180.0, "5"), (494.0, 180.0, "10"), (78.0, 206.0, "4"), (78.0, 306.0, "2"), (78.0, 406.0, "0")] {
            crate::stamp::add_text_at(&mut doc, 1, x / 600.0, 1.0 - y / 800.0, t, &style).unwrap();
        }
        let area = [100.0 / 600.0, 0.5, 500.0 / 600.0, 0.75];
        let s = series_in(&doc, 1, area).unwrap();
        assert_eq!(s.iter().map(|s| (s.name(), s.points.len())).collect::<Vec<_>>(), vec![("#ff0000 markers".to_string(), 2), ("#0000ff markers".to_string(), 2)]);
        // (A box dragged a little beside the frame does as well.)
        let (x, y) = find_axes(&doc, 1, [area[0] + 0.005, area[1], area[2], area[3] - 0.005]).expect("axes");
        let (px, py) = s[0].points[0];
        assert!((x.value(px) - 2.5).abs() < 1e-3 && (y.value(py) + 2.0).abs() < 1e-3, "{} {}", x.value(px), y.value(py));
        // The same from the look of the page, as where the numbers are shapes.
        let look = crate::render::RenderSnapshot::from_document(&doc).unwrap();
        let (x, y) = read_axes(&doc, &look, 1, area, &crate::ocr::label_reader()).expect("axes seen");
        assert!((x.value(px) - 2.5).abs() < 1e-3 && (y.value(py) + 2.0).abs() < 1e-3, "seen {} {}", x.value(px), y.value(py));
    }

    #[test]
    fn symbols_of_one_colour_are_kept_apart() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let id = *doc.get_pages().get(&1).unwrap();
        let mut ops = String::from("0 G 0 g ");
        for (k, x) in [150, 250, 350].into_iter().enumerate() {
            let y = 500 + 20 * k;
            ops += &format!("{} {} 5 5 re f ", x - 2, y);
            // An open diamond: white, then its outline. A cross. A plus drawn as "fill and stroke".
            let d = format!("{x} {} m {} 460 l {x} 463 l {} 460 l h", 457, x + 3, x - 3);
            ops += &format!("1 g {d} f 0 g {d} S ");
            ops += &format!("{0} 420 m {1} 426 l {0} 426 m {1} 420 l S ", x - 3, x + 3);
            ops += &format!("{} 400 m {} 400 l {x} 397 m {x} 403 l B ", x - 3, x + 3);
        }
        ops += "120 350 m 300 360 l 480 350 l S 120 330 m 300 340 l 480 330 l S";
        let sid = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), ops.into_bytes()));
        doc.get_object_mut(id).unwrap().as_dict_mut().unwrap().set("Contents", sid);
        let s = series_in(&doc, 1, [100.0 / 600.0, 200.0 / 800.0, 500.0 / 600.0, 500.0 / 800.0]).unwrap();
        let got: Vec<(&str, usize)> = s.iter().map(|s| (s.kind.as_str(), s.points.len())).collect();
        assert_eq!(got, vec![("squares", 3), ("open diamonds", 3), ("crosses", 3), ("pluses", 3), ("line 1", 3), ("line 2", 3)]);
        let (x, y) = s[2].points[1];
        assert!((x * 600.0 - 250.0).abs() < 1e-3 && (800.0 - y * 800.0 - 423.0).abs() < 1e-3, "{x} {y}");
    }

    #[test]
    fn powers_of_ten_stand_at_the_long_ticks() {
        // Both axes run over 10⁰ to 10³, 100 points a decade; the labels are set 4 points off
        // their ticks, nearer to the small tick at 0.9.
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let id = *doc.get_pages().get(&1).unwrap();
        let mut ops = String::from("0 G ");
        for k in 0..30 {
            let at = 100.0 * (k / 9) as f64 + 100.0 * ((k % 9 + 1) as f64).log10();
            let len = if k % 9 == 0 { 6 } else { 3 };
            if at <= 300.0 {
                ops += &format!("{0} 200 m {0} {1} l S 100 {2} m {3} {2} l S ", 100.0 + at, 200 - len, 200.0 + at, 100 - len);
            }
        }
        let sid = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), ops.into_bytes()));
        doc.get_object_mut(id).unwrap().as_dict_mut().unwrap().set("Contents", sid);
        let (big, small) = (crate::stamp::TextStyle { size: 10.0, ..Default::default() }, crate::stamp::TextStyle { size: 6.0, ..Default::default() });
        for k in 0..4 {
            let at = 100.0 * k as f64;
            for (x, y) in [(86.0 + at, 185.0), (70.0, 201.0 + at)] {
                crate::stamp::add_text_at(&mut doc, 1, x / 600.0, 1.0 - y / 800.0, "10", &big).unwrap();
                crate::stamp::add_text_at(&mut doc, 1, (x + 11.4) / 600.0, 1.0 - (y + 1.0) / 800.0, &k.to_string(), &small).unwrap();
            }
        }
        let (x, y) = find_axes(&doc, 1, [100.0 / 600.0, 0.375, 400.0 / 600.0, 0.75]).expect("axes");
        assert!(x.log && y.log);
        let (vx, vy) = (x.value(250.0 / 600.0), y.value(1.0 - 350.0 / 800.0));
        assert!((vx.log10() - 1.5).abs() < 1e-3 && (vy.log10() - 1.5).abs() < 1e-3, "{vx} {vy}");
    }

    #[test]
    fn finds_axes_from_tick_labels() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let style = crate::stamp::TextStyle { size: 8.0, ..Default::default() };
        // Plot area x 0.2..0.8, y 0.2..0.6 (fractions from the top). x labels 0, 50, 100 under
        // it; y labels 1, 10, 100 (log) on its left.
        for (fx, t) in [(0.2, "0"), (0.5, "50"), (0.8, "100")] {
            crate::stamp::add_text_at(&mut doc, 1, fx - 0.005, 0.63, t, &style).unwrap();
        }
        for (fy, t) in [(0.6, "1"), (0.4, "10"), (0.2, "100")] {
            crate::stamp::add_text_at(&mut doc, 1, 0.15, fy + 0.004, t, &style).unwrap();
        }
        crate::stamp::add_text_at(&mut doc, 1, 0.3, 0.9, "Figure 3. Some caption 2024", &style).unwrap();
        let (x, y) = find_axes(&doc, 1, [0.2, 0.2, 0.8, 0.6]).expect("axes");
        assert!(!x.log && y.log, "{x:?} {y:?}");
        assert!((x.value(0.5) - 50.0).abs() < 3.0, "{}", x.value(0.5));
        assert!((y.value(0.4) - 10.0).abs() < 1.5, "{}", y.value(0.4));
        assert!(find_axes(&doc, 1, [0.05, 0.05, 0.1, 0.1]).is_none());
    }
}
