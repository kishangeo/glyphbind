//! Text overlays drawn into page content: watermarks, headers/footers, page
//! numbers, Bates numbers and free text. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
//!
//! Everything is placed in the page's *displayed* orientation (after /Rotate),
//! inside its visible box (CropBox, else MediaBox).

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inherited_attr, page_box, page_rotation};

const FONT: &[u8] = b"F_GB";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    Center,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Anchor {
    pub const ALL: [Anchor; 7] = [
        Anchor::TopLeft,
        Anchor::TopCenter,
        Anchor::TopRight,
        Anchor::Center,
        Anchor::BottomLeft,
        Anchor::BottomCenter,
        Anchor::BottomRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Anchor::TopLeft => "Top left",
            Anchor::TopCenter => "Top center",
            Anchor::TopRight => "Top right",
            Anchor::Center => "Center",
            Anchor::BottomLeft => "Bottom left",
            Anchor::BottomCenter => "Bottom center",
            Anchor::BottomRight => "Bottom right",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TextStyle {
    pub size: f64,
    /// RGB, 0..=1.
    pub color: [f32; 3],
    /// 0..=1; 1 = opaque.
    pub opacity: f32,
    /// Counter-clockwise rotation of the text around its anchor, in degrees.
    pub angle_deg: f64,
    /// Distance from the page edge, in points.
    pub margin: f64,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self { size: 10.0, color: [0.0, 0.0, 0.0], opacity: 1.0, angle_deg: 0.0, margin: 24.0 }
    }
}

/// Matrix `[a b c d e f]` mapping upright *displayed* coordinates (origin at the
/// displayed bottom-left) to user space, for a page box and its /Rotate value.
/// Returns the matrix and the displayed (width, height).
pub(crate) fn display_to_user(bbox: [f64; 4], rotate: i64) -> ([f64; 6], f64, f64) {
    let [x0, y0, x1, y1] = bbox;
    let (w, h) = (x1 - x0, y1 - y0);
    match rotate.rem_euclid(360) {
        90 => ([0.0, 1.0, -1.0, 0.0, x1, y0], h, w),
        180 => ([-1.0, 0.0, 0.0, -1.0, x1, y1], w, h),
        270 => ([0.0, -1.0, 1.0, 0.0, x0, y1], h, w),
        _ => ([1.0, 0.0, 0.0, 1.0, x0, y0], w, h),
    }
}

/// The visible box (CropBox, else MediaBox) and its display matrix for a page.
pub(crate) fn page_frame(doc: &Document, page_id: ObjectId) -> ([f64; 4], [f64; 6], f64, f64) {
    let bbox = page_box(doc, page_id, b"CropBox")
        .or_else(|| page_box(doc, page_id, b"MediaBox"))
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let (m, w, h) = display_to_user(bbox, page_rotation(doc, page_id));
    (bbox, m, w, h)
}

/// The displayed size of a page (pt), after rotation.
pub fn page_display_size(doc: &Document, page: u32) -> Result<(f64, f64)> {
    let id = page_object(doc, page)?;
    let (_, _, w, h) = page_frame(doc, id);
    Ok((w, h))
}

/// Maps a point given as fractions of the displayed page (from its top-left) to user space.
pub(crate) fn frac_to_user(doc: &Document, page_id: ObjectId, fx: f64, fy: f64) -> (f64, f64) {
    let (_, m, w, h) = page_frame(doc, page_id);
    let (u, v) = (fx * w, (1.0 - fy) * h);
    (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5])
}

fn page_object(doc: &Document, page: u32) -> Result<ObjectId> {
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    pages.get(&page).copied().ok_or(GlyphbindError::InvalidPage { page, total })
}

/// Fractions of the displayed page (from its top-left) to user space.
pub fn page_frac_to_user(doc: &Document, page: u32, fx: f64, fy: f64) -> Result<(f64, f64)> {
    Ok(frac_to_user(doc, page_object(doc, page)?, fx, fy))
}

/// User space to fractions of the displayed page (from its top-left).
pub fn page_user_to_frac(doc: &Document, page: u32, x: f64, y: f64) -> Result<(f64, f64)> {
    let (_, m, w, h) = page_frame(doc, page_object(doc, page)?);
    let det = m[0] * m[3] - m[1] * m[2];
    let (dx, dy) = (x - m[4], y - m[5]);
    let u = (dx * m[3] - dy * m[2]) / det;
    let v = (dy * m[0] - dx * m[1]) / det;
    Ok((u / w, 1.0 - v / h))
}

/// User-space boxes as the reader sees them, on a page that may be turned: in points from the
/// displayed page's bottom-left. Also the displayed width and height.
pub(crate) fn shown_boxes(doc: &Document, page: u32, boxes: impl IntoIterator<Item = [f64; 4]>) -> Result<(Vec<[f64; 4]>, f64, f64)> {
    let (_, m, w, h) = page_frame(doc, page_object(doc, page)?);
    let m = crate::text::invert(&m).ok_or_else(|| GlyphbindError::InvalidArgument("The page has no area".into()))?;
    let at = |x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
    let turn = |b: [f64; 4]| {
        let (p, q) = (at(b[0], b[1]), at(b[2], b[3]));
        [p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)]
    };
    Ok((boxes.into_iter().map(turn).collect(), w, h))
}

/// A user-space rectangle from two corner points given as page fractions.
pub fn page_frac_rect(doc: &Document, page: u32, a: (f64, f64), b: (f64, f64)) -> Result<[f64; 4]> {
    let (ax, ay) = page_frac_to_user(doc, page, a.0, a.1)?;
    let (bx, by) = page_frac_to_user(doc, page, b.0, b.1)?;
    Ok([ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)])
}

/// Encodes text for a WinAnsiEncoding font; characters it cannot represent become the one they
/// look like ("−" a hyphen), a power "10⁻⁶" becomes "10^-6", and others '?'.
pub(crate) fn win_ansi(text: &str) -> Vec<u8> {
    let raised = |c: char| "⁰¹²³⁴⁵⁶⁷⁸⁹⁻⁺".contains(c);
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(raised) {
        let end = rest[at..].find(|c| !raised(c)).map_or(rest.len(), |n| at + n);
        plain.push_str(&rest[..at]);
        // (The font has ¹, ² and ³.)
        if rest[at..end].chars().all(|c| "¹²³".contains(c)) {
            plain.push_str(&rest[at..end]);
        } else {
            plain.push('^');
            plain.extend(rest[at..end].chars().map(crate::text::alike));
        }
        rest = &rest[end..];
    }
    plain.push_str(rest);
    plain
        .chars()
        .map(|c| match c {
            '€' => 0x80,
            '‚' => 0x82,
            '„' => 0x84,
            '…' => 0x85,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '™' => 0x99,
            c if (c as u32) < 0x80 || (0xA0..=0xFF).contains(&(c as u32)) => c as u8,
            c => match crate::text::alike(c) {
                a if a.is_ascii() || a == 'µ' => a as u8,
                _ => b'?',
            },
        })
        .collect()
}

#[cfg(test)]
#[test]
fn win_ansi_keeps_values() {
    let shown = |t: &str| win_ansi(t).iter().map(|b| *b as char).collect::<String>();
    assert_eq!(shown("−5 μm, 10⁻⁶ and 10¹⁴ m², ∼3 Ω"), "-5 µm, 10^-6 and 10^14 m², ~3 ?");
}

/// Helvetica advance widths (AFM, 1/1000 em) for ASCII 32..=126.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // ' '..'/'
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, // '0'..'?'
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, // '@'..'O'
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, // 'P'..'_'
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // '`'..'o'
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, // 'p'..'~'
];

/// Widths for WinAnsi 128..=255 (€, curly quotes, dashes, accented letters…), taken from
/// Arial, which is metric-compatible with Helvetica; 0 = unused code.
const HELVETICA_HIGH: [u16; 128] = [
    556, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0,
    0, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667,
    278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 552,
    400, 549, 333, 333, 333, 576, 537, 333, 333, 333, 365, 556, 834, 834, 834, 611,
    667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
    722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
    556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 549, 611, 556, 556, 556, 556, 500, 556, 500,
];

/// Helvetica advance width of WinAnsi-encoded text, in points.
pub(crate) fn helvetica_width(bytes: &[u8], size: f64) -> f64 {
    bytes
        .iter()
        .map(|&b| match b {
            32..=126 => HELVETICA[(b - 32) as usize] as f64,
            128..=255 if HELVETICA_HIGH[(b - 128) as usize] > 0 => HELVETICA_HIGH[(b - 128) as usize] as f64,
            _ => 556.0,
        })
        .sum::<f64>()
        * size
        / 1000.0
}

/// The page's effective /Resources as an owned dictionary (inherited or indirect
/// resources are copied), with `sub` (e.g. /Font) likewise resolved inline.
/// Copying keeps our additions from leaking into resources shared by other pages.
fn owned_resources(doc: &Document, page_id: ObjectId, subs: &[&[u8]]) -> Dictionary {
    let mut resources = match inherited_attr(doc, page_id, b"Resources") {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    for sub in subs {
        let inner = match resources.get(sub).map(|o| deref(doc, o)) {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        resources.set(*sub, Object::Dictionary(inner));
    }
    resources
}

fn helvetica(doc: &mut Document) -> ObjectId {
    doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type1".to_vec())),
        ("BaseFont", Object::Name(b"Helvetica".to_vec())),
        ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
    ]))
}

fn reals(v: &[f64]) -> Vec<Object> {
    v.iter().map(|x| Object::Real(*x as f32)).collect()
}

/// Appends `ops` (drawn in displayed coordinates) on top of a page's content.
/// The existing content is wrapped in q/Q so a leftover CTM cannot move the overlay.
// ponytail: each overlay adds one q/Q nesting level; fine for a handful of stamps per page.
fn append_overlay(doc: &mut Document, page_id: ObjectId, font: ObjectId, opacity: f32, ops: Vec<Operation>) -> Result<()> {
    append_overlay_named(doc, page_id, FONT, font, opacity, ops)
}

fn append_overlay_named(
    doc: &mut Document,
    page_id: ObjectId,
    font_name: &[u8],
    font: ObjectId,
    opacity: f32,
    ops: Vec<Operation>,
) -> Result<()> {
    let (_, m, _, _) = page_frame(doc, page_id);
    let gs_name = format!("GS_GB{}", (opacity * 100.0).round() as i32).into_bytes();

    let mut resources = owned_resources(doc, page_id, &[b"Font", b"ExtGState"]);
    if let Ok(Object::Dictionary(fonts)) = resources.get_mut(b"Font") {
        fonts.set(font_name, Object::Reference(font));
    }
    if let Ok(Object::Dictionary(gs)) = resources.get_mut(b"ExtGState") {
        gs.set(
            gs_name.clone(),
            Object::Dictionary(Dictionary::from_iter(vec![
                ("Type", Object::Name(b"ExtGState".to_vec())),
                ("ca", Object::Real(opacity)),
                ("CA", Object::Real(opacity)),
            ])),
        );
    }

    let mut all = vec![
        Operation::new("q", vec![]),
        Operation::new("cm", reals(&m)),
        Operation::new("gs", vec![Object::Name(gs_name)]),
    ];
    all.extend(ops);
    all.push(Operation::new("Q", vec![]));
    let stamp = doc.add_object(Stream::new(Dictionary::new(), Content { operations: all }.encode()?));
    let save = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let restore = doc.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec()));

    // Existing content: a stream ref, an inline array, or a ref to an array.
    let existing: Vec<Object> = match doc.get_dictionary(page_id)?.get(b"Contents") {
        Ok(Object::Reference(id)) => match doc.get_object(*id) {
            Ok(Object::Array(arr)) => arr.clone(),
            _ => vec![Object::Reference(*id)],
        },
        Ok(Object::Array(arr)) => arr.clone(),
        _ => vec![],
    };
    let mut contents = vec![Object::Reference(save)];
    contents.extend(existing);
    contents.push(Object::Reference(restore));
    contents.push(Object::Reference(stamp));

    let page = doc.get_dictionary_mut(page_id)?;
    page.set("Resources", Object::Dictionary(resources));
    page.set("Contents", Object::Array(contents));
    Ok(())
}

/// Text-drawing operations for one line placed with its anchor at (ax, ay).
fn text_ops(text: &[u8], style: &TextStyle, ax: f64, ay: f64, dx: f64, dy: f64) -> Vec<Operation> {
    let (s, c) = style.angle_deg.to_radians().sin_cos();
    vec![
        Operation::new("cm", reals(&[c, s, -s, c, ax, ay])),
        Operation::new("rg", style.color.iter().map(|v| Object::Real(*v)).collect()),
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec![Object::Name(FONT.to_vec()), Object::Real(style.size as f32)]),
        Operation::new("Td", reals(&[dx, dy])),
        Operation::new("Tj", vec![Object::String(text.to_vec(), lopdf::StringFormat::Literal)]),
        Operation::new("ET", vec![]),
    ]
}

fn resolve_pages(doc: &Document, pages: &[u32]) -> Result<Vec<(u32, ObjectId)>> {
    let all = doc.get_pages();
    if pages.is_empty() {
        return Ok(all.into_iter().collect());
    }
    let total = all.len() as u32;
    pages
        .iter()
        .map(|p| all.get(p).map(|id| (*p, *id)).ok_or(GlyphbindError::InvalidPage { page: *p, total }))
        .collect()
}

/// Draws one line of text per page at `anchor`. `label(page_number, total)` gives the
/// text; an empty label skips the page. `pages` empty = every page. Returns pages stamped.
pub fn stamp_pages(
    doc: &mut Document,
    pages: &[u32],
    anchor: Anchor,
    style: &TextStyle,
    label: impl Fn(u32, u32) -> String,
) -> Result<usize> {
    let targets = resolve_pages(doc, pages)?;
    let total = doc.get_pages().len() as u32;
    let font = helvetica(doc);
    let mut count = 0;
    for (number, page_id) in targets {
        let text = win_ansi(&label(number, total));
        if text.is_empty() {
            continue;
        }
        let (_, _, w, h) = page_frame(doc, page_id);
        let tw = helvetica_width(&text, style.size);
        let mg = style.margin;
        use Anchor::*;
        let ax = match anchor {
            TopLeft | BottomLeft => mg,
            TopCenter | Center | BottomCenter => w / 2.0,
            TopRight | BottomRight => w - mg,
        };
        let dx = match anchor {
            TopLeft | BottomLeft => 0.0,
            TopCenter | Center | BottomCenter => -tw / 2.0,
            TopRight | BottomRight => -tw,
        };
        let (ay, dy) = match anchor {
            TopLeft | TopCenter | TopRight => (h - mg, -style.size * 0.75),
            Center => (h / 2.0, -style.size * 0.35),
            BottomLeft | BottomCenter | BottomRight => (mg, 0.0),
        };
        append_overlay(doc, page_id, font, style.opacity, text_ops(&text, style, ax, ay, dx, dy))?;
        count += 1;
    }
    Ok(count)
}

/// Expands `{page}` and `{total}` in a header/footer template.
pub fn expand_template(template: &str, page: u32, total: u32) -> String {
    template.replace("{page}", &page.to_string()).replace("{total}", &total.to_string())
}

/// Writes (flattened) text onto a page, its first line's top-left at (fx, fy):
/// fractions of the displayed page measured from its top-left corner.
pub fn add_text_at(doc: &mut Document, page: u32, fx: f64, fy: f64, text: &str, style: &TextStyle) -> Result<()> {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    add_text_block(doc, page, fx, fy, &lines, style, style.size * 1.2)
}

/// Draws lines of already-encoded text (TJ arrays) in an existing font object, the
/// first baseline-left at page fraction (fx, fy) like [`add_text_block`]. Used to
/// write replacement text in a document's own embedded font.
pub(crate) fn add_runs_with_font(doc: &mut Document, page: u32, fx: f64, fy: f64, font: ObjectId, size: f64, leading: f64, lines: Vec<Vec<Object>>) -> Result<()> {
    let (_, page_id) = resolve_pages(doc, &[page])?[0];
    let (_, _, w, h) = page_frame(doc, page_id);
    let (x, top) = (fx * w, (1.0 - fy) * h);
    let name = format!("F_GB{}_{}", font.0, font.1).into_bytes();
    let mut ops = Vec::new();
    for (i, tj) in lines.into_iter().enumerate() {
        let baseline = top - size * 0.8 - leading * i as f64;
        ops.extend([
            Operation::new("q", vec![]),
            Operation::new("cm", reals(&[1.0, 0.0, 0.0, 1.0, x, baseline])),
            Operation::new("g", vec![Object::Integer(0)]),
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec![Object::Name(name.clone()), Object::Real(size as f32)]),
            Operation::new("TJ", vec![Object::Array(tj)]),
            Operation::new("ET", vec![]),
            Operation::new("Q", vec![]),
        ]);
    }
    append_overlay_named(doc, page_id, &name, font, 1.0, ops)
}

/// Like [`add_text_at`], with explicit lines and line pitch (`leading`, in points).
pub fn add_text_block(doc: &mut Document, page: u32, fx: f64, fy: f64, lines: &[String], style: &TextStyle, leading: f64) -> Result<()> {
    let (_, page_id) = resolve_pages(doc, &[page])?[0];
    let (_, _, w, h) = page_frame(doc, page_id);
    let (x, top) = (fx * w, (1.0 - fy) * h);
    let font = helvetica(doc);
    let mut ops = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let baseline = top - style.size * 0.8 - leading * i as f64;
        ops.push(Operation::new("q", vec![]));
        ops.extend(text_ops(&win_ansi(line), style, x, baseline, 0.0, 0.0));
        ops.push(Operation::new("Q", vec![]));
    }
    append_overlay(doc, page_id, font, style.opacity, ops)
}


/// Plain text as a PDF (Acrobat's Create PDF from Clipboard): A4 pages, 11 pt Helvetica,
/// lines wrapped at the margins, blank lines kept.
pub fn text_to_pdf(text: &str) -> Result<Document> {
    let (w, h, margin, size, leading) = (595.28, 841.89, 56.0, 11.0, 14.0);
    let mut lines: Vec<String> = Vec::new();
    for para in text.replace("\r\n", "\n").replace('\t', "    ").split('\n') {
        let mut cur = String::new();
        for word in para.split(' ') {
            let trial = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if !cur.is_empty() && helvetica_width(&win_ansi(&trial), size) > w - 2.0 * margin {
                lines.push(std::mem::take(&mut cur));
                cur = word.to_string();
            } else {
                cur = trial;
            }
        }
        lines.push(cur);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return Err(GlyphbindError::InvalidArgument("There is no text to make a PDF of".into()));
    }
    let per_page = ((h - 2.0 * margin) / leading) as usize;
    let mut doc = crate::pages::blank_document(w, h);
    let style = TextStyle { size, ..Default::default() };
    for (i, chunk) in lines.chunks(per_page).enumerate() {
        let page = i as u32 + 1;
        if page > 1 {
            crate::pages::insert_blank_page(&mut doc, page - 1, w, h)?;
        }
        add_text_block(&mut doc, page, margin / w, margin / h, chunk, &style, leading)?;
    }
    Ok(doc)
}

/// Writes `text` invisibly (text render mode 3, like an OCR layer) across the area
/// `rect` (user space), stretched to its width so selecting and searching line up
/// with the word in the scan underneath.
pub fn add_invisible_text(doc: &mut Document, page: u32, rect: [f64; 4], text: &str) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    let page_id = page_object(doc, page)?;
    let (_, m, _, _) = page_frame(doc, page_id);
    let det = m[0] * m[3] - m[1] * m[2];
    let to_display = |x: f64, y: f64| {
        let (dx, dy) = (x - m[4], y - m[5]);
        ((m[3] * dx - m[2] * dy) / det, (-m[1] * dx + m[0] * dy) / det)
    };
    let (a, b) = (to_display(rect[0], rect[1]), to_display(rect[2], rect[3]));
    let (x0, y0, x1, y1) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
    let size = (y1 - y0).max(1.0);
    let bytes = win_ansi(text);
    let natural = helvetica_width(&bytes, size).max(0.1);
    let stretch = ((x1 - x0) / natural * 100.0).clamp(10.0, 1000.0);
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tr", vec![Object::Integer(3)]),
        Operation::new("Tf", vec![Object::Name(FONT.to_vec()), Object::Real(size as f32)]),
        Operation::new("Tz", vec![Object::Real(stretch as f32)]),
        Operation::new("Td", vec![Object::Real(x0 as f32), Object::Real((y0 + size * 0.2) as f32)]),
        Operation::new("Tj", vec![Object::String(bytes, lopdf::StringFormat::Literal)]),
        Operation::new("ET", vec![]),
    ];
    let font = helvetica(doc);
    append_overlay(doc, page_id, font, 1.0, ops)
}

/// Redaction code sets: exemption codes printed on redacted areas.
pub const REDACTION_CODES: [(&str, &[&str]); 2] = [
    (
        "U.S. FOIA",
        &["(b)(1)(A)", "(b)(1)(B)", "(b)(2)", "(b)(3)(A)", "(b)(3)(B)", "(b)(4)", "(b)(5)", "(b)(6)", "(b)(7)(A)", "(b)(7)(B)", "(b)(7)(C)", "(b)(7)(D)", "(b)(7)(E)", "(b)(7)(F)", "(b)(8)", "(b)(9)"],
    ),
    ("U.S. Privacy Act", &["(d)(5)", "(j)(1)", "(j)(2)", "(k)(1)", "(k)(2)", "(k)(3)", "(k)(4)", "(k)(5)", "(k)(6)", "(k)(7)"]),
];

/// Prints `text` centred in each area (user space), upright as the page is shown,
/// sized to fit: white on dark `fill`, black on light. Used on redacted areas.
/// Areas too small for 3 pt text are left plain.
pub fn label_areas(doc: &mut Document, page: u32, rects: &[[f64; 4]], text: &str, fill: [f32; 3]) -> Result<usize> {
    let text = text.trim();
    if text.is_empty() || rects.is_empty() {
        return Ok(0);
    }
    let page_id = page_object(doc, page)?;
    let (_, m, _, _) = page_frame(doc, page_id);
    // Display coordinates of a user-space point (m maps display → user).
    let det = m[0] * m[3] - m[1] * m[2];
    let to_display = |x: f64, y: f64| {
        let (dx, dy) = (x - m[4], y - m[5]);
        ((m[3] * dx - m[2] * dy) / det, (-m[1] * dx + m[0] * dy) / det)
    };
    let bytes = win_ansi(text);
    let unit = helvetica_width(&bytes, 1.0).max(0.1);
    let light = 0.299 * fill[0] + 0.587 * fill[1] + 0.114 * fill[2] > 0.5;
    let ink = if light { 0.0 } else { 1.0 };
    let mut ops = vec![Operation::new("rg", vec![Object::Real(ink), Object::Real(ink), Object::Real(ink)])];
    let mut n = 0;
    for r in rects {
        let (a, b) = (to_display(r[0], r[1]), to_display(r[2], r[3]));
        let (x0, y0, x1, y1) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
        let size = ((y1 - y0) * 0.7).min((x1 - x0) * 0.9 / unit).min(14.0);
        if size < 3.0 {
            continue;
        }
        let (w, cx, cy) = (unit * size, (x0 + x1) / 2.0, (y0 + y1) / 2.0);
        ops.push(Operation::new("BT", vec![]));
        ops.push(Operation::new("Tf", vec![Object::Name(FONT.to_vec()), Object::Real(size as f32)]));
        ops.push(Operation::new("Td", vec![Object::Real((cx - w / 2.0) as f32), Object::Real((cy - size * 0.35) as f32)]));
        ops.push(Operation::new("Tj", vec![Object::String(bytes.clone(), lopdf::StringFormat::Literal)]));
        ops.push(Operation::new("ET", vec![]));
        n += 1;
    }
    if n > 0 {
        let font = helvetica(doc);
        append_overlay(doc, page_id, font, 1.0, ops)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frac_user_round_trip_on_rotated_pages() {
        for rot in [0, 90, 180, 270] {
            let mut doc = crate::pages::blank_document(600.0, 800.0);
            crate::pages::rotate_page(&mut doc, 1, rot).unwrap();
            let (x, y) = page_frac_to_user(&doc, 1, 0.25, 0.1).unwrap();
            let (fx, fy) = page_user_to_frac(&doc, 1, x, y).unwrap();
            assert!((fx - 0.25).abs() < 1e-9 && (fy - 0.1).abs() < 1e-9, "rot {rot}: {fx} {fy}");
        }
    }

    #[test]
    fn redacted_areas_get_their_code() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        stamp_pages(&mut doc, &[], Anchor::Center, &TextStyle { size: 12.0, ..Default::default() }, |_, _| "Patient John Smith".into()).unwrap();
        let g = crate::text::page_glyphs(&doc, 1).unwrap();
        let rects = crate::text::find_on_page(&g, "John Smith");
        crate::text::redact(&mut doc, 1, &rects, Some([0.0, 0.0, 0.0])).unwrap();
        assert_eq!(label_areas(&mut doc, 1, &rects, REDACTION_CODES[0].1[7], [0.0, 0.0, 0.0]).unwrap(), 1);
        let text = crate::text::page_text(&doc, 1);
        assert!(text.contains("(b)(6)") && !text.contains("Smith"), "{text}");
        // Far too small an area stays plain.
        assert_eq!(label_areas(&mut doc, 1, &[[10.0, 10.0, 12.0, 11.0]], "(b)(6)", [0.0; 3]).unwrap(), 0);
    }

    #[test]
    fn text_becomes_wrapped_pages() {
        let para = "Ringwoodite forms from olivine in shock veins. ".repeat(40);
        let text = format!("{para}\n\nSecond paragraph.\n{}", "line\n".repeat(120));
        let doc = text_to_pdf(&text).unwrap();
        assert_eq!(doc.get_pages().len(), 3);
        let p1 = crate::text::page_text(&doc, 1);
        assert!(p1.contains("Ringwoodite forms from olivine"));
        assert!(crate::text::page_text(&doc, 3).contains("line"));
        assert!(text_to_pdf("  \n ").is_err());
    }

    #[test]
    fn helvetica_widths_and_encoding() {
        assert_eq!(helvetica_width(b"0", 1000.0), 556.0);
        // Accented letters and dashes have their real widths: "é" 556, "—" 1000, "ß" 611.
        assert_eq!(helvetica_width(&win_ansi("é—ß"), 1000.0), 556.0 + 1000.0 + 611.0);
        assert!((helvetica_width(b"Wi", 10.0) - 11.66).abs() < 1e-9);
        assert_eq!(win_ansi("Bläß – x≠"), b"Bl\xE4\xDF \x96 x?".to_vec());
        assert_eq!(expand_template("Page {page} of {total}", 3, 9), "Page 3 of 9");
    }
}
