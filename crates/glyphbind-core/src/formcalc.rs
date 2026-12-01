//! Form field formats (number, percent, date), calculations and their order, and image
//! fields, written as the JavaScript actions Acrobat uses (AFNumber_Format, AFDate_FormatEx,
//! AFSimple_Calculate, simplified field notation) and evaluated here without a JavaScript
//! engine. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::forms::{list_fields, FieldKind, FormField};
use crate::inspect::{decode_text_string, deref};

fn bad(s: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(s.into())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Format {
    None,
    /// Decimals, thousands separator, currency symbol put in front.
    Number { decimals: u8, separator: bool, currency: String },
    Percent { decimals: u8 },
    /// An Acrobat date pattern such as `dd/mm/yyyy`, `mmm d, yyyy`, `yyyy-mm-dd HH:MM`.
    Date(String),
}

pub const DATE_PATTERNS: [&str; 8] = ["dd/mm/yyyy", "mm/dd/yyyy", "yyyy-mm-dd", "d mmm yyyy", "mmm d, yyyy", "d mmmm yyyy", "dd.mm.yy", "dd/mm/yyyy HH:MM"];

#[derive(Debug, Clone, PartialEq)]
pub enum Calculation {
    /// SUM, PRD, AVG, MIN or MAX of the named fields.
    Simple { op: String, fields: Vec<String> },
    /// Simplified field notation: field names with + - * / and brackets.
    Expression(String),
    /// Any other JavaScript (run in the script engine).
    Script(String),
}

pub const OPS: [(&str, &str); 5] = [("SUM", "Sum"), ("PRD", "Product"), ("AVG", "Average"), ("MIN", "Minimum"), ("MAX", "Maximum")];

fn js_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn js_text(doc: &Document, o: &Object) -> Option<String> {
    let d = deref(doc, o).as_dict().ok()?;
    match deref(doc, d.get(b"JS").ok()?) {
        Object::String(s, _) => Some(decode_text_string(s)),
        Object::Stream(s) => Some(String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned()),
        _ => None,
    }
}

/// The field's additional-action script for `key` (F format, K keystroke, C calculate).
fn script(doc: &Document, field: ObjectId, key: &[u8]) -> Option<String> {
    let d = doc.get_dictionary(field).ok()?;
    let aa = deref(doc, d.get(b"AA").ok()?).as_dict().ok()?;
    js_text(doc, aa.get(key).ok()?)
}

fn set_scripts(doc: &mut Document, field: ObjectId, scripts: &[(&str, Option<String>)]) -> Result<()> {
    let mut aa = match doc.get_dictionary(field)?.get(b"AA").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    for (key, js) in scripts {
        match js {
            Some(js) => aa.set(*key, Object::Dictionary(Dictionary::from_iter(vec![("S", Object::Name(b"JavaScript".to_vec())), ("JS", Object::string_literal(js.as_str()))]))),
            None => {
                aa.remove(key.as_bytes());
            }
        }
    }
    let d = doc.get_dictionary_mut(field)?;
    if aa.is_empty() {
        d.remove(b"AA");
    } else {
        d.set("AA", Object::Dictionary(aa));
    }
    Ok(())
}

/// Quoted string arguments and bare numbers of a script call, in order.
fn args(js: &str, func: &str) -> Option<Vec<String>> {
    let start = js.find(func)? + func.len();
    let rest = js[start..].trim_start().strip_prefix('(')?;
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quote, mut esc, mut depth) = (None, false, 0);
    for c in rest.chars() {
        if let Some(q) = quote {
            if esc {
                cur.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == q {
                out.push(std::mem::take(&mut cur));
                quote = None;
            } else {
                cur.push(c);
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' => depth += 1,
            ')' if depth == 0 => break,
            ')' => depth -= 1,
            ',' => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
            c if c.is_ascii_alphanumeric() || c == '.' || c == '-' => cur.push(c),
            _ => {
                if !cur.trim().is_empty() && !cur.trim().chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-') {
                    cur.clear(); // a keyword such as `new Array`
                }
            }
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    Some(out)
}

/// The field's display format, read from its format script.
pub fn field_format(doc: &Document, field: ObjectId) -> Format {
    let Some(js) = script(doc, field, b"F") else { return Format::None };
    if let Some(a) = args(&js, "AFDate_FormatEx").or_else(|| args(&js, "AFDate_Format")) {
        if let Some(p) = a.first() {
            // AFDate_Format takes an index into Acrobat's list; FormatEx the pattern.
            let p = match p.parse::<usize>() {
                Ok(i) => ["m/d", "m/d/yy", "mm/dd/yy", "mm/yy", "d-mmm", "d-mmm-yy", "dd-mmm-yy", "yy-mm-dd", "mmm-yy", "mmmm-yy", "mmm d, yyyy", "mmmm d, yyyy", "m/d/yy h:MM tt", "m/d/yy HH:MM"].get(i).unwrap_or(&"m/d/yy").to_string(),
                Err(_) => p.clone(),
            };
            return Format::Date(p);
        }
    }
    if let Some(a) = args(&js, "AFPercent_Format") {
        return Format::Percent { decimals: a.first().and_then(|d| d.parse().ok()).unwrap_or(2) };
    }
    if let Some(a) = args(&js, "AFNumber_Format") {
        // nDec, sepStyle, negStyle, currStyle, strCurrency, bCurrencyPrepend
        let decimals = a.first().and_then(|d| d.parse().ok()).unwrap_or(2);
        let separator = a.get(1).map(|s| s == "0" || s == "2").unwrap_or(true);
        let currency = if a.len() >= 6 { a[4].clone() } else { String::new() };
        return Format::Number { decimals, separator, currency };
    }
    Format::None
}

/// Sets a text field's format (as Acrobat's format and keystroke scripts).
pub fn set_format(doc: &mut Document, name: &str, format: &Format) -> Result<()> {
    let f = text_field(doc, name)?;
    let (fmt, key) = match format {
        Format::None => (None, None),
        Format::Number { decimals, separator, currency } => {
            let a = format!("{decimals}, {}, 0, 0, {}, true", if *separator { 0 } else { 1 }, js_quote(currency));
            (Some(format!("AFNumber_Format({a});")), Some(format!("AFNumber_Keystroke({a});")))
        }
        Format::Percent { decimals } => (Some(format!("AFPercent_Format({decimals}, 0);")), Some(format!("AFPercent_Keystroke({decimals}, 0);"))),
        Format::Date(p) => {
            if p.trim().is_empty() {
                return Err(bad("Give a date pattern, e.g. dd/mm/yyyy"));
            }
            (Some(format!("AFDate_FormatEx({});", js_quote(p))), Some(format!("AFDate_KeystrokeEx({});", js_quote(p))))
        }
    };
    set_scripts(doc, f.id, &[("F", fmt), ("K", key)])?;
    // Redraw the current value in the new format.
    let value = f.value.clone();
    if !value.is_empty() {
        crate::forms::set_field_value(doc, &f, &value)?;
    }
    Ok(())
}

fn text_field(doc: &Document, name: &str) -> Result<FormField> {
    let f = list_fields(doc).into_iter().find(|f| f.name == name).ok_or_else(|| bad(format!("No field called {name}")))?;
    if f.kind != FieldKind::Text {
        return Err(bad(format!("{name} is not a text field")));
    }
    Ok(f)
}

/// A number typed the usual ways: "1,234.5", "$12", "25 %", "-3".
pub fn parse_number(s: &str) -> Option<f64> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E')).collect();
    if t.is_empty() {
        return None;
    }
    t.parse().ok()
}

fn group(int: &str) -> String {
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn number_text(x: f64, decimals: u8, separator: bool) -> String {
    let s = format!("{:.*}", decimals as usize, x.abs());
    let (int, frac) = s.split_once('.').map(|(a, b)| (a.to_string(), Some(b.to_string()))).unwrap_or((s.clone(), None));
    let int = if separator { group(&int) } else { int };
    let sign = if x < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') { "-" } else { "" };
    match frac {
        Some(f) => format!("{sign}{int}.{f}"),
        None => format!("{sign}{int}"),
    }
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

fn days_in(year: i32, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Pattern tokens: runs of d, m, y, H, h, M, t; anything else is literal.
fn tokens(p: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in p.chars() {
        match out.last_mut() {
            Some(last) if last.starts_with(c) && "dmyHhMt".contains(c) => last.push(c),
            _ => out.push(c.to_string()),
        }
    }
    out
}

/// Parses what someone typed into a date field, reading day / month / year in the order
/// the pattern gives them (as Acrobat does); month names and yyyy-mm-dd are always understood.
pub fn parse_date(input: &str, pattern: &str) -> Option<DateTime> {
    let lower = input.to_lowercase();
    let month_name = MONTHS.iter().position(|m| {
        let m = m.to_lowercase();
        lower.split(|c: char| !c.is_alphabetic()).any(|w| w.len() >= 3 && m.starts_with(w))
    });
    let nums: Vec<&str> = input.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).collect();
    let order: Vec<char> = tokens(pattern).iter().filter_map(|t| t.chars().next()).filter(|c| "dmy".contains(*c)).collect();
    let (mut year, mut month, mut day) = (None, month_name.map(|m| m as u32 + 1), None);
    let mut rest = nums.iter();
    let iso = nums.first().is_some_and(|n| n.len() == 4) && month_name.is_none() && nums.len() >= 3;
    let order: Vec<char> = if iso { vec!['y', 'm', 'd'] } else { order };
    for c in order {
        if c == 'm' && month.is_some() {
            continue;
        }
        let Some(n) = rest.next() else { break };
        let v: u32 = n.parse().ok()?;
        match c {
            'd' => day = Some(v),
            'm' => month = Some(v),
            _ => year = Some(if n.len() <= 2 { if v < 50 { 2000 + v } else { 1900 + v } } else { v } as i32),
        }
    }
    let (hour, minute) = match (rest.next(), rest.next()) {
        (Some(h), Some(m)) => (h.parse().ok()?, m.parse().ok()?),
        _ => (0, 0),
    };
    let pm = lower.contains("pm") && hour < 12;
    let hour = if pm { hour + 12 } else { hour };
    let year = year.unwrap_or(crate::annotations::local_time()[..4].parse().unwrap_or(2026));
    let (month, day) = (month?, day.unwrap_or(1));
    if !(1..=12).contains(&month) || day == 0 || day > days_in(year, month) || hour > 23 || minute > 59 {
        return None;
    }
    Some(DateTime { year, month, day, hour, minute })
}

pub fn format_date(d: &DateTime, pattern: &str) -> String {
    tokens(pattern)
        .into_iter()
        .map(|t| match t.as_str() {
            "d" => d.day.to_string(),
            "dd" => format!("{:02}", d.day),
            "m" => d.month.to_string(),
            "mm" => format!("{:02}", d.month),
            "mmm" => MONTHS[d.month as usize - 1][..3].to_string(),
            "mmmm" => MONTHS[d.month as usize - 1].to_string(),
            "yy" => format!("{:02}", d.year.rem_euclid(100)),
            "yyyy" => d.year.to_string(),
            "H" => d.hour.to_string(),
            "HH" => format!("{:02}", d.hour),
            "h" => (if d.hour.is_multiple_of(12) { 12 } else { d.hour % 12 }).to_string(),
            "hh" => format!("{:02}", if d.hour.is_multiple_of(12) { 12 } else { d.hour % 12 }),
            "M" => d.minute.to_string(),
            "MM" => format!("{:02}", d.minute),
            "tt" => (if d.hour < 12 { "am" } else { "pm" }).to_string(),
            other => other.to_string(),
        })
        .collect()
}

/// For a value typed into a text field: (the value stored, the text shown), following the
/// field's format. Dates are stored as shown; numbers are stored plain and shown formatted.
pub(crate) fn prepare(doc: &Document, field: &FormField, value: &str, validate: bool) -> Result<(String, String)> {
    let mut value = value.to_string();
    // Custom keystroke (on commit) and validation scripts may change or refuse the value.
    if validate {
        for (key, name) in [(b"K".as_slice(), "Keystroke"), (b"V", "Validate")] {
            let Some(js) = script(doc, field.id, key).filter(|j| !crate::js::is_builtin(j)) else { continue };
            let r = crate::js::run(doc, &js, Some(crate::js::Event { target: &field.name, value: &value, name }))?;
            if !r.rc {
                let why = if r.alerts.is_empty() { format!("\"{value}\" is not accepted by {}", field.name) } else { r.alerts.join(" ") };
                return Err(bad(why));
            }
            value = r.value;
        }
    }
    let value = value.as_str();
    let v = value.trim();
    if v.is_empty() {
        return Ok((String::new(), String::new()));
    }
    Ok(match field_format(doc, field.id) {
        Format::None => {
            // A custom format script decides what is shown.
            match script(doc, field.id, b"F").filter(|j| !crate::js::is_builtin(j)) {
                Some(js) => {
                    let shown = crate::js::run(doc, &js, Some(crate::js::Event { target: &field.name, value, name: "Format" })).map(|r| r.value).unwrap_or_else(|_| value.to_string());
                    (value.to_string(), shown)
                }
                None => (value.to_string(), value.to_string()),
            }
        }
        Format::Date(p) => {
            let d = parse_date(v, &p).ok_or_else(|| bad(format!("\"{v}\" is not a date: {} should match the format {p}", field.name)))?;
            let s = format_date(&d, &p);
            (s.clone(), s)
        }
        Format::Number { decimals, separator, currency } => {
            let x = parse_number(v).ok_or_else(|| bad(format!("\"{v}\" is not a number ({})", field.name)))?;
            (plain(x), format!("{currency}{}", number_text(x, decimals, separator)))
        }
        Format::Percent { decimals } => {
            let x = parse_number(v).ok_or_else(|| bad(format!("\"{v}\" is not a number ({})", field.name)))?;
            // Typed "25%" means 0.25; a plain number is already the fraction.
            let x = if v.contains('%') { x / 100.0 } else { x };
            (plain(x), format!("{}%", number_text(x * 100.0, decimals, true)))
        }
    })
}

/// A number as JavaScript would print it (no trailing zeros).
fn plain(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        let s = format!("{:.10}", x);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

// ---- calculations ----

pub fn calculation(doc: &Document, field: ObjectId) -> Option<Calculation> {
    let js = script(doc, field, b"C")?;
    if let (Some(a), Some(b)) = (js.find("BVCALC"), js.find("EVCALC")) {
        return Some(Calculation::Expression(js[a + 6..b].trim().to_string()));
    }
    if crate::js::is_builtin(&js) {
        if let Some((op, fields)) = args(&js, "AFSimple_Calculate").as_ref().and_then(|a| a.split_first()) {
            return Some(Calculation::Simple { op: op.to_uppercase(), fields: fields.to_vec() });
        }
    }
    (!js.trim().is_empty()).then_some(Calculation::Script(js))
}

/// Sets a custom JavaScript calculation (`event.value = …`).
pub fn set_custom_calculation(doc: &mut Document, name: &str, js: &str) -> Result<()> {
    set_calculation(doc, name, Some(&Calculation::Script(js.to_string())))
}

/// Sets (or with empty `js`, removes) a field's custom script: `key` is "K" keystroke,
/// "V" validate or "F" format.
pub fn set_custom_script(doc: &mut Document, name: &str, key: &str, js: &str) -> Result<()> {
    if !matches!(key, "K" | "V" | "F") {
        return Err(bad("The script kind is K (keystroke), V (validate) or F (format)"));
    }
    let f = list_fields(doc).into_iter().find(|f| f.name == name).ok_or_else(|| bad(format!("No field called {name}")))?;
    let js = js.trim();
    set_scripts(doc, f.id, &[(key, (!js.is_empty()).then(|| js.to_string()))])
}

/// A field's custom script of kind K, V or F (built-in formats excluded).
pub fn custom_script(doc: &Document, field: ObjectId, key: &str) -> Option<String> {
    script(doc, field, key.as_bytes()).filter(|j| !crate::js::is_builtin(j))
}

/// Sets (or with `None` removes) a text field's calculation, keeping the calculation order.
pub fn set_calculation(doc: &mut Document, name: &str, calc: Option<&Calculation>) -> Result<()> {
    let f = text_field(doc, name)?;
    let names: Vec<String> = list_fields(doc).into_iter().map(|f| f.name).collect();
    let js = match calc {
        None => None,
        Some(Calculation::Simple { op, fields }) => {
            if !OPS.iter().any(|(o, _)| o == op) {
                return Err(bad(format!("Unknown calculation {op}: use SUM, PRD, AVG, MIN or MAX")));
            }
            if fields.is_empty() {
                return Err(bad("Choose the fields to calculate from"));
            }
            if let Some(m) = fields.iter().find(|n| !names.contains(n)) {
                return Err(bad(format!("No field called {m}")));
            }
            let list: Vec<String> = fields.iter().map(|n| js_quote(n)).collect();
            Some(format!("AFSimple_Calculate({}, new Array ({}));", js_quote(op), list.join(", ")))
        }
        Some(Calculation::Script(js)) => {
            if js.trim().is_empty() {
                return Err(bad("Write the calculation script"));
            }
            boa_engine::Context::default()
                .eval(boa_engine::Source::from_bytes(&format!("(function(){{ return; {js}
}})")))
                .map_err(|e| bad(format!("JavaScript error: {e}")))?;
            Some(js.clone())
        }
        Some(Calculation::Expression(e)) => {
            let ex = parse_expr(e)?;
            let mut used = Vec::new();
            ex.names(&mut used);
            if let Some(m) = used.iter().find(|n| !names.contains(n)) {
                return Err(bad(format!("No field called {m}")));
            }
            Some(format!("/*** BVCALC {e} EVCALC ***/ event.value = {};", ex.js()))
        }
    };
    let on = js.is_some();
    set_scripts(doc, f.id, &[("C", js)])?;
    // A field keeps its place in the order when its calculation changes.
    let mut order = order_ids(doc);
    if !on {
        order.retain(|id| *id != f.id);
    } else if !order.contains(&f.id) {
        order.push(f.id);
    }
    write_order(doc, &order)
}

fn acroform_mut(doc: &mut Document) -> Result<&mut Dictionary> {
    match doc.catalog()?.get(b"AcroForm") {
        Ok(Object::Reference(id)) => {
            let id = *id;
            doc.get_dictionary_mut(id).map_err(Into::into)
        }
        Ok(Object::Dictionary(_)) => match doc.catalog_mut()?.get_mut(b"AcroForm") {
            Ok(Object::Dictionary(d)) => Ok(d),
            _ => Err(bad("No form")),
        },
        _ => Err(bad("This document has no form")),
    }
}

fn order_ids(doc: &Document) -> Vec<ObjectId> {
    let form = doc.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()).and_then(|o| deref(doc, o).as_dict().ok());
    match form.and_then(|f| f.get(b"CO").ok()).map(|o| deref(doc, o)) {
        Some(Object::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
        _ => vec![],
    }
}

fn write_order(doc: &mut Document, ids: &[ObjectId]) -> Result<()> {
    let form = acroform_mut(doc)?;
    if ids.is_empty() {
        form.remove(b"CO");
    } else {
        form.set("CO", Object::Array(ids.iter().map(|i| Object::Reference(*i)).collect()));
    }
    Ok(())
}

/// Calculated fields in the order they are worked out (Acrobat's calculation order); fields
/// with a calculation that the order leaves out come last.
pub fn calculation_order(doc: &Document) -> Vec<String> {
    let fields = list_fields(doc);
    let mut out: Vec<String> = order_ids(doc).iter().filter_map(|id| fields.iter().find(|f| f.id == *id)).filter(|f| calculation(doc, f.id).is_some()).map(|f| f.name.clone()).collect();
    for f in &fields {
        if !out.contains(&f.name) && calculation(doc, f.id).is_some() {
            out.push(f.name.clone());
        }
    }
    out
}

pub fn set_calculation_order(doc: &mut Document, names: &[String]) -> Result<()> {
    let fields = list_fields(doc);
    let ids = names.iter().map(|n| fields.iter().find(|f| &f.name == n).map(|f| f.id).ok_or_else(|| bad(format!("No field called {n}")))).collect::<Result<Vec<_>>>()?;
    write_order(doc, &ids)
}

/// Works out every calculated field, in calculation order. Returns how many changed.
pub fn recalculate(doc: &mut Document) -> Result<usize> {
    let mut changed = 0;
    for name in calculation_order(doc) {
        let fields = list_fields(doc);
        let Some(f) = fields.iter().find(|f| f.name == name) else { continue };
        let Some(calc) = calculation(doc, f.id) else { continue };
        let value_of = |n: &str| fields.iter().find(|g| g.name == n).and_then(|g| parse_number(&g.value)).unwrap_or(0.0);
        let x = match &calc {
            Calculation::Simple { op, fields: names } => {
                let v: Vec<f64> = names.iter().map(|n| value_of(n)).collect();
                match op.as_str() {
                    "SUM" => v.iter().sum(),
                    "PRD" => v.iter().product(),
                    "AVG" => v.iter().sum::<f64>() / v.len().max(1) as f64,
                    "MIN" => v.iter().cloned().fold(f64::INFINITY, f64::min),
                    "MAX" => v.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                    _ => continue,
                }
            }
            Calculation::Expression(e) => parse_expr(e)?.eval(&value_of),
            Calculation::Script(js) => {
                let r = crate::js::run(doc, js, Some(crate::js::Event { target: &f.name, value: &f.value, name: "Calculate" }))?;
                changed += crate::js::apply_changes(doc, &r, &f.name)?;
                let value = parse_number(&r.value).filter(|_| r.value.trim().parse::<f64>().is_ok()).map(plain).unwrap_or(r.value.clone());
                if value != f.value {
                    let f = f.clone();
                    crate::forms::set_field_value_raw(doc, &f, &value)?;
                    changed += 1;
                }
                continue;
            }
        };
        let value = if x.is_finite() { plain(x) } else { String::new() };
        if value != f.value {
            let f = f.clone();
            crate::forms::set_field_value_raw(doc, &f, &value)?;
            changed += 1;
        }
    }
    Ok(changed)
}

#[derive(Debug)]
enum Expr {
    Num(f64),
    Field(String),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
}

impl Expr {
    fn eval(&self, v: &dyn Fn(&str) -> f64) -> f64 {
        match self {
            Expr::Num(x) => *x,
            Expr::Field(n) => v(n),
            Expr::Neg(e) => -e.eval(v),
            Expr::Bin(op, a, b) => {
                let (a, b) = (a.eval(v), b.eval(v));
                match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    _ => a / b,
                }
            }
        }
    }
    fn names(&self, out: &mut Vec<String>) {
        match self {
            Expr::Field(n) => out.push(n.clone()),
            Expr::Neg(e) => e.names(out),
            Expr::Bin(_, a, b) => {
                a.names(out);
                b.names(out);
            }
            Expr::Num(_) => {}
        }
    }
    fn js(&self) -> String {
        match self {
            Expr::Num(x) => plain(*x),
            Expr::Field(n) => format!("AFMakeNumber(getField({}).value)", js_quote(n)),
            Expr::Neg(e) => format!("-({})", e.js()),
            Expr::Bin(op, a, b) => format!("({} {op} {})", a.js(), b.js()),
        }
    }
}

/// Parses simplified field notation: `price * qty + shipping`, `(a + b) / 2`. A field name
/// with spaces or symbols is written with a backslash before each (`unit\ price`).
fn parse_expr(s: &str) -> Result<Expr> {
    let chars: Vec<char> = s.chars().collect();
    let mut pos = 0;
    let e = sum(&chars, &mut pos)?;
    skip(&chars, &mut pos);
    if pos < chars.len() {
        return Err(bad(format!("Cannot read the calculation after \"{}\"", chars[..pos].iter().collect::<String>())));
    }
    Ok(e)
}

fn skip(c: &[char], p: &mut usize) {
    while *p < c.len() && c[*p].is_whitespace() {
        *p += 1;
    }
}

fn sum(c: &[char], p: &mut usize) -> Result<Expr> {
    let mut a = product(c, p)?;
    loop {
        skip(c, p);
        match c.get(*p) {
            Some(&op @ ('+' | '-')) => {
                *p += 1;
                a = Expr::Bin(op, Box::new(a), Box::new(product(c, p)?));
            }
            _ => return Ok(a),
        }
    }
}

fn product(c: &[char], p: &mut usize) -> Result<Expr> {
    let mut a = atom(c, p)?;
    loop {
        skip(c, p);
        match c.get(*p) {
            Some(&op @ ('*' | '/')) => {
                *p += 1;
                a = Expr::Bin(op, Box::new(a), Box::new(atom(c, p)?));
            }
            _ => return Ok(a),
        }
    }
}

fn atom(c: &[char], p: &mut usize) -> Result<Expr> {
    skip(c, p);
    match c.get(*p) {
        Some('(') => {
            *p += 1;
            let e = sum(c, p)?;
            skip(c, p);
            if c.get(*p) != Some(&')') {
                return Err(bad("A bracket is not closed"));
            }
            *p += 1;
            Ok(e)
        }
        Some('-') => {
            *p += 1;
            Ok(Expr::Neg(Box::new(atom(c, p)?)))
        }
        Some(ch) if ch.is_ascii_digit() || *ch == '.' => {
            let start = *p;
            while *p < c.len() && (c[*p].is_ascii_digit() || c[*p] == '.') {
                *p += 1;
            }
            let s: String = c[start..*p].iter().collect();
            s.parse().map(Expr::Num).map_err(|_| bad(format!("{s} is not a number")))
        }
        Some(_) => {
            let mut name = String::new();
            while *p < c.len() {
                let ch = c[*p];
                if ch == '\\' && *p + 1 < c.len() {
                    name.push(c[*p + 1]);
                    *p += 2;
                } else if ch.is_alphanumeric() || ch == '_' || ch == '.' {
                    name.push(ch);
                    *p += 1;
                } else {
                    break;
                }
            }
            if name.is_empty() {
                return Err(bad(format!("Unexpected \"{}\" in the calculation", c[*p])));
            }
            Ok(Expr::Field(name))
        }
        None => Err(bad("The calculation ends too soon")),
    }
}

// ---- image fields ----

/// Adds an image field: a button that shows a picture (Acrobat's "Add image" field; in
/// Acrobat clicking it asks for the picture).
pub fn add_image_field(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), name: &str) -> Result<()> {
    crate::forms::add_field(doc, page, from, to, crate::forms::NewField::Text, name)?;
    let f = list_fields(doc).into_iter().find(|f| f.name == name.trim()).ok_or_else(|| bad("Field not created"))?;
    let d = doc.get_dictionary_mut(f.id)?;
    d.set("FT", Object::Name(b"Btn".to_vec()));
    d.set("Ff", Object::Integer(1 << 16));
    d.remove(b"DA");
    d.set("MK", dictionary! { "BC" => vec![Object::Real(0.6), Object::Real(0.6), Object::Real(0.6)], "TP" => 1 });
    d.set("A", dictionary! { "S" => "JavaScript", "JS" => Object::string_literal("event.target.buttonImportIcon();") });
    Ok(())
}

/// Puts a JPEG or PNG in a button (image) field, fitted inside it keeping its proportions.
pub fn set_button_image(doc: &mut Document, name: &str, image: &[u8]) -> Result<()> {
    let f = list_fields(doc).into_iter().find(|f| f.name == name).ok_or_else(|| bad(format!("No field called {name}")))?;
    if f.kind != FieldKind::PushButton {
        return Err(bad(format!("{name} is not an image (button) field")));
    }
    let (img, iw, ih) = crate::media::embed_image(doc, image)?;
    let widgets: Vec<ObjectId> = match doc.get_dictionary(f.id)?.get(b"Kids").map(|o| deref(doc, o)) {
        Ok(Object::Array(k)) if !k.is_empty() => k.iter().filter_map(|o| o.as_reference().ok()).collect(),
        _ => vec![f.id],
    };
    for w in widgets {
        let rect: Vec<f64> = match doc.get_dictionary(w)?.get(b"Rect").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.iter().filter_map(|v| v.as_float().ok().map(f64::from)).collect(),
            _ => continue,
        };
        if rect.len() != 4 {
            continue;
        }
        let (w_, h_) = ((rect[2] - rect[0]).abs(), (rect[3] - rect[1]).abs());
        let s = ((w_ - 2.0) / iw as f64).min((h_ - 2.0) / ih as f64);
        let (dw, dh) = (iw as f64 * s, ih as f64 * s);
        let content = format!("q {dw:.3} 0 0 {dh:.3} {:.3} {:.3} cm /Im0 Do Q", (w_ - dw) / 2.0, (h_ - dh) / 2.0);
        let form = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), Object::Real(w_ as f32), Object::Real(h_ as f32)],
                "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img } },
            },
            content.into_bytes(),
        ));
        let d = doc.get_dictionary_mut(w)?;
        d.set("AP", dictionary! { "N" => form });
        let mut mk = match d.get(b"MK") {
            Ok(Object::Dictionary(m)) => m.clone(),
            _ => Dictionary::new(),
        };
        mk.set("I", form);
        mk.set("TP", 1);
        d.set("MK", mk);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forms::{add_field, set_field_value, NewField};

    fn doc_with(names: &[&str]) -> Document {
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        for (i, n) in names.iter().enumerate() {
            let y = 0.1 + i as f64 * 0.06;
            add_field(&mut doc, 1, (0.1, y), (0.4, y + 0.04), NewField::Text, n).unwrap();
        }
        doc
    }

    fn value(doc: &Document, n: &str) -> String {
        list_fields(doc).into_iter().find(|f| f.name == n).unwrap().value
    }

    fn fill(doc: &mut Document, n: &str, v: &str) -> Result<()> {
        let f = list_fields(doc).into_iter().find(|f| f.name == n).unwrap();
        set_field_value(doc, &f, v)
    }

    #[test]
    fn dates_are_read_in_the_patterns_order() {
        let d = parse_date("3/4/2025", "dd/mm/yyyy").unwrap();
        assert_eq!((d.day, d.month, d.year), (3, 4, 2025));
        let d = parse_date("3/4/25", "mm/dd/yyyy").unwrap();
        assert_eq!((d.day, d.month, d.year), (4, 3, 2025));
        assert_eq!(format_date(&parse_date("2024-02-29", "dd/mm/yyyy").unwrap(), "d mmmm yyyy"), "29 February 2024");
        assert_eq!(format_date(&parse_date("5 Sept 1998", "dd/mm/yyyy").unwrap(), "mmm d, yyyy"), "Sep 5, 1998");
        assert!(parse_date("31/02/2025", "dd/mm/yyyy").is_none());
        assert!(parse_date("hello", "dd/mm/yyyy").is_none());
        let t = parse_date("1/12/2025 2:05 pm", "dd/mm/yyyy HH:MM").unwrap();
        assert_eq!(format_date(&t, "dd/mm/yyyy HH:MM"), "01/12/2025 14:05");
    }

    #[test]
    fn formats_calculations_and_order() {
        let mut doc = doc_with(&["price", "qty", "total", "tax", "grand", "when"]);
        set_format(&mut doc, "price", &Format::Number { decimals: 2, separator: true, currency: "$".into() }).unwrap();
        set_format(&mut doc, "when", &Format::Date("dd/mm/yyyy".into())).unwrap();
        assert_eq!(field_format(&doc, list_fields(&doc)[0].id), Format::Number { decimals: 2, separator: true, currency: "$".into() });
        fill(&mut doc, "price", "1,250.5").unwrap();
        assert_eq!(value(&doc, "price"), "1250.5");
        fill(&mut doc, "qty", "3").unwrap();
        fill(&mut doc, "when", "2025-11-30").unwrap();
        assert_eq!(value(&doc, "when"), "30/11/2025");
        assert!(fill(&mut doc, "when", "30/13/2025").is_err());

        set_calculation(&mut doc, "total", Some(&Calculation::Expression("price * qty".into()))).unwrap();
        set_calculation(&mut doc, "grand", Some(&Calculation::Simple { op: "SUM".into(), fields: vec!["total".into(), "tax".into()] })).unwrap();
        set_calculation(&mut doc, "tax", Some(&Calculation::Expression("total * 0.1".into()))).unwrap();
        assert!(set_calculation(&mut doc, "tax", Some(&Calculation::Expression("total * (2".into()))).is_err());
        assert!(set_calculation(&mut doc, "tax", Some(&Calculation::Expression("nope + 1".into()))).is_err());
        assert_eq!(calculation_order(&doc), ["total", "grand", "tax"]);
        // grand before tax uses the old (empty) tax; putting tax first fixes it.
        recalculate(&mut doc).unwrap();
        assert_eq!(value(&doc, "total"), "3751.5");
        assert_eq!(value(&doc, "grand"), "3751.5");
        set_calculation_order(&mut doc, &["total".into(), "tax".into(), "grand".into()]).unwrap();
        recalculate(&mut doc).unwrap();
        assert_eq!(value(&doc, "tax"), "375.15");
        assert_eq!(value(&doc, "grand"), "4126.65");
        // The scripts read back as written, and are what Acrobat expects.
        let t = list_fields(&doc).into_iter().find(|f| f.name == "total").unwrap();
        assert_eq!(calculation(&doc, t.id), Some(Calculation::Expression("price * qty".into())));
        assert!(script(&doc, t.id, b"C").unwrap().contains("AFMakeNumber(getField(\"price\").value)"));
        let g = list_fields(&doc).into_iter().find(|f| f.name == "grand").unwrap();
        assert_eq!(calculation(&doc, g.id), Some(Calculation::Simple { op: "SUM".into(), fields: vec!["total".into(), "tax".into()] }));
        assert_eq!(recalculate(&mut doc).unwrap(), 0);
        // Saved and reopened, the shown price is formatted.
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let back = Document::load_mem(&bytes).unwrap();
        assert_eq!(calculation_order(&back), ["total", "tax", "grand"]);
        set_calculation(&mut doc, "tax", None).unwrap();
        assert_eq!(calculation_order(&doc), ["total", "grand"]);
    }

    #[test]
    fn image_field_shows_the_picture() {
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        add_image_field(&mut doc, 1, (0.1, 0.1), (0.5, 0.3), "photo").unwrap();
        let f = list_fields(&doc).into_iter().find(|f| f.name == "photo").unwrap();
        assert_eq!(f.kind, FieldKind::PushButton);
        let mut png = Vec::new();
        image::RgbImage::from_pixel(40, 20, image::Rgb([200, 30, 30])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        set_button_image(&mut doc, "photo", &png).unwrap();
        crate::annotations::flatten(&mut doc, true).unwrap();
        let px = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let (x, y) = ((0.3 * px.width as f64) as usize, (0.2 * px.height as f64) as usize);
        let i = (y * px.width as usize + x) * 4;
        assert!(px.rgba[i] > 150 && px.rgba[i + 1] < 90, "{:?}", &px.rgba[i..i + 4]);
        assert!(set_button_image(&mut doc, "nope", &png).is_err());
    }
}
