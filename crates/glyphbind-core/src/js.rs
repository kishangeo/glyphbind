//! Acrobat JavaScript for forms: field calculate / validate / keystroke / format scripts,
//! document-level scripts, and a console, run in the Boa engine (pure Rust) with the parts of
//! Acrobat's object model forms use (`this.getField`, `event`, `app.alert`, `util.printf`,
//! the AF* built-ins). Scripts see a copy of the field values; what they change is returned.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use boa_engine::{Context, Source};
use lopdf::{Dictionary, Document, Object};

use crate::error::{GlyphbindError, Result};
use crate::forms::{list_fields, FieldKind};
use crate::inspect::{decode_text_string, deref, encode_text_string};

/// What a script did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptResult {
    /// `event.value` afterwards (for field events).
    pub value: String,
    /// `event.rc`: false means the value is refused.
    pub rc: bool,
    /// Other fields the script set: (name, value).
    pub changes: Vec<(String, String)>,
    /// Messages from `app.alert` and `console.println`.
    pub alerts: Vec<String>,
    pub log: Vec<String>,
    /// Field properties the script set: (field, "display" | "readonly" | "required", value).
    pub props: Vec<(String, String, i64)>,
    /// The last expression's value (console use).
    pub result: String,
}

/// The field event a script runs for.
pub struct Event<'a> {
    pub target: &'a str,
    pub value: &'a str,
    /// "Calculate", "Validate", "Keystroke" or "Format".
    pub name: &'a str,
}

const PRELUDE: &str = r#"
var __changes = {}, __alerts = [], __log = [], __props = {};
var display = { visible: 0, hidden: 1, noPrint: 2, noView: 3 };
function __set(n, k, v) { if (!__F[n]) return; __F[n][k] = v; (__props[n] = __props[n] || {})[k] = v; }
function Field(n) { this.name = n; }
Field.prototype = {
  get value() { var f = __F[this.name]; if (!f) return ''; var v = f.value;
    if (f.type == 'text' && v !== '' && !isNaN(Number(v))) return Number(v); return v; },
  set value(v) { if (!__F[this.name]) return; __F[this.name].value = String(v); __changes[this.name] = String(v); },
  get valueAsString() { var f = __F[this.name]; return f ? String(f.value) : ''; },
  get type() { var f = __F[this.name]; return f ? f.type : ''; },
  get readonly() { var f = __F[this.name]; return !!(f && f.readonly); }, set readonly(v) { __set(this.name, 'readonly', v ? 1 : 0); },
  get required() { var f = __F[this.name]; return !!(f && f.required); }, set required(v) { __set(this.name, 'required', v ? 1 : 0); },
  get display() { var f = __F[this.name]; return f ? f.display : 0; }, set display(v) { __set(this.name, 'display', Number(v) || 0); },
  get hidden() { return this.display == 1; }, set hidden(v) { this.display = v ? 1 : 0; },
  setFocus: function () {}, setAction: function () {},
  isBoxChecked: function () { var v = this.valueAsString; return v !== '' && v !== 'Off'; },
  checkThisBox: function (i, on) { var f = __F[this.name]; if (f) this.value = (on === false) ? 'Off' : (f.on || 'Yes'); }
};
function getField(n) { return Object.prototype.hasOwnProperty.call(__F, n) ? new Field(n) : null; }
function calculateNow() {}
function resetForm(names) { for (var k in __F) if (!names || names.indexOf(k) >= 0) { if (__F[k].type == 'text') new Field(k).value = ''; else if (__F[k].type == 'checkbox' || __F[k].type == 'radiobutton') new Field(k).value = 'Off'; } }
var app = { alert: function (m) { __alerts.push(String(m && m.cMsg !== undefined ? m.cMsg : m)); return 1; },
  beep: function () {}, response: function () { return null; }, viewerType: 'Exchange-Pro', viewerVersion: 11, platform: 'WIN', language: 'ENU' };
var console = { println: function (m) { __log.push(String(m)); }, show: function () {}, clear: function () { __log = []; } };
function __pad(s, w, z) { s = String(s); while (s.length < w) s = (z ? '0' : ' ') + s; return s; }
function __group(s) { var p = s.split('.'); p[0] = p[0].replace(/\B(?=(\d{3})+(?!\d))/g, ','); return p.join('.'); }
var util = {
  printf: function (f) { var a = arguments, i = 1;
    return String(f).replace(/%([,+0 -]*)(\d*)(?:\.(\d+))?([dfsx%])/g, function (m, fl, w, p, t) {
      if (t == '%') return '%'; var v = a[i++];
      if (t == 's') return __pad(v, +w || 0);
      var n = Number(v); if (t == 'x') return Math.round(n).toString(16);
      var s = t == 'd' ? String(Math.trunc(n)) : n.toFixed(p === undefined ? 6 : +p);
      if (fl.indexOf(',') >= 0 && fl.indexOf(',0') < 0) s = __group(s);
      if (fl.indexOf('+') >= 0 && n >= 0) s = '+' + s;
      return __pad(s, +w || 0, fl.indexOf('0') >= 0); }); },
  printd: function (f, d) { var M = ['January','February','March','April','May','June','July','August','September','October','November','December'];
    if (typeof f == 'number') f = ['yyyy-mm-dd', 'yyyymmddHHMMss', 'yyyy-mm-dd HH:MM'][f] || 'yyyy-mm-dd';
    return String(f).replace(/yyyy|yy|mmmm|mmm|mm|m|dd|d|HH|H|MM|ss/g, function (t) { switch (t) {
      case 'yyyy': return d.getFullYear(); case 'yy': return __pad(d.getFullYear() % 100, 2, 1);
      case 'mmmm': return M[d.getMonth()]; case 'mmm': return M[d.getMonth()].slice(0, 3);
      case 'mm': return __pad(d.getMonth() + 1, 2, 1); case 'm': return d.getMonth() + 1;
      case 'dd': return __pad(d.getDate(), 2, 1); case 'd': return d.getDate();
      case 'HH': return __pad(d.getHours(), 2, 1); case 'H': return d.getHours();
      case 'MM': return __pad(d.getMinutes(), 2, 1); case 'ss': return __pad(d.getSeconds(), 2, 1); } }); },
  scand: function (f, s) { var d = new Date(s); return isNaN(d) ? null : d; }
};
function AFMakeNumber(v) { if (typeof v == 'number') return v; var s = String(v).replace(/[^0-9.\-eE]/g, ''); if (s === '') return null; var n = Number(s); return isNaN(n) ? null : n; }
function __names(list) { if (typeof list == 'string') list = list.split(','); var out = [];
  for (var i = 0; i < list.length; i++) { var n = String(list[i]).trim();
    if (__F[n]) out.push(n); else for (var k in __F) if (k.indexOf(n + '.') == 0) out.push(k); } return out; }
function AFSimple_Calculate(op, list) { var v = __names(list).map(function (n) { return AFMakeNumber(__F[n].value) || 0; });
  var r = 0; switch (String(op).toUpperCase()) {
    case 'SUM': r = v.reduce(function (a, b) { return a + b; }, 0); break;
    case 'PRD': r = v.reduce(function (a, b) { return a * b; }, 1); break;
    case 'AVG': r = v.length ? v.reduce(function (a, b) { return a + b; }, 0) / v.length : 0; break;
    case 'MIN': r = v.length ? Math.min.apply(null, v) : 0; break;
    case 'MAX': r = v.length ? Math.max.apply(null, v) : 0; break; }
  event.value = r; }
function AFNumber_Format(nDec, sep, neg, curr, strCur, pre) { var x = AFMakeNumber(event.value); if (x === null) { event.value = ''; return; }
  var s = Math.abs(x).toFixed(nDec); if (sep == 0 || sep == 2) s = __group(s);
  if (sep == 2 || sep == 3) s = s.replace(/[.,]/g, function (c) { return c == '.' ? ',' : '.'; });
  s = pre ? strCur + s : s + strCur; event.value = (x < 0 ? (neg == 2 || neg == 3 ? '(' + s + ')' : '-' + s) : s); }
function AFNumber_Keystroke() { if (event.willCommit && event.value !== '' && AFMakeNumber(event.value) === null) {
  app.alert('The value entered does not match the format of the field [ ' + event.targetName + ' ]'); event.rc = false; } }
function AFPercent_Format(nDec) { var x = AFMakeNumber(event.value); event.value = x === null ? '' : __group((x * 100).toFixed(nDec)) + '%'; }
function AFPercent_Keystroke() { AFNumber_Keystroke(); }
function AFDate_FormatEx() {} function AFDate_KeystrokeEx() {} function AFDate_Format() {} function AFDate_Keystroke() {}
function AFTime_Format() {} function AFTime_Keystroke() {}
function AFSpecial_Format(n) { var d = String(event.value).replace(/\D/g, '');
  if (n == 0 && d.length >= 5) event.value = d.slice(0, 5); else if (n == 1 && d.length == 9) event.value = d.slice(0, 5) + '-' + d.slice(5);
  else if (n == 2 && d.length == 10) event.value = '(' + d.slice(0, 3) + ') ' + d.slice(3, 6) + '-' + d.slice(6);
  else if (n == 3 && d.length == 9) event.value = d.slice(0, 3) + '-' + d.slice(3, 5) + '-' + d.slice(5); }
function AFSpecial_Keystroke() {}
function AFRange_Validate(bG, nG, bL, nL) { var x = AFMakeNumber(event.value); if (x === null) return; var m = '';
  if (bG && bL && (x < nG || x > nL)) m = 'greater than or equal to ' + nG + ' and less than or equal to ' + nL;
  else if (bG && x < nG) m = 'greater than or equal to ' + nG; else if (bL && x > nL) m = 'less than or equal to ' + nL;
  if (m) { app.alert('Invalid value for field [ ' + event.targetName + ' ]: it must be ' + m + '.'); event.rc = false; } }
"#;

fn type_name(k: FieldKind) -> &'static str {
    match k {
        FieldKind::Text => "text",
        FieldKind::CheckBox => "checkbox",
        FieldKind::Radio => "radiobutton",
        FieldKind::Choice => "combobox",
        FieldKind::PushButton => "button",
        FieldKind::Signature => "signature",
    }
}

fn info_json(doc: &Document) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    if let Ok(Object::Reference(id)) = doc.trailer.get(b"Info") {
        if let Ok(d) = doc.get_dictionary(*id) {
            for (k, v) in d.iter() {
                if let Object::String(s, _) = v {
                    m.insert(String::from_utf8_lossy(k).into_owned(), decode_text_string(s).into());
                }
            }
        }
    }
    serde_json::Value::Object(m)
}

/// Runs `script` against the document's fields. `event` sets up a field event; without it
/// the script runs as from the console.
pub fn run(doc: &Document, script: &str, event: Option<Event>) -> Result<ScriptResult> {
    let fields: serde_json::Map<String, serde_json::Value> = list_fields(doc)
        .into_iter()
        .map(|f| {
            let (display, readonly, required) = field_state(doc, f.id);
            (f.name.clone(), serde_json::json!({ "value": f.value, "type": type_name(f.kind), "on": f.options.first(), "display": display, "readonly": readonly, "required": required }))
        })
        .collect();
    let mut ctx = Context::default();
    ctx.runtime_limits_mut().set_loop_iteration_limit(5_000_000);
    ctx.runtime_limits_mut().set_recursion_limit(400);
    let ev = event.as_ref().map(|e| serde_json::json!({ "target": e.target, "value": e.value, "name": e.name })).unwrap_or(serde_json::Value::Null);
    let setup = format!(
        "var __F = {}; var numPages = {}; var info = {}; var __ev = {};\n{PRELUDE}\nvar event = __ev ? {{ value: __ev.value, rc: true, willCommit: true, change: '', changeEx: '', name: __ev.name, type: 'Field', targetName: __ev.target, target: getField(__ev.target) || {{ name: __ev.target }}, source: null }} : {{ value: '', rc: true }};",
        serde_json::Value::Object(fields),
        doc.get_pages().len(),
        info_json(doc),
        ev
    );
    let err = |e: boa_engine::JsError| GlyphbindError::InvalidArgument(format!("JavaScript error: {e}"));
    ctx.eval(Source::from_bytes(&setup)).map_err(err)?;
    // Document-level scripts define functions the field scripts call.
    for (_, js) in document_scripts(doc) {
        let _ = ctx.eval(Source::from_bytes(&js));
    }
    let last = ctx.eval(Source::from_bytes(script)).map_err(err)?;
    let result = if last.is_undefined() { String::new() } else { last.to_string(&mut ctx).map(|s| s.to_std_string_escaped()).unwrap_or_default() };
    let out = ctx
        .eval(Source::from_bytes("JSON.stringify({ v: (event.value === null || event.value === undefined) ? '' : String(event.value), rc: event.rc !== false, c: __changes, a: __alerts, l: __log, p: __props })"))
        .map_err(err)?;
    let text = out.to_string(&mut ctx).map_err(err)?.to_std_string_escaped();
    let j: serde_json::Value = serde_json::from_str(&text).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?;
    let strings = |v: &serde_json::Value| v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect()).unwrap_or_default();
    Ok(ScriptResult {
        value: j["v"].as_str().unwrap_or_default().to_string(),
        rc: j["rc"].as_bool().unwrap_or(true),
        changes: j["c"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())).collect()).unwrap_or_default(),
        alerts: strings(&j["a"]),
        log: strings(&j["l"]),
        props: j["p"].as_object().map(|m| m.iter().flat_map(|(n, o)| o.as_object().into_iter().flatten().map(move |(k, v)| (n.clone(), k.clone(), v.as_i64().unwrap_or(0))))).into_iter().flatten().collect(),
        result,
    })
}

/// Writes what a script changed into the fields (skipping `except`, whose value the caller
/// sets). Returns how many changed.
pub fn apply_changes(doc: &mut Document, r: &ScriptResult, except: &str) -> Result<usize> {
    let mut n = 0;
    for (name, key, value) in &r.props {
        if let Some(f) = list_fields(doc).into_iter().find(|f| &f.name == name) {
            set_field_state(doc, f.id, key, *value)?;
            n += 1;
        }
    }
    for (name, value) in &r.changes {
        if name == except {
            continue;
        }
        if let Some(f) = list_fields(doc).into_iter().find(|f| &f.name == name) {
            if &f.value != value && crate::forms::set_field_value_raw(doc, &f, value).is_ok() {
                n += 1;
            }
        }
    }
    Ok(n)
}

fn field_widgets(doc: &Document, id: lopdf::ObjectId) -> Vec<lopdf::ObjectId> {
    match doc.get_dictionary(id).ok().and_then(|d| d.get(b"Kids").ok()).map(|o| deref(doc, o)) {
        Some(Object::Array(k)) if !k.is_empty() => k.iter().filter_map(|o| o.as_reference().ok()).collect(),
        _ => vec![id],
    }
}

/// (display, readonly, required) of a field, as Acrobat's JavaScript reports them.
fn field_state(doc: &Document, id: lopdf::ObjectId) -> (i64, bool, bool) {
    let ff = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Ff").ok()).and_then(|o| o.as_i64().ok()).unwrap_or(0);
    let f = field_widgets(doc, id).first().and_then(|w| doc.get_dictionary(*w).ok()).and_then(|d| d.get(b"F").ok()).and_then(|o| o.as_i64().ok()).unwrap_or(4);
    let display = if f & 2 != 0 { 1 } else if f & 32 != 0 { 3 } else if f & 4 == 0 { 2 } else { 0 };
    (display, ff & 1 != 0, ff & 2 != 0)
}

/// Shows / hides a field (annotation flags on its widgets) or sets read-only / required.
pub fn set_field_state(doc: &mut Document, id: lopdf::ObjectId, key: &str, value: i64) -> Result<()> {
    match key {
        "display" => {
            for w in field_widgets(doc, id) {
                let d = doc.get_dictionary_mut(w)?;
                let f = d.get(b"F").and_then(Object::as_i64).unwrap_or(4) & !(2 | 4 | 32);
                // visible = print; hidden; noPrint = shown but not printed; noView = printed only.
                d.set("F", f | [4, 2, 0, 36][value.clamp(0, 3) as usize]);
            }
        }
        "readonly" | "required" => {
            let bit = if key == "readonly" { 1 } else { 2 };
            let d = doc.get_dictionary_mut(id)?;
            let ff = d.get(b"Ff").and_then(Object::as_i64).unwrap_or(0);
            d.set("Ff", if value != 0 { ff | bit } else { ff & !bit });
        }
        _ => {}
    }
    Ok(())
}

/// Runs a script from the console: changes to fields are written into the document.
pub fn console(doc: &mut Document, script: &str) -> Result<ScriptResult> {
    let r = run(doc, script, None)?;
    apply_changes(doc, &r, "")?;
    if !r.changes.is_empty() {
        crate::formcalc::recalculate(doc)?;
    }
    Ok(r)
}

/// Document-level scripts (the /JavaScript name tree): (name, source).
pub fn document_scripts(doc: &Document) -> Vec<(String, String)> {
    crate::outline::catalog_names(doc, b"JavaScript")
        .into_iter()
        .filter_map(|(k, v)| {
            let d = deref(doc, &v).as_dict().ok()?;
            let js = match deref(doc, d.get(b"JS").ok()?) {
                Object::String(s, _) => decode_text_string(s),
                Object::Stream(s) => String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned(),
                _ => return None,
            };
            Some((decode_text_string(&k), js))
        })
        .collect()
}

/// Adds or replaces (or with empty `source`, removes) a document-level script.
pub fn set_document_script(doc: &mut Document, name: &str, source: &str) -> Result<()> {
    set_named_script(doc, name, source)
}

/// The document's trigger events (the catalog's /AA): (key, Acrobat's name).
pub const DOC_ACTIONS: [(&str, &str); 5] = [("WC", "Document Will Close"), ("WS", "Document Will Save"), ("DS", "Document Did Save"), ("WP", "Document Will Print"), ("DP", "Document Did Print")];

/// The JavaScript of a document action (`key` from [`DOC_ACTIONS`]), or "".
pub fn document_action(doc: &Document, key: &str) -> String {
    let Ok(cat) = doc.catalog() else { return String::new() };
    let Some(aa) = cat.get(b"AA").ok().and_then(|a| deref(doc, a).as_dict().ok()) else { return String::new() };
    let Some(act) = aa.get(key.as_bytes()).ok().and_then(|a| deref(doc, a).as_dict().ok()) else { return String::new() };
    match act.get(b"JS").map(|j| deref(doc, j)) {
        Ok(Object::String(s, _)) => decode_text_string(s),
        Ok(Object::Stream(s)) => String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned(),
        _ => String::new(),
    }
}

/// Sets (or, with empty `source`, removes) a document action's JavaScript.
pub fn set_document_action(doc: &mut Document, key: &str, source: &str) -> Result<()> {
    if !DOC_ACTIONS.iter().any(|(k, _)| *k == key) {
        return Err(GlyphbindError::InvalidArgument(format!("{key} is not a document action: use WC, WS, DS, WP or DP")));
    }
    let mut aa = match doc.catalog()?.get(b"AA").map(|a| deref(doc, a)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    if source.trim().is_empty() {
        aa.remove(key.as_bytes());
    } else {
        Context::default().eval(Source::from_bytes(&format!("(function(){{ return; {source}\n}})"))).map_err(|e| GlyphbindError::InvalidArgument(format!("JavaScript error: {e}")))?;
        aa.set(key, Object::Dictionary(Dictionary::from_iter(vec![("S", Object::Name(b"JavaScript".to_vec())), ("JS", encode_text_string(source))])));
    }
    let cat = doc.catalog_mut()?;
    if aa.is_empty() {
        cat.remove(b"AA");
    } else {
        cat.set("AA", Object::Dictionary(aa));
    }
    Ok(())
}

/// A page's open ("O") or close ("C") JavaScript action (Acrobat's Page Properties → Actions).
pub fn page_action(doc: &Document, page: u32, key: &str) -> String {
    let Some(pid) = doc.get_pages().get(&page).copied() else { return String::new() };
    let Some(aa) = doc.get_dictionary(pid).ok().and_then(|d| d.get(b"AA").ok()).and_then(|a| deref(doc, a).as_dict().ok()) else { return String::new() };
    let Some(act) = aa.get(key.as_bytes()).ok().and_then(|a| deref(doc, a).as_dict().ok()) else { return String::new() };
    match act.get(b"JS").map(|j| deref(doc, j)) {
        Ok(Object::String(s, _)) => decode_text_string(s),
        Ok(Object::Stream(s)) => String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned(),
        _ => String::new(),
    }
}

/// Sets (empty `source`: removes) a page's open ("O") or close ("C") JavaScript action.
pub fn set_page_action(doc: &mut Document, page: u32, key: &str, source: &str) -> Result<()> {
    if key != "O" && key != "C" {
        return Err(GlyphbindError::InvalidArgument("A page action is O (page open) or C (page close)".into()));
    }
    let pid = *doc.get_pages().get(&page).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No page {page}")))?;
    let mut aa = match doc.get_dictionary(pid)?.get(b"AA").map(|a| deref(doc, a)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    if source.trim().is_empty() {
        aa.remove(key.as_bytes());
    } else {
        Context::default().eval(Source::from_bytes(&format!("(function(){{ return; {source}\n}})"))).map_err(|e| GlyphbindError::InvalidArgument(format!("JavaScript error: {e}")))?;
        aa.set(key, Object::Dictionary(Dictionary::from_iter(vec![("S", Object::Name(b"JavaScript".to_vec())), ("JS", encode_text_string(source))])));
    }
    let d = doc.get_dictionary_mut(pid)?;
    if aa.is_empty() {
        d.remove(b"AA");
    } else {
        d.set("AA", Object::Dictionary(aa));
    }
    Ok(())
}

fn set_named_script(doc: &mut Document, name: &str, source: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Give the script a name".into()));
    }
    let mut entries: Vec<(Vec<u8>, Object)> = crate::outline::catalog_names(doc, b"JavaScript").into_iter().filter(|(k, _)| decode_text_string(k) != name).collect();
    if !source.trim().is_empty() {
        // Check it parses before saving it.
        Context::default().eval(Source::from_bytes(&format!("(function(){{ return; {source}\n}})"))).map_err(|e| GlyphbindError::InvalidArgument(format!("JavaScript error: {e}")))?;
        let action = doc.add_object(Dictionary::from_iter(vec![("S", Object::Name(b"JavaScript".to_vec())), ("JS", encode_text_string(source))]));
        let Object::String(key, _) = encode_text_string(name) else { unreachable!() };
        entries.push((key, Object::Reference(action)));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let flat: Vec<Object> = entries.into_iter().flat_map(|(k, v)| [Object::String(k, lopdf::StringFormat::Literal), v]).collect();
    let mut names = match doc.catalog()?.get(b"Names").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    if flat.is_empty() {
        names.remove(b"JavaScript");
    } else {
        names.set("JavaScript", Object::Dictionary(Dictionary::from_iter(vec![("Names", Object::Array(flat))])));
    }
    doc.catalog_mut()?.set("Names", Object::Dictionary(names));
    Ok(())
}

/// A button's JavaScript action (its /A, or a mouse-up /AA /U), on the field or its widget.
pub fn button_action(doc: &Document, field: lopdf::ObjectId) -> Option<String> {
    let mut ids = vec![field];
    if let Ok(Object::Array(k)) = doc.get_dictionary(field).ok()?.get(b"Kids").map(|o| deref(doc, o)) {
        ids.extend(k.iter().filter_map(|o| o.as_reference().ok()));
    }
    for id in ids {
        let d = doc.get_dictionary(id).ok()?;
        let a = d.get(b"A").ok().or_else(|| d.get(b"AA").ok().and_then(|aa| deref(doc, aa).as_dict().ok()).and_then(|aa| aa.get(b"U").ok()));
        let Some(a) = a.and_then(|a| deref(doc, a).as_dict().ok()) else { continue };
        if a.get(b"S").ok().and_then(|s| s.as_name().ok()) == Some(b"JavaScript") {
            return match deref(doc, a.get(b"JS").ok()?) {
                Object::String(s, _) => Some(decode_text_string(s)),
                Object::Stream(s) => Some(String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned()),
                _ => None,
            };
        }
    }
    None
}

/// Runs a button's action as if it were clicked: field changes are kept.
pub fn click_button(doc: &mut Document, name: &str) -> Result<ScriptResult> {
    let f = list_fields(doc).into_iter().find(|f| f.name == name).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No field called {name}")))?;
    let js = button_action(doc, f.id).ok_or_else(|| GlyphbindError::InvalidArgument(format!("{name} has no script")))?;
    let r = run(doc, &js, Some(Event { target: name, value: "", name: "MouseUp" }))?;
    apply_changes(doc, &r, "")?;
    crate::formcalc::recalculate(doc)?;
    Ok(r)
}

/// Is this one of the scripts Glyphbind handles natively (so needs no engine)?
pub(crate) fn is_builtin(js: &str) -> bool {
    let t = js.trim();
    let one = t.matches(';').count() <= 1;
    (one && ["AFNumber_", "AFPercent_", "AFDate_", "AFSimple_Calculate"].iter().any(|p| t.starts_with(p))) || t.contains("BVCALC")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forms::{add_field, NewField};

    #[test]
    fn page_actions_are_set_and_removed() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        set_page_action(&mut doc, 1, "O", "console.println('hello');").unwrap();
        assert_eq!(page_action(&doc, 1, "O"), "console.println('hello');");
        assert!(set_page_action(&mut doc, 1, "X", "1").is_err());
        assert!(set_page_action(&mut doc, 2, "O", "1").is_err());
        set_page_action(&mut doc, 1, "O", "").unwrap();
        assert!(doc.get_dictionary(doc.get_pages()[&1]).unwrap().get(b"AA").is_err());
    }

    #[test]
    fn document_actions_are_set_read_and_removed() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        set_document_action(&mut doc, "WS", "app.alert('Saving');").unwrap();
        set_document_action(&mut doc, "DP", "console.println('printed');").unwrap();
        assert_eq!(document_action(&doc, "WS"), "app.alert('Saving');");
        assert!(set_document_action(&mut doc, "XX", "1").is_err());
        assert!(set_document_action(&mut doc, "WC", "function (").is_err(), "syntax checked");
        set_document_action(&mut doc, "WS", "").unwrap();
        set_document_action(&mut doc, "DP", "").unwrap();
        assert!(doc.catalog().unwrap().get(b"AA").is_err());
    }

    fn doc() -> Document {
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        for (i, n) in ["mass", "volume", "density", "note"].iter().enumerate() {
            let y = 0.1 + i as f64 * 0.06;
            add_field(&mut doc, 1, (0.1, y), (0.4, y + 0.04), NewField::Text, n).unwrap();
        }
        doc
    }

    #[test]
    fn scripts_see_fields_and_acrobat_builtins() {
        let mut d = doc();
        let f = list_fields(&d).into_iter().find(|f| f.name == "mass").unwrap();
        crate::forms::set_field_value(&mut d, &f, "35.2").unwrap();
        let r = run(&d, "var m = this.getField('mass').value; event.value = util.printf('%.2f g', m * 2);", Some(Event { target: "note", value: "", name: "Calculate" })).unwrap();
        assert_eq!(r.value, "70.40 g");
        let r = run(&d, "event.value = 1234.5; AFNumber_Format(2, 0, 0, 0, '₹', true);", Some(Event { target: "note", value: "", name: "Format" })).unwrap();
        assert_eq!(r.value, "₹1,234.50");
        let r = run(&d, "AFRange_Validate(true, 0, true, 10);", Some(Event { target: "mass", value: "12", name: "Validate" })).unwrap();
        assert!(!r.rc && r.alerts[0].contains("less than or equal to 10"), "{r:?}");
        let r = console(&mut d, "getField('note').value = 'checked'; console.println(numPages); 6 * 7").unwrap();
        assert_eq!((r.result.as_str(), r.log[0].as_str()), ("42", "1"));
        assert_eq!(list_fields(&d).into_iter().find(|f| f.name == "note").unwrap().value, "checked");
        assert!(run(&d, "this is not javascript", None).is_err());
        // A runaway loop stops instead of hanging.
        assert!(run(&d, "while (true) {}", None).is_err());
    }

    #[test]
    fn document_scripts_define_functions_for_field_scripts() {
        let mut d = doc();
        set_document_script(&mut d, "helpers", "function density(m, v) { return v ? m / v : ''; }").unwrap();
        assert!(set_document_script(&mut d, "bad", "function (").is_err());
        assert_eq!(document_scripts(&d).len(), 1);
        crate::formcalc::set_custom_calculation(&mut d, "density", "event.value = density(this.getField('mass').value, this.getField('volume').value);").unwrap();
        for (n, v) in [("mass", "35.2"), ("volume", "11")] {
            let f = list_fields(&d).into_iter().find(|f| f.name == n).unwrap();
            crate::forms::set_field_value(&mut d, &f, v).unwrap();
        }
        crate::formcalc::recalculate(&mut d).unwrap();
        assert_eq!(list_fields(&d).into_iter().find(|f| f.name == "density").unwrap().value, "3.2");
        // A validation script refuses values.
        crate::formcalc::set_custom_script(&mut d, "volume", "V", "if (event.value <= 0) { app.alert('Volume must be positive'); event.rc = false; }").unwrap();
        let f = list_fields(&d).into_iter().find(|f| f.name == "volume").unwrap();
        let e = crate::forms::set_field_value(&mut d, &f, "-1").unwrap_err().to_string();
        assert!(e.contains("Volume must be positive"), "{e}");
        // A reset button clears the form.
        crate::formcalc::add_image_field(&mut d, 1, (0.6, 0.1), (0.8, 0.14), "reset").unwrap();
        let b = list_fields(&d).into_iter().find(|f| f.name == "reset").unwrap();
        d.get_dictionary_mut(b.id).unwrap().set("A", lopdf::dictionary! { "S" => "JavaScript", "JS" => Object::string_literal("this.resetForm(['mass']); app.alert('cleared');") });
        assert_eq!(click_button(&mut d, "reset").unwrap().alerts, ["cleared"]);
        assert_eq!(list_fields(&d).into_iter().find(|f| f.name == "mass").unwrap().value, "");
        set_document_script(&mut d, "helpers", "").unwrap();
        assert!(document_scripts(&d).is_empty());
        // Scripts show, hide and lock fields.
        console(&mut d, "this.getField('note').display = display.hidden; getField('mass').readonly = true;").unwrap();
        let id = |d: &Document, n: &str| list_fields(d).into_iter().find(|f| f.name == n).unwrap().id;
        assert_eq!(field_state(&d, id(&d, "note")), (1, false, false));
        assert_eq!(field_state(&d, id(&d, "mass")).1, true);
        assert_eq!(console(&mut d, "getField('note').hidden + ',' + getField('mass').readonly").unwrap().result, "true,true");
        console(&mut d, "this.getField('note').display = display.visible").unwrap();
        assert_eq!(field_state(&d, id(&d, "note")).0, 0);
    }
}
