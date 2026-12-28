//! Print production extras: printer marks (crop, bleed and registration marks, colour
//! bars, page information), fixing hairlines, and a space-usage audit (what the bytes
//! of a file are spent on).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inherited_attr};

fn num(o: &Object) -> f64 {
    o.as_float().map(f64::from).or_else(|_| o.as_i64().map(|i| i as f64)).unwrap_or(0.0)
}

fn rect_of(o: Option<&Object>, doc: &Document) -> Option<[f64; 4]> {
    let a = deref(doc, o?).as_array().ok()?;
    let v: Vec<f64> = a.iter().map(|x| num(deref(doc, x))).collect();
    (v.len() == 4).then(|| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

fn arr(r: [f64; 4]) -> Object {
    Object::Array(r.iter().map(|v| Object::Real(*v as f32)).collect())
}

fn grow(r: [f64; 4], by: f64) -> [f64; 4] {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}

#[derive(Debug, Clone)]
pub struct MarkOptions {
    pub crop: bool,
    pub bleed: bool,
    pub registration: bool,
    pub colour_bars: bool,
    pub page_info: bool,
    /// Bleed around the trim box (pt); 0 = none.
    pub bleed_pt: f64,
}

impl Default for MarkOptions {
    fn default() -> Self {
        MarkOptions { crop: true, bleed: true, registration: true, colour_bars: true, page_info: true, bleed_pt: 3.0 / 25.4 * 72.0 }
    }
}

const MARK_LEN: f64 = 18.0;
const MARK_WIDTH: f64 = 0.25;

/// A circle of radius `r` around (x, y) as four Bézier curves.
fn circle(x: f64, y: f64, r: f64) -> Vec<Operation> {
    let k = 0.5523 * r;
    let n = |v: f64| Object::Real(v as f32);
    vec![
        Operation::new("m", vec![n(x + r), n(y)]),
        Operation::new("c", vec![n(x + r), n(y + k), n(x + k), n(y + r), n(x), n(y + r)]),
        Operation::new("c", vec![n(x - k), n(y + r), n(x - r), n(y + k), n(x - r), n(y)]),
        Operation::new("c", vec![n(x - r), n(y - k), n(x - k), n(y - r), n(x), n(y - r)]),
        Operation::new("c", vec![n(x + k), n(y - r), n(x + r), n(y - k), n(x + r), n(y)]),
        Operation::new("S", vec![]),
    ]
}

fn line(ops: &mut Vec<Operation>, a: (f64, f64), b: (f64, f64)) {
    let n = |v: f64| Object::Real(v as f32);
    ops.push(Operation::new("m", vec![n(a.0), n(a.1)]));
    ops.push(Operation::new("l", vec![n(b.0), n(b.1)]));
}

/// Corner marks just outside `r`, starting `gap` away from it.
fn corner_marks(ops: &mut Vec<Operation>, r: [f64; 4], gap: f64, len: f64) {
    for &(x, sx) in &[(r[0], -1.0), (r[2], 1.0)] {
        for &(y, sy) in &[(r[1], -1.0), (r[3], 1.0)] {
            line(ops, (x + sx * gap, y), (x + sx * (gap + len), y));
            line(ops, (x, y + sy * gap), (x, y + sy * (gap + len)));
        }
    }
    ops.push(Operation::new("S", vec![]));
}

/// The page boxes Acrobat's Set Page Boxes dialog edits.
pub const PAGE_BOXES: [&str; 4] = ["CropBox", "TrimBox", "BleedBox", "ArtBox"];

/// A page's boxes that are set: (name, [x0, y0, x1, y1]), MediaBox first.
pub fn page_boxes(doc: &Document, page: u32) -> Vec<(String, [f64; 4])> {
    let Some(id) = doc.get_pages().get(&page).copied() else { return vec![] };
    let mut out = Vec::new();
    for name in ["MediaBox", "CropBox", "TrimBox", "BleedBox", "ArtBox"] {
        let o = if matches!(name, "MediaBox" | "CropBox") { inherited_attr(doc, id, name.as_bytes()) } else { doc.get_dictionary(id).ok().and_then(|d| d.get(name.as_bytes()).ok()) };
        if let Some(r) = rect_of(o, doc) {
            out.push((name.to_string(), r));
        }
    }
    out
}

/// Sets `name` (CropBox, TrimBox, BleedBox or ArtBox) on the pages to the media box less
/// `margins` (left, bottom, right, top, in points); all zero removes the box. Returns how many
/// pages changed.
pub fn set_page_box(doc: &mut Document, pages: &[u32], name: &str, margins: [f64; 4]) -> Result<usize> {
    if !PAGE_BOXES.contains(&name) {
        return Err(GlyphbindError::InvalidArgument(format!("{name} is not a page box: use CropBox, TrimBox, BleedBox or ArtBox")));
    }
    let ids = doc.get_pages();
    let mut n = 0;
    for p in pages {
        let id = *ids.get(p).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No page {p}")))?;
        let media = rect_of(inherited_attr(doc, id, b"MediaBox"), doc).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let page = doc.get_dictionary_mut(id)?;
        if margins.iter().all(|m| *m == 0.0) {
            page.remove(name.as_bytes());
        } else {
            let r = [media[0] + margins[0], media[1] + margins[1], media[2] - margins[2], media[3] - margins[3]];
            if r[2] - r[0] < 1.0 || r[3] - r[1] < 1.0 {
                return Err(GlyphbindError::InvalidArgument("The margins leave no page".into()));
            }
            page.set(name, arr(r));
        }
        n += 1;
    }
    Ok(n)
}

/// Adds printer marks around each page's trim box (TrimBox, else CropBox / MediaBox):
/// the page grows to make room, its TrimBox and BleedBox are set, and the artwork is
/// clipped to the bleed so it cannot run into the marks. Marks are drawn in the
/// registration colour (/All), so they print on every plate. `pages` empty = all.
pub fn add_printer_marks(doc: &mut Document, pages: &[u32], opts: &MarkOptions, label: &str) -> Result<usize> {
    let all = doc.get_pages();
    let total = all.len() as u32;
    let targets: Vec<u32> = if pages.is_empty() { (1..=total).collect() } else { pages.to_vec() };
    let font = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type1".to_vec())),
        ("BaseFont", Object::Name(b"Helvetica".to_vec())),
        ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
    ]));
    let tint = Dictionary::from_iter(vec![
        ("FunctionType", Object::Integer(2)),
        ("Domain", Object::Array(vec![0.into(), 1.into()])),
        ("C0", Object::Array(vec![0.into(), 0.into(), 0.into(), 0.into()])),
        ("C1", Object::Array(vec![1.into(), 1.into(), 1.into(), 1.into()])),
        ("N", Object::Integer(1)),
    ]);
    let all_cs = doc.add_object(Object::Array(vec![Object::Name(b"Separation".to_vec()), Object::Name(b"All".to_vec()), Object::Name(b"DeviceCMYK".to_vec()), Object::Dictionary(tint)]));
    let date = crate::sign::now().1;
    for p in &targets {
        let id = *all.get(p).ok_or(GlyphbindError::InvalidPage { page: *p, total })?;
        let page = doc.get_dictionary(id)?;
        let media = rect_of(inherited_attr(doc, id, b"MediaBox"), doc).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let trim = rect_of(page.get(b"TrimBox").ok(), doc).or_else(|| rect_of(inherited_attr(doc, id, b"CropBox"), doc)).unwrap_or(media);
        let bleed = opts.bleed_pt.max(0.0);
        let gap = bleed.max(6.0);
        let pad = gap + MARK_LEN + 16.0;
        let new_media = grow(trim, pad);
        let bleed_box = grow(trim, bleed);

        let mut ops = vec![Operation::new("q", vec![]), Operation::new("CS", vec![Object::Name(b"GBAll".to_vec())]), Operation::new("SCN", vec![Object::Real(1.0)]), Operation::new("cs", vec![Object::Name(b"GBAll".to_vec())]), Operation::new("scn", vec![Object::Real(1.0)]), Operation::new("w", vec![Object::Real(MARK_WIDTH as f32)])];
        if opts.crop {
            corner_marks(&mut ops, trim, gap, MARK_LEN);
        }
        if opts.bleed && bleed > 0.0 {
            corner_marks(&mut ops, bleed_box, gap - bleed + 2.0, MARK_LEN / 2.0);
        }
        if opts.registration {
            let d = gap + MARK_LEN / 2.0;
            let (cx, cy) = ((trim[0] + trim[2]) / 2.0, (trim[1] + trim[3]) / 2.0);
            for (x, y) in [(cx, trim[3] + d), (cx, trim[1] - d), (trim[0] - d, cy), (trim[2] + d, cy)] {
                ops.extend(circle(x, y, 4.5));
                line(&mut ops, (x - 7.0, y), (x + 7.0, y));
                line(&mut ops, (x, y - 7.0), (x, y + 7.0));
                ops.push(Operation::new("S", vec![]));
            }
        }
        if opts.colour_bars {
            // Process inks, overprints and black tints, above the top edge.
            let patches: [[f32; 4]; 11] = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.], [1., 1., 0., 0.], [1., 0., 1., 0.], [0., 1., 1., 0.], [0., 0., 0., 0.75], [0., 0., 0., 0.5], [0., 0., 0., 0.25], [0., 0., 0., 0.1]];
            let s = 9.0;
            let (x0, y0) = (trim[0] + 24.0, trim[3] + gap + 2.0);
            for (i, c) in patches.iter().enumerate() {
                ops.push(Operation::new("k", c.iter().map(|v| Object::Real(*v)).collect()));
                ops.push(Operation::new("re", vec![Object::Real((x0 + i as f64 * s) as f32), Object::Real(y0 as f32), Object::Real(s as f32), Object::Real(s as f32)]));
                ops.push(Operation::new("f", vec![]));
            }
            ops.push(Operation::new("cs", vec![Object::Name(b"GBAll".to_vec())]));
            ops.push(Operation::new("scn", vec![Object::Real(1.0)]));
        }
        if opts.page_info {
            let text = format!("{label}   Page {p}   {date}");
            ops.push(Operation::new("BT", vec![]));
            ops.push(Operation::new("Tf", vec![Object::Name(b"GBMarkFont".to_vec()), Object::Real(6.0)]));
            ops.push(Operation::new("Td", vec![Object::Real((trim[0] + 24.0) as f32), Object::Real((trim[1] - gap - 8.0) as f32)]));
            ops.push(Operation::new("Tj", vec![Object::String(crate::stamp::win_ansi(&text), lopdf::StringFormat::Literal)]));
            ops.push(Operation::new("ET", vec![]));
        }
        ops.push(Operation::new("Q", vec![]));

        // Resources (copied, so pages sharing a resource dictionary are not affected).
        let mut res = match inherited_attr(doc, id, b"Resources").map(|o| deref(doc, o)) {
            Some(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        for (sub, key, val) in [(b"Font".as_slice(), b"GBMarkFont".as_slice(), font), (b"ColorSpace", b"GBAll", all_cs)] {
            let mut inner = match res.get(sub).map(|o| deref(doc, o)) {
                Ok(Object::Dictionary(d)) => d.clone(),
                _ => Dictionary::new(),
            };
            inner.set(key, Object::Reference(val));
            res.set(sub, Object::Dictionary(inner));
        }
        let clip = format!("q {} {} {} {} re W n\n", bleed_box[0], bleed_box[1], bleed_box[2] - bleed_box[0], bleed_box[3] - bleed_box[1]);
        let save = doc.add_object(Stream::new(Dictionary::new(), clip.into_bytes()));
        let restore = doc.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec()));
        let marks = doc.add_object(Stream::new(Dictionary::new(), Content { operations: ops }.encode()?));
        let existing: Vec<Object> = match doc.get_dictionary(id)?.get(b"Contents") {
            Ok(Object::Reference(r)) => match doc.get_object(*r) {
                Ok(Object::Array(a)) => a.clone(),
                _ => vec![Object::Reference(*r)],
            },
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![],
        };
        let mut contents = vec![Object::Reference(save)];
        contents.extend(existing);
        contents.push(Object::Reference(restore));
        contents.push(Object::Reference(marks));
        let page = doc.get_dictionary_mut(id)?;
        page.set("Resources", Object::Dictionary(res));
        page.set("Contents", Object::Array(contents));
        page.set("MediaBox", arr(new_media));
        page.remove(b"CropBox");
        page.set("TrimBox", arr(trim));
        page.set("BleedBox", arr(bleed_box));
    }
    Ok(targets.len())
}

/// Raises every line width below `min_pt` (including 0, "thinnest the device can
/// print") to `min_pt`, in page content, forms, patterns and graphics states.
/// Widths are compared in each stream's own units.
// ponytail: ignores scaling by the CTM (a 0.1 w inside a 10× cm is not a hairline); fine for typical drawings.
pub fn fix_hairlines(doc: &mut Document, min_pt: f64) -> Result<usize> {
    let count = Cell::new(0usize);
    crate::colour::rewrite_streams(doc, |_, ops| {
        let mut changed = false;
        let ops = ops
            .into_iter()
            .map(|mut op| {
                if op.operator == "w" && op.operands.len() == 1 && num(&op.operands[0]) < min_pt {
                    op.operands[0] = Object::Real(min_pt as f32);
                    count.set(count.get() + 1);
                    changed = true;
                }
                op
            })
            .collect();
        (ops, changed)
    })?;
    let mut n = count.get();
    for obj in doc.objects.values_mut() {
        if let Object::Dictionary(d) = obj {
            let is_gs = d.get(b"Type").and_then(Object::as_name).ok() == Some(b"ExtGState".as_slice()) || d.has(b"LW") && !d.has(b"Type");
            if is_gs {
                if let Ok(lw) = d.get(b"LW").map(num) {
                    if lw < min_pt {
                        d.set("LW", Object::Real(min_pt as f32));
                        n += 1;
                    }
                }
            }
        }
    }
    Ok(n)
}

/// One row of the space audit.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SpaceUse {
    pub category: &'static str,
    pub bytes: usize,
    pub objects: usize,
}

/// Rough size of an object as written (streams: their stored, compressed data).
fn size_of(o: &Object) -> usize {
    match o {
        Object::Null | Object::Boolean(_) => 5,
        Object::Integer(_) | Object::Real(_) => 6,
        Object::Name(n) => n.len() + 2,
        Object::String(s, _) => s.len() + 2,
        Object::Reference(_) => 8,
        Object::Array(a) => a.iter().map(size_of).sum::<usize>() + 2,
        Object::Dictionary(d) => d.iter().map(|(k, v)| k.len() + 2 + size_of(v)).sum::<usize>() + 4,
        Object::Stream(s) => s.content.len() + size_of(&Object::Dictionary(s.dict.clone())) + 18,
    }
}

/// What the file's bytes are spent on (Acrobat's "Audit space usage"), largest first.
/// Sizes are as stored (compressed), plus about 20 bytes of overhead per object.
pub fn space_usage(doc: &Document) -> Vec<SpaceUse> {
    let refs = |o: &Object| -> Vec<ObjectId> {
        match o {
            Object::Reference(r) => vec![*r],
            Object::Array(a) => a.iter().filter_map(|x| x.as_reference().ok()).collect(),
            _ => vec![],
        }
    };
    let mut kind: HashMap<ObjectId, &'static str> = HashMap::new();
    for (_, pid) in doc.get_pages() {
        kind.insert(pid, "Pages");
        for c in doc.get_page_contents(pid) {
            kind.insert(c, "Page content");
        }
    }
    // Appearance streams of comments and form fields.
    let mut appearance: HashSet<ObjectId> = HashSet::new();
    let mut icc: HashSet<ObjectId> = HashSet::new();
    let mut font_files: HashSet<ObjectId> = HashSet::new();
    for obj in doc.objects.values() {
        let d = match obj {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            Object::Array(a) => {
                if a.first().and_then(|o| o.as_name().ok()) == Some(b"ICCBased".as_slice()) {
                    icc.extend(a.get(1).and_then(|o| o.as_reference().ok()));
                }
                continue;
            }
            _ => continue,
        };
        if let Ok(ap) = d.get(b"AP").map(|o| deref(doc, o)).and_then(Object::as_dict) {
            for (_, v) in ap.iter() {
                match deref(doc, v) {
                    Object::Dictionary(states) => appearance.extend(states.iter().flat_map(|(_, s)| refs(s))),
                    _ => appearance.extend(refs(v)),
                }
            }
        }
        for key in [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"] {
            font_files.extend(d.get(key).ok().and_then(|o| o.as_reference().ok()));
        }
        for (_, v) in d.iter() {
            if let Ok(a) = deref(doc, v).as_array() {
                if a.first().and_then(|o| o.as_name().ok()) == Some(b"ICCBased".as_slice()) {
                    icc.extend(a.get(1).and_then(|o| o.as_reference().ok()));
                }
            }
        }
    }
    let mut totals: HashMap<&'static str, (usize, usize)> = HashMap::new();
    for (id, obj) in &doc.objects {
        let d = match obj {
            Object::Dictionary(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        };
        let name = |k: &[u8]| d.and_then(|d| d.get(k).and_then(Object::as_name).ok());
        let cat = if let Some(k) = kind.get(id) {
            k
        } else if appearance.contains(id) || matches!(name(b"Type"), Some(b"Annot")) || name(b"FT").is_some() || d.is_some_and(|d| d.has(b"Fields")) {
            "Comments and form fields"
        } else if font_files.contains(id) || matches!(name(b"Type"), Some(b"Font" | b"FontDescriptor")) || matches!(name(b"Subtype"), Some(b"CIDFontType0C" | b"Type1C" | b"OpenType")) {
            "Fonts"
        } else if matches!(name(b"Subtype"), Some(b"Image")) || d.is_some_and(|d| d.has(b"SMaskInData")) {
            "Images"
        } else if matches!(name(b"Subtype"), Some(b"Form")) || d.is_some_and(|d| d.has(b"PatternType") || d.has(b"ShadingType")) {
            "Drawings (forms, patterns)"
        } else if icc.contains(id) {
            "Colour profiles"
        } else if matches!(name(b"Type"), Some(b"Metadata")) {
            "Metadata (XMP)"
        } else if matches!(name(b"Type"), Some(b"EmbeddedFile" | b"Filespec")) {
            "Attachments"
        } else if matches!(name(b"Type"), Some(b"StructElem" | b"StructTreeRoot" | b"MCR" | b"OBJR")) || d.is_some_and(|d| d.has(b"Nums") && d.has(b"ParentTree")) {
            "Structure tags"
        } else if d.is_some_and(|d| d.has(b"Title") && d.has(b"Parent")) || matches!(name(b"Type"), Some(b"Outlines")) {
            "Bookmarks"
        } else if matches!(name(b"Type"), Some(b"ObjStm" | b"XRef")) {
            "Cross-reference and object streams"
        } else {
            "Other"
        };
        let e = totals.entry(cat).or_default();
        e.0 += size_of(obj) + 20;
        e.1 += 1;
    }
    let mut out: Vec<SpaceUse> = totals.into_iter().map(|(category, (bytes, objects))| SpaceUse { category, bytes, objects }).collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.category.cmp(b.category)));
    out
}

/// One operator's line in the content-stream audit.
#[derive(Debug, Clone, serde::Serialize)]
pub struct OperatorUse {
    pub operator: String,
    pub description: &'static str,
    pub count: usize,
}

fn op_description(op: &str) -> &'static str {
    match op {
        "w" => "Line width", "J" => "Line cap", "j" => "Line join", "M" => "Miter limit", "d" => "Dash pattern", "ri" => "Rendering intent", "i" => "Flatness", "gs" => "Graphics state",
        "q" => "Save graphics state", "Q" => "Restore graphics state", "cm" => "Transform", "m" => "Move to", "l" => "Line to", "c" | "v" | "y" => "Curve", "h" => "Close path", "re" => "Rectangle",
        "S" | "s" => "Stroke", "f" | "F" | "f*" => "Fill", "B" | "B*" | "b" | "b*" => "Fill and stroke", "n" => "End path", "W" | "W*" => "Clip",
        "BT" => "Begin text", "ET" => "End text", "Tc" => "Character spacing", "Tw" => "Word spacing", "Tz" => "Horizontal scaling", "TL" => "Leading", "Tf" => "Font and size", "Tr" => "Text render mode", "Ts" => "Text rise",
        "Td" | "TD" | "T*" => "Move to next line", "Tm" => "Text matrix", "Tj" | "'" | "\"" => "Show text", "TJ" => "Show text (with spacing)", "d0" | "d1" => "Type 3 glyph width",
        "cs" | "CS" => "Colour space", "sc" | "scn" | "SC" | "SCN" => "Colour", "g" | "G" => "Gray colour", "rg" | "RG" => "RGB colour", "k" | "K" => "CMYK colour",
        "sh" => "Shading", "BI" | "ID" | "EI" => "Inline image", "Do" => "Draw image or form", "BDC" | "BMC" => "Begin marked content", "EMC" => "End marked content", "MP" | "DP" => "Marked point", "BX" | "EX" => "Compatibility section",
        _ => "Other",
    }
}

/// Acrobat's Content Stream Audit: how often each operator appears across page content,
/// forms and patterns, most used first.
pub fn content_audit(doc: &Document) -> Vec<OperatorUse> {
    let mut streams: HashSet<ObjectId> = HashSet::new();
    for (_, pid) in doc.get_pages() {
        streams.extend(doc.get_page_contents(pid));
    }
    for (id, obj) in &doc.objects {
        if let Ok(s) = obj.as_stream() {
            if s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form".as_slice()) || s.dict.has(b"PatternType") {
                streams.insert(*id);
            }
        }
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for id in streams {
        let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { continue };
        let data = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
        let Ok(c) = crate::content::decode(&data) else { continue };
        for op in c.operations {
            *counts.entry(op.operator).or_default() += 1;
        }
    }
    let mut out: Vec<OperatorUse> = counts.into_iter().map(|(operator, count)| OperatorUse { description: op_description(&operator), operator, count }).collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.operator.cmp(&b.operator)));
    out
}

#[cfg(test)]
mod box_tests {
    use super::*;

    #[test]
    fn page_boxes_are_set_listed_and_removed() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        assert_eq!(set_page_box(&mut doc, &[1], "TrimBox", [36.0, 36.0, 36.0, 36.0]).unwrap(), 1);
        set_page_box(&mut doc, &[1], "BleedBox", [27.0, 27.0, 27.0, 27.0]).unwrap();
        let b = page_boxes(&doc, 1);
        assert_eq!(b[0], ("MediaBox".to_string(), [0.0, 0.0, 600.0, 800.0]));
        assert!(b.contains(&("TrimBox".to_string(), [36.0, 36.0, 564.0, 764.0])));
        set_page_box(&mut doc, &[1], "TrimBox", [0.0; 4]).unwrap();
        assert!(!page_boxes(&doc, 1).iter().any(|(n, _)| n == "TrimBox"));
        assert!(set_page_box(&mut doc, &[1], "PaperBox", [1.0; 4]).is_err());
        assert!(set_page_box(&mut doc, &[1], "ArtBox", [400.0, 0.0, 400.0, 0.0]).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_audit_counts_operators() {
        let doc = crate::pages::blank_document(100.0, 100.0);
        let mut doc = doc;
        let page = doc.get_pages()[&1];
        let c = doc.add_object(Stream::new(Dictionary::new(), b"q 1 0 0 1 0 0 cm 0 0 m 1 1 l S 0 0 m 2 2 l S Q".to_vec()));
        doc.get_dictionary_mut(page).unwrap().set("Contents", Object::Reference(c));
        let a = content_audit(&doc);
        let get = |op: &str| a.iter().find(|u| u.operator == op).map(|u| u.count);
        assert_eq!((get("m"), get("S"), get("q")), (Some(2), Some(2), Some(1)));
        assert_eq!(a.iter().find(|u| u.operator == "S").unwrap().description, "Stroke");
    }

    #[test]
    fn printer_marks_grow_the_page_and_set_trim_and_bleed() {
        let mut doc = crate::pages::blank_document(400.0, 600.0);
        assert_eq!(add_printer_marks(&mut doc, &[], &MarkOptions::default(), "test.pdf").unwrap(), 1);
        let id = doc.get_pages()[&1];
        let page = doc.get_dictionary(id).unwrap();
        let trim = rect_of(page.get(b"TrimBox").ok(), &doc).unwrap();
        let bleed = rect_of(page.get(b"BleedBox").ok(), &doc).unwrap();
        let media = rect_of(page.get(b"MediaBox").ok(), &doc).unwrap();
        assert_eq!(trim, [0.0, 0.0, 400.0, 600.0]);
        assert!((bleed[0] + 8.5).abs() < 0.1 && media[0] < bleed[0] - 20.0, "{bleed:?} {media:?}");
        let text = crate::text::page_text(&doc, 1);
        assert!(text.contains("test.pdf") && text.contains("Page 1"), "{text}");
        // Still renders.
        crate::render::RenderSnapshot::from_document(&doc).unwrap();
    }

    #[test]
    fn hairlines_are_thickened() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        let id = doc.get_pages()[&1];
        let c = doc.add_object(Stream::new(Dictionary::new(), b"0 w 0 0 m 100 100 l S 0.1 w 0 0 m 50 0 l S 2 w 0 0 m 0 50 l S".to_vec()));
        doc.get_dictionary_mut(id).unwrap().set("Contents", Object::Reference(c));
        assert_eq!(fix_hairlines(&mut doc, 0.25).unwrap(), 2);
        let data = doc.get_object(c).unwrap().as_stream().unwrap().decompressed_content().unwrap_or_else(|_| doc.get_object(c).unwrap().as_stream().unwrap().content.clone());
        let ops = Content::decode(&data).unwrap().operations;
        let widths: Vec<f64> = ops.iter().filter(|o| o.operator == "w").map(|o| num(&o.operands[0])).collect();
        assert_eq!(widths, [0.25, 0.25, 2.0]);
    }

    #[test]
    fn space_audit_finds_images_and_content() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        let img = Stream::new(Dictionary::from_iter(vec![("Subtype", Object::Name(b"Image".to_vec()))]), vec![7u8; 5000]);
        doc.add_object(img);
        let rows = space_usage(&doc);
        assert_eq!(rows[0].category, "Images");
        assert!(rows[0].bytes >= 5000);
        assert!(rows.iter().any(|r| r.category == "Pages"));
    }
}
