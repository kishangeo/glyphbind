//! Text geometry: where every glyph sits on a page, so text can be selected,
//! marked up, found on the page, and truly removed (redaction).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;

use lopdf::content::{Content, Operation};
use lopdf::Encoding;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inherited_attr};

type Mat = [f64; 6];
const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mul(a: &Mat, b: &Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(m: &Mat, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

fn num(o: &Object) -> f64 {
    match o {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => *r as f64,
        _ => 0.0,
    }
}

fn mat(ops: &[Object]) -> Option<Mat> {
    (ops.len() == 6).then(|| [num(&ops[0]), num(&ops[1]), num(&ops[2]), num(&ops[3]), num(&ops[4]), num(&ops[5])])
}

/// One glyph on a page, in user space.
#[derive(Debug, Clone)]
pub struct Glyph {
    pub text: String,
    /// Axis-aligned box `[x0, y0, x1, y1]`.
    pub bbox: [f64; 4],
    /// Font size in user-space units (≈ line height).
    pub size: f64,
    /// Unit vector of the writing direction (1, 0 for ordinary upright text).
    pub dir: (f64, f64),
    /// Index of the page-level content operator that drew it (the `Do` for form XObjects).
    pub op: usize,
    /// The font object, its character code and advance width (1/1000 text space).
    pub font: Option<ObjectId>,
    pub code: Vec<u8>,
    pub width: f64,
    /// A space character comes right before this glyph in the file.
    pub space_before: bool,
}

impl Glyph {
    /// A word starts at this glyph, `gap` after the previous glyph on its line: a visible gap,
    /// or any gap at all where the file itself has a space (justified lines set tight have
    /// word gaps under 0.2 em).
    pub fn starts_word(&self, gap: f64) -> bool {
        gap > self.size * 0.2 || (self.space_before && gap > self.size * 0.05)
    }

    fn center(&self) -> (f64, f64) {
        ((self.bbox[0] + self.bbox[2]) / 2.0, (self.bbox[1] + self.bbox[3]) / 2.0)
    }
}

/// The character of a WinAnsi code (None for control codes and unused slots).
fn win_ansi_char(b: u8) -> Option<char> {
    const HIGH: [u16; 32] = [
        0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
    ];
    match b {
        0x20..=0x7E | 0xA0..=0xFF => Some(b as char),
        0x80..=0x9F => char::from_u32(HIGH[(b - 0x80) as usize] as u32).filter(|c| *c != '\0'),
        _ => None,
    }
}

/// Unicode text for a glyph name (Adobe Glyph List conventions): uniXXXX, uXXXX[XX],
/// ligatures (fi, ffl, T_h, f_f_i), letters, digits, Greek and common punctuation;
/// suffixes such as ".sc" or ".alt" are ignored.
pub(crate) fn glyph_name_to_text(name: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(name).ok()?;
    let base = name.split('.').next().unwrap_or(name);
    if base.is_empty() {
        return None;
    }
    if base.contains('_') {
        return base.split('_').map(|p| glyph_name_to_text(p.as_bytes())).collect::<Option<String>>();
    }
    if let Some(hex) = base.strip_prefix("uni") {
        if hex.len() >= 4 && hex.len() % 4 == 0 {
            return (0..hex.len()).step_by(4).map(|i| u32::from_str_radix(&hex[i..i + 4], 16).ok().and_then(char::from_u32)).collect();
        }
    }
    if let Some(hex) = base.strip_prefix('u') {
        if (4..=6).contains(&hex.len()) {
            if let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                return Some(c.to_string());
            }
        }
    }
    if base.len() == 1 && base.chars().all(|c| c.is_ascii_alphabetic()) {
        return Some(base.to_string());
    }
    let s = match base {
        "ff" => "ff", "fi" => "fi", "fl" => "fl", "ffi" => "ffi", "ffl" => "ffl", "Th" => "Th", "st" => "st",
        "zero" => "0", "one" => "1", "two" => "2", "three" => "3", "four" => "4", "five" => "5", "six" => "6", "seven" => "7", "eight" => "8", "nine" => "9",
        "space" | "nbspace" | "nonbreakingspace" => " ", "period" => ".", "comma" => ",", "colon" => ":", "semicolon" => ";", "hyphen" | "minus" => "-", "endash" => "–", "emdash" => "—",
        "quoteright" => "’", "quoteleft" => "‘", "quotedblleft" => "“", "quotedblright" => "”", "quotesingle" => "'", "quotedbl" => "\"", "exclam" => "!", "question" => "?",
        "parenleft" => "(", "parenright" => ")", "bracketleft" => "[", "bracketright" => "]", "braceleft" => "{", "braceright" => "}", "slash" => "/", "backslash" => "\\",
        "percent" => "%", "ampersand" => "&", "asterisk" => "*", "plus" => "+", "equal" => "=", "less" => "<", "greater" => ">", "at" => "@", "numbersign" => "#", "dollar" => "$",
        "bullet" => "•", "periodcentered" | "middot" => "·", "ellipsis" => "…", "degree" => "°", "plusminus" => "±", "multiply" => "×", "divide" => "÷", "mu" | "micro" => "µ",
        "approxequal" => "≈", "lessequal" => "≤", "greaterequal" => "≥", "notequal" => "≠", "infinity" => "∞", "arrowright" => "→", "arrowleft" => "←", "dagger" => "†", "daggerdbl" => "‡",
        "section" => "§", "paragraph" => "¶", "copyright" => "©", "registered" => "®", "trademark" => "™", "angstrom" | "Aring" => "Å", "aring" => "å", "germandbls" => "ß",
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ", "epsilon" => "ε", "zeta" => "ζ", "eta" => "η", "theta" => "θ", "iota" => "ι", "kappa" => "κ", "lambda" => "λ",
        "nu" => "ν", "xi" => "ξ", "omicron" => "ο", "pi" => "π", "rho" => "ρ", "sigma" => "σ", "tau" => "τ", "upsilon" => "υ", "phi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        "Alpha" => "Α", "Beta" => "Β", "Gamma" => "Γ", "Delta" => "Δ", "Theta" => "Θ", "Lambda" => "Λ", "Pi" => "Π", "Sigma" => "Σ", "Phi" => "Φ", "Psi" => "Ψ", "Omega" => "Ω",
        _ => return None,
    };
    Some(s.to_string())
}

/// A font's /ToUnicode map, read leniently: every bfchar and bfrange entry in the stream,
/// whatever surrounds them. lopdf parses these maps strictly, rejects many that real files
/// carry (printer drivers, old distillers) and then answers with StandardEncoding.
// ponytail: keyed by code value alone; key by (length, value) if a file mixes 1- and 2-byte codes.
fn to_unicode_map(data: &[u8]) -> HashMap<u32, String> {
    fn utf16(b: &[u8], add: u32) -> String {
        let mut u: Vec<u16> = b.chunks(2).map(|c| c.iter().fold(0u16, |v, x| (v << 8) | *x as u16)).collect();
        if let Some(last) = u.last_mut() {
            *last = last.wrapping_add(add as u16);
        }
        String::from_utf16_lossy(&u)
    }
    let code = |b: &[u8]| b.iter().fold(0u32, |v, x| (v << 8) | *x as u32);
    let mut map = HashMap::new();
    // mode: 0 outside, 1 in a bfchar section, 2 in a bfrange section.
    let (mut mode, mut hexes, mut in_array) = (0u8, Vec::<Vec<u8>>::new(), false);
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'<' if mode != 0 => {
                let end = data[i..].iter().position(|b| *b == b'>').map_or(data.len(), |p| i + p);
                let digits: Vec<u8> = data[i + 1..end].iter().filter_map(|b| (*b as char).to_digit(16).map(|d| d as u8)).collect();
                hexes.push(digits.chunks(2).map(|p| (p[0] << 4) | p.get(1).copied().unwrap_or(0)).collect());
                i = end + 1;
                if mode == 1 && hexes.len() == 2 {
                    map.insert(code(&hexes[0]), utf16(&hexes[1], 0));
                    hexes.clear();
                } else if mode == 2 && !in_array && hexes.len() == 3 {
                    let lo = code(&hexes[0]);
                    for c in lo..=code(&hexes[1]).min(lo.saturating_add(65_535)) {
                        map.insert(c, utf16(&hexes[2], c - lo));
                    }
                    hexes.clear();
                }
            }
            b'[' if mode == 2 && hexes.len() == 2 => {
                in_array = true;
                i += 1;
            }
            b']' if in_array => {
                let lo = code(&hexes[0]);
                for (k, dst) in hexes[2..].iter().enumerate() {
                    map.insert(lo + k as u32, utf16(dst, 0));
                }
                hexes.clear();
                in_array = false;
                i += 1;
            }
            b if b.is_ascii_alphabetic() => {
                let end = data[i..].iter().position(|b| !b.is_ascii_alphabetic()).map_or(data.len(), |p| i + p);
                mode = match &data[i..end] {
                    b"beginbfchar" => 1,
                    b"beginbfrange" => 2,
                    b"endbfchar" | b"endbfrange" => 0,
                    _ => mode,
                };
                if matches!(&data[i..end], b"beginbfchar" | b"beginbfrange" | b"endbfchar" | b"endbfrange") {
                    hexes.clear();
                    in_array = false;
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    map
}

/// A run of glyphs on one line.
#[derive(Debug, Clone)]
pub struct TextLine {
    pub text: String,
    pub bbox: [f64; 4],
    /// Largest font size on the line (user space).
    pub size: f64,
}

struct Font<'a> {
    two_byte: bool,
    widths: HashMap<u32, f64>,
    default_width: f64,
    /// Type 3 fonts use their own glyph space.
    scale: f64,
    encoding: Option<Encoding<'a>>,
    id: Option<ObjectId>,
    /// Glyph names from a simple font's /Differences, for codes its ToUnicode map
    /// leaves empty (publishers' fonts often do this for ligatures such as "fi").
    names: HashMap<u8, Vec<u8>>,
    /// The font's /ToUnicode map, by code.
    unicode: HashMap<u32, String>,
    /// lopdf gave up on the /Differences (one glyph name it does not know is enough) and
    /// answered with StandardEncoding: the names are read here instead.
    differences_lost: bool,
}

impl Font<'_> {
    fn width(&self, code: u32) -> f64 {
        self.widths.get(&code).copied().unwrap_or(self.default_width) * self.scale
    }

    fn decode(&self, bytes: &[u8]) -> String {
        let blank = |s: &str| s.is_empty() || s.chars().all(|c| c.is_control() || c == '\u{fffd}');
        // The font's own ToUnicode map comes first (ISO 32000-2, 9.10.2).
        if let Some(s) = self.unicode.get(&bytes.iter().fold(0u32, |c, b| (c << 8) | *b as u32)).filter(|s| !blank(s)) {
            return s.clone();
        }
        if self.differences_lost {
            if let Some(s) = bytes.first().and_then(|b| self.names.get(b)).and_then(|n| glyph_name_to_text(n)) {
                return s;
            }
        }
        let s = match &self.encoding {
            Some(e) => e.bytes_to_string(bytes).unwrap_or_default(),
            None => bytes.iter().map(|b| *b as char).collect(),
        };
        if !blank(&s) || self.two_byte {
            return s;
        }
        // Fall back to the glyph names, then to WinAnsi.
        let fixed: String = bytes
            .iter()
            .map(|b| match self.names.get(b) {
                Some(n) => glyph_name_to_text(n).unwrap_or_default(),
                None => win_ansi_char(*b).map(String::from).unwrap_or_default(),
            })
            .collect();
        if fixed.is_empty() { s } else { fixed }
    }
}

fn load_font<'a>(doc: &'a Document, dict: &'a Dictionary) -> Font<'a> {
    let subtype = dict.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
    let mut widths = HashMap::new();
    let mut default_width = 500.0;
    let mut scale = 1.0;
    let two_byte = subtype == b"Type0";
    if two_byte {
        default_width = 1000.0;
        let desc = dict
            .get(b"DescendantFonts")
            .ok()
            .and_then(|o| deref(doc, o).as_array().ok())
            .and_then(|a| a.first())
            .and_then(|o| deref(doc, o).as_dict().ok());
        if let Some(desc) = desc {
            if let Ok(dw) = desc.get(b"DW") {
                default_width = num(deref(doc, dw));
            }
            if let Ok(Object::Array(w)) = desc.get(b"W").map(|o| deref(doc, o)) {
                let mut i = 0;
                while i + 1 < w.len() {
                    let first = num(deref(doc, &w[i])) as u32;
                    match deref(doc, &w[i + 1]) {
                        Object::Array(list) => {
                            for (k, v) in list.iter().enumerate() {
                                widths.insert(first + k as u32, num(deref(doc, v)));
                            }
                            i += 2;
                        }
                        last if i + 2 < w.len() => {
                            let (last, wv) = (num(last) as u32, num(deref(doc, &w[i + 2])));
                            for c in first..=last.min(first + 65_535) {
                                widths.insert(c, wv);
                            }
                            i += 3;
                        }
                        _ => break,
                    }
                }
            }
        }
    } else {
        let first = dict.get(b"FirstChar").map(|o| num(deref(doc, o))).unwrap_or(0.0) as u32;
        if let Ok(Object::Array(w)) = dict.get(b"Widths").map(|o| deref(doc, o)) {
            for (k, v) in w.iter().enumerate() {
                widths.insert(first + k as u32, num(deref(doc, v)));
            }
        }
        if let Some(d) = dict.get(b"FontDescriptor").ok().and_then(|o| deref(doc, o).as_dict().ok()) {
            if let Ok(mw) = d.get(b"MissingWidth") {
                default_width = num(deref(doc, mw));
            }
        }
        if widths.is_empty() {
            // Standard 14 fonts carry no /Widths.
            let base = dict.get(b"BaseFont").and_then(Object::as_name).unwrap_or(b"");
            if base.starts_with(b"Courier") {
                default_width = 600.0;
            } else {
                for c in (32u32..=126).chain(128..=255) {
                    widths.insert(c, crate::stamp::helvetica_width(&[c as u8], 1000.0));
                }
            }
        }
        if subtype == b"Type3" {
            if let Ok(Object::Array(m)) = dict.get(b"FontMatrix").map(|o| deref(doc, o)) {
                scale = m.first().map(|v| num(deref(doc, v)) * 1000.0).unwrap_or(1.0);
            }
        }
    }
    let mut names = HashMap::new();
    if !two_byte {
        if let Ok(Ok(diffs)) = dict.get(b"Encoding").map(|e| deref(doc, e)).and_then(Object::as_dict).map(|e| e.get(b"Differences").map(|d| deref(doc, d))) {
            if let Ok(list) = diffs.as_array() {
                let mut code = 0i64;
                for item in list {
                    match deref(doc, item) {
                        Object::Integer(c) => code = *c,
                        Object::Name(n) => {
                            if (0..256).contains(&code) {
                                names.insert(code as u8, n.clone());
                            }
                            code += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    let unicode = dict
        .get(b"ToUnicode")
        .ok()
        .and_then(|o| deref(doc, o).as_stream().ok())
        .and_then(|s| s.get_plain_content_with_limit(16 << 20).ok())
        .map(|d| to_unicode_map(&d))
        .unwrap_or_default();
    let encoding = dict.get_font_encoding(doc).ok();
    let differences_lost = !names.is_empty() && matches!(encoding, Some(Encoding::OneByteEncoding(_)));
    Font { two_byte, widths, default_width, scale, encoding, id: None, names, unicode, differences_lost }
}

#[derive(Clone)]
struct TextState {
    ctm: Mat,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    rise: f64,
    size: f64,
    font: Vec<u8>,
}

/// What to remove while walking: glyphs and images touching any of these rects.
struct Redact<'r> {
    rects: &'r [[f64; 4]],
    glyphs: usize,
    images: usize,
    /// Remove text only (images stay), e.g. to correct an OCR text layer over a scan.
    text_only: bool,
}

fn intersects(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

struct Walker<'a, 'r> {
    doc: &'a Document,
    glyphs: Vec<Glyph>,
    redact: Option<Redact<'r>>,
    /// Page-level form XObjects rewritten by redaction: resource name -> new content.
    forms: Vec<(Vec<u8>, Vec<u8>)>,
    images: Vec<PlacedImage>,
    /// Current page-level operator index.
    top: usize,
}

/// An image drawn on a page.
#[derive(Debug, Clone)]
pub struct PlacedImage {
    /// Its resource name and object.
    pub name: Vec<u8>,
    pub id: Option<ObjectId>,
    /// Axis-aligned box on the page (user space).
    pub bbox: [f64; 4],
    /// The transformation that maps the image's unit square onto the page.
    pub ctm: [f64; 6],
    /// Index of its `Do` in the page's own content; None inside a form XObject
    /// (listed, but not movable).
    pub op_index: Option<usize>,
    pub width: u32,
    pub height: u32,
}

fn resolve_dict<'a>(doc: &'a Document, res: &'a Dictionary, key: &[u8], name: &[u8]) -> Option<&'a Object> {
    let sub = deref(doc, res.get(key).ok()?).as_dict().ok()?;
    sub.get(name).ok().map(|o| deref(doc, o))
}

impl<'a> Walker<'a, '_> {
    /// Walks `ops`, collecting glyphs; returns the ops with redacted glyphs/images removed.
    fn run(&mut self, ops: Vec<Operation>, res: &'a Dictionary, ctm: Mat, depth: usize) -> Vec<Operation> {
        let mut fonts: HashMap<Vec<u8>, Font<'a>> = HashMap::new();
        let mut st = TextState { ctm, tc: 0.0, tw: 0.0, th: 1.0, tl: 0.0, rise: 0.0, size: 0.0, font: vec![] };
        let mut stack: Vec<TextState> = Vec::new();
        let (mut tm, mut tlm) = (IDENTITY, IDENTITY);
        let mut out = Vec::with_capacity(ops.len());

        for (idx, op) in ops.into_iter().enumerate() {
            if depth == 0 {
                self.top = idx;
            }
            let a = &op.operands;
            match op.operator.as_str() {
                "q" => stack.push(st.clone()),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        st = s;
                    }
                }
                "cm" => {
                    if let Some(m) = mat(a) {
                        st.ctm = mul(&m, &st.ctm);
                    }
                }
                "BT" => {
                    tm = IDENTITY;
                    tlm = IDENTITY;
                }
                "Tc" if !a.is_empty() => st.tc = num(&a[0]),
                "Tw" if !a.is_empty() => st.tw = num(&a[0]),
                "Tz" if !a.is_empty() => st.th = num(&a[0]) / 100.0,
                "TL" if !a.is_empty() => st.tl = num(&a[0]),
                "Ts" if !a.is_empty() => st.rise = num(&a[0]),
                "Tf" if a.len() == 2 => {
                    st.font = a[0].as_name().map(<[u8]>::to_vec).unwrap_or_default();
                    st.size = num(&a[1]);
                }
                "Td" | "TD" if a.len() == 2 => {
                    if op.operator == "TD" {
                        st.tl = -num(&a[1]);
                    }
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, num(&a[0]), num(&a[1])], &tlm);
                    tm = tlm;
                }
                "Tm" => {
                    if let Some(m) = mat(a) {
                        tlm = m;
                        tm = m;
                    }
                }
                "T*" => {
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -st.tl], &tlm);
                    tm = tlm;
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let mut prefix = Vec::new();
                    if op.operator == "\"" && a.len() == 3 {
                        st.tw = num(&a[0]);
                        st.tc = num(&a[1]);
                        prefix.push(Operation::new("Tw", vec![a[0].clone()]));
                        prefix.push(Operation::new("Tc", vec![a[1].clone()]));
                    }
                    if op.operator == "'" || op.operator == "\"" {
                        tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -st.tl], &tlm);
                        tm = tlm;
                        prefix.push(Operation::new("T*", vec![]));
                    }
                    let items: Vec<Object> = match op.operator.as_str() {
                        "TJ" => a.first().and_then(|o| o.as_array().ok()).cloned().unwrap_or_default(),
                        _ => a.last().cloned().into_iter().collect(),
                    };
                    if !fonts.contains_key(&st.font) {
                        if let Some(Object::Dictionary(fd)) = resolve_dict(self.doc, res, b"Font", &st.font) {
                            let mut f = load_font(self.doc, fd);
                            f.id = res.get(b"Font").ok().and_then(|o| deref(self.doc, o).as_dict().ok()).and_then(|d| d.get(&st.font).ok()).and_then(|o| o.as_reference().ok());
                            fonts.insert(st.font.clone(), f);
                        }
                    }
                    let font = fonts.get(&st.font);
                    let (new_items, changed) = self.show(&items, font, &st, &mut tm);
                    if changed {
                        out.extend(prefix);
                        out.push(Operation::new("TJ", vec![Object::Array(new_items)]));
                    } else {
                        out.push(op);
                    }
                    continue;
                }
                "Do" if !a.is_empty() && depth < 8 => {
                    let name = a[0].as_name().map(<[u8]>::to_vec).unwrap_or_default();
                    if let Some(Object::Stream(xs)) = resolve_dict(self.doc, res, b"XObject", &name) {
                        match xs.dict.get(b"Subtype").and_then(Object::as_name) {
                            Ok(b"Form") => {
                                let m = xs.dict.get(b"Matrix").ok().and_then(|o| o.as_array().ok()).and_then(|v| mat(v)).unwrap_or(IDENTITY);
                                let inner_res = xs.dict.get(b"Resources").ok().and_then(|o| deref(self.doc, o).as_dict().ok()).unwrap_or(res);
                                let data = xs.decompressed_content().unwrap_or_else(|_| xs.content.clone());
                                if let Ok(c) = Content::decode(&data) {
                                    let before = self.removed();
                                    let new_ops = self.run(c.operations, inner_res, mul(&m, &st.ctm), depth + 1);
                                    if depth == 0 && self.removed() != before {
                                        if let Ok(bytes) = (Content { operations: new_ops }).encode() {
                                            self.forms.push((name, bytes));
                                        }
                                    }
                                }
                            }
                            Ok(b"Image") => {
                                let pts = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| apply(&st.ctm, x, y));
                                let bb = bbox_of(&pts);
                                let id = deref(self.doc, res.get(b"XObject").unwrap_or(&Object::Null))
                                    .as_dict()
                                    .ok()
                                    .and_then(|x| x.get(&name).ok())
                                    .and_then(|o| o.as_reference().ok());
                                let dim = |k: &[u8]| xs.dict.get(k).ok().map(|o| num(deref(self.doc, o)) as u32).unwrap_or(0);
                                self.images.push(PlacedImage {
                                    name: name.clone(),
                                    id,
                                    bbox: bb,
                                    ctm: st.ctm,
                                    op_index: (depth == 0).then_some(idx),
                                    width: dim(b"Width"),
                                    height: dim(b"Height"),
                                });
                                if let Some(r) = &mut self.redact {
                                    if !r.text_only && r.rects.iter().any(|rr| intersects(rr, &bb)) {
                                        r.images += 1;
                                        continue; // drop the whole image draw
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            out.push(op);
        }
        out
    }

    fn removed(&self) -> usize {
        self.redact.as_ref().map_or(0, |r| r.glyphs + r.images)
    }

    /// Lays out one text-showing operation. Returns the (possibly redacted) TJ array
    /// and whether anything was removed.
    fn show(&mut self, items: &[Object], font: Option<&Font>, st: &TextState, tm: &mut Mat) -> (Vec<Object>, bool) {
        let mut out = Vec::new();
        let mut changed = false;
        let fs = st.size;
        for item in items {
            match item {
                Object::String(bytes, _) => {
                    let step = if font.is_some_and(|f| f.two_byte) { 2 } else { 1 };
                    let mut kept = Vec::new();
                    for code_bytes in bytes.chunks(step) {
                        let code = code_bytes.iter().fold(0u32, |acc, b| acc * 256 + *b as u32);
                        let w0 = font.map_or(500.0, |f| f.width(code));
                        let text = font.map_or_else(|| (code as u8 as char).to_string(), |f| f.decode(code_bytes));
                        let trm = mul(&mul(&[fs * st.th, 0.0, 0.0, fs, 0.0, st.rise], tm), &st.ctm);
                        let pts = [(0.0, -0.2), (w0 / 1000.0, -0.2), (w0 / 1000.0, 0.8), (0.0, 0.8)].map(|(x, y)| apply(&trm, x, y));
                        let bb = bbox_of(&pts);
                        let scale = (trm[2] * trm[2] + trm[3] * trm[3]).sqrt();
                        let word_space = if step == 1 && code == 32 { st.tw } else { 0.0 };
                        let tx = (w0 / 1000.0 * fs + st.tc + word_space) * st.th;
                        let mut removed = false;
                        if let Some(r) = &mut self.redact {
                            if r.rects.iter().any(|rr| intersects(rr, &bb)) && !text.trim().is_empty() {
                                removed = true;
                                r.glyphs += 1;
                            }
                        }
                        if removed {
                            changed = true;
                            if !kept.is_empty() {
                                out.push(Object::String(std::mem::take(&mut kept), StringFormat::Hexadecimal));
                            }
                            if fs != 0.0 {
                                // Same advance as the removed glyph, so the rest of the line stays put.
                                out.push(Object::Real((-(w0 + (st.tc + word_space) * 1000.0 / fs)) as f32));
                            }
                        } else {
                            kept.extend_from_slice(code_bytes);
                            let len = (trm[0] * trm[0] + trm[1] * trm[1]).sqrt().max(1e-9);
                            let dir = if fs * st.th < 0.0 { (-trm[0] / len, -trm[1] / len) } else { (trm[0] / len, trm[1] / len) };
                            self.glyphs.push(Glyph { text, bbox: bb, size: scale, dir, op: self.top, font: font.and_then(|f| f.id), code: code_bytes.to_vec(), width: w0, space_before: false });
                        }
                        *tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], tm);
                    }
                    if !kept.is_empty() {
                        out.push(Object::String(kept, StringFormat::Hexadecimal));
                    }
                }
                other => {
                    let adj = num(other);
                    *tm = mul(&[1.0, 0.0, 0.0, 1.0, -adj / 1000.0 * fs * st.th, 0.0], tm);
                    out.push(other.clone());
                }
            }
        }
        (out, changed)
    }
}

fn bbox_of(pts: &[(f64, f64); 4]) -> [f64; 4] {
    let xs = pts.map(|p| p.0);
    let ys = pts.map(|p| p.1);
    let min = |v: [f64; 4]| v.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = |v: [f64; 4]| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    [min(xs), min(ys), max(xs), max(ys)]
}

fn page_id(doc: &Document, page: u32) -> Result<ObjectId> {
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    pages.get(&page).copied().ok_or(GlyphbindError::InvalidPage { page, total })
}

fn page_ops(doc: &Document, id: ObjectId) -> Result<(Vec<Operation>, Dictionary)> {
    let content = doc.get_page_content(id);
    let ops = Content::decode(&content).map(|c| c.operations).unwrap_or_default();
    let res = match inherited_attr(doc, id, b"Resources") {
        Some(Object::Dictionary(d)) => d.clone(),
        Some(Object::Reference(r)) => doc.get_dictionary(*r).cloned().unwrap_or_default(),
        _ => Dictionary::new(),
    };
    Ok((ops, res))
}

/// Every image drawn on a page, in drawing order.
pub fn page_images(doc: &Document, page: u32) -> Result<Vec<PlacedImage>> {
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    let mut w = Walker { doc, glyphs: Vec::new(), redact: None, forms: Vec::new(), images: Vec::new(), top: 0 };
    w.run(ops, &res, IDENTITY, 0);
    Ok(w.images)
}

/// The page's content operations (all content streams, decoded) and resources.
pub(crate) fn page_content(doc: &Document, page: u32) -> Result<(ObjectId, Vec<Operation>, Dictionary)> {
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    Ok((id, ops, res))
}

/// Replaces a page's content with `ops` (one compressed stream).
pub(crate) fn set_page_content(doc: &mut Document, page_id: ObjectId, ops: Vec<Operation>) -> Result<()> {
    let mut stream = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
    let _ = stream.compress();
    let cid = doc.add_object(stream);
    doc.get_dictionary_mut(page_id)?.set("Contents", Object::Reference(cid));
    Ok(())
}

pub(crate) fn invert(m: &[f64; 6]) -> Option<[f64; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

pub(crate) fn mat_mul(a: &[f64; 6], b: &[f64; 6]) -> [f64; 6] {
    mul(a, b)
}

/// Every visible glyph on a page, in content order.
pub fn page_glyphs(doc: &Document, page: u32) -> Result<Vec<Glyph>> {
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    let mut w = Walker { doc, glyphs: Vec::new(), redact: None, forms: Vec::new(), images: Vec::new(), top: 0 };
    w.run(ops, &res, IDENTITY, 0);
    let mut space = false;
    for g in &mut w.glyphs {
        g.space_before = space;
        space = g.text.trim().is_empty();
    }
    Ok(w.glyphs)
}

/// A page's text in reading order (columns detected), with a blank line between
/// paragraphs. Falls back to lopdf's extractor when the glyph engine finds nothing.
pub fn page_text(doc: &Document, page: u32) -> String {
    match page_glyphs(doc, page) {
        Ok(g) if g.iter().any(|g| !g.text.trim().is_empty()) => {
            let mut out = String::new();
            let mut prev: Option<TextLine> = None;
            for l in reading_lines(&g) {
                if let Some(p) = &prev {
                    let h = (p.bbox[3] - p.bbox[1]).max(1.0);
                    // A clear vertical gap, or jumping back up (next column), starts a paragraph.
                    let gap = p.bbox[1] - l.bbox[3];
                    if gap > h * 0.8 || l.bbox[1] > p.bbox[3] {
                        out.push('\n');
                    }
                }
                out.push_str(&l.text);
                out.push('\n');
                prev = Some(l);
            }
            out
        }
        _ => doc.extract_text(&[page]).unwrap_or_default(),
    }
}

/// Writing-direction coordinates for a set of glyphs.
struct Frame {
    dx: f64,
    dy: f64,
}

impl Frame {
    fn of(glyphs: &[&Glyph]) -> Self {
        let (dx, dy) = glyphs.first().map_or((1.0, 0.0), |g| g.dir);
        Self { dx, dy }
    }
    fn along(&self, x: f64, y: f64) -> f64 {
        x * self.dx + y * self.dy
    }
    fn across(&self, x: f64, y: f64) -> f64 {
        -x * self.dy + y * self.dx
    }
    fn key(&self, g: &Glyph) -> (f64, f64) {
        let (x, y) = g.center();
        (self.along(x, y), self.across(x, y))
    }
    fn span(&self, g: &Glyph) -> (f64, f64) {
        let c = [(g.bbox[0], g.bbox[1]), (g.bbox[2], g.bbox[1]), (g.bbox[0], g.bbox[3]), (g.bbox[2], g.bbox[3])].map(|(x, y)| self.along(x, y));
        (c.iter().cloned().fold(f64::MAX, f64::min), c.iter().cloned().fold(f64::MIN, f64::max))
    }
}

/// Glyphs bucketed into lines, top to bottom, each left to right.
fn bucket_lines<'g>(glyphs: &[&'g Glyph], f: &Frame) -> Vec<Vec<&'g Glyph>> {
    let mut sorted: Vec<&Glyph> = glyphs.to_vec();
    // A plain top-to-bottom, left-to-right order (a tolerance inside the comparison would
    // not be a total order, which the standard sort may reject with a panic). Lines are
    // formed below by grouping glyphs whose heights are within half a size.
    sorted.sort_by(|a, b| {
        let ((aa, ac), (ba, bc)) = (f.key(a), f.key(b));
        bc.total_cmp(&ac).then(aa.total_cmp(&ba))
    });
    let mut lines: Vec<(Vec<&Glyph>, f64)> = Vec::new();
    for g in sorted {
        let c = f.key(g).1;
        match lines.last_mut() {
            Some((line, y)) if (c - *y).abs() <= g.size.max(1.0) * 0.5 => line.push(g),
            _ => lines.push((vec![g], c)),
        }
    }
    for (l, _) in &mut lines {
        l.sort_by(|a, b| f.key(a).0.total_cmp(&f.key(b).0));
    }
    lines.into_iter().map(|(l, _)| l).collect()
}

fn make_line(gs: &[&Glyph], f: &Frame) -> TextLine {
    let mut text = String::new();
    let mut bbox = gs[0].bbox;
    let mut prev: Option<&Glyph> = None;
    for g in gs {
        if let Some(p) = prev {
            if g.starts_word(f.span(g).0 - f.span(p).1) && !text.ends_with(' ') && !g.text.starts_with(' ') {
                text.push(' ');
            }
        }
        text.push_str(&g.text);
        bbox = [bbox[0].min(g.bbox[0]), bbox[1].min(g.bbox[1]), bbox[2].max(g.bbox[2]), bbox[3].max(g.bbox[3])];
        prev = Some(g);
    }
    let size = gs.iter().map(|g| g.size).fold(0.0, f64::max);
    TextLine { text: text.trim().to_string(), bbox, size }
}

/// The page's main-direction glyphs grouped into lines (top to bottom, each left to
/// right), keeping the glyphs so callers can locate characters.
pub fn glyph_lines(glyphs: &[Glyph]) -> Vec<Vec<&Glyph>> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    let Some(main) = by_direction(&refs).into_iter().next() else { return vec![] };
    let f = Frame::of(&main);
    bucket_lines(&main, &f)
}

/// Groups glyphs into lines (same baseline band), each sorted left to right,
/// inserting spaces at visible gaps.
pub fn group_lines(glyphs: &[&Glyph]) -> Vec<TextLine> {
    by_direction(glyphs)
        .into_iter()
        .flat_map(|group| {
            let f = Frame::of(&group);
            bucket_lines(&group, &f).iter().map(|l| make_line(l, &f)).collect::<Vec<_>>()
        })
        .filter(|l| !l.text.is_empty())
        .collect()
}

/// Splits glyphs by writing direction (rotated watermarks, vertical labels…),
/// the most common direction first.
fn by_direction<'g>(glyphs: &[&'g Glyph]) -> Vec<Vec<&'g Glyph>> {
    let mut groups: Vec<((i32, i32), Vec<&Glyph>)> = Vec::new();
    for g in glyphs {
        let key = ((g.dir.0 * 50.0).round() as i32, (g.dir.1 * 50.0).round() as i32);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(g),
            None => groups.push((key, vec![g])),
        }
    }
    groups.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    groups.into_iter().map(|(_, v)| v).collect()
}

/// A page's text as paragraphs for reading on a narrow screen (Acrobat's Reflow view):
/// lines in reading order joined into paragraphs, words hyphenated at line ends put back
/// together. The flag marks headings (text clearly larger than the body).
pub fn reflow_paragraphs(doc: &Document, page: u32) -> Vec<(String, bool)> {
    let Ok(glyphs) = page_glyphs(doc, page) else { return vec![] };
    let lines = reading_lines(&glyphs);
    if lines.is_empty() {
        return vec![];
    }
    let mut sizes: Vec<f64> = lines.iter().map(|l| l.size).collect();
    sizes.sort_by(f64::total_cmp);
    let body = sizes[sizes.len() / 2].max(1.0);
    let mut widths: Vec<f64> = lines.iter().map(|l| l.bbox[2] - l.bbox[0]).collect();
    widths.sort_by(f64::total_cmp);
    let full = widths[widths.len() * 3 / 4].max(1.0);
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut prev: Option<&TextLine> = None;
    for l in &lines {
        let heading = l.size > body * 1.15;
        let new_para = match prev {
            None => true,
            Some(p) => {
                let gap = p.bbox[1] - l.bbox[3];
                let ended = p.text.trim_end().ends_with(['.', ':', '?', '!']) && (p.bbox[2] - p.bbox[0]) < full * 0.8;
                (p.size > body * 1.15) != heading || (p.size - l.size).abs() > body * 0.15 || gap > p.size.max(l.size) * 0.9 || gap < -p.size * 2.0 || ended
            }
        };
        let text = l.text.trim();
        match out.last_mut() {
            Some((para, _)) if !new_para => {
                if para.ends_with('-') && text.starts_with(char::is_lowercase) && para.chars().rev().nth(1).is_some_and(char::is_alphabetic) {
                    para.pop();
                    para.push_str(text);
                } else {
                    para.push(' ');
                    para.push_str(text);
                }
            }
            _ => out.push((text.to_string(), heading)),
        }
        prev = Some(l);
    }
    out.retain(|(t, _)| !t.is_empty());
    out
}

/// Lines in reading order: on multi-column pages, each column top to bottom,
/// with lines that span the gutter (titles, full-width headings) kept in place.
pub fn reading_lines(glyphs: &[Glyph]) -> Vec<TextLine> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    by_direction(&refs).into_iter().flat_map(|group| reading_lines_one(&group)).collect()
}

fn reading_lines_one(refs: &[&Glyph]) -> Vec<TextLine> {
    if refs.is_empty() {
        return vec![];
    }
    let f = Frame::of(refs);
    reading_groups(refs, &f).iter().map(|l| make_line(l, &f)).filter(|l| !l.text.is_empty()).collect()
}

/// Glyph lines in reading order (columns one after another), each left to right.
pub fn reading_glyph_lines(glyphs: &[Glyph]) -> Vec<Vec<&Glyph>> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    by_direction(&refs)
        .into_iter()
        .flat_map(|group| {
            let f = Frame::of(&group);
            reading_groups(&group, &f)
        })
        .collect()
}

/// Glyphs grouped into lines in reading order (see [`reading_lines`]).
fn reading_groups<'g>(refs: &[&'g Glyph], f: &Frame) -> Vec<Vec<&'g Glyph>> {
    let lines = bucket_lines(refs, f);
    let (lo, hi) = refs.iter().map(|g| f.span(g)).fold((f64::MAX, f64::MIN), |a, s| (a.0.min(s.0), a.1.max(s.1)));
    let width = hi - lo;

    // Gutter: the position in the middle of the page crossed by the fewest lines.
    let crosses = |x: f64, l: &[&Glyph]| l.iter().any(|g| {
        let s = f.span(g);
        s.0 < x && x < s.1
    }) || l.windows(2).any(|w| {
        let (a, b) = (f.span(w[0]), f.span(w[1]));
        a.1 < x && x < b.0 && b.0 - a.1 < w[1].size * 0.8 // a normal word gap still joins the line
    });
    // Lines split at x into two halves of column-width text (not table cells, not a narrow
    // sidebar beside an abstract).
    let wide_splits = |x: f64| {
        lines
            .iter()
            .filter(|l| !crosses(x, l))
            .filter(|l| {
                let (a, b): (Vec<_>, Vec<_>) = l.iter().map(|g| f.span(g)).partition(|s| s.1 <= x);
                let w = |v: &[(f64, f64)]| v.iter().map(|s| s.1).fold(f64::MIN, f64::max) - v.iter().map(|s| s.0).fold(f64::MAX, f64::min);
                !a.is_empty() && !b.is_empty() && w(&a).min(w(&b)) > width * 0.3
            })
            .count()
    };
    // The fewest crossings, and the most column-width splits.
    let mut best: Option<(usize, f64)> = None;
    let mut best_split: Option<(usize, f64)> = None;
    // One point per step on any real page; a damaged file can put a glyph at 1e15, and a
    // scan of that width in points would never end.
    if width > 0.0 && width.is_finite() {
        let step = (width / 4000.0).max(1.0);
        let mut x = lo + width * 0.3;
        while x <= lo + width * 0.7 {
            let n = lines.iter().filter(|l| crosses(x, l)).count();
            if best.is_none_or(|(bn, _)| n < bn) {
                best = Some((n, x));
            }
            let s = wide_splits(x);
            if best_split.is_none_or(|(bs, _)| s > bs) {
                best_split = Some((s, x));
            }
            x += step;
        }
    }
    let sides = |x: f64| {
        let left = lines.iter().filter(|l| !crosses(x, l) && l.iter().any(|g| f.span(g).1 < x)).count();
        let right = lines.iter().filter(|l| !crosses(x, l) && l.iter().any(|g| f.span(g).0 > x)).count();
        left >= 5 && right >= 5
    };
    // Two real columns: most lines avoid the gutter and both sides are populated. On a first
    // page the full-width title and abstract cross it too; there, many lines split at the
    // gutter into two column-width halves still mark the columns.
    let gutter = best
        .filter(|(n, x)| n * 4 < lines.len() && sides(*x))
        .map(|(_, x)| x)
        .or_else(|| best_split.filter(|(s, x)| *s >= 6 && sides(*x)).map(|(_, x)| x));
    let Some(gx) = gutter else {
        return lines;
    };

    let mut out = Vec::new();
    // Above the first two-column line (title, abstract), a sidebar beside the abstract.
    let mut lines = lines;
    let first = lines.iter().position(|l| !crosses(gx, l) && l.iter().any(|g| f.span(g).1 <= gx) && l.iter().any(|g| f.span(g).0 >= gx)).unwrap_or(0);
    let body = lines.split_off(first);
    match sidebar_apart(&lines, f, lo, width) {
        Some(mut head) => out.append(&mut head),
        None => lines.extend(body.iter().cloned()),
    }
    let lines = if out.is_empty() { lines } else { body };
    let (mut left, mut right): (Vec<Vec<&Glyph>>, Vec<Vec<&Glyph>>) = (vec![], vec![]);
    for l in lines {
        if crosses(gx, &l) {
            out.append(&mut left);
            out.append(&mut right);
            out.push(l);
        } else {
            let (a, b): (Vec<&Glyph>, Vec<&Glyph>) = l.iter().partition(|g| f.span(g).1 <= gx);
            if !a.is_empty() {
                left.push(a);
            }
            if !b.is_empty() {
                right.push(b);
            }
        }
    }
    out.append(&mut left);
    out.append(&mut right);
    out
}

/// Full-width lines of a first page where a narrow sidebar ("Article info", keywords)
/// stands beside the abstract: the sidebar is read first, then the abstract, instead of
/// line by line across both. The two are apart by more than two ems on at least three
/// lines; the sidebar is narrow and the abstract one run of text (not table cells).
fn sidebar_apart<'g>(lines: &[Vec<&'g Glyph>], f: &Frame, lo: f64, width: f64) -> Option<Vec<Vec<&'g Glyph>>> {
    let gap = |w: &[&Glyph]| f.span(w[1]).0 - f.span(w[0]).1 >= 2.0 * w[1].size;
    let crosses = |x: f64, l: &[&Glyph]| l.iter().any(|g| f.span(g).0 < x && x < f.span(g).1) || l.windows(2).any(|w| f.span(w[0]).1 < x && x < f.span(w[1]).0 && !gap(w));
    let both = |x: f64, l: &[&Glyph]| {
        let (p, q): (Vec<&Glyph>, Vec<&Glyph>) = l.iter().partition(|g| f.span(g).1 <= x);
        let narrow = |v: &[&Glyph]| f.span(v[v.len() - 1]).1 - f.span(v[0]).0 < 0.3 * width;
        !crosses(x, l) && !p.is_empty() && !q.is_empty() && (narrow(&p) && !q.windows(2).any(gap) || narrow(&q) && !p.windows(2).any(gap))
    };
    let mut best: Option<(usize, f64)> = None;
    let step = (width / 4000.0).max(1.0);
    let mut x = lo + 0.1 * width;
    while x < lo + 0.9 * width {
        let n = lines.iter().filter(|l| both(x, l)).count();
        if n >= 3 && best.is_none_or(|(bn, _)| n > bn) {
            best = Some((n, x));
        }
        x += step;
    }
    let (_, sx) = best?;
    let mut out = Vec::new();
    let (mut a, mut b): (Vec<Vec<&Glyph>>, Vec<Vec<&Glyph>>) = (vec![], vec![]);
    for l in lines {
        if crosses(sx, l) {
            out.append(&mut a);
            out.append(&mut b);
            out.push(l.clone());
        } else {
            let (p, q): (Vec<&Glyph>, Vec<&Glyph>) = l.iter().partition(|g| f.span(g).1 <= sx);
            if !p.is_empty() {
                a.push(p);
            }
            if !q.is_empty() {
                b.push(q);
            }
        }
    }
    out.append(&mut a);
    out.append(&mut b);
    Some(out)
}

/// Text selected by dragging from `from` to `to` (user space), the way readers do:
/// every glyph between the one nearest the start and the one nearest the end, in
/// reading order (so a drag across a column break continues in the next column).
pub fn select_between(glyphs: &[Glyph], from: (f64, f64), to: (f64, f64)) -> Vec<TextLine> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    let Some(main) = by_direction(&refs).into_iter().next() else { return vec![] };
    let f = Frame::of(&main);
    let lines = reading_groups(&main, &f);
    let flat: Vec<(usize, &Glyph)> = lines.iter().enumerate().flat_map(|(i, l)| l.iter().map(move |g| (i, *g))).collect();
    let dist = |g: &Glyph, p: (f64, f64)| {
        let dx = (g.bbox[0] - p.0).max(p.0 - g.bbox[2]).max(0.0);
        let dy = (g.bbox[1] - p.1).max(p.1 - g.bbox[3]).max(0.0);
        dx * dx + dy * dy * 4.0 // being on the right line matters more
    };
    let nearest = |p: (f64, f64)| (0..flat.len()).min_by(|a, b| dist(flat[*a].1, p).total_cmp(&dist(flat[*b].1, p)));
    let (Some(a), Some(b)) = (nearest(from), nearest(to)) else { return vec![] };
    let (a, b) = (a.min(b), a.max(b));
    let mut out: Vec<Vec<&Glyph>> = Vec::new();
    let mut cur = usize::MAX;
    for (line, g) in &flat[a..=b] {
        if *line != cur {
            out.push(Vec::new());
            cur = *line;
        }
        out.last_mut().unwrap().push(g);
    }
    out.iter().map(|l| make_line(l, &f)).filter(|l| !l.text.is_empty()).collect()
}

/// Lines of the glyphs whose centres fall inside `rect` (user space).
pub fn text_in_rect(glyphs: &[Glyph], rect: [f64; 4]) -> Vec<TextLine> {
    let inside: Vec<&Glyph> = glyphs
        .iter()
        .filter(|g| {
            let (x, y) = g.center();
            x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
        })
        .collect();
    group_lines(&inside)
}

/// Boxes (one per line touched) of every case-insensitive occurrence of `query`.
pub fn find_on_page(glyphs: &[Glyph], query: &str) -> Vec<[f64; 4]> {
    let needle: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if needle.is_empty() {
        return vec![];
    }
    // Match on the glyph stream with whitespace ignored, so line breaks and spacing don't matter.
    let flat: Vec<(char, usize)> = glyphs
        .iter()
        .enumerate()
        .flat_map(|(i, g)| g.text.to_lowercase().chars().filter(|c| !c.is_whitespace()).map(move |c| (c, i)).collect::<Vec<_>>())
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= flat.len() {
        if flat[i..i + needle.len()].iter().map(|p| p.0).eq(needle.iter().copied()) {
            let (a, b) = (flat[i].1, flat[i + needle.len() - 1].1);
            let hit: Vec<&Glyph> = glyphs[a..=b].iter().collect();
            out.extend(group_lines(&hit).into_iter().map(|l| l.bbox));
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Redaction result.
#[derive(Debug, Clone, Default)]
pub struct RedactReport {
    pub glyphs: usize,
    pub images: usize,
    pub annotations: usize,
}

/// Permanently removes text and images under `rects` (user space) from a page —
/// the content itself, not just a cover — removes annotations there, and paints
/// the areas with `fill` (None = leave them blank).
pub fn redact(doc: &mut Document, page: u32, rects: &[[f64; 4]], fill: Option<[f32; 3]>) -> Result<RedactReport> {
    redact_with(doc, page, rects, fill, false)
}

/// Removes only the text under `rects` (images and comments stay). Returns the
/// characters removed.
pub fn remove_text(doc: &mut Document, page: u32, rects: &[[f64; 4]]) -> Result<usize> {
    Ok(redact_with(doc, page, rects, None, true)?.glyphs)
}

fn redact_with(doc: &mut Document, page: u32, rects: &[[f64; 4]], fill: Option<[f32; 3]>, text_only: bool) -> Result<RedactReport> {
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    let (new_ops, forms, glyphs, images) = {
        let mut w = Walker { doc, glyphs: Vec::new(), redact: Some(Redact { rects, glyphs: 0, images: 0, text_only }), forms: Vec::new(), images: Vec::new(), top: 0 };
        let new_ops = w.run(ops, &res, IDENTITY, 0);
        let r = w.redact.take().unwrap();
        (new_ops, w.forms, r.glyphs, r.images)
    };

    let mut operations = vec![Operation::new("q", vec![])];
    operations.extend(new_ops);
    operations.push(Operation::new("Q", vec![]));
    if let Some([r, g, b]) = fill {
        operations.push(Operation::new("q", vec![]));
        operations.push(Operation::new("rg", vec![Object::Real(r), Object::Real(g), Object::Real(b)]));
        for rc in rects {
            let v = [rc[0], rc[1], rc[2] - rc[0], rc[3] - rc[1]].map(|x| Object::Real(x as f32)).to_vec();
            operations.push(Operation::new("re", v));
        }
        operations.push(Operation::new("f", vec![]));
        operations.push(Operation::new("Q", vec![]));
    }
    let mut stream = Stream::new(Dictionary::new(), Content { operations }.encode()?);
    let _ = stream.compress();
    let content_id = doc.add_object(stream);

    // Forms that held redacted content get a private copy for this page.
    let mut resources = res.clone();
    if !forms.is_empty() {
        let mut xobjects = match resources.get(b"XObject").map(|o| deref(doc, o)) {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        for (name, bytes) in forms {
            if let Some(Object::Stream(orig)) = xobjects.get(&name).ok().map(|o| deref(doc, o)).cloned() {
                let mut dict = orig.dict.clone();
                dict.remove(b"Filter");
                dict.remove(b"DecodeParms");
                let mut s = Stream::new(dict, bytes);
                let _ = s.compress();
                let new_id = doc.add_object(s);
                xobjects.set(name, Object::Reference(new_id));
            }
        }
        resources.set("XObject", Object::Dictionary(xobjects));
    }

    // Annotations over the area go too (their text would survive otherwise).
    let mut annotations = 0;
    let annots: Vec<Object> = match doc.get_dictionary(id)?.get(b"Annots").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    let kept: Vec<Object> = annots
        .into_iter()
        .filter(|a| {
            let rect = deref(doc, a).as_dict().ok().and_then(|d| d.get(b"Rect").ok()).and_then(|r| deref(doc, r).as_array().ok()).map(|r| r.iter().map(num).collect::<Vec<_>>());
            let hit = !text_only && rect.is_some_and(|r| r.len() == 4 && rects.iter().any(|rr| intersects(rr, &[r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])])));
            if hit {
                annotations += 1;
            }
            !hit
        })
        .collect();

    let page = doc.get_dictionary_mut(id)?;
    page.set("Contents", Object::Reference(content_id));
    page.set("Resources", Object::Dictionary(resources));
    page.set("Annots", Object::Array(kept));
    doc.prune_objects();
    Ok(RedactReport { glyphs, images, annotations })
}

/// The document's own font for a replacement: the font most used in the selection,
/// with a character → (code, width) table built from text already shown in it.
// ponytail: only characters the document already uses in that font can be written (subset fonts hold nothing else); otherwise Helvetica is used.
struct OriginalFont {
    id: ObjectId,
    map: HashMap<char, (Vec<u8>, f64)>,
}

impl OriginalFont {
    fn pick(doc: &Document, page_glyphs: &[Glyph], inside: &[&Glyph], text: &str) -> Option<Self> {
        let mut counts: HashMap<ObjectId, usize> = HashMap::new();
        for g in inside {
            if let Some(f) = g.font {
                *counts.entry(f).or_default() += 1;
            }
        }
        let id = counts.into_iter().max_by_key(|(_, n)| *n)?.0;
        let mut font = OriginalFont { id, map: HashMap::new() };
        font.learn(page_glyphs);
        if !font.covers(text) {
            for p in 1..=doc.get_pages().len() as u32 {
                font.learn(&page_glyphs_of(doc, p));
                if font.covers(text) {
                    break;
                }
            }
        }
        font.covers(text).then_some(font)
    }

    fn learn(&mut self, glyphs: &[Glyph]) {
        for g in glyphs.iter().filter(|g| g.font == Some(self.id)) {
            let mut chars = g.text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                self.map.entry(c).or_insert_with(|| (g.code.clone(), g.width));
            }
        }
    }

    fn covers(&self, text: &str) -> bool {
        text.chars().all(|c| c == ' ' || c == '\n' || self.map.contains_key(&c))
    }

    /// Advance of `text` in points at `size`; a missing space is 250 units.
    fn width(&self, text: &str, size: f64) -> f64 {
        text.chars().map(|c| self.map.get(&c).map_or(250.0, |m| m.1)).sum::<f64>() * size / 1000.0
    }

    fn tj(&self, text: &str) -> Vec<Object> {
        let mut out = Vec::new();
        let mut run = Vec::new();
        for c in text.chars() {
            match self.map.get(&c) {
                Some((code, _)) => run.extend_from_slice(code),
                None => {
                    if !run.is_empty() {
                        out.push(Object::String(std::mem::take(&mut run), StringFormat::Hexadecimal));
                    }
                    out.push(Object::Real(-250.0));
                }
            }
        }
        if !run.is_empty() {
            out.push(Object::String(run, StringFormat::Hexadecimal));
        }
        out
    }
}

fn page_glyphs_of(doc: &Document, page: u32) -> Vec<Glyph> {
    page_glyphs(doc, page).unwrap_or_default()
}

/// Replaces the text inside `rect` (user space) with `new_text`, set in Helvetica
/// at the original size and starting where the original text started.
/// Returns how many glyphs were replaced.
pub fn replace_text(doc: &mut Document, page: u32, rect: [f64; 4], new_text: &str) -> Result<usize> {
    let glyphs = page_glyphs(doc, page)?;
    let inside: Vec<&Glyph> = glyphs
        .iter()
        .filter(|g| {
            let (x, y) = g.center();
            x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3] && !g.text.trim().is_empty()
        })
        .collect();
    let Some(top) = inside.iter().max_by(|a, b| a.center().1.total_cmp(&b.center().1)) else {
        return Err(GlyphbindError::InvalidArgument("No text in the selected area".into()));
    };
    let size = top.size;
    let line_y = top.center().1;
    let x = inside.iter().filter(|g| (g.center().1 - line_y).abs() < size * 0.5).map(|g| g.bbox[0]).fold(f64::MAX, f64::min);
    let baseline = top.bbox[1] + 0.2 * size;
    let original = OriginalFont::pick(doc, &glyphs, &inside, new_text);
    let removed = redact(doc, page, &[rect], None)?.glyphs;
    if !new_text.trim().is_empty() {
        let (fx, fy) = crate::stamp::page_user_to_frac(doc, page, x, baseline + 0.8 * size)?;
        match original {
            Some(f) => crate::stamp::add_runs_with_font(doc, page, fx, fy, f.id, size, size * 1.2, new_text.lines().map(|l| f.tj(l)).collect())?,
            None => crate::stamp::add_text_at(doc, page, fx, fy, new_text, &crate::stamp::TextStyle { size, margin: 0.0, ..Default::default() })?,
        }
    }
    Ok(removed)
}

/// Replaces a whole paragraph (the text inside `rect`) with `new_text`, wrapped
/// to the paragraph's width at its original size and line spacing, in the document's
/// own font when it already contains every character (else Helvetica). Longer text is
/// set smaller (down to 60 %) so it stays inside the paragraph's original space instead
/// of running into the text below. Returns the lines written and the size used
/// (1.0 = original size).
pub fn replace_paragraph(doc: &mut Document, page: u32, rect: [f64; 4], new_text: &str) -> Result<(usize, f64)> {
    let glyphs = page_glyphs(doc, page)?;
    let lines = text_in_rect(&glyphs, rect);
    let Some(first) = lines.first() else {
        return Err(GlyphbindError::InvalidArgument("No text in the selected area".into()));
    };
    let size = first.size.max(1.0);
    let left = lines.iter().map(|l| l.bbox[0]).fold(f64::MAX, f64::min);
    let right = lines.iter().map(|l| l.bbox[2]).fold(f64::MIN, f64::max).max(rect[2].min(left + 2000.0));
    let width = (right - left).max(size * 4.0);
    // Line pitch from the original lines (tops), else 1.2 × size.
    let leading = if lines.len() > 1 {
        let mut gaps: Vec<f64> = lines.windows(2).map(|w| (w[0].bbox[3] - w[1].bbox[3]).abs()).filter(|g| *g > size * 0.5).collect();
        gaps.sort_by(|a, b| a.total_cmp(b));
        gaps.get(gaps.len() / 2).copied().unwrap_or(size * 1.2)
    } else {
        size * 1.2
    };
    // Greedy word wrap with the document's font widths when it has every character, else Helvetica.
    let inside: Vec<&Glyph> = glyphs.iter().filter(|g| { let (x, y) = g.center(); x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3] }).collect();
    let original = OriginalFont::pick(doc, &glyphs, &inside, new_text);
    let wrap = |size: f64| {
        let measure = |t: &str| match &original {
            Some(f) => f.width(t, size),
            None => crate::stamp::helvetica_width(&crate::stamp::win_ansi(t), size),
        };
        let mut wrapped: Vec<String> = Vec::new();
        for para in new_text.split('\n') {
            let mut cur = String::new();
            for word in para.split_whitespace() {
                let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if measure(&candidate) > width && !cur.is_empty() {
                    wrapped.push(std::mem::replace(&mut cur, word.to_string()));
                } else {
                    cur = candidate;
                }
            }
            wrapped.push(cur);
        }
        wrapped
    };
    // Fit into the original block: from the first line's top to the last line's bottom.
    let height = (first.bbox[3] - lines.last().map_or(first.bbox[1], |l| l.bbox[1])).max(size);
    let mut scale = 1.0;
    let mut wrapped = wrap(size);
    while scale > 0.6 && (wrapped.len() as f64 - 1.0) * leading * scale + size * scale > height + size * 0.3 {
        scale *= 0.95;
        wrapped = wrap(size * scale);
    }
    let (size_used, leading) = (size * scale, leading * scale);
    // The first line's top stays where the paragraph started.
    let baseline = first.bbox[3] - 0.8 * size_used;
    redact(doc, page, &[rect], None)?;
    let (fx, fy) = crate::stamp::page_user_to_frac(doc, page, left, baseline + 0.8 * size_used)?;
    match &original {
        Some(f) => crate::stamp::add_runs_with_font(doc, page, fx, fy, f.id, size_used, leading, wrapped.iter().map(|l| f.tj(l)).collect())?,
        None => crate::stamp::add_text_block(doc, page, fx, fy, &wrapped, &crate::stamp::TextStyle { size: size_used, margin: 0.0, ..Default::default() }, leading)?,
    }
    Ok((wrapped.len(), scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    fn doc() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let c = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 20 Tf 100 700 Td (Secret olivine) Tj 0 -30 Td [(Public) -250 (data)] TJ ET".to_vec(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => c,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", cat);
        doc
    }

    #[test]
    fn glyph_positions_follow_text_state() {
        let d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        assert_eq!(g.iter().map(|g| g.text.as_str()).collect::<String>(), "Secret olivinePublicdata");
        // "S" starts at x=100, baseline 700; Helvetica S is 667/1000 em wide.
        assert!((g[0].bbox[0] - 100.0).abs() < 0.01 && (g[0].bbox[2] - 113.34).abs() < 0.01);
        assert!(g[0].bbox[1] < 700.0 && g[0].bbox[3] > 710.0);
        // TJ adjustment of -250 moves "data" right by 5 pt.
        let p_end = g[19].bbox[2]; // last glyph of "Public"
        assert!((g[20].bbox[0] - p_end - 5.0).abs() < 0.01, "{} vs {}", g[20].bbox[0], p_end);

        let lines = text_in_rect(&g, [0.0, 660.0, 612.0, 720.0]);
        assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Secret olivine", "Public data"]);
        assert_eq!(find_on_page(&g, "OLIVINE").len(), 1);
        assert_eq!(find_on_page(&g, "public data").len(), 1);
    }

    #[test]
    fn tounicode_maps_are_read_leniently() {
        // Sections on one line, a range with an array, a pair of surrogates, text around them.
        let m = to_unicode_map(b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /x def\n1 begincodespacerange <01> <5b> endcodespacerange\n2 beginbfrange\n<01> <02> <0041>\n<10> <11> [<0066 0069> <D835 DC00>]\nendbfrange 1 beginbfchar <0003> <0020> endbfchar endcmap");
        assert_eq!((m[&1].as_str(), m[&2].as_str(), m[&0x10].as_str(), m[&0x11].as_str(), m[&3].as_str()), ("A", "B", "fi", "\u{1D400}", " "));
    }

    #[test]
    fn tounicode_and_glyph_names_win_over_a_lost_encoding() {
        // One glyph name lopdf does not know (/C223) costs it the whole /Differences.
        let mut d = doc();
        let cmap = d.add_object(Stream::new(dictionary! {}, b"1 beginbfchar <01> <0066> endbfchar".to_vec()));
        let font = d.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "ToUnicode" => cmap,
            "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => vec![1.into(), "C223".into(), "r".into(), "o".into(), "m".into()] },
        });
        let f = load_font(&d, d.get_dictionary(font).unwrap());
        assert_eq!([1u8, 2, 3, 4].iter().map(|b| f.decode(&[*b])).collect::<String>(), "from");
    }

    #[test]
    fn a_glyph_far_off_the_page_does_not_stall_the_column_scan() {
        // From a damaged paper: one coordinate of 1e15 made the search for the gutter run
        // for ever (it stepped across the text width one point at a time).
        let mut d = doc();
        let c = d.add_object(Stream::new(dictionary! {}, b"BT /F1 20 Tf 100 700 Td (near) Tj 1000000000000000 0 Td (far) Tj ET".to_vec()));
        let page = d.page_iter().next().unwrap();
        d.get_dictionary_mut(page).unwrap().set("Contents", c);
        assert!(page_text(&d, 1).contains("near"));
    }

    #[test]
    fn a_tight_justified_line_keeps_its_spaces() {
        // Word spacing of -2.4 pt at 20 pt leaves a word gap of 0.16 em: under the visible-gap
        // limit, but the file has a space there.
        let mut d = doc();
        let c = d.add_object(Stream::new(dictionary! {}, b"BT /F1 20 Tf -2.4 Tw 100 700 Td (site population and the unit) Tj ET".to_vec()));
        let page = d.page_iter().next().unwrap();
        d.get_dictionary_mut(page).unwrap().set("Contents", c);
        assert_eq!(page_text(&d, 1).trim(), "site population and the unit");
    }

    #[test]
    fn two_columns_read_left_then_right() {
        let mut d = Document::with_version("1.7");
        let pages_id = d.new_object_id();
        let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let mut c = String::from("BT /F1 16 Tf 72 740 Td (A full width title across the page) Tj ET ");
        for i in 0..6 {
            let y = 700 - i * 14;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (left{i} words) Tj ET BT /F1 10 Tf 320 {y} Td (right{i} words) Tj ET "));
        }
        let cs = d.add_object(Stream::new(dictionary! {}, c.into_bytes()));
        let page = d.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => cs,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        d.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        d.trailer.set("Root", cat);
        let lines: Vec<String> = reading_lines(&page_glyphs(&d, 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(lines[0], "A full width title across the page");
        assert_eq!(&lines[1..4], ["left0 words", "left1 words", "left2 words"]);
        assert_eq!(lines[7], "right0 words");
        // Dragging from "words" on left4 to "right0" continues down the left column, then into the right one.
        let g = page_glyphs(&d, 1).unwrap();
        let sel: Vec<String> = {
            let at = |t: &str, y: f64| g.iter().find(|x| x.text == t && (x.bbox[1] - y).abs() < 4.0 && (x.bbox[0] < 300.0) == (t != "i")).map(|x| ((x.bbox[0] + x.bbox[2]) / 2.0, (x.bbox[1] + x.bbox[3]) / 2.0)).unwrap();
            select_between(&g, at("w", 644.0), at("i", 698.0))
        }.into_iter().map(|l| l.text).collect();
        assert_eq!(sel, ["words", "left5 words", "ri"], "{sel:?}");
        // A drag within one line selects just that part.
        let sel: Vec<String> = select_between(&g, (72.0, 703.0), (88.0, 703.0)).into_iter().map(|l| l.text).collect();
        assert_eq!(sel, ["left0"]);
    }

    fn page_of(content: String) -> Document {
        let mut d = Document::with_version("1.7");
        let pages_id = d.new_object_id();
        let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let cs = d.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page = d.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => cs,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        d.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        d.trailer.set("Root", cat);
        d
    }

    #[test]
    fn first_page_columns_under_a_long_abstract() {
        // 20 full-width abstract lines over 12 two-column lines: the columns are still read one after the other.
        let mut c = String::new();
        for i in 0..20 {
            c.push_str(&format!("BT /F1 10 Tf 72 {} Td (abstract line {i} runs all the way across the page from margin to margin) Tj ET ", 760 - i * 12));
        }
        for i in 0..12 {
            let y = 480 - i * 12;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (left column body text line {i} here) Tj ET BT /F1 10 Tf 320 {y} Td (right column text line {i} here too) Tj ET "));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(lines[20], "left column body text line 0 here", "{lines:?}");
        assert_eq!(lines[32], "right column text line 0 here too");
    }

    #[test]
    fn article_info_sidebar_is_read_apart_from_the_abstract() {
        let mut c = String::from("BT /F1 14 Tf 72 760 Td (A title that runs across the whole width of the first page) Tj ET ");
        for i in 0..8 {
            let y = 720 - i * 12;
            if i < 5 {
                c.push_str(&format!("BT /F1 8 Tf 72 {y} Td (Keyword {i}) Tj ET "));
            }
            c.push_str(&format!("BT /F1 10 Tf 200 {y} Td (abstract line {i} runs on to the right margin of the page) Tj ET "));
        }
        for i in 0..12 {
            let y = 580 - i * 12;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (left column body text line {i} here) Tj ET BT /F1 10 Tf 320 {y} Td (right column text line {i} here too) Tj ET "));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(&lines[1..7], ["Keyword 0", "Keyword 1", "Keyword 2", "Keyword 3", "Keyword 4", "abstract line 0 runs on to the right margin of the page"], "{lines:?}");
        assert_eq!(lines[14], "left column body text line 0 here");
    }

    #[test]
    fn table_rows_on_a_single_column_page_stay_rows() {
        let mut c = String::new();
        for i in 0..10 {
            c.push_str(&format!("BT /F1 10 Tf 72 {} Td (paragraph line {i} runs all the way across the page from margin to margin) Tj ET ", 760 - i * 12));
        }
        for i in 0..10 {
            let y = 600 - i * 12;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (Sample{i}) Tj ET BT /F1 10 Tf 330 {y} Td (12.{i}) Tj ET "));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(lines[10], "Sample0 12.0", "{lines:?}");
    }

    #[test]
    fn replace_text_swaps_words() {
        let mut d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        let word = [g[0].bbox[0] - 1.0, g[0].bbox[1], g[5].bbox[2] + 1.0, g[0].bbox[3]];
        assert_eq!(replace_text(&mut d, 1, word, "Public").unwrap(), 6);
        let lines = text_in_rect(&page_glyphs(&d, 1).unwrap(), [0.0, 690.0, 612.0, 720.0]);
        assert_eq!(lines[0].text, "Public olivine");
    }

    #[test]
    fn replacement_reuses_the_documents_font_when_it_can() {
        let original = page_glyphs(&doc(), 1).unwrap()[0].font.unwrap();
        let font_of = |d: &Document, word: &str| {
            let g = page_glyphs(d, 1).unwrap();
            let first = word.chars().next().unwrap().to_string();
            g.iter().filter(|g| g.text == first && g.bbox[1] > 690.0 && g.bbox[0] < 120.0).map(|g| g.font).next().flatten()
        };
        // Every letter of "live oil" is already shown in the page's font.
        let mut d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        let word = [g[0].bbox[0] - 1.0, g[0].bbox[1], g[5].bbox[2] + 1.0, g[0].bbox[3]];
        replace_text(&mut d, 1, word, "live oil").unwrap();
        assert_eq!(font_of(&d, "live"), Some(original));
        assert!(text_in_rect(&page_glyphs(&d, 1).unwrap(), [0.0, 690.0, 612.0, 720.0])[0].text.starts_with("live oil"));
        // "Zebra": no Z in the document, so Helvetica is used.
        let mut d = doc();
        replace_text(&mut d, 1, word, "Zebra").unwrap();
        assert_ne!(font_of(&d, "Zebra"), Some(original));
        // Paragraph replacement too.
        let mut d = doc();
        replace_paragraph(&mut d, 1, [0.0, 660.0, 612.0, 720.0], "data in olivine").unwrap();
        assert_eq!(font_of(&d, "data"), Some(original));
        crate::render::RenderSnapshot::from_document(&d).unwrap().render_page(1, 1.0).unwrap();
    }

    #[test]
    fn redaction_removes_text_but_keeps_layout() {
        let mut d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        let secret = [g[0].bbox[0] - 1.0, g[0].bbox[1], g[5].bbox[2] + 1.0, g[0].bbox[3]];
        let r = redact(&mut d, 1, &[secret], Some([0.0, 0.0, 0.0])).unwrap();
        assert_eq!(r.glyphs, 6);
        let text = d.extract_text(&[1]).unwrap();
        assert!(!text.contains("Secret") && text.contains("olivine") && text.contains("Public"), "{text:?}");
        // "olivine" did not move.
        let after = page_glyphs(&d, 1).unwrap();
        let o_before = g.iter().find(|x| x.text == "o").unwrap().bbox;
        let o_after = after.iter().find(|x| x.text == "o").unwrap().bbox;
        assert!((o_before[0] - o_after[0]).abs() < 0.01);
    }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    #[test]
    fn longer_paragraph_shrinks_to_stay_in_its_space() {
        let mut d = crate::pages::blank_document(400.0, 500.0);
        let st = crate::stamp::TextStyle { size: 10.0, margin: 0.0, ..Default::default() };
        crate::stamp::add_text_block(&mut d, 1, 0.1, 0.1, &["Shock veins in the Tenham chondrite".into(), "contain ringwoodite and majorite.".into()], &st, 12.0).unwrap();
        crate::stamp::add_text_at(&mut d, 1, 0.1, 0.3, "Next paragraph stays put.", &st).unwrap();
        let g = page_glyphs(&d, 1).unwrap();
        let para: Vec<&Glyph> = g.iter().filter(|g| g.bbox[1] > 400.0).collect();
        let (top, bottom) = (para.iter().map(|g| g.bbox[3]).fold(f64::MIN, f64::max), para.iter().map(|g| g.bbox[1]).fold(f64::MAX, f64::min));
        let next_before: Vec<[f64; 4]> = g.iter().filter(|g| g.bbox[1] < 400.0).map(|g| g.bbox).collect();
        let long = "Shock veins in the Tenham L6 chondrite contain ringwoodite, majorite, akimotoite and bridgmanite-derived glass, recording peak pressures above 23 GPa during the impact.";
        let (lines, scale) = replace_paragraph(&mut d, 1, [30.0, bottom - 1.0, 390.0, top + 1.0], long).unwrap();
        assert!(scale < 1.0 && scale >= 0.6 && lines >= 2, "{lines} lines at {scale}");
        let after = page_glyphs(&d, 1).unwrap();
        let new: Vec<&Glyph> = after.iter().filter(|g| g.bbox[1] > 400.0 - 20.0).collect();
        let new_bottom = new.iter().map(|g| g.bbox[1]).fold(f64::MAX, f64::min);
        assert!(new_bottom >= bottom - 10.0 * 0.3 - 0.5, "ran below the paragraph: {new_bottom} < {bottom}");
        let next_after: Vec<[f64; 4]> = after.iter().filter(|g| g.bbox[1] < 400.0 - 20.0).map(|g| g.bbox).collect();
        assert_eq!(next_after, next_before, "the next paragraph changed");
        // Short text keeps the original size.
        let mut d2 = crate::pages::blank_document(400.0, 500.0);
        crate::stamp::add_text_at(&mut d2, 1, 0.1, 0.1, "Original words here", &st).unwrap();
        assert_eq!(replace_paragraph(&mut d2, 1, [0.0, 400.0, 400.0, 500.0], "New words").unwrap().1, 1.0);
    }
}

#[cfg(test)]
mod glyph_name_tests {
    use super::*;

    #[test]
    fn glyph_names_give_text_when_tounicode_is_empty() {
        assert_eq!(glyph_name_to_text(b"T_h").as_deref(), Some("Th"));
        assert_eq!(glyph_name_to_text(b"ffi").as_deref(), Some("ffi"));
        assert_eq!(glyph_name_to_text(b"uni03BC").as_deref(), Some("μ"));
        assert_eq!(glyph_name_to_text(b"f_f_i.alt").as_deref(), Some("ffi"));
        assert_eq!(glyph_name_to_text(b"endash").as_deref(), Some("–"));
        assert_eq!(glyph_name_to_text(b"xyzzy"), None);
        assert_eq!(win_ansi_char(0x96), Some('–'));
        assert_eq!(win_ansi_char(0x81), None);
    }
}
