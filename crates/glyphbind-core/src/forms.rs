//! AcroForm fields: list and fill. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref, encode_text_string};
use crate::stamp::{helvetica_width, win_ansi};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    CheckBox,
    Radio,
    Choice,
    PushButton,
    Signature,
}

#[derive(Debug, Clone)]
pub struct FormField {
    pub id: ObjectId,
    /// Fully qualified name (`parent.child`).
    pub name: String,
    pub kind: FieldKind,
    pub value: String,
    /// Choice options, or the "on" states of a check box / radio group.
    pub options: Vec<String>,
}

fn name_str(o: &Object) -> Option<String> {
    match o {
        Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
        Object::String(s, _) => Some(decode_text_string(s)),
        _ => None,
    }
}

/// Widget annotations of a terminal field: its widget kids, or the field itself.
fn widgets(doc: &Document, id: ObjectId) -> Vec<ObjectId> {
    let Ok(d) = doc.get_dictionary(id) else { return vec![] };
    match d.get(b"Kids").map(|o| deref(doc, o)) {
        Ok(Object::Array(kids)) if !kids.is_empty() => kids.iter().filter_map(|k| k.as_reference().ok()).collect(),
        _ => vec![id],
    }
}

/// Appearance-state names other than /Off, across a field's widgets.
fn on_states(doc: &Document, id: ObjectId) -> Vec<String> {
    let mut out = Vec::new();
    for w in widgets(doc, id) {
        let Ok(d) = doc.get_dictionary(w) else { continue };
        let Some(n) = d
            .get(b"AP")
            .ok()
            .and_then(|ap| deref(doc, ap).as_dict().ok())
            .and_then(|ap| ap.get(b"N").ok())
            .and_then(|n| deref(doc, n).as_dict().ok())
        else {
            continue;
        };
        for (k, _) in n.iter() {
            let k = String::from_utf8_lossy(k).into_owned();
            if k != "Off" && !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

fn walk(doc: &Document, id: ObjectId, prefix: &str, ft: Option<Vec<u8>>, ff: i64, out: &mut Vec<FormField>, depth: usize) {
    let Ok(d) = doc.get_dictionary(id) else { return };
    if depth > 32 {
        return;
    }
    let partial = match d.get(b"T").map(|o| deref(doc, o)) {
        Ok(Object::String(s, _)) => decode_text_string(s),
        _ => String::new(),
    };
    let name = match (prefix.is_empty(), partial.is_empty()) {
        (_, true) => prefix.to_string(),
        (true, false) => partial,
        (false, false) => format!("{prefix}.{partial}"),
    };
    let ft = d.get(b"FT").ok().and_then(|o| o.as_name().ok()).map(<[u8]>::to_vec).or(ft);
    let ff = d.get(b"Ff").and_then(Object::as_i64).unwrap_or(ff);

    // Kids that carry a /T are child fields; kids without one are just widgets.
    if let Ok(Object::Array(kids)) = d.get(b"Kids").map(|o| deref(doc, o)) {
        let fields: Vec<ObjectId> = kids
            .iter()
            .filter_map(|k| k.as_reference().ok())
            .filter(|k| doc.get_dictionary(*k).map(|kd| kd.has(b"T")).unwrap_or(false))
            .collect();
        if !fields.is_empty() {
            for k in fields {
                walk(doc, k, &name, ft.clone(), ff, out, depth + 1);
            }
            return;
        }
    }

    let kind = match ft.as_deref() {
        Some(b"Tx") => FieldKind::Text,
        Some(b"Ch") => FieldKind::Choice,
        Some(b"Sig") => FieldKind::Signature,
        Some(b"Btn") if ff & (1 << 16) != 0 => FieldKind::PushButton,
        Some(b"Btn") if ff & (1 << 15) != 0 => FieldKind::Radio,
        Some(b"Btn") => FieldKind::CheckBox,
        _ => return,
    };
    let value = d.get(b"V").ok().map(|v| deref(doc, v)).and_then(name_str).unwrap_or_default();
    let options = match kind {
        FieldKind::Choice => match d.get(b"Opt").map(|o| deref(doc, o)) {
            Ok(Object::Array(opts)) => opts
                .iter()
                .filter_map(|o| match deref(doc, o) {
                    Object::Array(pair) => pair.get(1).and_then(name_str),
                    other => name_str(other),
                })
                .collect(),
            _ => vec![],
        },
        FieldKind::CheckBox | FieldKind::Radio => on_states(doc, id),
        _ => vec![],
    };
    out.push(FormField { id, name, kind, value, options });
}

fn acroform(doc: &Document) -> Option<&Dictionary> {
    deref(doc, doc.catalog().ok()?.get(b"AcroForm").ok()?).as_dict().ok()
}

/// Every fillable field, in /Fields order.
pub fn list_fields(doc: &Document) -> Vec<FormField> {
    let mut out = Vec::new();
    if let Some(Ok(Object::Array(fields))) = acroform(doc).map(|f| f.get(b"Fields").map(|o| deref(doc, o))) {
        for f in fields.iter().filter_map(|f| f.as_reference().ok()) {
            walk(doc, f, "", None, 0, &mut out, 0);
        }
    }
    out
}

/// Font size from a /DA string such as `/Helv 0 Tf 0 g` (0 = auto).
fn da_size(da: &str) -> f64 {
    let toks: Vec<&str> = da.split_whitespace().collect();
    toks.iter().position(|t| *t == "Tf").and_then(|i| i.checked_sub(1)).and_then(|i| toks[i].parse().ok()).unwrap_or(0.0)
}

/// A single-line Helvetica appearance for a text widget.
fn text_appearance(doc: &mut Document, widget: ObjectId, value: &str, da: &str) -> Result<()> {
    widget_appearance(doc, widget, &[value.to_string()], None, da)
}

/// A comb field's character count (Ff bit 25 with /MaxLen), on the field or its parent.
fn comb_len(doc: &Document, field: ObjectId) -> Option<usize> {
    let d = doc.get_dictionary(field).ok()?;
    let parent = d.get(b"Parent").and_then(Object::as_reference).ok().and_then(|p| doc.get_dictionary(p).ok());
    let get = |k: &[u8]| d.get(k).ok().or_else(|| parent.and_then(|p| p.get(k).ok())).and_then(|o| o.as_i64().ok());
    (get(b"Ff").unwrap_or(0) & (1 << 24) != 0).then(|| get(b"MaxLen")).flatten().filter(|n| *n > 0).map(|n| n as usize)
}

/// Helvetica appearance: one line centred vertically, or (list boxes, `selected` given)
/// one line per option from the top with the selected one highlighted.
fn widget_appearance(doc: &mut Document, widget: ObjectId, lines: &[String], selected: Option<usize>, da: &str) -> Result<()> {
    let rect: Vec<f64> = match doc.get_dictionary(widget)?.get(b"Rect").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.iter().filter_map(|v| v.as_float().ok().map(f64::from)).collect(),
        _ => return Ok(()),
    };
    if rect.len() != 4 {
        return Ok(());
    }
    let (w, h) = ((rect[2] - rect[0]).abs(), (rect[3] - rect[1]).abs());
    // `selected` = usize::MAX - n marks a comb of n boxes, one character per box.
    let comb = selected.filter(|s| *s > usize::MAX / 2).map(|s| usize::MAX - s);
    if let Some(n) = comb {
        let size = { let s = da_size(da); if s > 0.0 { s } else { (h * 0.7).min(12.0) } };
        let cell = w / n as f64;
        let mut content = format!("/Tx BMC q BT /Helv {size:.2} Tf 0 g ").into_bytes();
        let y = (h - size) / 2.0 + size * 0.22;
        for (i, ch) in lines.iter().enumerate() {
            let x = cell * (i as f64 + 0.5) - helvetica_width(&win_ansi(ch), size) / 2.0;
            content.extend(format!("1 0 0 1 {x:.2} {y:.2} Tm (").into_bytes());
            for b in win_ansi(ch) {
                if matches!(b, b'(' | b')' | b'\\') {
                    content.push(b'\\');
                }
                content.push(b);
            }
            content.extend_from_slice(b") Tj ");
        }
        content.extend_from_slice(b"ET Q EMC");
        let font = doc.add_object(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Font".to_vec())),
            ("Subtype", Object::Name(b"Type1".to_vec())),
            ("BaseFont", Object::Name(b"Helvetica".to_vec())),
            ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
        ]));
        let form = doc.add_object(Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)], "Resources" => dictionary! { "Font" => dictionary! { "Helv" => font } } },
            content,
        ));
        doc.get_dictionary_mut(widget)?.set("AP", dictionary! { "N" => form });
        return Ok(());
    }
    // The field's own settings: multi-line, alignment, border and fill colours.
    let wd = doc.get_dictionary(widget)?.clone();
    let parent = wd.get(b"Parent").and_then(Object::as_reference).ok().and_then(|p| doc.get_dictionary(p).ok());
    let inherited = |k: &[u8]| wd.get(k).ok().or_else(|| parent.and_then(|p| p.get(k).ok())).and_then(|o| o.as_i64().ok());
    let multiline = selected.is_none() && inherited(b"Ff").unwrap_or(0) & (1 << 12) != 0;
    let align = inherited(b"Q").or_else(|| acroform(doc).and_then(|f| f.get(b"Q").ok()).and_then(|o| o.as_i64().ok())).unwrap_or(0);
    let mk = wd.get(b"MK").ok().and_then(|m| deref(doc, m).as_dict().ok());
    let colour = |k: &[u8]| -> Option<String> {
        let a: Vec<f32> = mk?.get(k).ok().and_then(|o| o.as_array().ok())?.iter().filter_map(|v| v.as_float().ok()).collect();
        match a.len() {
            1 => Some(format!("{} g", a[0])),
            3 => Some(format!("{} {} {} rg", a[0], a[1], a[2])),
            4 => Some(format!("{} {} {} {} k", a[0], a[1], a[2], a[3])),
            _ => None,
        }
    };
    let mut size = da_size(da);
    // A multi-line value wraps at word boundaries.
    let wrapped: Vec<String>;
    let lines = if multiline && lines.len() == 1 {
        if size <= 0.0 {
            size = 10.0f64.min(h * 0.7);
        }
        let mut out = Vec::new();
        for para in lines[0].split('\n') {
            let mut cur = String::new();
            for word in para.split(' ') {
                let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if helvetica_width(&win_ansi(&candidate), size) > w - 4.0 && !cur.is_empty() {
                    out.push(std::mem::replace(&mut cur, word.to_string()));
                } else {
                    cur = candidate;
                }
            }
            out.push(cur);
        }
        wrapped = out;
        &wrapped[..]
    } else {
        lines
    };
    let list = selected.is_some() || lines.len() > 1;
    if size <= 0.0 {
        size = if list { 10.0f64.min(h * 0.7) } else { (h * 0.7).min(12.0) };
        let widest = lines.iter().map(|l| helvetica_width(&win_ansi(l), size)).fold(0.0, f64::max);
        if widest > w - 4.0 && widest > 0.0 {
            size = (size * (w - 4.0) / widest).max(4.0);
        }
    }
    let ink = da_colour(da);
    let mut content = Vec::new();
    if let Some(bg) = colour(b"BG") {
        content.extend(format!("q {bg} 0 0 {w:.2} {h:.2} re f Q ").into_bytes());
    }
    if let Some(bc) = colour(b"BC") {
        content.extend(format!("q {} 1 w 0.5 0.5 {:.2} {:.2} re S Q ", bc.replace(" rg", " RG").replace(" g", " G").replace(" k", " K"), w - 1.0, h - 1.0).into_bytes());
    }
    content.extend(format!("/Tx BMC q 1 1 {:.2} {:.2} re W n ", w - 2.0, h - 2.0).into_bytes());
    let step = size * 1.15;
    for (i, line) in lines.iter().enumerate() {
        let y = if list { h - 2.0 - step * (i + 1) as f64 + size * 0.25 } else { (h - size) / 2.0 + size * 0.22 };
        if selected == Some(i) {
            content.extend(format!("0.6 0.75 0.95 rg 1 {:.2} {:.2} {step:.2} re f ", y - size * 0.25, w - 2.0).into_bytes());
        }
        let tw = helvetica_width(&win_ansi(line), size);
        let x = match align {
            1 => (w - tw) / 2.0,
            2 => w - 2.0 - tw,
            _ => 2.0,
        };
        content.extend(format!("BT /Helv {size:.2} Tf {ink} {x:.2} {y:.2} Td (").into_bytes());
        for b in win_ansi(line) {
            if matches!(b, b'(' | b')' | b'\\') {
                content.push(b'\\');
            }
            content.push(b);
        }
        content.extend_from_slice(b") Tj ET ");
    }
    content.extend_from_slice(b"Q EMC");
    let font = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type1".to_vec())),
        ("BaseFont", Object::Name(b"Helvetica".to_vec())),
        ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
    ]));
    let form = doc.add_object(Stream::new(
        Dictionary::from_iter(vec![
            ("Type", Object::Name(b"XObject".to_vec())),
            ("Subtype", Object::Name(b"Form".to_vec())),
            ("BBox", Object::Array(vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)])),
            (
                "Resources",
                Object::Dictionary(Dictionary::from_iter(vec![(
                    "Font",
                    Object::Dictionary(Dictionary::from_iter(vec![("Helv", Object::Reference(font))])),
                )])),
            ),
        ]),
        content,
    ));
    doc.get_dictionary_mut(widget)?
        .set("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(form))])));
    Ok(())
}

/// Tab orders Acrobat offers: (code, name). "" = the order the fields were added in.
pub const TAB_ORDERS: [(&str, &str); 4] = [("R", "By row"), ("C", "By column"), ("S", "By structure"), ("", "In the order added")];

/// Sets every page's tab order (/Tabs R, C or S; "" removes it). By row and by column also
/// sort the page's fields that way, so viewers that ignore /Tabs follow the same order.
/// Returns how many pages changed.
pub fn set_tab_order(doc: &mut Document, mode: &str) -> Result<usize> {
    let mut n = 0;
    for (_, id) in doc.get_pages() {
        let annots: Vec<Object> = match doc.get_dictionary(id)?.get(b"Annots").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.clone(),
            _ => continue,
        };
        if annots.is_empty() {
            continue;
        }
        let pos = |o: &Object| -> (f64, f64) {
            let r: Vec<f64> = o.as_reference().ok().and_then(|r| doc.get_dictionary(r).ok()).and_then(|d| d.get(b"Rect").ok()).and_then(|r| r.as_array().ok()).map(|a| a.iter().filter_map(|v| v.as_float().ok().map(f64::from)).collect()).unwrap_or_default();
            if r.len() == 4 { (r[0].min(r[2]), r[1].max(r[3])) } else { (0.0, 0.0) }
        };
        let mut sorted = annots.clone();
        match mode {
            // Rows from the top (5 pt tolerance), then left to right.
            "R" => sorted.sort_by(|a, b| {
                let (pa, pb) = (pos(a), pos(b));
                ((-pa.1 / 5.0).round() as i64, pa.0 as i64).cmp(&((-pb.1 / 5.0).round() as i64, pb.0 as i64))
            }),
            "C" => sorted.sort_by(|a, b| {
                let (pa, pb) = (pos(a), pos(b));
                ((pa.0 / 5.0).round() as i64, -pa.1 as i64).cmp(&((pb.0 / 5.0).round() as i64, -pb.1 as i64))
            }),
            _ => {}
        }
        let d = doc.get_dictionary_mut(id)?;
        if mode.is_empty() {
            d.remove(b"Tabs");
        } else {
            d.set("Tabs", Object::Name(mode.as_bytes().to_vec()));
        }
        if sorted != annots {
            d.set("Annots", Object::Array(sorted));
        }
        n += 1;
    }
    Ok(n)
}

/// An empty signature field for someone to sign later (Acrobat's "Add digital signature
/// field"), with a dashed outline and "Sign here".
pub fn add_signature_field(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), name: &str) -> Result<()> {
    add_field(doc, page, from, to, NewField::Text, name)?;
    let f = list_fields(doc).into_iter().find(|f| f.name == name.trim()).ok_or_else(|| GlyphbindError::InvalidArgument("The field was not created".into()))?;
    let r: Vec<f64> = doc.get_dictionary(f.id)?.get(b"Rect").and_then(Object::as_array).map(|a| a.iter().filter_map(|v| v.as_float().ok().map(f64::from)).collect()).unwrap_or_default();
    let (w, h) = ((r[2] - r[0]).abs(), (r[3] - r[1]).abs());
    let size = (h * 0.3).clamp(6.0, 12.0);
    let ap = format!("0.55 0.55 0.6 RG 0.8 w [3 2] 0 d 0.5 0.5 {:.2} {:.2} re S BT /Helv {size:.2} Tf 0.55 0.55 0.6 rg 4 {:.2} Td (Sign here) Tj ET", w - 1.0, h - 1.0, (h - size) / 2.0);
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let form = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)], "Resources" => dictionary! { "Font" => dictionary! { "Helv" => font } } }, ap.into_bytes()));
    let d = doc.get_dictionary_mut(f.id)?;
    d.set("FT", Object::Name(b"Sig".to_vec()));
    d.remove(b"DA");
    d.remove(b"V");
    d.set("AP", dictionary! { "N" => form });
    Ok(())
}

/// The text colour of a /DA string ("0 g", "1 0 0 rg"…), black when none is given.
fn da_colour(da: &str) -> String {
    let t: Vec<&str> = da.split_whitespace().collect();
    for (i, op) in t.iter().enumerate() {
        let n = match *op {
            "g" => 1,
            "rg" => 3,
            "k" => 4,
            _ => continue,
        };
        if i >= n && t[i - n..i].iter().all(|v| v.parse::<f64>().is_ok()) {
            return format!("{} {op}", t[i - n..i].join(" "));
        }
    }
    "0 g".into()
}

/// Acrobat's field Properties: tooltip, read-only, required, multi-line, character limit,
/// alignment (0 left, 1 centre, 2 right), font size (0 = auto), border and fill colours, and
/// default value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FieldProps {
    pub tooltip: String,
    pub read_only: bool,
    pub required: bool,
    pub multiline: bool,
    pub max_len: u32,
    pub align: u8,
    pub font_size: f64,
    pub border: Option<[f32; 3]>,
    pub fill: Option<[f32; 3]>,
    pub default: String,
}

fn rgb_of(o: Option<&Object>) -> Option<[f32; 3]> {
    let a: Vec<f32> = o?.as_array().ok()?.iter().filter_map(|v| v.as_float().ok()).collect();
    match a.len() {
        1 => Some([a[0]; 3]),
        3 => Some([a[0], a[1], a[2]]),
        _ => None,
    }
}

pub fn field_props(doc: &Document, field: &FormField) -> FieldProps {
    let Ok(d) = doc.get_dictionary(field.id) else { return FieldProps::default() };
    let parent = d.get(b"Parent").and_then(Object::as_reference).ok().and_then(|p| doc.get_dictionary(p).ok());
    let get = |k: &[u8]| d.get(k).ok().or_else(|| parent.and_then(|p| p.get(k).ok())).map(|o| deref(doc, o));
    let ff = get(b"Ff").and_then(|o| o.as_i64().ok()).unwrap_or(0);
    let w = widgets(doc, field.id).first().and_then(|w| doc.get_dictionary(*w).ok()).cloned().unwrap_or_default();
    let mk = w.get(b"MK").ok().and_then(|m| deref(doc, m).as_dict().ok()).cloned().unwrap_or_default();
    let da = get(b"DA").and_then(|o| o.as_str().ok()).map(|s| String::from_utf8_lossy(s).into_owned()).unwrap_or_default();
    FieldProps {
        tooltip: get(b"TU").and_then(name_str).unwrap_or_default(),
        read_only: ff & 1 != 0,
        required: ff & 2 != 0,
        multiline: ff & (1 << 12) != 0,
        max_len: get(b"MaxLen").and_then(|o| o.as_i64().ok()).unwrap_or(0).max(0) as u32,
        align: get(b"Q").and_then(|o| o.as_i64().ok()).unwrap_or(0).clamp(0, 2) as u8,
        font_size: da_size(&da),
        border: rgb_of(mk.get(b"BC").ok()),
        fill: rgb_of(mk.get(b"BG").ok()),
        default: get(b"DV").and_then(name_str).unwrap_or_default(),
    }
}

/// Sets a field's properties and redraws it.
pub fn set_field_props(doc: &mut Document, field: &FormField, p: &FieldProps) -> Result<()> {
    let rgb = |c: [f32; 3]| Object::Array(c.iter().map(|v| Object::Real(*v)).collect());
    {
        let d = doc.get_dictionary_mut(field.id)?;
        if p.tooltip.trim().is_empty() {
            d.remove(b"TU");
        } else {
            d.set("TU", encode_text_string(p.tooltip.trim()));
        }
        let mut ff = d.get(b"Ff").and_then(Object::as_i64).unwrap_or(0) & !(1 | 2);
        ff |= p.read_only as i64 | ((p.required as i64) << 1);
        if field.kind == FieldKind::Text {
            ff = if p.multiline { ff | (1 << 12) } else { ff & !(1 << 12) };
            if p.max_len > 0 {
                d.set("MaxLen", p.max_len as i64);
            } else {
                d.remove(b"MaxLen");
            }
            d.set("Q", p.align.min(2) as i64);
            if p.default.is_empty() {
                d.remove(b"DV");
            } else {
                d.set("DV", encode_text_string(&p.default));
            }
            d.set("DA", Object::string_literal(format!("/Helv {} Tf 0 g", crate::measure::fmt(p.font_size.max(0.0)))));
        }
        d.set("Ff", ff);
    }
    for w in widgets(doc, field.id) {
        let wd = doc.get_dictionary_mut(w)?;
        let mut mk = match wd.get(b"MK") {
            Ok(Object::Dictionary(m)) => m.clone(),
            _ => Dictionary::new(),
        };
        match p.border {
            Some(c) => mk.set("BC", rgb(c)),
            None => {
                mk.remove(b"BC");
            }
        }
        match p.fill {
            Some(c) => mk.set("BG", rgb(c)),
            None => {
                mk.remove(b"BG");
            }
        }
        wd.set("MK", mk);
    }
    if field.kind == FieldKind::Text {
        // Redraw with the new look (a value longer than the limit is cut).
        let mut v = field.value.clone();
        if p.max_len > 0 {
            v = v.chars().take(p.max_len as usize).collect();
        }
        set_value(doc, field, &v, false)?;
    }
    Ok(())
}

/// Sets a field's value. Text: any string. Check box / radio: one of
/// `FormField::options`, or "Off". Choice: the option text.
pub fn set_field_value(doc: &mut Document, field: &FormField, value: &str) -> Result<()> {
    set_value(doc, field, value, true)
}

/// Where each of `fields`' widgets sits on `page`: (field name, required, rect).
pub fn widget_rects(doc: &Document, page: u32, fields: &[FormField]) -> Vec<(String, bool, [f64; 4])> {
    let Some(pid) = doc.get_pages().get(&page).copied() else { return vec![] };
    let on_page: std::collections::HashSet<ObjectId> = match doc.get_dictionary(pid).and_then(|d| d.get(b"Annots")).map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
        _ => return vec![],
    };
    let mut out = Vec::new();
    for f in fields {
        let required = doc.get_dictionary(f.id).ok().and_then(|d| d.get(b"Ff").ok()).and_then(|v| v.as_i64().ok()).is_some_and(|ff| ff & 2 != 0);
        for w in widgets(doc, f.id).into_iter().filter(|w| on_page.contains(w)) {
            let r: Vec<f64> = doc.get_dictionary(w).ok().and_then(|d| d.get(b"Rect").ok()).and_then(|r| r.as_array().ok()).map(|a| a.iter().filter_map(|v| v.as_float().ok().map(f64::from)).collect()).unwrap_or_default();
            if r.len() == 4 {
                out.push((f.name.clone(), required, [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]));
            }
        }
    }
    out
}

/// Acrobat's Clear Form: every field back to its default value (/DV), or empty / off.
/// Returns how many fields were reset.
pub fn clear_form(doc: &mut Document) -> Result<usize> {
    let mut n = 0;
    for f in list_fields(doc) {
        let dv = match doc.get_dictionary(f.id).and_then(|d| d.get(b"DV")).map(|o| deref(doc, o).clone()) {
            Ok(Object::String(s, _)) => decode_text_string(&s),
            Ok(Object::Name(v)) => String::from_utf8_lossy(&v).into_owned(),
            _ => String::new(),
        };
        let value = match f.kind {
            FieldKind::CheckBox | FieldKind::Radio if dv.is_empty() => "Off".to_string(),
            FieldKind::PushButton | FieldKind::Signature => continue,
            _ => dv,
        };
        if f.value != value && set_value(doc, &f, &value, false).is_ok() {
            n += 1;
        }
    }
    Ok(n)
}

/// [`set_field_value`] without the field's keystroke and validation scripts (for values a
/// calculation or script sets).
pub fn set_field_value_raw(doc: &mut Document, field: &FormField, value: &str) -> Result<()> {
    set_value(doc, field, value, false)
}

fn set_value(doc: &mut Document, field: &FormField, value: &str, validate: bool) -> Result<()> {
    match field.kind {
        FieldKind::Text => {
            let da = match doc.get_dictionary(field.id)?.get(b"DA").map(|o| deref(doc, o)) {
                Ok(Object::String(s, _)) => String::from_utf8_lossy(s).into_owned(),
                _ => acroform(doc)
                    .and_then(|f| f.get(b"DA").ok())
                    .and_then(|o| o.as_str().ok())
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .unwrap_or_default(),
            };
            let (value, shown) = crate::formcalc::prepare(doc, field, value, validate)?;
            doc.get_dictionary_mut(field.id)?.set("V", encode_text_string(&value));
            let comb = comb_len(doc, field.id);
            for w in widgets(doc, field.id) {
                match comb {
                    // One character centred in each box.
                    Some(n) => widget_appearance(doc, w, &shown.chars().take(n).map(String::from).collect::<Vec<_>>(), Some(usize::MAX - n), &da)?,
                    None => text_appearance(doc, w, &shown, &da)?,
                }
            }
        }
        FieldKind::CheckBox | FieldKind::Radio => {
            if value != "Off" && !field.options.iter().any(|o| o == value) {
                return Err(GlyphbindError::InvalidArgument(format!("\"{value}\" is not a state of {}", field.name)));
            }
            doc.get_dictionary_mut(field.id)?.set("V", Object::Name(value.as_bytes().to_vec()));
            for w in widgets(doc, field.id) {
                let has = on_states(doc, w).iter().any(|s| s == value);
                let state = if has { value } else { "Off" };
                doc.get_dictionary_mut(w)?.set("AS", Object::Name(state.as_bytes().to_vec()));
            }
        }
        FieldKind::Choice => {
            doc.get_dictionary_mut(field.id)?.set("V", encode_text_string(value));
            // Combo box (Ff bit 18, possibly on the parent): the chosen text; list box: every option.
            let dict = doc.get_dictionary(field.id)?;
            let ff = dict.get(b"Ff").and_then(Object::as_i64).ok().or_else(|| {
                let parent = dict.get(b"Parent").and_then(Object::as_reference).ok()?;
                doc.get_dictionary(parent).ok()?.get(b"Ff").and_then(Object::as_i64).ok()
            });
            let da = dict.get(b"DA").ok().and_then(|o| deref(doc, o).as_str().ok()).map(|s| String::from_utf8_lossy(s).into_owned()).unwrap_or_default();
            let combo = ff.unwrap_or(0) & (1 << 17) != 0;
            for w in widgets(doc, field.id) {
                if combo {
                    text_appearance(doc, w, value, &da)?;
                } else {
                    widget_appearance(doc, w, &field.options, field.options.iter().position(|o| o == value), &da)?;
                }
            }
            // Other viewers may still redraw with their own styling.
            let form = doc.catalog()?.get(b"AcroForm").and_then(Object::as_reference);
            match form {
                Ok(id) => doc.get_dictionary_mut(id)?.set("NeedAppearances", true),
                Err(_) => {
                    if let Ok(Object::Dictionary(f)) = doc.catalog_mut()?.get_mut(b"AcroForm") {
                        f.set("NeedAppearances", true);
                    }
                }
            }
        }
        FieldKind::PushButton | FieldKind::Signature => {
            return Err(GlyphbindError::InvalidArgument(format!("{} cannot be filled", field.name)));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewField {
    Text,
    CheckBox,
}

fn form_xobject(doc: &mut Document, w: f64, h: f64, content: String) -> ObjectId {
    doc.add_object(Stream::new(
        Dictionary::from_iter(vec![
            ("Type", Object::Name(b"XObject".to_vec())),
            ("Subtype", Object::Name(b"Form".to_vec())),
            ("BBox", Object::Array(vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)])),
        ]),
        content.into_bytes(),
    ))
}

/// Creates a text field or check box in the box between two page-fraction corners.
pub fn add_field(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), kind: NewField, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Give the field a name".into()));
    }
    if list_fields(doc).iter().any(|f| f.name == name) {
        return Err(GlyphbindError::InvalidArgument(format!("A field called {name} already exists")));
    }
    let rect = crate::stamp::page_frac_rect(doc, page, from, to)?;
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if w < 6.0 || h < 6.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out a larger field".into()));
    }
    let page_id = doc.get_pages()[&page];
    let border = format!("0.6 0.6 0.6 RG 1 w 0.5 0.5 {:.2} {:.2} re S", w - 1.0, h - 1.0);
    let mut field = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Annot".to_vec())),
        ("Subtype", Object::Name(b"Widget".to_vec())),
        ("T", encode_text_string(name)),
        ("Rect", Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect())),
        ("F", Object::Integer(4)),
        ("P", Object::Reference(page_id)),
        (
            "MK",
            Object::Dictionary(Dictionary::from_iter(vec![("BC", Object::Array(vec![Object::Real(0.6), Object::Real(0.6), Object::Real(0.6)]))])),
        ),
    ]);
    match kind {
        NewField::Text => {
            field.set("FT", Object::Name(b"Tx".to_vec()));
            field.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
            let ap = form_xobject(doc, w, h, border);
            field.set("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(ap))])));
        }
        NewField::CheckBox => {
            field.set("FT", Object::Name(b"Btn".to_vec()));
            field.set("V", Object::Name(b"Off".to_vec()));
            field.set("AS", Object::Name(b"Off".to_vec()));
            let (m, s) = (w.min(h) * 0.2, w.min(h) * 0.12);
            let tick = format!("{border} 0 g {s:.2} w 1 J {m:.2} {:.2} m {:.2} {m:.2} l {:.2} {:.2} l S", h * 0.5, w * 0.42, w - m, h - m);
            let on = form_xobject(doc, w, h, tick);
            let off = form_xobject(doc, w, h, border);
            field.set(
                "AP",
                Object::Dictionary(Dictionary::from_iter(vec![(
                    "N",
                    Object::Dictionary(Dictionary::from_iter(vec![("Yes", Object::Reference(on)), ("Off", Object::Reference(off))])),
                )])),
            );
        }
    }
    let field_id = doc.add_object(field);

    // Page /Annots and the document's /AcroForm /Fields.
    let mut annots = match doc.get_dictionary(page_id)?.get(b"Annots").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    annots.push(Object::Reference(field_id));
    doc.get_dictionary_mut(page_id)?.set("Annots", Object::Array(annots));

    let form_ref = doc.catalog()?.get(b"AcroForm").and_then(Object::as_reference).ok();
    let mut form = match form_ref {
        Some(id) => doc.get_dictionary(id)?.clone(),
        None => match doc.catalog()?.get(b"AcroForm") {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        },
    };
    let mut fields = match form.get(b"Fields").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    fields.push(Object::Reference(field_id));
    form.set("Fields", Object::Array(fields));
    if !form.has(b"DA") {
        form.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
    }
    if !form.has(b"DR") {
        form.set(
            "DR",
            Object::Dictionary(Dictionary::from_iter(vec![(
                "Font",
                Object::Dictionary(Dictionary::from_iter(vec![(
                    "Helv",
                    Object::Dictionary(Dictionary::from_iter(vec![
                        ("Type", Object::Name(b"Font".to_vec())),
                        ("Subtype", Object::Name(b"Type1".to_vec())),
                        ("BaseFont", Object::Name(b"Helvetica".to_vec())),
                        ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
                    ])),
                )])),
            )])),
        );
    }
    match form_ref {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(form));
        }
        None => doc.catalog_mut()?.set("AcroForm", Object::Dictionary(form)),
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Form data as XFDF (Adobe's XML form-data format).
pub fn export_xfdf(doc: &Document) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\">\n<fields>\n");
    for f in list_fields(doc) {
        if matches!(f.kind, FieldKind::PushButton | FieldKind::Signature) {
            continue;
        }
        out.push_str(&format!("<field name=\"{}\"><value>{}</value></field>\n", xml_escape(&f.name), xml_escape(&f.value)));
    }
    out.push_str("</fields>\n</xfdf>\n");
    out
}

/// Fills fields from XFDF (flat `<field name="a.b">` entries). Returns how many were set.
pub fn import_xfdf(doc: &mut Document, xfdf: &str) -> Result<usize> {
    let fields = list_fields(doc);
    let mut set = 0;
    for chunk in xfdf.split("<field ").skip(1) {
        let Some(name) = chunk.split("name=\"").nth(1).and_then(|s| s.split('"').next()) else { continue };
        let value = chunk.split("<value>").nth(1).and_then(|s| s.split("</value>").next()).map(xml_unescape).unwrap_or_default();
        let name = xml_unescape(name);
        if let Some(f) = fields.iter().find(|f| f.name == name) {
            if f.value != value && set_field_value(doc, f, &value).is_ok() {
                set += 1;
            }
        }
    }
    Ok(set)
}


/// Adds a radio button to group `group` (created on first use) with export value `value`.
pub fn add_radio(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), group: &str, value: &str) -> Result<()> {
    let (group, value) = (group.trim(), value.trim());
    if group.is_empty() || value.is_empty() || value == "Off" {
        return Err(GlyphbindError::InvalidArgument("Give the radio group a name and the button a value".into()));
    }
    let rect = crate::stamp::page_frac_rect(doc, page, from, to)?;
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if w < 6.0 || h < 6.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out a larger button".into()));
    }
    let page_id = doc.get_pages()[&page];
    let parent_id = match list_fields(doc).into_iter().find(|f| f.name == group) {
        Some(f) if f.kind == FieldKind::Radio => f.id,
        Some(_) => return Err(GlyphbindError::InvalidArgument(format!("{group} is not a radio group"))),
        None => {
            let id = doc.add_object(Dictionary::from_iter(vec![
                ("FT", Object::Name(b"Btn".to_vec())),
                ("Ff", Object::Integer((1 << 15) | (1 << 14))), // Radio | NoToggleToOff
                ("T", encode_text_string(group)),
                ("V", Object::Name(b"Off".to_vec())),
                ("Kids", Object::Array(vec![])),
            ]));
            register_field(doc, id)?;
            id
        }
    };
    let r = w.min(h) / 2.0;
    let (cx, cy) = (w / 2.0, h / 2.0);
    let circle = |rad: f64, op: &str| {
        let k = rad * 0.5523;
        format!(
            "{:.2} {cy:.2} m {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c {op} ",
            cx + rad, cx + rad, cy + k, cx + k, cy + rad, cy + rad, cx - k, cy + rad, cx - rad, cy + k, cx - rad,
            cx - rad, cy - k, cx - k, cy - rad, cy - rad, cx + k, cy - rad, cx + rad, cy - k, cx + rad
        )
    };
    let ring = format!("0.5 G 1 w {}", circle(r - 1.0, "S"));
    let on = form_xobject(doc, w, h, format!("{ring}0 g {}", circle(r * 0.45, "f")));
    let off = form_xobject(doc, w, h, ring);
    let widget = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Annot".to_vec())),
        ("Subtype", Object::Name(b"Widget".to_vec())),
        ("Parent", Object::Reference(parent_id)),
        ("Rect", Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect())),
        ("F", Object::Integer(4)),
        ("P", Object::Reference(page_id)),
        ("AS", Object::Name(b"Off".to_vec())),
        (
            "AP",
            Object::Dictionary(Dictionary::from_iter(vec![(
                "N",
                Object::Dictionary(Dictionary::from_iter(vec![(value, Object::Reference(on)), ("Off", Object::Reference(off))])),
            )])),
        ),
    ]));
    if let Ok(Object::Array(kids)) = doc.get_dictionary_mut(parent_id)?.get_mut(b"Kids") {
        kids.push(Object::Reference(widget));
    }
    add_to_page(doc, page_id, widget)
}

/// Adds a drop-down list (combo box) with `options`; the first is selected.
pub fn add_choice(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), name: &str, options: &[String]) -> Result<()> {
    let name = name.trim();
    let options: Vec<&String> = options.iter().filter(|o| !o.trim().is_empty()).collect();
    if name.is_empty() || options.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Give the list a name and at least one option".into()));
    }
    if list_fields(doc).iter().any(|f| f.name == name) {
        return Err(GlyphbindError::InvalidArgument(format!("A field called {name} already exists")));
    }
    let rect = crate::stamp::page_frac_rect(doc, page, from, to)?;
    if rect[2] - rect[0] < 10.0 || rect[3] - rect[1] < 6.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out a larger list".into()));
    }
    let page_id = doc.get_pages()[&page];
    let id = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Annot".to_vec())),
        ("Subtype", Object::Name(b"Widget".to_vec())),
        ("FT", Object::Name(b"Ch".to_vec())),
        ("Ff", Object::Integer(1 << 17)), // Combo
        ("T", encode_text_string(name)),
        ("Opt", Object::Array(options.iter().map(|o| encode_text_string(o)).collect())),
        ("V", encode_text_string(options[0])),
        ("DA", Object::string_literal("/Helv 0 Tf 0 g")),
        ("Rect", Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect())),
        ("F", Object::Integer(4)),
        ("P", Object::Reference(page_id)),
    ]));
    text_appearance(doc, id, options[0], "/Helv 0 Tf 0 g")?;
    register_field(doc, id)?;
    add_to_page(doc, page_id, id)
}

fn add_to_page(doc: &mut Document, page_id: ObjectId, annot: ObjectId) -> Result<()> {
    let mut annots = match doc.get_dictionary(page_id)?.get(b"Annots").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    annots.push(Object::Reference(annot));
    doc.get_dictionary_mut(page_id)?.set("Annots", Object::Array(annots));
    Ok(())
}

/// Appends a top-level field to /AcroForm /Fields (creating the form if needed).
fn register_field(doc: &mut Document, field: ObjectId) -> Result<()> {
    let form_ref = doc.catalog()?.get(b"AcroForm").and_then(Object::as_reference).ok();
    let mut form = match form_ref {
        Some(id) => doc.get_dictionary(id)?.clone(),
        None => match doc.catalog()?.get(b"AcroForm") {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        },
    };
    let mut fields = match form.get(b"Fields").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    fields.push(Object::Reference(field));
    form.set("Fields", Object::Array(fields));
    if !form.has(b"DA") {
        form.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
    }
    match form_ref {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(form));
        }
        None => doc.catalog_mut()?.set("AcroForm", Object::Dictionary(form)),
    }
    Ok(())
}

/// Acrobat's "Merge data files into spreadsheet": the field values of many filled-in
/// copies of a form, one row per file (first column: file name), one column per field
/// in the order first seen. Files that cannot be read get a row with the reason.
pub fn merge_form_data(paths: &[std::path::PathBuf]) -> Vec<Vec<String>> {
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<(String, std::collections::HashMap<String, String>)> = Vec::new();
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut values = std::collections::HashMap::new();
        match Document::load(p) {
            Ok(doc) => {
                for f in list_fields(&doc) {
                    if matches!(f.kind, FieldKind::Signature | FieldKind::PushButton) {
                        continue;
                    }
                    if !columns.contains(&f.name) {
                        columns.push(f.name.clone());
                    }
                    values.insert(f.name, f.value);
                }
            }
            Err(e) => {
                values.insert("(error)".into(), e.to_string());
                if !columns.iter().any(|c| c == "(error)") {
                    columns.push("(error)".into());
                }
            }
        }
        rows.push((name, values));
    }
    let mut table = vec![std::iter::once("File".to_string()).chain(columns.iter().cloned()).collect::<Vec<_>>()];
    for (name, values) in rows {
        table.push(std::iter::once(name).chain(columns.iter().map(|c| values.get(c).cloned().unwrap_or_default())).collect());
    }
    table
}

/// A table as CSV (cells quoted when needed).
pub fn table_csv(table: &[Vec<String>]) -> String {
    let cell = |c: &str| if c.contains([',', '"', '\n', '\r']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c.to_string() };
    table.iter().map(|r| r.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",") + "\r\n").collect()
}

/// Ways to line up form fields (Prepare Form → Align, Center, Distribute, Match size).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrange {
    Left,
    Right,
    Top,
    Bottom,
    CenterHorizontally,
    CenterVertically,
    DistributeHorizontally,
    DistributeVertically,
    SameWidth,
    SameHeight,
}

impl Arrange {
    pub const ALL: [Arrange; 10] = [
        Arrange::Left,
        Arrange::Right,
        Arrange::Top,
        Arrange::Bottom,
        Arrange::CenterHorizontally,
        Arrange::CenterVertically,
        Arrange::DistributeHorizontally,
        Arrange::DistributeVertically,
        Arrange::SameWidth,
        Arrange::SameHeight,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Arrange::Left => "Align left",
            Arrange::Right => "Align right",
            Arrange::Top => "Align top",
            Arrange::Bottom => "Align bottom",
            Arrange::CenterHorizontally => "Centre on a vertical line",
            Arrange::CenterVertically => "Centre on a horizontal line",
            Arrange::DistributeHorizontally => "Space evenly across",
            Arrange::DistributeVertically => "Space evenly down",
            Arrange::SameWidth => "Same width",
            Arrange::SameHeight => "Same height",
        }
    }
}

fn rect_of(doc: &Document, id: ObjectId) -> Option<[f64; 4]> {
    let a = doc.get_dictionary(id).ok()?.get(b"Rect").ok()?.as_array().ok()?;
    let v: Vec<f64> = a.iter().map(|x| x.as_float().map(f64::from).or_else(|_| x.as_i64().map(|i| i as f64)).unwrap_or(0.0)).collect();
    (v.len() == 4).then(|| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

fn set_rect(doc: &mut Document, id: ObjectId, r: [f64; 4]) -> Result<()> {
    doc.get_dictionary_mut(id)?.set("Rect", Object::Array(r.iter().map(|v| Object::Real(*v as f32)).collect()));
    Ok(())
}

/// Lines up the named fields (in page coordinates). The first field is the one the
/// others are aligned to or sized like; spacing keeps the outermost two in place.
/// A field with several widgets (a radio group) moves as one block and is not resized.
/// Returns how many fields moved or changed size.
pub fn arrange_fields(doc: &mut Document, names: &[String], how: Arrange) -> Result<usize> {
    let fields = list_fields(doc);
    let mut items: Vec<(Vec<ObjectId>, [f64; 4])> = Vec::new();
    for n in names {
        let f = fields.iter().find(|f| &f.name == n).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No field called {n}")))?;
        let ws = widgets(doc, f.id);
        let rects: Vec<[f64; 4]> = ws.iter().filter_map(|w| rect_of(doc, *w)).collect();
        let Some(b) = rects.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { continue };
        items.push((ws, b));
    }
    let min = if matches!(how, Arrange::DistributeHorizontally | Arrange::DistributeVertically) { 3 } else { 2 };
    if items.len() < min {
        return Err(GlyphbindError::InvalidArgument(format!("Choose at least {min} fields")));
    }
    let anchor = items[0].1;
    // New position (dx, dy) or size for each item.
    let mut moves: Vec<(usize, f64, f64)> = Vec::new();
    let mut sizes: Vec<(usize, Option<f64>, Option<f64>)> = Vec::new();
    let centre = |b: [f64; 4]| ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    match how {
        Arrange::DistributeHorizontally | Arrange::DistributeVertically => {
            let horizontal = how == Arrange::DistributeHorizontally;
            let key = |b: [f64; 4]| if horizontal { centre(b).0 } else { centre(b).1 };
            let mut order: Vec<usize> = (0..items.len()).collect();
            order.sort_by(|a, b| key(items[*a].1).total_cmp(&key(items[*b].1)));
            let (first, last) = (key(items[order[0]].1), key(items[*order.last().expect("3+ items")].1));
            let step = (last - first) / (order.len() - 1) as f64;
            for (k, &i) in order.iter().enumerate() {
                let d = first + step * k as f64 - key(items[i].1);
                moves.push(if horizontal { (i, d, 0.0) } else { (i, 0.0, d) });
            }
        }
        Arrange::SameWidth => sizes.extend((1..items.len()).map(|i| (i, Some(anchor[2] - anchor[0]), None))),
        Arrange::SameHeight => sizes.extend((1..items.len()).map(|i| (i, None, Some(anchor[3] - anchor[1])))),
        _ => {
            for (i, (_, b)) in items.iter().enumerate().skip(1) {
                let (dx, dy) = match how {
                    Arrange::Left => (anchor[0] - b[0], 0.0),
                    Arrange::Right => (anchor[2] - b[2], 0.0),
                    Arrange::Top => (0.0, anchor[3] - b[3]),
                    Arrange::Bottom => (0.0, anchor[1] - b[1]),
                    Arrange::CenterHorizontally => (centre(anchor).0 - centre(*b).0, 0.0),
                    _ => (0.0, centre(anchor).1 - centre(*b).1),
                };
                moves.push((i, dx, dy));
            }
        }
    }
    let mut changed = 0;
    for (i, dx, dy) in moves {
        if dx.abs() < 0.01 && dy.abs() < 0.01 {
            continue;
        }
        for w in items[i].0.clone() {
            if let Some(r) = rect_of(doc, w) {
                set_rect(doc, w, [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy])?;
            }
        }
        changed += 1;
    }
    for (i, w, h) in sizes {
        let (ws, b) = &items[i];
        if ws.len() != 1 {
            continue;
        }
        // Keep the top-left corner; the appearance is scaled into the new box by viewers.
        let r = [b[0], h.map_or(b[1], |h| b[3] - h), w.map_or(b[2], |w| b[0] + w), b[3]];
        if r != *b {
            set_rect(doc, ws[0], r)?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// Puts copies of a field on other pages (Acrobat's "Duplicate Across Pages"): the
/// copies are widgets of the same field, so they always show the same value. Pages
/// that already show the field are skipped. Returns how many copies were added.
pub fn duplicate_field(doc: &mut Document, name: &str, pages: &[u32]) -> Result<usize> {
    let field = list_fields(doc).into_iter().find(|f| f.name == name).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No field called {name}")))?;
    let widget_ids = widgets(doc, field.id);
    let first = *widget_ids.first().ok_or_else(|| GlyphbindError::InvalidArgument("The field has no widget".into()))?;
    let template = doc.get_dictionary(first)?.clone();
    // A field that is its own widget is split into a field with one widget kid.
    let parent = if first == field.id {
        let mut parent = Dictionary::new();
        let mut widget = template.clone();
        for key in [b"T".as_slice(), b"FT", b"V", b"DV", b"Ff", b"Opt", b"TU", b"TM", b"MaxLen", b"DA", b"Q", b"AA", b"Parent", b"Kids"] {
            if let Ok(v) = widget.get(key) {
                parent.set(key, v.clone());
                if key != b"DA" && key != b"Q" {
                    widget.remove(key);
                }
            }
        }
        let parent_id = doc.add_object(parent);
        widget.set("Parent", Object::Reference(parent_id));
        doc.objects.insert(first, Object::Dictionary(widget));
        doc.get_dictionary_mut(parent_id)?.set("Kids", Object::Array(vec![Object::Reference(first)]));
        // Point the form's field list (or the old parent's kids) at the new field.
        let holder: Option<ObjectId> = template.get(b"Parent").and_then(Object::as_reference).ok();
        let swap = |list: &mut Vec<Object>| {
            for o in list.iter_mut() {
                if *o == Object::Reference(first) {
                    *o = Object::Reference(parent_id);
                }
            }
        };
        match holder {
            Some(h) => {
                let mut kids = match doc.get_dictionary(h)?.get(b"Kids").map(|o| deref(doc, o)) {
                    Ok(Object::Array(a)) => a.clone(),
                    _ => vec![],
                };
                swap(&mut kids);
                doc.get_dictionary_mut(h)?.set("Kids", Object::Array(kids));
            }
            None => {
                let form_ref = doc.catalog()?.get(b"AcroForm").and_then(Object::as_reference).ok();
                let mut form = match form_ref {
                    Some(id) => doc.get_dictionary(id)?.clone(),
                    None => doc.catalog()?.get(b"AcroForm").and_then(Object::as_dict).cloned().unwrap_or_default(),
                };
                let mut fields = match form.get(b"Fields").map(|o| deref(doc, o)) {
                    Ok(Object::Array(a)) => a.clone(),
                    _ => vec![],
                };
                swap(&mut fields);
                form.set("Fields", Object::Array(fields));
                match form_ref {
                    Some(id) => {
                        doc.objects.insert(id, Object::Dictionary(form));
                    }
                    None => doc.catalog_mut()?.set("AcroForm", Object::Dictionary(form)),
                }
            }
        }
        parent_id
    } else {
        field.id
    };
    let on_pages: Vec<ObjectId> = widgets(doc, parent).iter().filter_map(|w| doc.get_dictionary(*w).ok()?.get(b"P").ok()?.as_reference().ok()).collect();
    let all = doc.get_pages();
    let mut added = 0;
    for p in pages {
        let page_id = *all.get(p).ok_or(GlyphbindError::InvalidPage { page: *p, total: all.len() as u32 })?;
        if on_pages.contains(&page_id) {
            continue;
        }
        let mut copy = doc.get_dictionary(first)?.clone();
        copy.set("P", Object::Reference(page_id));
        copy.set("Parent", Object::Reference(parent));
        copy.remove(b"StructParent");
        let cid = doc.add_object(copy);
        let mut annots = match doc.get_dictionary(page_id)?.get(b"Annots").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![],
        };
        annots.push(Object::Reference(cid));
        doc.get_dictionary_mut(page_id)?.set("Annots", Object::Array(annots));
        let mut kids = match doc.get_dictionary(parent)?.get(b"Kids").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![],
        };
        kids.push(Object::Reference(cid));
        doc.get_dictionary_mut(parent)?.set("Kids", Object::Array(kids));
        added += 1;
    }
    Ok(added)
}

#[cfg(test)]
mod props_tests {
    use super::*;

    #[test]
    fn clear_form_restores_defaults() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_field(&mut doc, 1, (0.1, 0.1), (0.5, 0.2), NewField::Text, "name").unwrap();
        add_field(&mut doc, 1, (0.1, 0.3), (0.5, 0.4), NewField::Text, "country").unwrap();
        add_field(&mut doc, 1, (0.1, 0.5), (0.2, 0.6), NewField::CheckBox, "agree").unwrap();
        let f = |doc: &Document, n: &str| list_fields(doc).into_iter().find(|f| f.name == n).unwrap();
        let mut p = field_props(&doc, &f(&doc, "country"));
        p.default = "India".into();
        let x = f(&doc, "country");
        set_field_props(&mut doc, &x, &p).unwrap();
        let x = f(&doc, "name");
        set_field_value(&mut doc, &x, "Kishan").unwrap();
        let x = f(&doc, "country");
        set_field_value(&mut doc, &x, "Japan").unwrap();
        let on = f(&doc, "agree").options[0].clone();
        let x = f(&doc, "agree");
        set_field_value(&mut doc, &x, &on).unwrap();
        assert_eq!(clear_form(&mut doc).unwrap(), 3);
        assert_eq!((f(&doc, "name").value, f(&doc, "country").value, f(&doc, "agree").value), (String::new(), "India".to_string(), "Off".to_string()));
        assert_eq!(clear_form(&mut doc).unwrap(), 0);
        let fields = list_fields(&doc);
        let r = widget_rects(&doc, 1, &fields);
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|(_, req, b)| !req && b[2] > b[0] && b[3] > b[1]));
    }

    #[test]
    fn tab_order_by_row_and_column() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        // Added out of order: bottom-left, top-right, top-left.
        add_field(&mut doc, 1, (0.1, 0.6), (0.4, 0.7), NewField::Text, "c").unwrap();
        add_field(&mut doc, 1, (0.6, 0.1), (0.9, 0.2), NewField::Text, "b").unwrap();
        add_field(&mut doc, 1, (0.1, 0.1), (0.4, 0.2), NewField::Text, "a").unwrap();
        let order = |doc: &Document| -> Vec<String> {
            let id = doc.get_pages()[&1];
            doc.get_dictionary(id).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| list_fields(doc).into_iter().find(|f| Object::Reference(f.id) == *o).unwrap().name).collect()
        };
        assert_eq!(set_tab_order(&mut doc, "R").unwrap(), 1);
        assert_eq!(order(&doc), ["a", "b", "c"]);
        set_tab_order(&mut doc, "C").unwrap();
        assert_eq!(order(&doc), ["a", "c", "b"]);
        let id = doc.get_pages()[&1];
        assert_eq!(doc.get_dictionary(id).unwrap().get(b"Tabs").unwrap().as_name().unwrap(), b"C");
    }

    #[test]
    fn properties_round_trip_and_change_the_look() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_field(&mut doc, 1, (0.1, 0.1), (0.9, 0.4), NewField::Text, "Notes").unwrap();
        let f = list_fields(&doc).remove(0);
        let p = FieldProps { tooltip: "Describe the thin section".into(), required: true, multiline: true, max_len: 200, align: 1, font_size: 11.0, border: Some([0.0, 0.0, 0.0]), fill: Some([1.0, 1.0, 0.8]), default: "None".into(), ..Default::default() };
        set_field_props(&mut doc, &f, &p).unwrap();
        assert_eq!(field_props(&doc, &f), p);
        set_field_value(&mut doc, &f, "Shock veins with ringwoodite lamellae and majorite garnet; olivine shows planar fractures and mosaicism").unwrap();
        // Wrapped onto several lines, on the yellow fill.
        crate::annotations::flatten(&mut doc, true).unwrap();
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let yellow = img.rgba.chunks(4).filter(|c| c[0] > 240 && c[1] > 240 && c[2] > 180 && c[2] < 220).count();
        assert!(yellow > 15_000, "{yellow}"); // the 240 × 90 box less text and border
        let text = crate::text::page_text(&doc, 1);
        assert!(text.lines().filter(|l| !l.trim().is_empty()).count() >= 2, "{text}");
        assert_eq!(da_colour("/Helv 0 Tf 1 0 0 rg"), "1 0 0 rg");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_duplicated_across_pages_shares_its_value() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        for i in 1..4 {
            crate::pages::insert_blank_page(&mut doc, i, 300.0, 300.0).unwrap();
        }
        add_field(&mut doc, 1, (0.1, 0.9), (0.5, 0.95), NewField::Text, "Sample ID").unwrap();
        assert_eq!(duplicate_field(&mut doc, "Sample ID", &[1, 2, 3, 4]).unwrap(), 3);
        assert_eq!(duplicate_field(&mut doc, "Sample ID", &[2]).unwrap(), 0, "already there");
        let fields = list_fields(&doc);
        assert_eq!(fields.iter().filter(|f| f.name == "Sample ID").count(), 1, "still one field");
        set_field_value(&mut doc, &fields[0], "Katol L6").unwrap();
        for p in 1..=4 {
            let text = crate::text::page_text(&{ let mut d = doc.clone(); crate::annotations::flatten(&mut d, true).unwrap(); d }, p);
            assert!(text.contains("Katol L6"), "page {p}: {text}");
        }
    }

    #[test]
    fn fields_align_distribute_and_match_size() {
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        add_field(&mut doc, 1, (0.10, 0.10), (0.40, 0.15), NewField::Text, "a").unwrap();
        add_field(&mut doc, 1, (0.17, 0.30), (0.37, 0.36), NewField::Text, "b").unwrap();
        add_field(&mut doc, 1, (0.12, 0.80), (0.30, 0.84), NewField::Text, "c").unwrap();
        let names: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let rect = |doc: &Document, n: &str| rect_of(doc, list_fields(doc).into_iter().find(|f| f.name == n).unwrap().id).unwrap();
        assert_eq!(arrange_fields(&mut doc, &names, Arrange::Left).unwrap(), 2);
        assert!((rect(&doc, "b")[0] - rect(&doc, "a")[0]).abs() < 0.01 && (rect(&doc, "c")[0] - rect(&doc, "a")[0]).abs() < 0.01);
        arrange_fields(&mut doc, &names, Arrange::SameWidth).unwrap();
        let w = |r: [f64; 4]| r[2] - r[0];
        assert!((w(rect(&doc, "c")) - w(rect(&doc, "a"))).abs() < 0.01);
        arrange_fields(&mut doc, &names, Arrange::DistributeVertically).unwrap();
        let cy = |r: [f64; 4]| (r[1] + r[3]) / 2.0;
        let (a, b, c) = (cy(rect(&doc, "a")), cy(rect(&doc, "b")), cy(rect(&doc, "c")));
        assert!(((a - b) - (b - c)).abs() < 0.01, "{a} {b} {c}");
        assert!(arrange_fields(&mut doc, &names[..2], Arrange::DistributeVertically).is_err());
        assert!(arrange_fields(&mut doc, &["a".into(), "nope".into()], Arrange::Top).is_err());
    }

    #[test]
    fn returned_forms_merge_into_one_table() {
        let dir = std::env::temp_dir().join(format!("glyphbind-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for (i, (sample, shocked)) in [("Katol, L6", true), ("Tenham", false)].iter().enumerate() {
            let mut doc = crate::pages::blank_document(300.0, 300.0);
            add_field(&mut doc, 1, (0.1, 0.1), (0.8, 0.2), NewField::Text, "sample").unwrap();
            add_field(&mut doc, 1, (0.1, 0.3), (0.16, 0.36), NewField::CheckBox, "shocked").unwrap();
            let fields = list_fields(&doc);
            set_field_value(&mut doc, fields.iter().find(|f| f.name == "sample").unwrap(), sample).unwrap();
            if *shocked {
                let f = list_fields(&doc).into_iter().find(|f| f.name == "shocked").unwrap();
                let on = f.options.first().cloned().unwrap_or_else(|| "Yes".into());
                set_field_value(&mut doc, &f, &on).unwrap();
            }
            let p = dir.join(format!("form{i}.pdf"));
            doc.save(&p).unwrap();
            paths.push(p);
        }
        paths.push(dir.join("missing.pdf"));
        let t = merge_form_data(&paths);
        assert_eq!(t[0][..3], ["File", "sample", "shocked"]);
        assert_eq!(t[1][..2], ["form0.pdf", "Katol, L6"]);
        assert!(!t[1][2].is_empty() && t[2][2].is_empty() || t[2][2] == "Off", "{t:?}");
        assert!(t[3].last().unwrap().len() > 3, "the unreadable file says why: {t:?}");
        assert!(table_csv(&t).contains("\"Katol, L6\""));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn create_fill_export_import() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_field(&mut doc, 1, (0.1, 0.1), (0.8, 0.2), NewField::Text, "sample").unwrap();
        add_field(&mut doc, 1, (0.1, 0.3), (0.16, 0.36), NewField::CheckBox, "shocked").unwrap();
        assert!(add_field(&mut doc, 1, (0.1, 0.5), (0.8, 0.6), NewField::Text, "sample").is_err());
        let f = list_fields(&doc);
        assert_eq!(f.iter().map(|f| (f.name.as_str(), f.kind)).collect::<Vec<_>>(), [("sample", FieldKind::Text), ("shocked", FieldKind::CheckBox)]);
        assert_eq!(f[1].options, ["Yes"]);

        set_field_value(&mut doc, &f[0], "Jilin <L5> & co").unwrap();
        let xfdf = export_xfdf(&doc);
        assert!(xfdf.contains("<value>Jilin &lt;L5&gt; &amp; co</value>"), "{xfdf}");

        let mut other = crate::pages::blank_document(300.0, 300.0);
        add_field(&mut other, 1, (0.1, 0.1), (0.8, 0.2), NewField::Text, "sample").unwrap();
        add_field(&mut other, 1, (0.1, 0.3), (0.16, 0.36), NewField::CheckBox, "shocked").unwrap();
        let xfdf = xfdf.replace("<field name=\"shocked\"><value>Off</value>", "<field name=\"shocked\"><value>Yes</value>");
        assert_eq!(import_xfdf(&mut other, &xfdf).unwrap(), 2);
        let g = list_fields(&other);
        assert_eq!((g[0].value.as_str(), g[1].value.as_str()), ("Jilin <L5> & co", "Yes"));
    }
}
