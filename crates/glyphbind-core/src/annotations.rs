//! Comments: sticky notes, area highlights and rectangles, as real PDF annotations
//! with appearance streams (so every viewer, including ours, draws them).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};

use std::collections::HashMap;

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref, encode_text_string};
use crate::stamp::frac_to_user;

#[derive(Debug, Clone)]
pub struct AnnotationInfo {
    pub page: u32,
    /// Position in the page's /Annots array.
    pub index: usize,
    pub subtype: String,
    pub contents: String,
    pub author: String,
    /// Index (in the same page's /Annots) of the comment this one replies to.
    pub reply_to: Option<usize>,
    /// Review status set on it (Accepted, Rejected, Cancelled, Completed), if any.
    pub status: Option<String>,
    /// Ticked with a check mark (Acrobat's "Mark with checkmark").
    pub checked: bool,
    /// Modification date as written (D:YYYYMMDD…).
    pub date: String,
    /// Where it sits on the page (/Rect, user space); zeros when the file gives none.
    pub rect: [f64; 4],
    /// The corners of the words a highlight, underline or strike-out covers (/QuadPoints).
    pub quads: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Markup {
    Highlight,
    Rectangle,
}

fn page_id(doc: &Document, page: u32) -> Result<ObjectId> {
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    pages.get(&page).copied().ok_or(GlyphbindError::InvalidPage { page, total })
}

/// The page's /Annots entries (empty when it has none).
pub(crate) fn page_annots(doc: &Document, page_id: ObjectId) -> Vec<Object> {
    annots(doc, page_id)
}

fn annots(doc: &Document, page_id: ObjectId) -> Vec<Object> {
    match doc.get_dictionary(page_id).ok().and_then(|d| d.get(b"Annots").ok()).map(|o| deref(doc, o)) {
        Some(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

fn text_of(doc: &Document, d: &Dictionary, key: &[u8]) -> String {
    match d.get(key).map(|o| deref(doc, o)) {
        Ok(Object::String(s, _)) => decode_text_string(s),
        _ => String::new(),
    }
}

/// Every comment-like annotation (links, form widgets and popups are left out).
pub fn list_annotations(doc: &Document) -> Vec<AnnotationInfo> {
    let mut out = Vec::new();
    for (page, id) in doc.get_pages() {
        let list = annots(doc, id);
        // Review states are replies with a /StateModel; the last one set wins.
        let mut states: HashMap<usize, (Option<String>, bool)> = HashMap::new();
        for a in &list {
            let Object::Dictionary(d) = deref(doc, a) else { continue };
            let (Some(target), Ok(model)) = (d.get(b"IRT").ok().and_then(|irt| list.iter().position(|x| x == irt)), d.get(b"StateModel").and_then(Object::as_str)) else { continue };
            let state = text_of(doc, d, b"State");
            let e = states.entry(target).or_default();
            match model {
                b"Marked" => e.1 = state == "Marked",
                _ => e.0 = (state != "None").then_some(state),
            }
        }
        for (index, a) in list.iter().enumerate() {
            let Object::Dictionary(d) = deref(doc, a) else { continue };
            if d.has(b"StateModel") {
                continue;
            }
            let reply_to = d.get(b"IRT").ok().and_then(|irt| list.iter().position(|x| x == irt));
            let subtype = d.get(b"Subtype").and_then(Object::as_name).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
            if matches!(subtype.as_str(), "Link" | "Widget" | "Popup") {
                continue;
            }
            let (status, checked) = states.remove(&index).unwrap_or_default();
            out.push(AnnotationInfo {
                page,
                index,
                subtype,
                contents: text_of(doc, d, b"Contents"),
                author: text_of(doc, d, b"T"),
                reply_to,
                status,
                checked,
                date: text_of(doc, d, b"M"),
                rect: <[f64; 4]>::try_from(floats(doc, d.get(b"Rect").ok())).unwrap_or_default(),
                quads: floats(doc, d.get(b"QuadPoints").ok()),
            });
        }
    }
    out
}

fn reals(v: &[f64]) -> Object {
    Object::Array(v.iter().map(|x| Object::Real(*x as f32)).collect())
}

/// Adds an annotation dictionary with a normal appearance drawn by `ap` into a
/// `w` × `h` form.
fn push_annot(doc: &mut Document, page_id: ObjectId, mut annot: Dictionary, rect: [f64; 4], ap: impl Into<Vec<u8>>, resources: Dictionary) -> Result<()> {
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    let form = doc.add_object(Stream::new(
        Dictionary::from_iter(vec![
            ("Type", Object::Name(b"XObject".to_vec())),
            ("Subtype", Object::Name(b"Form".to_vec())),
            ("BBox", reals(&[0.0, 0.0, w, h])),
            ("Resources", Object::Dictionary(resources)),
        ]),
        ap.into(),
    ));
    annot.set("Type", Object::Name(b"Annot".to_vec()));
    annot.set("Rect", reals(&rect));
    annot.set("P", Object::Reference(page_id));
    annot.set("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(form))])));
    let id = doc.add_object(annot);
    let mut list = annots(doc, page_id);
    list.push(Object::Reference(id));
    doc.get_dictionary_mut(page_id)?.set("Annots", Object::Array(list));
    Ok(())
}

fn base(subtype: &str, text: &str, author: &str, color: [f32; 3], flags: i64) -> Dictionary {
    let mut d = Dictionary::from_iter(vec![
        ("Subtype", Object::Name(subtype.as_bytes().to_vec())),
        ("F", Object::Integer(flags)),
        ("C", Object::Array(color.iter().map(|c| Object::Real(*c)).collect())),
    ]);
    if !text.is_empty() {
        d.set("Contents", encode_text_string(text));
    }
    if !author.is_empty() {
        d.set("T", encode_text_string(author));
    }
    d
}

/// Adds a sticky note whose icon's top-left sits at (fx, fy), fractions of the
/// displayed page from its top-left.
pub fn add_note(doc: &mut Document, page: u32, fx: f64, fy: f64, text: &str, author: &str) -> Result<()> {
    let id = page_id(doc, page)?;
    let (x, y) = frac_to_user(doc, id, fx, fy);
    const S: f64 = 22.0;
    let rect = [x, y - S, x + S, y];
    // Print | NoZoom | NoRotate: the icon stays upright and constant-size.
    let annot = base("Text", text, author, [1.0, 0.82, 0.2], 4 | 8 | 16);
    let ap = "1 0.82 0.2 rg 0.35 0.25 0 RG 1 w 0.5 0.5 21 21 re B \
              0.35 0.25 0 RG 1.2 w 5 16 m 17 16 l 5 11.5 m 17 11.5 l 5 7 m 13 7 l S"
        .to_string();
    let mut annot = annot;
    annot.set("Name", Object::Name(b"Comment".to_vec()));
    push_annot(doc, id, annot, rect, ap, Dictionary::new())
}

/// Attaches a file as a comment (a paper-clip icon at a point given as fractions of the page),
/// as Acrobat's Comment → Attach File does.
pub fn add_file_attachment(doc: &mut Document, page: u32, fx: f64, fy: f64, name: &str, data: Vec<u8>, author: &str) -> Result<()> {
    let id = page_id(doc, page)?;
    let (x, y) = frac_to_user(doc, id, fx, fy);
    let name = std::path::Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
    let spec = crate::outline::embed_file(doc, &name, data);
    let mut annot = base("FileAttachment", &name, author, [0.2, 0.4, 0.8], 4 | 8 | 16);
    annot.set("FS", Object::Reference(spec));
    annot.set("Name", Object::Name(b"PaperclipTag".to_vec()));
    // A paper clip, 14 x 22.
    let ap = "0.2 0.4 0.8 RG 1.4 w 1 J 9 4 m 9 17 l 9 20 4 20 4 17 c 4 6 l 4 2.5 11 2.5 11 6 c 11 15 l 11 17 7 17 7 15 c 7 7 l S";
    push_annot(doc, id, annot, [x, y - 22.0, x + 14.0, y], ap, Dictionary::new())
}

/// Adds a highlight or rectangle over the area between two points given as
/// fractions of the displayed page (from its top-left).
pub fn add_markup(
    doc: &mut Document,
    page: u32,
    from: (f64, f64),
    to: (f64, f64),
    kind: Markup,
    color: [f32; 3],
    text: &str,
    author: &str,
) -> Result<()> {
    let id = page_id(doc, page)?;
    let (ax, ay) = frac_to_user(doc, id, from.0, from.1);
    let (bx, by) = frac_to_user(doc, id, to.0, to.1);
    let rect = [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)];
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if w < 2.0 || h < 2.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out a larger area".into()));
    }
    let [r, g, b] = color;
    match kind {
        Markup::Highlight => {
            let mut annot = base("Highlight", text, author, color, 4);
            annot.set("QuadPoints", reals(&[rect[0], rect[3], rect[2], rect[3], rect[0], rect[1], rect[2], rect[1]]));
            let gs = Dictionary::from_iter(vec![(
                "ExtGState",
                Object::Dictionary(Dictionary::from_iter(vec![(
                    "GS0",
                    Object::Dictionary(Dictionary::from_iter(vec![
                        ("Type", Object::Name(b"ExtGState".to_vec())),
                        ("BM", Object::Name(b"Multiply".to_vec())),
                        ("ca", Object::Real(0.6)),
                    ])),
                )])),
            )]);
            let ap = format!("/GS0 gs {r} {g} {b} rg 0 0 {w:.2} {h:.2} re f");
            push_annot(doc, id, annot, rect, ap, gs)
        }
        Markup::Rectangle => {
            let annot = base("Square", text, author, color, 4);
            let ap = format!("{r} {g} {b} RG 2 w 1 1 {:.2} {:.2} re S", w - 2.0, h - 2.0);
            push_annot(doc, id, annot, rect, ap, Dictionary::new())
        }
    }
}

/// Removes the annotation at `index` in the page's /Annots (and its popup).
pub fn delete_annotation(doc: &mut Document, page: u32, index: usize) -> Result<()> {
    let id = page_id(doc, page)?;
    let mut list = annots(doc, id);
    if index >= list.len() {
        return Err(GlyphbindError::InvalidArgument("No such annotation".into()));
    }
    let removed = list.remove(index);
    if let Object::Dictionary(d) = deref(doc, &removed) {
        if let Ok(popup) = d.get(b"Popup") {
            let popup = popup.clone();
            list.retain(|o| *o != popup);
        }
    }
    doc.get_dictionary_mut(id)?.set("Annots", Object::Array(list));
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMarkup {
    Highlight,
    Underline,
    StrikeOut,
}

fn union(boxes: &[[f64; 4]]) -> [f64; 4] {
    boxes.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

fn multiply_gs() -> Dictionary {
    Dictionary::from_iter(vec![(
        "ExtGState",
        Object::Dictionary(Dictionary::from_iter(vec![(
            "GS0",
            Object::Dictionary(Dictionary::from_iter(vec![
                ("Type", Object::Name(b"ExtGState".to_vec())),
                ("BM", Object::Name(b"Multiply".to_vec())),
                ("ca", Object::Real(0.6)),
            ])),
        )])),
    )])
}

/// Highlights, underlines or strikes out text, given one user-space box per line
/// (from [`crate::text::text_in_rect`] or [`crate::text::find_on_page`]).
pub fn add_text_markup(
    doc: &mut Document,
    page: u32,
    lines: &[[f64; 4]],
    kind: TextMarkup,
    color: [f32; 3],
    text: &str,
    author: &str,
) -> Result<()> {
    if lines.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Select some text first".into()));
    }
    let id = page_id(doc, page)?;
    let rect = union(lines);
    let [r, g, b] = color;
    let subtype = match kind {
        TextMarkup::Highlight => "Highlight",
        TextMarkup::Underline => "Underline",
        TextMarkup::StrikeOut => "StrikeOut",
    };
    let mut quads = Vec::new();
    let mut ap = if kind == TextMarkup::Highlight { format!("/GS0 gs {r} {g} {b} rg ") } else { format!("{r} {g} {b} RG ") };
    for l in lines {
        quads.extend([l[0], l[3], l[2], l[3], l[0], l[1], l[2], l[1]]);
        let (x0, y0, x1, y1) = (l[0] - rect[0], l[1] - rect[1], l[2] - rect[0], l[3] - rect[1]);
        let h = y1 - y0;
        let lw = (h * 0.06).max(0.5);
        match kind {
            TextMarkup::Highlight => ap.push_str(&format!("{x0:.2} {y0:.2} {:.2} {h:.2} re f ", x1 - x0)),
            TextMarkup::Underline => {
                let y = y0 + h * 0.12;
                ap.push_str(&format!("{lw:.2} w {x0:.2} {y:.2} m {x1:.2} {y:.2} l S "))
            }
            TextMarkup::StrikeOut => {
                let y = y0 + h * 0.45;
                ap.push_str(&format!("{lw:.2} w {x0:.2} {y:.2} m {x1:.2} {y:.2} l S "))
            }
        }
    }
    let mut annot = base(subtype, text, author, color, 4);
    annot.set("QuadPoints", reals(&quads));
    let resources = if kind == TextMarkup::Highlight { multiply_gs() } else { Dictionary::new() };
    push_annot(doc, id, annot, rect, ap, resources)
}

/// Freehand ink (also used for drawn signatures). `strokes` are lists of points
/// as page fractions.
/// Rect, appearance and /InkList of strokes in user space.
fn ink_parts(user: &[Vec<(f64, f64)>], color: [f32; 3], width: f64) -> ([f64; 4], String, Vec<Object>) {
    let pts: Vec<[f64; 4]> = user.iter().flatten().map(|p| [p.0, p.1, p.0, p.1]).collect();
    let u = union(&pts);
    let pad = width + 1.0;
    let rect = [u[0] - pad, u[1] - pad, u[2] + pad, u[3] + pad];
    let [r, g, b] = color;
    let mut ap = format!("{r} {g} {b} RG {width:.2} w 1 J 1 j ");
    let mut ink = Vec::new();
    for s in user {
        let mut list = Vec::new();
        for (i, (x, y)) in s.iter().enumerate() {
            ap.push_str(&format!("{:.2} {:.2} {} ", x - rect[0], y - rect[1], if i == 0 { "m" } else { "l" }));
            list.extend([Object::Real(*x as f32), Object::Real(*y as f32)]);
        }
        ap.push_str("S ");
        ink.push(Object::Array(list));
    }
    (rect, ap, ink)
}

/// Erases ink drawings along a path (fractions of the page from its top-left) as Acrobat's
/// pencil eraser does: points within `radius` points of the path go, strokes split where they
/// were cut, and a drawing with nothing left is removed. Returns how many drawings changed.
pub fn erase_ink(doc: &mut Document, page: u32, path: &[(f64, f64)], radius: f64) -> Result<usize> {
    let id = page_id(doc, page)?;
    let path: Vec<(f64, f64)> = path.iter().map(|p| frac_to_user(doc, id, p.0, p.1)).collect();
    if path.is_empty() {
        return Ok(0);
    }
    let near = |(x, y): (f64, f64)| {
        let d2 = |a: (f64, f64), b: (f64, f64)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx * dx + dy * dy;
            let t = if len == 0.0 { 0.0 } else { (((x - a.0) * dx + (y - a.1) * dy) / len).clamp(0.0, 1.0) };
            let (px, py) = (a.0 + t * dx - x, a.1 + t * dy - y);
            px * px + py * py
        };
        let best = if path.len() == 1 { d2(path[0], path[0]) } else { path.windows(2).map(|w| d2(w[0], w[1])).fold(f64::MAX, f64::min) };
        best <= radius * radius
    };
    let mut changed = 0;
    let mut list = annots(doc, id);
    let mut keep = Vec::new();
    for a in list.drain(..) {
        let Ok(aid) = a.as_reference() else {
            keep.push(a);
            continue;
        };
        let Ok(d) = doc.get_dictionary(aid) else {
            keep.push(a);
            continue;
        };
        if d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Ink") {
            keep.push(a);
            continue;
        }
        let strokes: Vec<Vec<(f64, f64)>> = match d.get(b"InkList").map(|o| deref(doc, o)) {
            Ok(Object::Array(s)) => s
                .iter()
                .filter_map(|st| deref(doc, st).as_array().ok())
                .map(|st| st.iter().filter_map(|v| v.as_float().ok().map(f64::from).or_else(|| v.as_i64().ok().map(|i| i as f64))).collect::<Vec<f64>>().as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect())
                .collect(),
            _ => vec![],
        };
        let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
        for st in &strokes {
            let mut cur = Vec::new();
            for p in st {
                if near(*p) {
                    if cur.len() > 1 {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                } else {
                    cur.push(*p);
                }
            }
            if cur.len() > 1 {
                out.push(cur);
            }
        }
        if out == strokes {
            keep.push(a);
            continue;
        }
        changed += 1;
        if out.is_empty() {
            continue;
        }
        let color: Vec<f32> = d.get(b"C").and_then(Object::as_array).map(|c| c.iter().filter_map(|v| v.as_float().ok()).collect()).unwrap_or_default();
        let color = if color.len() == 3 { [color[0], color[1], color[2]] } else { [0.0, 0.0, 0.0] };
        let width = d.get(b"BS").ok().and_then(|b| deref(doc, b).as_dict().ok()).and_then(|b| b.get(b"W").ok()).and_then(|w| w.as_float().ok()).map(f64::from).unwrap_or(1.0);
        let (rect, ap, ink) = ink_parts(&out, color, width);
        let form = doc.add_object(Stream::new(
            Dictionary::from_iter(vec![("Type", Object::Name(b"XObject".to_vec())), ("Subtype", Object::Name(b"Form".to_vec())), ("BBox", reals(&[0.0, 0.0, rect[2] - rect[0], rect[3] - rect[1]]))]),
            ap.into_bytes(),
        ));
        let dm = doc.get_dictionary_mut(aid)?;
        dm.set("InkList", Object::Array(ink));
        dm.set("Rect", reals(&rect));
        dm.set("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(form))])));
        keep.push(a);
    }
    doc.get_dictionary_mut(id)?.set("Annots", Object::Array(keep));
    Ok(changed)
}

pub fn add_ink(doc: &mut Document, page: u32, strokes: &[Vec<(f64, f64)>], color: [f32; 3], width: f64, text: &str, author: &str) -> Result<()> {
    let id = page_id(doc, page)?;
    let user: Vec<Vec<(f64, f64)>> =
        strokes.iter().filter(|s| s.len() > 1).map(|s| s.iter().map(|p| frac_to_user(doc, id, p.0, p.1)).collect()).collect();
    if user.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Draw something first".into()));
    }
    let (rect, ap, ink) = ink_parts(&user, color, width);
    let mut annot = base("Ink", text, author, color, 4);
    annot.set("InkList", Object::Array(ink));
    annot.set("BS", Object::Dictionary(Dictionary::from_iter(vec![("W", Object::Real(width as f32))])));
    push_annot(doc, id, annot, rect, ap, Dictionary::new())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Line,
    Arrow,
    Ellipse,
}

/// A line, arrow (pointing at `to`) or ellipse between two page-fraction points.
#[allow(clippy::too_many_arguments)]
pub fn add_shape(
    doc: &mut Document,
    page: u32,
    from: (f64, f64),
    to: (f64, f64),
    shape: Shape,
    color: [f32; 3],
    width: f64,
    text: &str,
    author: &str,
) -> Result<()> {
    let id = page_id(doc, page)?;
    let (ax, ay) = frac_to_user(doc, id, from.0, from.1);
    let (bx, by) = frac_to_user(doc, id, to.0, to.1);
    if ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt() < 3.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out a longer shape".into()));
    }
    let pad = width + if shape == Shape::Arrow { 12.0 } else { 2.0 };
    let rect = [ax.min(bx) - pad, ay.min(by) - pad, ax.max(bx) + pad, ay.max(by) + pad];
    let [r, g, b] = color;
    let (x1, y1, x2, y2) = (ax - rect[0], ay - rect[1], bx - rect[0], by - rect[1]);
    let mut ap = format!("{r} {g} {b} RG {r} {g} {b} rg {width:.2} w 1 J 1 j ");
    let mut annot;
    match shape {
        Shape::Line | Shape::Arrow => {
            ap.push_str(&format!("{x1:.2} {y1:.2} m {x2:.2} {y2:.2} l S "));
            annot = base("Line", text, author, color, 4);
            annot.set("L", reals(&[ax, ay, bx, by]));
            if shape == Shape::Arrow {
                let ang = (y2 - y1).atan2(x2 - x1);
                let len = 8.0 + width * 2.0;
                let p = |da: f64| (x2 - len * (ang + da).cos(), y2 - len * (ang + da).sin());
                let (l, rr) = (p(0.45), p(-0.45));
                ap.push_str(&format!("{:.2} {:.2} m {x2:.2} {y2:.2} l {:.2} {:.2} l h f ", l.0, l.1, rr.0, rr.1));
                annot.set("LE", Object::Array(vec![Object::Name(b"None".to_vec()), Object::Name(b"ClosedArrow".to_vec())]));
                annot.set("IC", Object::Array(color.iter().map(|c| Object::Real(*c)).collect()));
            }
        }
        Shape::Ellipse => {
            // Four Bézier arcs (k = 0.5523) inside the inner box.
            let (cx, cy) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
            let (rx, ry) = ((x2 - x1).abs() / 2.0, (y2 - y1).abs() / 2.0);
            let (kx, ky) = (rx * 0.5523, ry * 0.5523);
            let f = |v: f64| format!("{v:.2}");
            ap.push_str(&format!(
                "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c S ",
                f(cx + rx), f(cy),
                f(cx + rx), f(cy + ky), f(cx + kx), f(cy + ry), f(cx), f(cy + ry),
                f(cx - kx), f(cy + ry), f(cx - rx), f(cy + ky), f(cx - rx), f(cy),
                f(cx - rx), f(cy - ky), f(cx - kx), f(cy - ry), f(cx), f(cy - ry),
                f(cx + kx), f(cy - ry), f(cx + rx), f(cy - ky), f(cx + rx), f(cy),
            ));
            annot = base("Circle", text, author, color, 4);
        }
    }
    annot.set("BS", Object::Dictionary(Dictionary::from_iter(vec![("W", Object::Real(width as f32))])));
    push_annot(doc, id, annot, rect, ap, Dictionary::new())
}

/// Saves a measurement as Acrobat's measurement comment: a distance (two points) becomes a
/// Line annotation of intent LineDimension, an area (three or more) a Polygon of intent
/// PolygonDimension, each with its scale (/Measure) and its value as the comment text, so
/// Acrobat lists it with the measuring tools. Points are in page coordinates; `units_per_pt`
/// and `unit` give the scale (e.g. 0.35 µm per point), `label` the value shown.
pub fn add_measurement(doc: &mut Document, page: u32, pts: &[(f64, f64)], units_per_pt: f64, unit: &str, label: &str, author: &str) -> Result<()> {
    if pts.len() < 2 {
        return Err(GlyphbindError::InvalidArgument("A measurement needs two points or more".into()));
    }
    let id = page_id(doc, page)?;
    let area = pts.len() >= 3;
    let color = [0.92f32, 0.35, 0.05];
    let (x0, y0) = (pts.iter().map(|p| p.0).fold(f64::MAX, f64::min), pts.iter().map(|p| p.1).fold(f64::MAX, f64::min));
    let (x1, y1) = (pts.iter().map(|p| p.0).fold(f64::MIN, f64::max), pts.iter().map(|p| p.1).fold(f64::MIN, f64::max));
    let size = 9.0;
    let text = crate::stamp::win_ansi(label);
    let tw = crate::stamp::helvetica_width(&text, size);
    let (cx, cy) = if area { (pts.iter().map(|p| p.0).sum::<f64>() / pts.len() as f64, pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64) } else { ((pts[0].0 + pts[1].0) / 2.0, (pts[0].1 + pts[1].1) / 2.0 + 6.0) };
    let rect = [x0.min(cx - tw / 2.0 - 3.0) - 4.0, y0.min(cy - 4.0) - 4.0, x1.max(cx + tw / 2.0 + 3.0) + 4.0, y1.max(cy + size + 2.0) + 4.0];
    let (ox, oy) = (rect[0], rect[1]);
    let mut ap = String::from("0.92 0.35 0.05 RG 1.2 w 1 J 1 j ");
    for (i, p) in pts.iter().enumerate() {
        ap.push_str(&format!("{:.2} {:.2} {} ", p.0 - ox, p.1 - oy, if i == 0 { "m" } else { "l" }));
    }
    ap.push_str(if area { "h S " } else { "S " });
    if !area {
        // Short end ticks, as on a dimension line.
        let (dx, dy) = (pts[1].0 - pts[0].0, pts[1].1 - pts[0].1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-9);
        let (nx, ny) = (-dy / len * 4.0, dx / len * 4.0);
        for p in &pts[..2] {
            ap.push_str(&format!("{:.2} {:.2} m {:.2} {:.2} l S ", p.0 - ox + nx, p.1 - oy + ny, p.0 - ox - nx, p.1 - oy - ny));
        }
    }
    let mut esc = Vec::new();
    for b in &text {
        if matches!(b, b'(' | b')' | b'\\') {
            esc.push(b'\\');
        }
        esc.push(*b);
    }
    let (lx, ly) = (cx - ox - tw / 2.0, cy - oy);
    ap.push_str(&format!("1 g {:.2} {:.2} {:.2} {:.2} re f 0.92 0.35 0.05 rg BT /Helv {size} Tf {lx:.2} {:.2} Td (", lx - 2.0, ly - 2.0, tw + 4.0, size + 3.0, ly + 0.5));
    let mut ap = ap.into_bytes();
    ap.extend(esc);
    ap.extend_from_slice(b") Tj ET");
    let fmt = |u: &str, c: f64| Object::Array(vec![Object::Dictionary(dictionary! { "Type" => "NumberFormat", "U" => Object::string_literal(crate::stamp::win_ansi(u)), "C" => Object::Real(c as f32), "D" => 100 })]);
    let measure = dictionary! {
        "Type" => "Measure", "Subtype" => "RL",
        "R" => Object::string_literal(crate::stamp::win_ansi(&format!("1 pt = {} {unit}", crate::measure::fmt(units_per_pt)))),
        "X" => fmt(unit, units_per_pt), "D" => fmt(unit, 1.0), "A" => fmt(&format!("{unit}²"), 1.0),
    };
    let mut annot = base(if area { "Polygon" } else { "Line" }, label, author, color, 4);
    annot.set("Measure", measure);
    annot.set("BS", dictionary! { "W" => 1.2 });
    if area {
        annot.set("IT", Object::Name(b"PolygonDimension".to_vec()));
        annot.set("Vertices", reals(&pts.iter().flat_map(|p| [p.0, p.1]).collect::<Vec<_>>()));
    } else {
        annot.set("IT", Object::Name(b"LineDimension".to_vec()));
        annot.set("L", reals(&[pts[0].0, pts[0].1, pts[1].0, pts[1].1]));
        annot.set("Cap", true);
        annot.set("CP", Object::Name(b"Top".to_vec()));
    }
    push_annot(doc, id, annot, rect, ap, helv_resources("Helvetica"))
}

fn helv_resources(base_font: &str) -> Dictionary {
    Dictionary::from_iter(vec![(
        "Font",
        Object::Dictionary(Dictionary::from_iter(vec![(
            "Helv",
            Object::Dictionary(Dictionary::from_iter(vec![
                ("Type", Object::Name(b"Font".to_vec())),
                ("Subtype", Object::Name(b"Type1".to_vec())),
                ("BaseFont", Object::Name(base_font.as_bytes().to_vec())),
                ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
            ])),
        )])),
    )])
}

fn pdf_literal(bytes: &[u8]) -> String {
    let mut s = String::from("(");
    for &b in bytes {
        match b {
            b'(' | b')' | b'\\' => {
                s.push('\\');
                s.push(b as char);
            }
            32..=126 => s.push(b as char),
            _ => s.push_str(&format!("\\{b:03o}")),
        }
    }
    s.push(')');
    s
}

/// A typewriter-style text box comment (FreeText) whose top-left is at (fx, fy).
#[allow(clippy::too_many_arguments)]
pub fn add_free_text(doc: &mut Document, page: u32, fx: f64, fy: f64, text: &str, size: f64, color: [f32; 3], author: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(GlyphbindError::InvalidArgument("Type the comment text first".into()));
    }
    let id = page_id(doc, page)?;
    let (x, y) = frac_to_user(doc, id, fx, fy);
    let lines: Vec<Vec<u8>> = text.lines().map(crate::stamp::win_ansi).collect();
    let w = lines.iter().map(|l| crate::stamp::helvetica_width(l, size)).fold(0.0, f64::max) + 6.0;
    let h = size * 1.2 * lines.len() as f64 + 4.0;
    let rect = [x, y - h, x + w, y];
    // Text in a light colour (the default highlighter yellow) cannot be read on paper: black then.
    let [r, g, b] = if 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2] > 0.6 { [0.0; 3] } else { color };
    // On white paper of its own: placed over a paragraph, the text could not be read.
    let mut ap = format!("1 1 1 rg 0 0 {w:.2} {h:.2} re f BT /Helv {size:.2} Tf {r} {g} {b} rg {:.2} TL 3 {:.2} Td ", size * 1.2, h - 2.0 - size * 0.9);
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            ap.push_str("T* ");
        }
        ap.push_str(&pdf_literal(l));
        ap.push_str(" Tj ");
    }
    ap.push_str("ET");
    let mut annot = base("FreeText", text, author, color, 4);
    annot.set("DA", Object::string_literal(format!("/Helv {size:.1} Tf {r} {g} {b} rg")));
    push_annot(doc, id, annot, rect, ap, helv_resources("Helvetica"))
}

/// Changes a comment's text (its /Contents). Text boxes draw their text in an
/// appearance, so they are edited on the page instead.
pub fn set_contents(doc: &mut Document, page: u32, index: usize, text: &str) -> Result<()> {
    let pid = page_id(doc, page)?;
    let aid = annots(doc, pid).get(index).and_then(|o| o.as_reference().ok()).ok_or_else(|| GlyphbindError::InvalidArgument("The comment is gone".into()))?;
    let d = doc.get_dictionary_mut(aid)?;
    if d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"FreeText".as_slice()) {
        return Err(GlyphbindError::InvalidArgument("Text boxes are corrected on the page (double-click the text box)".into()));
    }
    d.set("Contents", encode_text_string(text));
    Ok(())
}

/// Fill & Sign marks for paper-style forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Check,
    Cross,
    Dot,
    Circle,
    Line,
}

impl Mark {
    pub const ALL: [Mark; 5] = [Mark::Check, Mark::Cross, Mark::Dot, Mark::Circle, Mark::Line];
    pub fn label(self) -> &'static str {
        match self {
            Mark::Check => "✔ Check mark",
            Mark::Cross => "✖ Cross",
            Mark::Dot => "● Dot",
            Mark::Circle => "◯ Circle",
            Mark::Line => "— Line",
        }
    }
}

/// A circle of radius `rad` around (c, c), as PDF path operators.
fn circle_path(c: f64, rad: f64) -> String {
    let q = 0.5523 * rad;
    let (a, b) = (c + rad, c - rad);
    format!(
        "{a} {c} m {a} {} {} {a} {c} {a} c {} {a} {b} {} {b} {c} c {b} {} {} {b} {c} {b} c {} {b} {a} {} {a} {c} c",
        c + q, c + q, c - q, c + q, c - q, c - q, c + q, c - q
    )
}

/// A check mark, cross, dot, circle or line of `size` pt centred at (fx, fy)
/// (Acrobat's Fill & Sign marks), drawn as a flattenable annotation.
pub fn add_mark(doc: &mut Document, page: u32, fx: f64, fy: f64, mark: Mark, size: f64, color: [f32; 3], author: &str) -> Result<()> {
    let id = page_id(doc, page)?;
    let (x, y) = frac_to_user(doc, id, fx, fy);
    let s = size.max(4.0);
    let (w, h) = if mark == Mark::Line { (s * 3.0, s * 0.4) } else { (s, s) };
    let rect = [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0];
    let [r, g, b] = color;
    let lw = (s / 8.0).max(1.0);
    let c = s / 2.0;
    let ap = match mark {
        Mark::Check => format!("{r} {g} {b} RG {lw} w 1 J 1 j {} {} m {} {} l {} {} l S", s * 0.12, s * 0.5, s * 0.4, s * 0.15, s * 0.9, s * 0.88),
        Mark::Cross => format!("{r} {g} {b} RG {lw} w 1 J {0} {0} m {1} {1} l S {0} {1} m {1} {0} l S", s * 0.15, s * 0.85),
        Mark::Dot => format!("{r} {g} {b} rg {} f", circle_path(c, s * 0.3)),
        Mark::Circle => format!("{r} {g} {b} RG {lw} w {} S", circle_path(c, c - lw)),
        Mark::Line => format!("{r} {g} {b} RG {lw} w 1 J {lw} {} m {} {} l S", h / 2.0, w - lw, h / 2.0),
    };
    let name = mark.label().trim_start_matches(|ch: char| !ch.is_ascii_alphabetic());
    let mut annot = base("Stamp", name, author, color, 4);
    annot.set("Name", Object::Name(format!("GB{mark:?}").into_bytes()));
    push_annot(doc, id, annot, rect, ap, Dictionary::new())
}

// Rubber stamps offered by the Comment tool.
pub const STAMPS: [&str; 15] = [
    "APPROVED", "DRAFT", "CONFIDENTIAL", "FINAL", "REVIEWED", "NOT APPROVED", "FOR COMMENT", "VOID", "RECEIVED", "ACCEPTED", "REJECTED", "REVISED", "SIGN HERE", "INITIAL HERE", "WITNESS",
];

/// The usual colour of a stamp: green for approvals, blue for "sign here" marks, red otherwise.
pub fn stamp_color(label: &str) -> [f32; 3] {
    match label {
        "APPROVED" | "FINAL" | "REVIEWED" | "RECEIVED" | "ACCEPTED" => [0.1, 0.5, 0.15],
        "SIGN HERE" | "INITIAL HERE" | "WITNESS" => [0.1, 0.25, 0.65],
        _ => [0.75, 0.1, 0.1],
    }
}

/// Local date and time as "2026-11-29 14:05" (UTC on systems where it is unknown).
pub fn local_time() -> String {
    #[cfg(windows)]
    {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        format!("{:04}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
    }
    #[cfg(not(windows))]
    crate::sign::now().1
}

/// A rubber-stamp annotation (e.g. "APPROVED") centred at (fx, fy).
pub fn add_stamp(doc: &mut Document, page: u32, fx: f64, fy: f64, label: &str, color: [f32; 3], author: &str) -> Result<()> {
    add_stamp_with(doc, page, fx, fy, label, color, author, None)
}

/// A rubber stamp with a second, smaller line under the label, e.g. "By Kishan Tiwari,
/// 2026-11-29 14:05" (Acrobat's dynamic stamps).
pub fn add_dynamic_stamp(doc: &mut Document, page: u32, fx: f64, fy: f64, label: &str, color: [f32; 3], author: &str) -> Result<()> {
    let by = if author.trim().is_empty() { local_time() } else { format!("By {}, {}", author.trim(), local_time()) };
    add_stamp_with(doc, page, fx, fy, label, color, author, Some(&by))
}

#[allow(clippy::too_many_arguments)]
fn add_stamp_with(doc: &mut Document, page: u32, fx: f64, fy: f64, label: &str, color: [f32; 3], author: &str, detail: Option<&str>) -> Result<()> {
    let id = page_id(doc, page)?;
    let (x, y) = frac_to_user(doc, id, fx, fy);
    let size = 18.0;
    let small = 7.5;
    let bytes = crate::stamp::win_ansi(label);
    let detail_bytes = detail.map(crate::stamp::win_ansi);
    let w = (crate::stamp::helvetica_width(&bytes, size) * 1.08).max(detail_bytes.as_ref().map_or(0.0, |d| crate::stamp::helvetica_width(d, small) * 1.08)) + 20.0;
    let h = size + 14.0 + if detail.is_some() { small + 3.0 } else { 0.0 };
    let rect = [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0];
    let [r, g, b] = color;
    let mut ap = format!(
        "{r} {g} {b} RG {r} {g} {b} rg 2.5 w 2 2 {:.2} {:.2} re S BT /Helv {size} Tf 10 {:.2} Td {} Tj ET",
        w - 4.0,
        h - 4.0,
        h - 7.0 - size * 0.8,
        pdf_literal(&bytes)
    );
    if let Some(d) = &detail_bytes {
        ap.push_str(&format!(" BT /Helv {small} Tf 10 {:.2} Td {} Tj ET", 7.5, pdf_literal(d)));
    }
    let mut annot = base("Stamp", &detail.map_or(label.to_string(), |d| format!("{label} — {d}")), author, color, 4);
    let name: String = label.split_whitespace().map(|w| w[..1].to_uppercase() + &w[1..].to_lowercase()).collect();
    annot.set("Name", Object::Name(name.into_bytes()));
    push_annot(doc, id, annot, rect, ap, helv_resources("Helvetica-Bold"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    Page(u32),
}

/// A clickable area (between two page-fraction corners) that opens a URL or a page.
pub fn add_link(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), target: &LinkTarget) -> Result<()> {
    let id = page_id(doc, page)?;
    let (ax, ay) = frac_to_user(doc, id, from.0, from.1);
    let (bx, by) = frac_to_user(doc, id, to.0, to.1);
    let rect = [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)];
    if rect[2] - rect[0] < 2.0 || rect[3] - rect[1] < 2.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out the link area".into()));
    }
    let mut annot = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Annot".to_vec())),
        ("Subtype", Object::Name(b"Link".to_vec())),
        ("Rect", reals(&rect)),
        ("Border", Object::Array(vec![0.into(), 0.into(), 0.into()])),
        ("P", Object::Reference(id)),
    ]);
    match target {
        LinkTarget::Url(u) => {
            if u.trim().is_empty() {
                return Err(GlyphbindError::InvalidArgument("Enter the web address".into()));
            }
            annot.set(
                "A",
                Object::Dictionary(Dictionary::from_iter(vec![
                    ("S", Object::Name(b"URI".to_vec())),
                    ("URI", Object::string_literal(u.trim())),
                ])),
            );
        }
        LinkTarget::Page(p) => {
            let target = page_id(doc, *p)?;
            annot.set("Dest", Object::Array(vec![Object::Reference(target), Object::Name(b"Fit".to_vec())]));
        }
    }
    let aid = doc.add_object(annot);
    let mut list = annots(doc, id);
    list.push(Object::Reference(aid));
    doc.get_dictionary_mut(id)?.set("Annots", Object::Array(list));
    Ok(())
}

fn floats(doc: &Document, o: Option<&Object>) -> Vec<f64> {
    o.and_then(|r| deref(doc, r).as_array().ok())
        .map(|r| r.iter().map(|v| v.as_float().map(f64::from).unwrap_or(0.0)).collect())
        .unwrap_or_default()
}

/// Draws every comment's (and, with `forms`, every form field's) appearance into
/// the page content and removes the annotation, so it can no longer be edited.
/// Links stay. Returns how many were flattened.
pub fn flatten(doc: &mut Document, forms: bool) -> Result<usize> {
    let mut count = 0;
    for (_, pid) in doc.get_pages() {
        let list = annots(doc, pid);
        let before = list.len();
        let mut keep = Vec::new();
        let mut ops = String::new();
        let mut xobjects = Vec::new();
        for a in list {
            let Object::Dictionary(d) = deref(doc, &a).clone() else { continue };
            let subtype = d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"").to_vec();
            let flags = d.get(b"F").and_then(Object::as_i64).unwrap_or(0);
            if subtype == b"Link" || subtype == b"Popup" || (subtype == b"Widget" && !forms) {
                keep.push(a);
                continue;
            }
            count += 1;
            if flags & 2 != 0 {
                continue; // hidden: just drop it
            }
            // Normal appearance; check boxes pick their /AS state.
            let n = d.get(b"AP").ok().and_then(|ap| deref(doc, ap).as_dict().ok()).and_then(|ap| ap.get(b"N").ok()).cloned();
            let stream_ref = match n.as_ref().map(|n| deref(doc, n)) {
                Some(Object::Dictionary(states)) => {
                    d.get(b"AS").ok().and_then(|s| s.as_name().ok()).and_then(|s| states.get(s).ok()).cloned()
                }
                _ => n,
            };
            let rect = floats(doc, d.get(b"Rect").ok());
            if let (Some(Object::Reference(sref)), 4) = (stream_ref, rect.len()) {
                if let Ok(Object::Stream(s)) = doc.get_object(sref) {
                    let mut bbox = floats(doc, s.dict.get(b"BBox").ok());
                    if bbox.len() != 4 {
                        bbox = vec![0.0, 0.0, 1.0, 1.0];
                    }
                    let (bw, bh) = ((bbox[2] - bbox[0]).abs().max(1e-6), (bbox[3] - bbox[1]).abs().max(1e-6));
                    let (sx, sy) = ((rect[2] - rect[0]).abs() / bw, (rect[3] - rect[1]).abs() / bh);
                    let (rx, ry) = (rect[0].min(rect[2]), rect[1].min(rect[3]));
                    let name = format!("GBfl{count}");
                    ops.push_str(&format!(
                        "q {sx:.4} 0 0 {sy:.4} {:.3} {:.3} cm /{name} Do Q\n",
                        rx - bbox[0].min(bbox[2]) * sx,
                        ry - bbox[1].min(bbox[3]) * sy
                    ));
                    xobjects.push((name, sref));
                }
            }
        }
        if keep.len() == before {
            continue;
        }
        for (_, sref) in &xobjects {
            if let Ok(Object::Stream(s)) = doc.get_object_mut(*sref) {
                s.dict.set("Type", Object::Name(b"XObject".to_vec()));
                s.dict.set("Subtype", Object::Name(b"Form".to_vec()));
            }
        }
        let mut res = match crate::inspect::inherited_attr(doc, pid, b"Resources").map(|o| deref(doc, o)) {
            Some(Object::Dictionary(r)) => r.clone(),
            _ => Dictionary::new(),
        };
        let mut xo = match res.get(b"XObject").map(|o| deref(doc, o)) {
            Ok(Object::Dictionary(x)) => x.clone(),
            _ => Dictionary::new(),
        };
        for (name, sref) in xobjects {
            xo.set(name.into_bytes(), Object::Reference(sref));
        }
        res.set("XObject", Object::Dictionary(xo));
        let existing: Vec<Object> = match doc.get_dictionary(pid)?.get(b"Contents") {
            Ok(Object::Reference(r)) => match doc.get_object(*r) {
                Ok(Object::Array(arr)) => arr.clone(),
                _ => vec![Object::Reference(*r)],
            },
            Ok(Object::Array(arr)) => arr.clone(),
            _ => vec![],
        };
        let save = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
        let tail = doc.add_object(Stream::new(Dictionary::new(), format!("\nQ\n{ops}").into_bytes()));
        let mut contents = vec![Object::Reference(save)];
        contents.extend(existing);
        contents.push(Object::Reference(tail));
        let page = doc.get_dictionary_mut(pid)?;
        page.set("Contents", Object::Array(contents));
        page.set("Resources", Object::Dictionary(res));
        page.set("Annots", Object::Array(keep));
    }
    if forms {
        if let Ok(catalog) = doc.catalog_mut() {
            catalog.remove(b"AcroForm");
        }
    }
    Ok(count)
}

/// A closed polygon or open polyline through page-fraction points.
pub fn add_polygon(doc: &mut Document, page: u32, points: &[(f64, f64)], closed: bool, color: [f32; 3], width: f64, text: &str, author: &str) -> Result<()> {
    if points.len() < 2 || (closed && points.len() < 3) {
        return Err(GlyphbindError::InvalidArgument("Click at least three points".into()));
    }
    let id = page_id(doc, page)?;
    let user: Vec<(f64, f64)> = points.iter().map(|p| frac_to_user(doc, id, p.0, p.1)).collect();
    let u = union(&user.iter().map(|p| [p.0, p.1, p.0, p.1]).collect::<Vec<_>>());
    let pad = width + 1.0;
    let rect = [u[0] - pad, u[1] - pad, u[2] + pad, u[3] + pad];
    let [r, g, b] = color;
    let mut ap = format!("{r} {g} {b} RG {width:.2} w 1 j ");
    for (i, (x, y)) in user.iter().enumerate() {
        ap.push_str(&format!("{:.2} {:.2} {} ", x - rect[0], y - rect[1], if i == 0 { "m" } else { "l" }));
    }
    ap.push_str(if closed { "s" } else { "S" });
    let mut annot = base(if closed { "Polygon" } else { "PolyLine" }, text, author, color, 4);
    annot.set("Vertices", reals(&user.iter().flat_map(|p| [p.0, p.1]).collect::<Vec<_>>()));
    annot.set("BS", Object::Dictionary(Dictionary::from_iter(vec![("W", Object::Real(width as f32))])));
    push_annot(doc, id, annot, rect, ap, Dictionary::new())
}

/// An insertion mark (caret) at (fx, fy) — "insert text here" in proofreading.
pub fn add_caret(doc: &mut Document, page: u32, fx: f64, fy: f64, text: &str, author: &str) -> Result<()> {
    let id = page_id(doc, page)?;
    let (x, y) = frac_to_user(doc, id, fx, fy);
    let rect = [x - 6.0, y - 10.0, x + 6.0, y + 2.0];
    let ap = "0 0 1 rg 0 0 m 6 12 l 12 0 l 9 0 l 6 6 l 3 0 l f".to_string();
    let annot = base("Caret", text, author, [0.0, 0.0, 1.0], 4);
    push_annot(doc, id, annot, rect, ap, Dictionary::new())
}

/// Adds a reply to the comment at `index` on `page`.
pub fn add_reply(doc: &mut Document, page: u32, index: usize, text: &str, author: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(GlyphbindError::InvalidArgument("Type the reply first".into()));
    }
    let id = page_id(doc, page)?;
    let list = annots(doc, id);
    let parent = list.get(index).cloned().ok_or_else(|| GlyphbindError::InvalidArgument("No such comment".into()))?;
    let rect = deref(doc, &parent).as_dict().ok().and_then(|d| d.get(b"Rect").ok()).cloned().unwrap_or_else(|| reals(&[0.0; 4]));
    let mut reply = base("Text", text, author, [1.0, 0.82, 0.2], 4 | 32); // Print | NoView: shown in the list, not on the page
    reply.set("Type", Object::Name(b"Annot".to_vec()));
    reply.set("IRT", parent);
    reply.set("RT", Object::Name(b"R".to_vec()));
    reply.set("Rect", rect);
    reply.set("P", Object::Reference(id));
    let rid = doc.add_object(reply);
    let mut list = list;
    list.push(Object::Reference(rid));
    doc.get_dictionary_mut(id)?.set("Annots", Object::Array(list));
    Ok(())
}

/// Review statuses a comment can be given.
pub const REVIEW_STATES: [&str; 5] = ["Accepted", "Rejected", "Cancelled", "Completed", "None"];

/// Sets a comment's review status (`REVIEW_STATES`; "None" clears it), or with
/// `marked` its check mark, as Acrobat does: a hidden state reply to the comment.
pub fn set_review_state(doc: &mut Document, page: u32, index: usize, state: &str, marked: Option<bool>, author: &str) -> Result<()> {
    let id = page_id(doc, page)?;
    let list = annots(doc, id);
    let parent = list.get(index).cloned().ok_or_else(|| GlyphbindError::InvalidArgument("No such comment".into()))?;
    let (model, value) = match marked {
        Some(on) => ("Marked", if on { "Marked" } else { "Unmarked" }),
        None if REVIEW_STATES.contains(&state) => ("Review", state),
        None => return Err(GlyphbindError::InvalidArgument(format!("Unknown status {state}"))),
    };
    let rect = deref(doc, &parent).as_dict().ok().and_then(|d| d.get(b"Rect").ok()).cloned().unwrap_or_else(|| reals(&[0.0; 4]));
    let text = format!("{author} set status: {value}");
    let mut st = base("Text", text.trim(), author, [1.0, 0.82, 0.2], 32);
    st.set("Type", Object::Name(b"Annot".to_vec()));
    st.set("IRT", parent);
    st.set("StateModel", Object::string_literal(model));
    st.set("State", Object::string_literal(value));
    st.set("Rect", rect);
    st.set("P", Object::Reference(id));
    let sid = doc.add_object(st);
    let mut list = list;
    list.push(Object::Reference(sid));
    doc.get_dictionary_mut(id)?.set("Annots", Object::Array(list));
    Ok(())
}

/// "Summarize comments": a new PDF listing every comment page by page (type, author,
/// date, status and text).
pub fn comment_summary(doc: &Document, title: &str) -> Result<Document> {
    let comments: Vec<AnnotationInfo> = list_annotations(doc);
    let mut lines: Vec<(String, f64, bool)> = vec![(format!("Summary of comments: {title}"), 14.0, true), (format!("{} comment(s)", comments.len()), 9.0, false), (String::new(), 9.0, false)];
    let date = |m: &str| {
        let d: String = m.trim_start_matches("D:").chars().take(12).collect();
        if d.len() >= 8 { format!("{}-{}-{} {}", &d[0..4], &d[4..6], &d[6..8], if d.len() >= 12 { format!("{}:{}", &d[8..10], &d[10..12]) } else { String::new() }) } else { String::new() }
    };
    let wrap = |text: &str, width: f64, size: f64| -> Vec<String> {
        let mut out = Vec::new();
        for para in text.lines() {
            let mut line = String::new();
            for w in para.split_whitespace() {
                let candidate = if line.is_empty() { w.to_string() } else { format!("{line} {w}") };
                if crate::stamp::helvetica_width(&crate::stamp::win_ansi(&candidate), size) > width && !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                    line = w.to_string();
                } else {
                    line = candidate;
                }
            }
            out.push(line);
        }
        out
    };
    let mut page = 0;
    for c in &comments {
        if c.page != page {
            page = c.page;
            lines.push((String::new(), 6.0, false));
            lines.push((format!("Page {page}"), 11.0, true));
        }
        let head = format!(
            "{}{} — {}{}{}",
            if c.reply_to.is_some() { "    Reply: " } else { "" },
            c.subtype,
            if c.author.is_empty() { "unknown author" } else { &c.author },
            if c.date.is_empty() { String::new() } else { format!(", {}", date(&c.date)) },
            match (&c.status, c.checked) {
                (Some(s), true) => format!("  [{s}, ✓]"),
                (Some(s), false) => format!("  [{s}]"),
                (None, true) => "  [✓]".into(),
                (None, false) => String::new(),
            }
        );
        lines.push((head, 9.0, true));
        for l in wrap(&c.contents, 470.0, 9.0) {
            lines.push((format!("{}{l}", if c.reply_to.is_some() { "        " } else { "    " }), 9.0, false));
        }
    }
    // Pages of A4, top to bottom.
    let mut out = crate::pages::blank_document(595.0, 842.0);
    let (mut y, mut n) = (60.0, 1u32);
    for (text, size, bold) in lines {
        let lead = size * 1.45;
        if y + lead > 800.0 {
            crate::pages::insert_blank_page(&mut out, n, 595.0, 842.0)?;
            n += 1;
            y = 60.0;
        }
        if !text.is_empty() {
            let style = crate::stamp::TextStyle { size, color: if bold { [0.1, 0.1, 0.3] } else { [0.0, 0.0, 0.0] }, ..Default::default() };
            crate::stamp::add_text_at(&mut out, n, 60.0 / 595.0, y / 842.0, &text, &style)?;
        }
        y += lead;
    }
    Ok(out)
}

/// A custom stamp: an image (PNG/JPEG) as a movable stamp annotation.
pub fn add_image_stamp(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), image: &[u8], author: &str) -> Result<()> {
    let id = page_id(doc, page)?;
    let (img, w, h) = crate::media::embed_image(doc, image)?;
    let (ax, ay) = frac_to_user(doc, id, from.0, from.1);
    let (bx, by) = frac_to_user(doc, id, to.0, to.1);
    let (bw, bh) = ((bx - ax).abs(), (by - ay).abs());
    if bw < 4.0 || bh < 4.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out the stamp area".into()));
    }
    // Fit, keeping the image's aspect ratio.
    let s = (bw / w as f64).min(bh / h as f64);
    let (iw, ih) = (w as f64 * s, h as f64 * s);
    let (x0, y0) = (ax.min(bx) + (bw - iw) / 2.0, ay.min(by) + (bh - ih) / 2.0);
    let rect = [x0, y0, x0 + iw, y0 + ih];
    let res = Dictionary::from_iter(vec![("XObject", Object::Dictionary(Dictionary::from_iter(vec![("Im0", Object::Reference(img))])))]);
    let mut annot = base("Stamp", "", author, [0.0, 0.0, 0.0], 4);
    annot.set("Name", Object::Name(b"Image".to_vec()));
    push_annot(doc, id, annot, rect, format!("q {iw:.3} 0 0 {ih:.3} 0 0 cm /Im0 Do Q"), res)
}

/// A revision cloud around the polygon through page-fraction points.
pub fn add_cloud(doc: &mut Document, page: u32, points: &[(f64, f64)], color: [f32; 3], width: f64, text: &str, author: &str) -> Result<()> {
    if points.len() < 3 {
        return Err(GlyphbindError::InvalidArgument("Click at least three corners".into()));
    }
    let id = page_id(doc, page)?;
    let user: Vec<(f64, f64)> = points.iter().map(|p| frac_to_user(doc, id, p.0, p.1)).collect();
    // Orientation decides which side is "outside" for the bumps.
    let area: f64 = user.iter().zip(user.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
    let out_sign = if area > 0.0 { 1.0 } else { -1.0 };
    let r = 6.0 + width;
    let u = union(&user.iter().map(|p| [p.0, p.1, p.0, p.1]).collect::<Vec<_>>());
    let pad = r * 1.6 + width;
    let rect = [u[0] - pad, u[1] - pad, u[2] + pad, u[3] + pad];
    let [cr, cg, cb] = color;
    let mut ap = format!("{cr} {cg} {cb} RG {width:.2} w 1 j ");
    let mut first = true;
    for (a, b) in user.iter().zip(user.iter().cycle().skip(1)) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let n = (len / (2.0 * r)).ceil().max(1.0) as usize;
        // Outward normal.
        let (nx, ny) = (dy / len * out_sign, -dx / len * out_sign);
        for k in 0..n {
            let t0 = k as f64 / n as f64;
            let t1 = (k + 1) as f64 / n as f64;
            let p0 = (a.0 + dx * t0 - rect[0], a.1 + dy * t0 - rect[1]);
            let p1 = (a.0 + dx * t1 - rect[0], a.1 + dy * t1 - rect[1]);
            let bulge = r * 1.3;
            let c0 = (p0.0 + nx * bulge, p0.1 + ny * bulge);
            let c1 = (p1.0 + nx * bulge, p1.1 + ny * bulge);
            if first {
                ap.push_str(&format!("{:.2} {:.2} m ", p0.0, p0.1));
                first = false;
            }
            ap.push_str(&format!("{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ", c0.0, c0.1, c1.0, c1.1, p1.0, p1.1));
        }
    }
    ap.push('S');
    let mut annot = base("Polygon", text, author, color, 4);
    annot.set("Vertices", reals(&user.iter().flat_map(|p| [p.0, p.1]).collect::<Vec<_>>()));
    annot.set("BE", Object::Dictionary(Dictionary::from_iter(vec![("S", Object::Name(b"C".to_vec())), ("I", Object::Integer(1))])));
    annot.set("BS", Object::Dictionary(Dictionary::from_iter(vec![("W", Object::Real(width as f32))])));
    push_annot(doc, id, annot, rect, ap, Dictionary::new())
}

/// A callout: a text box at `box_at` with a leader line pointing to `target`
/// (both page fractions; `box_at` is the box's top-left).
#[allow(clippy::too_many_arguments)]
pub fn add_callout(doc: &mut Document, page: u32, target: (f64, f64), box_at: (f64, f64), text: &str, size: f64, color: [f32; 3], author: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(GlyphbindError::InvalidArgument("Type the callout text first".into()));
    }
    let id = page_id(doc, page)?;
    let (tx, ty) = frac_to_user(doc, id, target.0, target.1);
    let (bx, by) = frac_to_user(doc, id, box_at.0, box_at.1);
    let lines: Vec<Vec<u8>> = text.lines().map(crate::stamp::win_ansi).collect();
    let w = lines.iter().map(|l| crate::stamp::helvetica_width(l, size)).fold(0.0, f64::max) + 8.0;
    let h = size * 1.2 * lines.len() as f64 + 6.0;
    let boxr = [bx, by - h, bx + w, by];
    // Leader from the box edge nearest the target to the target.
    let knee = (tx.clamp(boxr[0], boxr[2]), ty.clamp(boxr[1], boxr[3]));
    let rect = [boxr[0].min(tx) - 6.0, boxr[1].min(ty) - 6.0, boxr[2].max(tx) + 6.0, boxr[3].max(ty) + 6.0];
    let [r, g, b] = color;
    let o = |x: f64, y: f64| (x - rect[0], y - rect[1]);
    let (k, t) = (o(knee.0, knee.1), o(tx, ty));
    let ang = (t.1 - k.1).atan2(t.0 - k.0);
    let head = |da: f64| (t.0 - 7.0 * (ang + da).cos(), t.1 - 7.0 * (ang + da).sin());
    let (h1, h2) = (head(0.45), head(-0.45));
    let (x0, y0) = o(boxr[0], boxr[1]);
    let mut ap = format!(
        "1 1 1 rg {r} {g} {b} RG 1 w {x0:.2} {y0:.2} {w:.2} {h:.2} re B {:.2} {:.2} m {:.2} {:.2} l S {r} {g} {b} rg {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l h f BT /Helv {size:.2} Tf 0 0 0 rg {:.2} TL {:.2} {:.2} Td ",
        k.0, k.1, t.0, t.1, h1.0, h1.1, t.0, t.1, h2.0, h2.1, size * 1.2, x0 + 4.0, y0 + h - 3.0 - size * 0.9
    );
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            ap.push_str("T* ");
        }
        ap.push_str(&pdf_literal(l));
        ap.push_str(" Tj ");
    }
    ap.push_str("ET");
    let mut annot = base("FreeText", text, author, color, 4);
    annot.set("IT", Object::Name(b"FreeTextCallout".to_vec()));
    annot.set("CL", reals(&[tx, ty, knee.0, knee.1]));
    annot.set("LE", Object::Name(b"OpenArrow".to_vec()));
    annot.set("RD", reals(&[boxr[0] - rect[0], boxr[1] - rect[1], rect[2] - boxr[2], rect[3] - boxr[3]]));
    annot.set("DA", Object::string_literal(format!("/Helv {size:.1} Tf 0 g")));
    push_annot(doc, id, annot, rect, ap, helv_resources("Helvetica"))
}

/// Deep-copies `obj` from `src` into `dst`, re-numbering referenced objects.
/// References to pages are mapped through `pages`; /P and /Parent are dropped
/// by the caller where needed.
pub(crate) fn copy_into(dst: &mut Document, src: &Document, obj: &Object, map: &mut std::collections::HashMap<ObjectId, ObjectId>, pages: &std::collections::HashMap<ObjectId, ObjectId>, depth: usize) -> Object {
    if depth > 40 {
        return Object::Null;
    }
    match obj {
        Object::Reference(id) => {
            if let Some(p) = pages.get(id) {
                return Object::Reference(*p);
            }
            if let Some(m) = map.get(id) {
                return Object::Reference(*m);
            }
            let new_id = dst.new_object_id();
            map.insert(*id, new_id);
            let copied = match src.get_object(*id) {
                Ok(o) => copy_into(dst, src, o, map, pages, depth + 1),
                Err(_) => Object::Null,
            };
            dst.objects.insert(new_id, copied);
            Object::Reference(new_id)
        }
        Object::Array(a) => Object::Array(a.iter().map(|o| copy_into(dst, src, o, map, pages, depth + 1)).collect()),
        Object::Dictionary(d) => {
            let mut nd = Dictionary::new();
            for (k, v) in d.iter() {
                if k == b"Parent" || k == b"P" {
                    continue; // page/field links are re-established by the caller
                }
                nd.set(k.clone(), copy_into(dst, src, v, map, pages, depth + 1));
            }
            Object::Dictionary(nd)
        }
        Object::Stream(s) => {
            let mut ns = s.clone();
            let mut nd = Dictionary::new();
            for (k, v) in s.dict.iter() {
                nd.set(k.clone(), copy_into(dst, src, v, map, pages, depth + 1));
            }
            ns.dict = nd;
            Object::Stream(ns)
        }
        other => other.clone(),
    }
}

/// Imports the comments of a reviewer's copy (same pages) into this document —
/// a shared review without a server. Comments already present (same type,
/// position and text) are skipped. Returns how many were added.
pub fn import_comments(doc: &mut Document, other: &Document) -> Result<usize> {
    let mine = doc.get_pages();
    let theirs = other.get_pages();
    let pages: std::collections::HashMap<ObjectId, ObjectId> = theirs.iter().filter_map(|(n, id)| mine.get(n).map(|m| (*id, *m))).collect();
    let key = |d: &Document, a: &Dictionary| {
        let rect = a.get(b"Rect").ok().map(|r| format!("{:?}", deref(d, r)));
        (a.get(b"Subtype").and_then(Object::as_name).map(<[u8]>::to_vec).unwrap_or_default(), rect, text_of(d, a, b"Contents"))
    };
    let mut map = std::collections::HashMap::new();
    let mut added = 0;
    for (n, their_page) in &theirs {
        let Some(my_page) = mine.get(n).copied() else { continue };
        let existing: Vec<_> = annots(doc, my_page).iter().filter_map(|a| deref(doc, a).as_dict().ok().map(|d| key(doc, d))).collect();
        let mut list = annots(doc, my_page);
        for a in annots(other, *their_page) {
            let Ok(d) = deref(other, &a).as_dict() else { continue };
            let sub = d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
            if matches!(sub, b"Link" | b"Widget" | b"Popup") || existing.contains(&key(other, d)) {
                continue;
            }
            let copied = copy_into(doc, other, &a, &mut map, &pages, 0);
            let Object::Reference(new_id) = (match copied {
                Object::Reference(r) => Object::Reference(r),
                Object::Dictionary(dd) => Object::Reference(doc.add_object(dd)),
                _ => continue,
            }) else {
                continue;
            };
            if let Ok(nd) = doc.get_dictionary_mut(new_id) {
                nd.set("P", Object::Reference(my_page));
                nd.remove(b"Popup");
            }
            list.push(Object::Reference(new_id));
            added += 1;
        }
        doc.get_dictionary_mut(my_page)?.set("Annots", Object::Array(list));
    }
    Ok(added)
}

/// The comments as an FDF file (Acrobat's Comments → Export): each comment with its
/// appearance and replies, tagged with its page, for a reviewer to send back by e-mail.
pub fn export_comments_fdf(doc: &Document, pdf_name: &str) -> Result<Vec<u8>> {
    let mut fdf = Document::with_version("1.2");
    let mut map = std::collections::HashMap::new();
    let none = std::collections::HashMap::new();
    let mut list = Vec::new();
    for (n, pid) in doc.get_pages() {
        for a in annots(doc, pid) {
            let Ok(d) = deref(doc, &a).as_dict() else { continue };
            if matches!(d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b""), b"Link" | b"Widget" | b"Popup") {
                continue;
            }
            let id = match copy_into(&mut fdf, doc, &a, &mut map, &none, 0) {
                Object::Reference(r) => r,
                Object::Dictionary(dd) => fdf.add_object(dd),
                _ => continue,
            };
            if let Ok(nd) = fdf.get_dictionary_mut(id) {
                nd.set("Page", Object::Integer(n as i64 - 1));
                nd.remove(b"Popup");
            }
            list.push(Object::Reference(id));
        }
    }
    let cat = fdf.add_object(dictionary! { "FDF" => dictionary! { "Annots" => list, "F" => crate::inspect::encode_text_string(pdf_name) } });
    fdf.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    fdf.save_to(&mut bytes)?;
    // Same file syntax, FDF header (same length, so the cross-reference offsets hold).
    if bytes.starts_with(b"%PDF-") && bytes.get(6) == Some(&b'.') {
        bytes[..8].copy_from_slice(b"%FDF-1.2");
    }
    Ok(bytes)
}

/// Imports comments from an FDF file (Acrobat's Comments → Import). Comments already present
/// (same type, position and text) are skipped. Returns how many were added.
pub fn import_comments_fdf(doc: &mut Document, bytes: &[u8]) -> Result<usize> {
    let mut b = bytes.to_vec();
    if b.starts_with(b"%FDF-") {
        b[1..4].copy_from_slice(b"PDF");
    }
    let fdf = Document::load_mem(&b).map_err(|e| GlyphbindError::InvalidArgument(format!("Not a readable FDF file: {e}")))?;
    let list: Vec<Object> = fdf
        .trailer
        .get(b"Root")
        .ok()
        .and_then(|r| deref(&fdf, r).as_dict().ok())
        .and_then(|c| c.get(b"FDF").ok())
        .and_then(|f| deref(&fdf, f).as_dict().ok())
        .and_then(|f| f.get(b"Annots").ok())
        .and_then(|a| deref(&fdf, a).as_array().ok())
        .cloned()
        .ok_or_else(|| GlyphbindError::InvalidArgument("The FDF file has no comments".into()))?;
    let pages = doc.get_pages();
    let none = std::collections::HashMap::new();
    let mut map = std::collections::HashMap::new();
    let key = |d: &Document, a: &Dictionary| {
        let rect = a.get(b"Rect").ok().map(|r| format!("{:?}", deref(d, r)));
        (a.get(b"Subtype").and_then(Object::as_name).map(<[u8]>::to_vec).unwrap_or_default(), rect, text_of(d, a, b"Contents"))
    };
    let mut added = 0;
    for a in list {
        let Ok(d) = deref(&fdf, &a).as_dict() else { continue };
        let page = d.get(b"Page").and_then(Object::as_i64).unwrap_or(0) as u32 + 1;
        let Some(my_page) = pages.get(&page).copied() else { continue };
        let existing: Vec<_> = annots(doc, my_page).iter().filter_map(|x| deref(doc, x).as_dict().ok().map(|dd| key(doc, dd))).collect();
        if existing.contains(&key(&fdf, d)) {
            continue;
        }
        let id = match copy_into(doc, &fdf, &a, &mut map, &none, 0) {
            Object::Reference(r) => r,
            Object::Dictionary(dd) => doc.add_object(dd),
            _ => continue,
        };
        if let Ok(nd) = doc.get_dictionary_mut(id) {
            nd.remove(b"Page");
            nd.set("P", Object::Reference(my_page));
        }
        let mut l = annots(doc, my_page);
        l.push(Object::Reference(id));
        doc.get_dictionary_mut(my_page)?.set("Annots", Object::Array(l));
        added += 1;
    }
    Ok(added)
}

/// A comment summary as CSV (page, type, author, date, text), e.g. for a review log.
pub fn comments_csv(doc: &Document) -> String {
    let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let mut out = String::from("Page,Type,Author,Date,Comment,In reply to\n");
    let pages = doc.get_pages();
    for a in list_annotations(doc) {
        let date = pages
            .get(&a.page)
            .map(|id| annots(doc, *id))
            .and_then(|l| l.get(a.index).cloned())
            .and_then(|o| deref(doc, &o).as_dict().ok().map(|d| text_of(doc, d, b"M")))
            .unwrap_or_default();
        out.push_str(&format!(
            "{},{},{},{},{},{}\n",
            a.page,
            quote(&a.subtype),
            quote(&a.author),
            quote(&date),
            quote(&a.contents),
            a.reply_to.map(|i| (i + 1).to_string()).unwrap_or_default()
        ));
    }
    out
}

/// A comment with the text it marks, for exporting reading notes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoteItem {
    pub page: u32,
    /// "Highlight", "Underline", "Note", "Text box", …
    pub kind: String,
    /// The page text under a highlight / underline / strike-out.
    pub quoted: String,
    pub comment: String,
    pub author: String,
    /// (author, text) of replies.
    pub replies: Vec<(String, String)>,
}

fn kind_label(subtype: &str) -> String {
    match subtype {
        "Text" => "Note",
        "FreeText" => "Text box",
        "StrikeOut" => "Strike-out",
        "Squiggly" => "Squiggly underline",
        "Square" => "Rectangle",
        "Circle" => "Ellipse",
        "PolyLine" => "Polyline",
        "Ink" => "Drawing",
        "Caret" => "Insert mark",
        s => s,
    }
    .to_string()
}

/// Every comment in page order (top to bottom), with highlighted text and replies.
pub fn review_notes(doc: &Document) -> Vec<NoteItem> {
    let mut out = Vec::new();
    for (page, id) in doc.get_pages() {
        let list = annots(doc, id);
        let glyphs = crate::text::page_glyphs(doc, page).unwrap_or_default();
        let mut items: Vec<(f64, usize, NoteItem)> = Vec::new();
        let mut replies: Vec<(usize, (String, String))> = Vec::new();
        for (index, a) in list.iter().enumerate() {
            let Object::Dictionary(d) = deref(doc, a) else { continue };
            let subtype = d.get(b"Subtype").and_then(Object::as_name).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
            if matches!(subtype.as_str(), "Link" | "Widget" | "Popup") {
                continue;
            }
            let (comment, author) = (text_of(doc, d, b"Contents"), text_of(doc, d, b"T"));
            if let Some(parent) = d.get(b"IRT").ok().and_then(|irt| list.iter().position(|x| x == irt)) {
                replies.push((parent, (author, comment)));
                continue;
            }
            let rect = floats(doc, d.get(b"Rect").ok());
            let top = rect.get(3).copied().unwrap_or(0.0).max(rect.get(1).copied().unwrap_or(0.0));
            let quoted = if matches!(subtype.as_str(), "Highlight" | "Underline" | "StrikeOut" | "Squiggly") {
                let q = floats(doc, d.get(b"QuadPoints").ok());
                let boxes: Vec<[f64; 4]> = if q.len() >= 8 {
                    q.chunks(8).filter(|c| c.len() == 8).map(|c| {
                        let xs = [c[0], c[2], c[4], c[6]];
                        let ys = [c[1], c[3], c[5], c[7]];
                        [xs.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max), ys.iter().cloned().fold(f64::MIN, f64::max)]
                    }).collect()
                } else if rect.len() == 4 {
                    vec![[rect[0], rect[1], rect[2], rect[3]]]
                } else {
                    vec![]
                };
                let mut parts: Vec<String> = Vec::new();
                for b in boxes {
                    for l in crate::text::text_in_rect(&glyphs, b) {
                        parts.push(l.text);
                    }
                }
                // Join lines, mending words hyphenated at a line break.
                let mut q = String::new();
                for p in parts {
                    if q.ends_with('-') && p.chars().next().is_some_and(|c| c.is_lowercase()) {
                        q.pop();
                    } else if !q.is_empty() {
                        q.push(' ');
                    }
                    q.push_str(&p);
                }
                q
            } else {
                String::new()
            };
            items.push((top, index, NoteItem { page, kind: kind_label(&subtype), quoted, comment, author, replies: vec![] }));
        }
        for (parent, r) in replies {
            if let Some(it) = items.iter_mut().find(|i| i.1 == parent) {
                it.2.replies.push(r);
            }
        }
        items.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        out.extend(items.into_iter().map(|i| i.2).filter(|n| !n.quoted.is_empty() || !n.comment.is_empty() || !n.replies.is_empty()));
    }
    out
}

/// Reading notes as Markdown, grouped by page.
pub fn notes_markdown(notes: &[NoteItem], title: &str) -> String {
    let mut md = format!("# Notes: {title}\n");
    let mut page = 0;
    for n in notes {
        if n.page != page {
            page = n.page;
            md.push_str(&format!("\n## Page {page}\n\n"));
        }
        if n.quoted.is_empty() {
            md.push_str(&format!("- **{}**: {}", n.kind, n.comment.replace('\n', " ")));
        } else {
            md.push_str(&format!("- **{}**: \u{201c}{}\u{201d}", n.kind, n.quoted));
            if !n.comment.is_empty() {
                md.push_str(&format!(" — {}", n.comment.replace('\n', " ")));
            }
        }
        md.push('\n');
        for (who, text) in &n.replies {
            md.push_str(&format!("  - ↳ {}{}\n", if who.is_empty() { String::new() } else { format!("{who}: ") }, text.replace('\n', " ")));
        }
    }
    md
}

/// Reading notes as a Word document, grouped by page.
pub fn notes_docx(notes: &[NoteItem], title: &str) -> Result<Vec<u8>> {
    use crate::office::Para;
    let mut paras = vec![(format!("Notes: {title}"), Para::Heading1)];
    let mut page = 0;
    for n in notes {
        if n.page != page {
            page = n.page;
            paras.push((format!("Page {page}"), Para::Heading2));
        }
        if !n.quoted.is_empty() {
            paras.push((format!("\u{201c}{}\u{201d}", n.quoted), Para::Quote));
        }
        let comment = if n.comment.is_empty() { format!("[{}]", n.kind) } else { format!("[{}] {}", n.kind, n.comment) };
        paras.push((comment, Para::Normal));
        for (who, text) in &n.replies {
            paras.push((format!("↳ {}{text}", if who.is_empty() { String::new() } else { format!("{who}: ") }), Para::Normal));
        }
    }
    crate::office::docx_from_paragraphs(&paras)
}

#[cfg(test)]
mod fdf_tests {
    use super::*;

    #[test]
    fn eraser_cuts_ink_strokes() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        // One horizontal stroke across the page, at 1-pt steps.
        let stroke: Vec<(f64, f64)> = (10..=90).map(|x| (x as f64 / 100.0, 0.5)).collect();
        add_ink(&mut doc, 1, &[stroke], [0.0, 0.0, 1.0], 2.0, "", "me").unwrap();
        // A vertical swipe through the middle cuts it in two.
        assert_eq!(erase_ink(&mut doc, 1, &[(0.5, 0.2), (0.5, 0.8)], 3.0).unwrap(), 1);
        let id = doc.get_pages()[&1];
        let a = annots(&doc, id)[0].as_reference().unwrap();
        assert_eq!(doc.get_dictionary(a).unwrap().get(b"InkList").unwrap().as_array().unwrap().len(), 2);
        // Missing it changes nothing; a swipe along the whole line removes the drawing.
        assert_eq!(erase_ink(&mut doc, 1, &[(0.1, 0.1), (0.9, 0.1)], 3.0).unwrap(), 0);
        assert_eq!(erase_ink(&mut doc, 1, &[(0.05, 0.5), (0.95, 0.5)], 3.0).unwrap(), 1);
        assert!(annots(&doc, id).is_empty());
    }

    #[test]
    fn files_attach_as_comments_and_come_back() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_file_attachment(&mut doc, 1, 0.5, 0.5, "C:/data/raman_spectra.csv", b"shift,intensity\n784,1200\n".to_vec(), "Kishan Tiwari").unwrap();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let mut doc = Document::load_mem(&bytes).unwrap();
        let a = crate::outline::list_attachments(&doc);
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].name.as_str(), a[0].page), ("raman_spectra.csv", Some(1)));
        assert_eq!(crate::outline::attachment_data(&doc, "raman_spectra.csv").unwrap(), b"shift,intensity\n784,1200\n");
        assert!(list_annotations(&doc).iter().any(|c| c.contents == "raman_spectra.csv"));
        crate::outline::remove_attachment(&mut doc, "raman_spectra.csv").unwrap();
        assert!(crate::outline::list_attachments(&doc).is_empty());
    }

    #[test]
    fn comments_go_out_as_fdf_and_come_back() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::pages::insert_blank_page(&mut doc, 1, 300.0, 300.0).unwrap();
        add_note(&mut doc, 2, 0.5, 0.5, "Check the Fo number", "Reviewer 2").unwrap();
        add_shape(&mut doc, 1, (0.1, 0.1), (0.4, 0.3), Shape::Ellipse, [1.0, 0.0, 0.0], 2.0, "this grain", "Reviewer 2").unwrap();
        let fdf = export_comments_fdf(&doc, "thesis.pdf").unwrap();
        assert!(fdf.starts_with(b"%FDF-1.2"));
        // The author's copy without comments takes them back, on the right pages.
        let mut clean = crate::pages::blank_document(300.0, 300.0);
        crate::pages::insert_blank_page(&mut clean, 1, 300.0, 300.0).unwrap();
        assert_eq!(import_comments_fdf(&mut clean, &fdf).unwrap(), 2);
        let back = list_annotations(&clean);
        assert!(back.iter().any(|a| a.page == 2 && a.contents == "Check the Fo number" && a.author == "Reviewer 2"));
        assert!(back.iter().any(|a| a.page == 1 && a.contents == "this grain"));
        assert_eq!(import_comments_fdf(&mut clean, &fdf).unwrap(), 0, "no duplicates");
        assert!(import_comments_fdf(&mut clean, b"not fdf").is_err());
    }
}

#[cfg(test)]
mod measurement_tests {
    use super::*;

    #[test]
    fn measurements_become_acrobat_measurement_comments() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_measurement(&mut doc, 1, &[(50.0, 50.0), (150.0, 50.0)], 0.5, "µm", "50.0 µm", "KT").unwrap();
        add_measurement(&mut doc, 1, &[(50.0, 100.0), (150.0, 100.0), (100.0, 180.0)], 0.5, "µm", "1000 µm²", "KT").unwrap();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let back = Document::load_mem(&bytes).unwrap();
        let notes = list_annotations(&back);
        assert_eq!(notes.len(), 2);
        assert!(notes.iter().any(|n| n.contents == "50.0 µm"));
        let id = back.get_pages()[&1];
        let a: Vec<Dictionary> = annots(&back, id).iter().filter_map(|o| o.as_reference().ok()).filter_map(|r| back.get_dictionary(r).ok().cloned()).collect();
        assert_eq!(a[0].get(b"IT").unwrap().as_name().unwrap(), b"LineDimension");
        assert_eq!(a[1].get(b"IT").unwrap().as_name().unwrap(), b"PolygonDimension");
        let m = a[0].get(b"Measure").unwrap().as_dict().unwrap();
        assert_eq!(m.get(b"Subtype").unwrap().as_name().unwrap(), b"RL");
        // The label is drawn: some orange pixels near the line's middle.
        let img = crate::render::RenderSnapshot::from_document(&back).unwrap().render_page(1, 2.0).unwrap();
        let orange = img.rgba.chunks(4).filter(|p| p[0] > 200 && p[1] > 60 && p[1] < 140 && p[2] < 60).count();
        assert!(orange > 50, "{orange}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_stamps_carry_name_and_time() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_dynamic_stamp(&mut doc, 1, 0.5, 0.5, "APPROVED", stamp_color("APPROVED"), "Kishan Tiwari").unwrap();
        add_stamp(&mut doc, 1, 0.5, 0.2, "SIGN HERE", stamp_color("SIGN HERE"), "").unwrap();
        assert_eq!(flatten(&mut doc, true).unwrap(), 2);
        let text = crate::text::page_text(&doc, 1);
        assert!(text.contains("APPROVED") && text.contains("By Kishan Tiwari, 20") && text.contains("SIGN HERE"), "{text}");
    }

    #[test]
    fn fill_and_sign_marks_are_flattenable_stamps() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        for m in Mark::ALL {
            add_mark(&mut doc, 1, 0.5, 0.5, m, 12.0, [0.0, 0.0, 0.6], "me").unwrap();
        }
        let page = doc.get_pages()[&1];
        assert_eq!(annots(&doc, page).len(), 5);
        assert_eq!(flatten(&mut doc, true).unwrap(), 5);
        crate::render::RenderSnapshot::from_document(&doc).unwrap();
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    #[test]
    fn review_status_check_marks_and_summary() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_note(&mut doc, 1, 0.2, 0.2, "Is this 50 µm or 5 µm?", "Reviewer 2").unwrap();
        add_note(&mut doc, 1, 0.5, 0.5, "Typo in the caption", "Reviewer 1").unwrap();
        set_review_state(&mut doc, 1, 0, "Accepted", None, "Kishan").unwrap();
        set_review_state(&mut doc, 1, 0, "Completed", None, "Kishan").unwrap();
        set_review_state(&mut doc, 1, 1, "", Some(true), "Kishan").unwrap();
        let list = list_annotations(&doc);
        assert_eq!(list.len(), 2, "state replies are not comments: {list:?}");
        assert_eq!((list[0].status.as_deref(), list[0].checked), (Some("Completed"), false));
        assert_eq!((list[1].status.as_deref(), list[1].checked), (None, true));
        set_review_state(&mut doc, 1, 0, "None", None, "Kishan").unwrap();
        assert_eq!(list_annotations(&doc)[0].status, None);
        assert!(set_review_state(&mut doc, 1, 0, "Maybe", None, "x").is_err());
        let summary = comment_summary(&doc, "draft.pdf").unwrap();
        let text = crate::text::page_text(&summary, 1);
        assert!(text.contains("Summary of comments") && text.contains("Reviewer 2") && text.contains("Typo in the caption") && text.contains("Page 1"), "{text}");
    }
}
