//! Accessibility Full Check, modelled on Acrobat's checker (32 rules in the same seven
//! groups: document, page content, forms, alternate text, tables, lists, headings),
//! with the automatic fixes Acrobat offers (tab order, title, language) and an HTML
//! report.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;

use lopdf::content::Content;
use lopdf::{Document, Object, ObjectId};
use serde::Serialize;

use crate::error::Result;
use crate::inspect::deref;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Status {
    Passed,
    Failed,
    /// Only a person can judge it (e.g. reading order, colour contrast).
    NeedsManualCheck,
    /// Nothing of that kind in the document.
    NotApplicable,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Passed => "Passed",
            Status::Failed => "Failed",
            Status::NeedsManualCheck => "Needs manual check",
            Status::NotApplicable => "Not applicable",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleResult {
    pub group: &'static str,
    pub rule: &'static str,
    pub status: Status,
    pub detail: String,
    /// A fix Glyphbind can make (see [`fix`]).
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Fix {
    TabOrder,
    ShowTitle,
    Language,
}

/// One element of the structure tree.
struct Elem {
    typ: String,
    parent: Option<usize>,
    alt: bool,
    /// Marked content or objects belong to it directly.
    content: bool,
    /// It holds an annotation (OBJR).
    objr: bool,
    /// Table attributes: ColSpan of a cell, Summary of a table.
    colspan: usize,
    summary: bool,
}

fn name_of(o: &Object) -> Option<String> {
    o.as_name().ok().map(|n| String::from_utf8_lossy(n).into_owned())
}

/// The structure tree, flattened (types mapped through the role map).
fn structure(doc: &Document) -> Vec<Elem> {
    let Some(root) = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(|o| deref(doc, o).as_dict().ok()) else { return vec![] };
    let roles: HashMap<String, String> = root
        .get(b"RoleMap")
        .ok()
        .and_then(|o| deref(doc, o).as_dict().ok())
        .map(|m| m.iter().filter_map(|(k, v)| name_of(deref(doc, v)).map(|v| (String::from_utf8_lossy(k).into_owned(), v))).collect())
        .unwrap_or_default();
    let role = |t: String| {
        let mut t = t;
        for _ in 0..8 {
            match roles.get(&t) {
                Some(n) if n != &t => t = n.clone(),
                _ => break,
            }
        }
        t
    };
    let mut out: Vec<Elem> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<(Object, Option<usize>)> = match root.get(b"K") {
        Ok(Object::Array(a)) => a.iter().map(|k| (k.clone(), None)).collect(),
        Ok(k) => vec![(k.clone(), None)],
        Err(_) => vec![],
    };
    while let Some((k, parent)) = stack.pop() {
        if let Object::Reference(id) = k {
            if !seen.insert(id) {
                continue;
            }
        }
        let Ok(d) = deref(doc, &k).as_dict() else {
            // A bare MCID number: content of the parent.
            if let (Some(p), Object::Integer(_)) = (parent, &k) {
                out[p].content = true;
            }
            continue;
        };
        match d.get(b"Type").ok().and_then(name_of).as_deref() {
            Some("MCR") => {
                if let Some(p) = parent {
                    out[p].content = true;
                }
                continue;
            }
            Some("OBJR") => {
                if let Some(p) = parent {
                    out[p].objr = true;
                    out[p].content = true;
                }
                continue;
            }
            _ => {}
        }
        let Some(typ) = d.get(b"S").ok().and_then(name_of) else { continue };
        let attrs: Vec<&lopdf::Dictionary> = match d.get(b"A").map(|o| deref(doc, o)) {
            Ok(Object::Dictionary(a)) => vec![a],
            Ok(Object::Array(list)) => list.iter().filter_map(|a| deref(doc, a).as_dict().ok()).collect(),
            _ => vec![],
        };
        let attr = |k: &[u8]| attrs.iter().find_map(|a| a.get(k).ok());
        let idx = out.len();
        out.push(Elem {
            typ: role(typ),
            parent,
            alt: d.has(b"Alt") || d.has(b"ActualText"),
            content: false,
            objr: false,
            colspan: attr(b"ColSpan").and_then(|v| v.as_i64().ok()).unwrap_or(1).max(1) as usize,
            summary: attr(b"Summary").is_some() || d.has(b"Alt"),
        });
        match d.get(b"K") {
            Ok(Object::Array(a)) => stack.extend(a.iter().rev().map(|k| (k.clone(), Some(idx)))),
            Ok(k) => stack.push((k.clone(), Some(idx))),
            Err(_) => {}
        }
    }
    out
}

fn has_ancestor(elems: &[Elem], i: usize, f: impl Fn(&Elem) -> bool) -> bool {
    let mut p = elems[i].parent;
    while let Some(j) = p {
        if f(&elems[j]) {
            return true;
        }
        p = elems[j].parent;
    }
    false
}

/// Text-showing operators outside marked content (untagged text), per page.
fn untagged_text(doc: &Document) -> Vec<u32> {
    let mut pages = Vec::new();
    for (page, id) in doc.get_pages() {
        let Ok(c) = Content::decode(&doc.get_page_content(id)) else { continue };
        let mut depth = 0usize;
        let bad = c.operations.iter().any(|op| match op.operator.as_str() {
            "BDC" | "BMC" => {
                depth += 1;
                false
            }
            "EMC" => {
                depth = depth.saturating_sub(1);
                false
            }
            "Tj" | "TJ" | "'" | "\"" => depth == 0,
            _ => false,
        });
        if bad {
            pages.push(page);
        }
    }
    pages
}

fn annots(doc: &Document) -> Vec<(u32, lopdf::Dictionary)> {
    let mut out = Vec::new();
    for (page, id) in doc.get_pages() {
        let list = match doc.get_dictionary(id).ok().and_then(|d| d.get(b"Annots").ok()).map(|o| deref(doc, o)) {
            Some(Object::Array(a)) => a.clone(),
            _ => continue,
        };
        out.extend(list.iter().filter_map(|a| deref(doc, a).as_dict().ok().cloned()).map(|d| (page, d)));
    }
    out
}

fn pages_text(p: &[u32]) -> String {
    let mut p = p.to_vec();
    p.sort_unstable();
    p.dedup();
    let shown: Vec<String> = p.iter().take(10).map(u32::to_string).collect();
    format!("page{} {}{}", if p.len() == 1 { "" } else { "s" }, shown.join(", "), if p.len() > 10 { ", …" } else { "" })
}

/// Runs every rule.
pub fn full_check(doc: &Document) -> Vec<RuleResult> {
    let mut r = Vec::new();
    let mut add = |group: &'static str, rule: &'static str, status: Status, detail: String, fix: Option<Fix>| r.push(RuleResult { group, rule, status, detail, fix });
    let ok = |b: bool| if b { Status::Passed } else { Status::Failed };
    let catalog = doc.catalog().ok();
    let elems = structure(doc);
    let tagged = catalog.is_some_and(|c| c.has(b"StructTreeRoot")) && catalog.and_then(|c| c.get(b"MarkInfo").ok()).and_then(|m| deref(doc, m).as_dict().ok()).and_then(|m| m.get(b"Marked").ok()).and_then(|v| v.as_bool().ok()).unwrap_or(false);
    let overview = crate::inspect::inspect_document(doc);
    let pages = doc.get_pages().len() as u32;
    let has_text = (1..=pages).any(|p| !crate::text::page_text(doc, p).trim().is_empty());
    let has_images = (1..=pages).any(|p| crate::text::page_images(doc, p).is_ok_and(|i| !i.is_empty()));
    let all_annots = annots(doc);
    let scripts = overview.has_javascript;
    let multimedia: Vec<&(u32, lopdf::Dictionary)> = all_annots.iter().filter(|(_, a)| matches!(a.get(b"Subtype").ok().and_then(name_of).as_deref(), Some("Screen" | "Movie" | "Sound" | "RichMedia" | "3D"))).collect();

    // Document
    let p_ok = match doc.trailer.get(b"Encrypt").ok().map(|o| deref(doc, o)).and_then(|e| e.as_dict().ok()) {
        Some(e) => e.get(b"P").ok().and_then(|p| p.as_i64().ok()).is_none_or(|p| p & (1 << 9) != 0),
        None => true,
    };
    add("Document", "Accessibility permission flag", ok(p_ok), if p_ok { "Assistive technology may read the text".into() } else { "Security settings stop screen readers copying the text".into() }, None);
    let image_only = !has_text && has_images;
    add("Document", "Image-only PDF", ok(!image_only), if image_only { "No text layer: recognise the text (OCR) first".into() } else { "The document has text".into() }, None);
    add("Document", "Tagged PDF", ok(tagged), if tagged { format!("{} structure element(s)", elems.len()) } else { "Not tagged: use Make accessible (auto-tag)".into() }, None);
    add("Document", "Logical reading order", if tagged { Status::NeedsManualCheck } else { Status::Failed }, "Check that the tags follow the reading order (Inspect → tags)".into(), None);
    let lang = catalog.and_then(|c| c.get(b"Lang").ok()).is_some();
    add("Document", "Primary language", ok(lang), if lang { "Set".into() } else { "No document language".into() }, (!lang).then_some(Fix::Language));
    let title = !overview.metadata.title.trim().is_empty();
    let shows = catalog.and_then(|c| c.get(b"ViewerPreferences").ok()).and_then(|v| deref(doc, v).as_dict().ok()).and_then(|v| v.get(b"DisplayDocTitle").ok()).and_then(|v| v.as_bool().ok()).unwrap_or(false);
    add("Document", "Title", ok(title && shows), match (title, shows) { (false, _) => "No title in the document properties".into(), (true, false) => "The window shows the file name, not the title".into(), _ => "Title shown".into() }, (title && !shows).then_some(Fix::ShowTitle));
    let bookmarks = !crate::outline::list_bookmarks(doc).is_empty();
    add("Document", "Bookmarks", if pages <= 20 { Status::NotApplicable } else { ok(bookmarks) }, if pages <= 20 { "Needed for documents over 20 pages".into() } else if bookmarks { "Present".into() } else { "Long document without bookmarks".into() }, None);
    add("Document", "Colour contrast", Status::NeedsManualCheck, "Check that text contrasts enough with its background".into(), None);

    // Page content
    let untagged = if tagged { untagged_text(doc) } else { vec![] };
    add("Page Content", "Tagged content", if !tagged { Status::Failed } else { ok(untagged.is_empty()) }, if !tagged { "Not tagged".into() } else if untagged.is_empty() { "All text is tagged or an artifact".into() } else { format!("Untagged text on {}", pages_text(&untagged)) }, None);
    let visible: Vec<&(u32, lopdf::Dictionary)> = all_annots.iter().filter(|(_, a)| !matches!(a.get(b"Subtype").ok().and_then(name_of).as_deref(), Some("Popup"))).collect();
    let untagged_annots: Vec<u32> = visible.iter().filter(|(_, a)| !a.has(b"StructParent")).map(|(p, _)| *p).collect();
    add("Page Content", "Tagged annotations", if visible.is_empty() { Status::NotApplicable } else { ok(untagged_annots.is_empty()) }, if untagged_annots.is_empty() { format!("{} annotation(s)", visible.len()) } else { format!("{} untagged annotation(s) on {}", untagged_annots.len(), pages_text(&untagged_annots)) }, None);
    let no_tabs: Vec<u32> = doc.get_pages().into_iter().filter(|(p, id)| all_annots.iter().any(|(q, _)| q == p) && doc.get_dictionary(*id).ok().and_then(|d| d.get(b"Tabs").ok()).and_then(name_of).as_deref() != Some("S")).map(|(p, _)| p).collect();
    add("Page Content", "Tab order", if all_annots.is_empty() { Status::NotApplicable } else { ok(no_tabs.is_empty()) }, if no_tabs.is_empty() { "Follows the structure".into() } else { format!("Tab order not set to the structure on {}", pages_text(&no_tabs)) }, (!no_tabs.is_empty()).then_some(Fix::TabOrder));
    let fonts_without: Vec<String> = doc.objects.values().filter_map(|o| o.as_dict().ok()).filter(|d| d.get(b"Type").ok().and_then(name_of).as_deref() == Some("Font")).filter(|d| {
        let sub = d.get(b"Subtype").ok().and_then(name_of).unwrap_or_default();
        let standard = d.get(b"Encoding").ok().and_then(name_of).is_some_and(|e| matches!(e.as_str(), "WinAnsiEncoding" | "MacRomanEncoding" | "StandardEncoding"));
        !d.has(b"ToUnicode") && (sub == "Type0" || (sub == "Type3") || (!standard && !d.has(b"Encoding") && sub != "TrueType" && sub != "Type1"))
    }).filter_map(|d| d.get(b"BaseFont").ok().and_then(name_of)).collect();
    add("Page Content", "Character encoding", ok(fonts_without.is_empty()), if fonts_without.is_empty() { "Every font maps to Unicode".into() } else { format!("No Unicode mapping: {}", fonts_without.iter().take(5).cloned().collect::<Vec<_>>().join(", ")) }, None);
    let untagged_media = multimedia.iter().filter(|(_, a)| !a.has(b"StructParent")).count();
    add("Page Content", "Tagged multimedia", if multimedia.is_empty() { Status::NotApplicable } else { ok(untagged_media == 0) }, format!("{} multimedia object(s), {untagged_media} untagged", multimedia.len()), None);
    let dynamic = scripts || !multimedia.is_empty();
    add("Page Content", "Screen flicker", if dynamic { Status::NeedsManualCheck } else { Status::NotApplicable }, "Nothing may flash more than three times a second".into(), None);
    add("Page Content", "Scripts", if scripts { Status::NeedsManualCheck } else { Status::NotApplicable }, "Scripts must not get in the way of keyboard and assistive technology".into(), None);
    add("Page Content", "Timed responses", if scripts { Status::NeedsManualCheck } else { Status::NotApplicable }, "No response should have to be given within a time limit".into(), None);
    let links: Vec<&(u32, lopdf::Dictionary)> = all_annots.iter().filter(|(_, a)| a.get(b"Subtype").ok().and_then(name_of).as_deref() == Some("Link")).collect();
    let untagged_links = links.iter().filter(|(_, a)| !a.has(b"StructParent")).count();
    add("Page Content", "Navigation links", if links.is_empty() { Status::NotApplicable } else { ok(untagged_links == 0) }, format!("{} link(s), {untagged_links} untagged", links.len()), None);

    // Forms
    let widgets: Vec<&(u32, lopdf::Dictionary)> = all_annots.iter().filter(|(_, a)| a.get(b"Subtype").ok().and_then(name_of).as_deref() == Some("Widget")).collect();
    let untagged_fields = widgets.iter().filter(|(_, a)| !a.has(b"StructParent")).count();
    add("Forms", "Tagged form fields", if widgets.is_empty() { Status::NotApplicable } else { ok(untagged_fields == 0) }, format!("{} field widget(s), {untagged_fields} untagged", widgets.len()), None);
    let fields = crate::forms::list_fields(doc);
    let undescribed: Vec<String> = fields.iter().filter(|f| doc.get_dictionary(f.id).is_ok_and(|d| !d.has(b"TU"))).map(|f| f.name.clone()).collect();
    add("Forms", "Field descriptions", if fields.is_empty() { Status::NotApplicable } else { ok(undescribed.is_empty()) }, if undescribed.is_empty() { "Every field has a tooltip".into() } else { format!("No description (tooltip): {}", undescribed.iter().take(6).cloned().collect::<Vec<_>>().join(", ")) }, None);

    // Alternate text
    let count = |f: &dyn Fn(usize, &Elem) -> bool| elems.iter().enumerate().filter(|(i, e)| f(*i, e)).count();
    let figures = count(&|_, e| e.typ == "Figure");
    let figures_bad = count(&|_, e| e.typ == "Figure" && !e.alt);
    add("Alternate Text", "Figures alternate text", if figures == 0 { Status::NotApplicable } else { ok(figures_bad == 0) }, format!("{figures} figure(s), {figures_bad} without alternate text"), None);
    let nested = count(&|i, e| e.alt && has_ancestor(&elems, i, |a| a.alt));
    add("Alternate Text", "Nested alternate text", ok(nested == 0), format!("{nested} element(s) with alternate text inside another"), None);
    let orphan = count(&|i, e| e.alt && !e.content && !elems.iter().any(|c| c.parent == Some(i)));
    add("Alternate Text", "Associated with content", ok(orphan == 0), format!("{orphan} element(s) with alternate text but no content"), None);
    let hides = count(&|_, e| e.alt && e.objr);
    add("Alternate Text", "Hides annotation", ok(hides == 0), format!("{hides} element(s) whose alternate text hides an annotation"), None);
    let formulas = count(&|_, e| e.typ == "Formula" && !e.alt);
    add("Alternate Text", "Other elements alternate text", ok(formulas == 0), format!("{formulas} formula(s) without alternate text"), None);

    // Tables
    let tables: Vec<usize> = elems.iter().enumerate().filter(|(_, e)| e.typ == "Table").map(|(i, _)| i).collect();
    let na = |n: usize| if n == 0 { Status::NotApplicable } else { Status::Passed };
    let parent_type = |e: &Elem| e.parent.map(|p| elems[p].typ.as_str()).unwrap_or("");
    let rows_bad = count(&|_, e| e.typ == "TR" && !matches!(parent_type(e), "Table" | "THead" | "TBody" | "TFoot"));
    add("Tables", "Rows", if tables.is_empty() { Status::NotApplicable } else { ok(rows_bad == 0) }, format!("{rows_bad} row(s) outside a table"), None);
    let cells_bad = count(&|_, e| matches!(e.typ.as_str(), "TH" | "TD") && parent_type(e) != "TR");
    add("Tables", "TH and TD", if tables.is_empty() { Status::NotApplicable } else { ok(cells_bad == 0) }, format!("{cells_bad} cell(s) outside a row"), None);
    let in_table = |i: usize, t: usize| {
        let mut p = elems[i].parent;
        while let Some(j) = p {
            if j == t {
                return true;
            }
            if elems[j].typ == "Table" {
                return false;
            }
            p = elems[j].parent;
        }
        false
    };
    let headerless = tables.iter().filter(|t| !elems.iter().enumerate().any(|(i, e)| e.typ == "TH" && in_table(i, **t))).count();
    add("Tables", "Headers", if tables.is_empty() { na(0) } else { ok(headerless == 0) }, format!("{} table(s), {headerless} without header cells", tables.len()), None);
    let irregular = tables
        .iter()
        .filter(|t| {
            let widths: Vec<usize> = elems.iter().enumerate().filter(|(i, e)| e.typ == "TR" && in_table(*i, **t)).map(|(r, _)| elems.iter().filter(|c| c.parent == Some(r) && matches!(c.typ.as_str(), "TH" | "TD")).map(|c| c.colspan).sum()).collect();
            widths.windows(2).any(|w| w[0] != w[1])
        })
        .count();
    add("Tables", "Regularity", if tables.is_empty() { Status::NotApplicable } else { ok(irregular == 0) }, format!("{irregular} table(s) with rows of different lengths"), None);
    let no_summary = tables.iter().filter(|t| !elems[**t].summary).count();
    add("Tables", "Summary", if tables.is_empty() { Status::NotApplicable } else { ok(no_summary == 0) }, format!("{no_summary} table(s) without a summary"), None);

    // Lists
    let lists = count(&|_, e| e.typ == "L");
    let li_bad = count(&|_, e| e.typ == "LI" && parent_type(e) != "L");
    add("Lists", "List items", if lists == 0 { Status::NotApplicable } else { ok(li_bad == 0) }, format!("{li_bad} list item(s) outside a list"), None);
    let lbl_bad = count(&|_, e| matches!(e.typ.as_str(), "Lbl" | "LBody") && parent_type(e) != "LI");
    add("Lists", "Lbl and LBody", if lists == 0 { Status::NotApplicable } else { ok(lbl_bad == 0) }, format!("{lbl_bad} label / body element(s) outside a list item"), None);

    // Headings
    let levels: Vec<u32> = elems.iter().filter_map(|e| e.typ.strip_prefix('H').and_then(|n| n.parse::<u32>().ok())).collect();
    let skips = levels.windows(2).filter(|w| w[1] > w[0] + 1).count() + usize::from(levels.first().is_some_and(|l| *l > 1));
    add("Headings", "Appropriate nesting", if levels.is_empty() { Status::NotApplicable } else { ok(skips == 0) }, if skips == 0 { format!("{} heading(s) in order", levels.len()) } else { format!("{skips} place(s) where a heading level is skipped") }, None);
    r
}

/// Makes an automatic fix. `lang` is used by [`Fix::Language`].
pub fn fix(doc: &mut Document, f: Fix, lang: &str) -> Result<String> {
    match f {
        Fix::TabOrder => {
            let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
            for id in &ids {
                doc.get_dictionary_mut(*id)?.set("Tabs", Object::Name(b"S".to_vec()));
            }
            Ok(format!("Tab order set to the structure on {} page(s)", ids.len()))
        }
        Fix::ShowTitle => {
            let mut v = crate::pages::initial_view(doc);
            v.display_title = true;
            crate::pages::set_initial_view(doc, &v)?;
            Ok("The window now shows the document title".into())
        }
        Fix::Language => {
            let lang = if lang.trim().is_empty() { "en-US" } else { lang.trim() };
            doc.catalog_mut()?.set("Lang", Object::string_literal(lang));
            Ok(format!("Document language set to {lang}"))
        }
    }
}

/// The results as a stand-alone HTML report (summary and details by group).
pub fn report_html(file_name: &str, results: &[RuleResult]) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let n = |s: Status| results.iter().filter(|r| r.status == s).count();
    let mut h = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>Accessibility report</title><style>body{{font-family:Segoe UI,sans-serif;max-width:56em;margin:2em auto}}td,th{{padding:.3em .8em;border-bottom:1px solid #ddd;text-align:left}}.Failed{{color:#b00}}.Passed{{color:#070}}</style></head><body>\n<h1>Accessibility report</h1>\n<p>{}</p>\n<p>Passed: {}, failed: {}, needs manual check: {}, not applicable: {}.</p>\n",
        esc(file_name),
        n(Status::Passed),
        n(Status::Failed),
        n(Status::NeedsManualCheck),
        n(Status::NotApplicable)
    );
    let mut group = "";
    for r in results {
        if r.group != group {
            if !group.is_empty() {
                h.push_str("</table>\n");
            }
            group = r.group;
            h.push_str(&format!("<h2>{}</h2>\n<table><tr><th>Rule</th><th>Status</th><th>Details</th></tr>\n", esc(group)));
        }
        h.push_str(&format!("<tr><td>{}</td><td class=\"{:?}\">{}</td><td>{}</td></tr>\n", esc(r.rule), r.status, r.status.label(), esc(&r.detail)));
    }
    h.push_str("</table>\n</body></html>\n");
    h
}


// ---------------------------------------------------------------------------
// Tags panel: viewing and editing the structure tree.

/// One structure element, in tree order.
#[derive(Debug, Clone, Serialize)]
pub struct TagNode {
    pub id: ObjectId,
    pub depth: usize,
    /// Its type as written (e.g. P, H1, Figure, or a custom name).
    pub typ: String,
    pub alt: Option<String>,
    /// The page of its first content, when known.
    pub page: Option<u32>,
    pub children: usize,
}

/// The structure tree, depth first (direct elements only; content references are
/// counted in `children`).
pub fn tag_tree(doc: &Document) -> Vec<TagNode> {
    let pages: HashMap<ObjectId, u32> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let Some(root) = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(|o| deref(doc, o).as_dict().ok()) else { return vec![] };
    // A single kid stays a reference (so it can be followed); an array is opened.
    let kids = |k: Option<&Object>| -> Vec<Object> {
        match k {
            Some(o) => match deref(doc, o) {
                Object::Array(a) => a.clone(),
                _ => vec![o.clone()],
            },
            None => vec![],
        }
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<(Object, usize)> = kids(root.get(b"K").ok()).into_iter().rev().map(|k| (k, 0)).collect();
    while let Some((k, depth)) = stack.pop() {
        let Object::Reference(id) = k else { continue };
        if !seen.insert(id) || out.len() > 20_000 {
            continue;
        }
        let Ok(d) = doc.get_dictionary(id) else { continue };
        let Some(typ) = d.get(b"S").ok().and_then(name_of) else { continue };
        let ks = kids(d.get(b"K").ok());
        let page = d.get(b"Pg").ok().and_then(|p| p.as_reference().ok()).and_then(|p| pages.get(&p).copied());
        let alt = d.get(b"Alt").ok().and_then(|a| a.as_str().ok()).map(crate::inspect::decode_text_string);
        out.push(TagNode { id, depth, typ, alt, page, children: ks.len() });
        for k in ks.into_iter().rev() {
            if matches!(k, Object::Reference(r) if doc.get_dictionary(r).is_ok_and(|kd| kd.has(b"S"))) {
                stack.push((k, depth + 1));
            }
        }
    }
    out
}

/// Changes a tag's type (e.g. P → H2).
pub fn set_tag_type(doc: &mut Document, id: ObjectId, typ: &str) -> Result<()> {
    let typ = typ.trim();
    if typ.is_empty() || typ.contains(char::is_whitespace) {
        return Err(crate::error::GlyphbindError::InvalidArgument("A tag type is one word, e.g. H2".into()));
    }
    doc.get_dictionary_mut(id)?.set("S", Object::Name(typ.as_bytes().to_vec()));
    Ok(())
}

/// Sets (or, when empty, removes) a tag's alternate text.
pub fn set_tag_alt(doc: &mut Document, id: ObjectId, alt: &str) -> Result<()> {
    let d = doc.get_dictionary_mut(id)?;
    if alt.trim().is_empty() {
        d.remove(b"Alt");
    } else {
        d.set("Alt", crate::inspect::encode_text_string(alt.trim()));
    }
    Ok(())
}

/// Removes a tag but keeps what it held: its children take its place in its parent.
pub fn remove_tag(doc: &mut Document, id: ObjectId) -> Result<()> {
    let d = doc.get_dictionary(id)?.clone();
    let parent = d.get(b"P").and_then(Object::as_reference).map_err(|_| crate::error::GlyphbindError::InvalidArgument("The tag has no parent".into()))?;
    let kids: Vec<Object> = match d.get(b"K").map(|o| deref(doc, o).clone()) {
        Ok(Object::Array(a)) => a,
        Ok(o) => vec![o],
        Err(_) => vec![],
    };
    for k in &kids {
        if let Object::Reference(r) = k {
            if let Ok(kd) = doc.get_dictionary_mut(*r) {
                if kd.has(b"S") {
                    kd.set("P", Object::Reference(parent));
                }
            }
        }
    }
    // Content references (MCIDs) need a page; give them the removed tag's if they lack one.
    let pg = d.get(b"Pg").ok().cloned();
    let kids: Vec<Object> = kids
        .into_iter()
        .map(|k| match (&k, &pg) {
            (Object::Integer(mcid), Some(pg)) => Object::Dictionary(lopdf::dictionary! { "Type" => "MCR", "MCID" => *mcid, "Pg" => pg.clone() }),
            _ => k,
        })
        .collect();
    let pd = doc.get_dictionary_mut(parent)?;
    let siblings: Vec<Object> = match pd.get(b"K") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(o) => vec![o.clone()],
        Err(_) => vec![],
    };
    let mut new = Vec::with_capacity(siblings.len() + kids.len());
    for s in siblings {
        if s == Object::Reference(id) {
            new.extend(kids.iter().cloned());
        } else {
            new.push(s);
        }
    }
    pd.set("K", Object::Array(new));
    // The parent tree (content → tag) now points at the parent.
    let tree = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(|o| deref(doc, o).as_dict().ok()).and_then(|r| r.get(b"ParentTree").ok()).cloned();
    let mut queue: Vec<ObjectId> = tree.iter().filter_map(|t| t.as_reference().ok()).collect();
    fn swap(o: &mut Object, from: ObjectId, to: ObjectId, queue: &mut Vec<ObjectId>) {
        match o {
            Object::Reference(r) if *r == from => *r = to,
            Object::Reference(r) => queue.push(*r),
            Object::Array(a) => a.iter_mut().for_each(|x| swap(x, from, to, queue)),
            Object::Dictionary(d) => {
                for key in [b"Nums".as_slice(), b"Kids"] {
                    if let Ok(v) = d.get_mut(key) {
                        swap(v, from, to, queue);
                    }
                }
            }
            _ => {}
        }
    }
    let mut done = std::collections::HashSet::new();
    while let Some(n) = queue.pop() {
        if !done.insert(n) || n == parent {
            continue;
        }
        // Only parent-tree nodes and the arrays they hold are visited.
        let is_node = matches!(doc.get_object(n), Ok(Object::Array(_))) || doc.get_dictionary(n).is_ok_and(|d| (d.has(b"Nums") || d.has(b"Kids")) && !d.has(b"S"));
        if !is_node {
            continue;
        }
        if let Ok(o) = doc.get_object_mut(n) {
            swap(o, id, parent, &mut queue);
        }
    }
    doc.objects.remove(&id);
    Ok(())
}
/// Re-marks content: `/P <</MCID 3>> BDC` → `/Artifact BMC` for the given MCIDs of a page.
fn remark_artifact(doc: &mut Document, page: ObjectId, set: &std::collections::HashSet<i64>) -> Result<usize> {
    let bytes = doc.get_page_content(page);
    let Ok(mut c) = Content::decode(&bytes) else { return Ok(0) };
    let mut changed = 0;
    for op in c.operations.iter_mut() {
        if op.operator == "BDC" && op_mcid(op).is_some_and(|m| set.contains(&m)) {
            op.operator = "BMC".into();
            op.operands = vec![Object::Name(b"Artifact".to_vec())];
            changed += 1;
        }
    }
    if changed > 0 {
        doc.change_page_content(page, c.encode()?)?;
    }
    Ok(changed)
}

/// For each page-content operator, the marked-content id it sits in (innermost).
pub(crate) fn op_mcids(ops: &[lopdf::content::Operation]) -> Vec<Option<i64>> {
    let mut stack: Vec<Option<i64>> = Vec::new();
    let mut out = vec![None; ops.len()];
    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "BDC" => stack.push(op_mcid(op).or(stack.last().copied().flatten())),
            "BMC" => stack.push(stack.last().copied().flatten()),
            "EMC" => {
                stack.pop();
            }
            _ => {}
        }
        out[i] = stack.last().copied().flatten();
    }
    out
}

fn op_mcid(op: &lopdf::content::Operation) -> Option<i64> {
    op.operands.get(1).and_then(|o| o.as_dict().ok()).and_then(|d| d.get(b"MCID").ok()).and_then(|m| m.as_i64().ok())
}

/// Calls `f` on the parent-tree array of the page whose /StructParents is `key`.
fn with_parent_array(doc: &mut Document, key: i64, f: impl FnOnce(&mut Vec<Object>)) {
    let Some(tree) = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(|o| deref(doc, o).as_dict().ok()).and_then(|r| r.get(b"ParentTree").ok()).and_then(|t| t.as_reference().ok()) else { return };
    // Find the node holding the key (flat /Nums, or one level of /Kids).
    let mut nodes = vec![tree];
    if let Ok(Object::Array(kids)) = doc.get_dictionary(tree).and_then(|d| d.get(b"Kids")) {
        nodes.extend(kids.iter().filter_map(|k| k.as_reference().ok()));
    }
    for node in nodes {
        let Ok(Object::Array(nums)) = doc.get_dictionary(node).and_then(|d| d.get(b"Nums")) else { continue };
        let Some(i) = nums.chunks(2).position(|p| p[0].as_i64().ok() == Some(key)) else { continue };
        match nums.get(i * 2 + 1) {
            Some(Object::Reference(arr)) => {
                if let Ok(Object::Array(a)) = doc.get_object_mut(*arr) {
                    f(a);
                }
            }
            Some(Object::Array(_)) => {
                if let Ok(Object::Array(nums)) = doc.get_dictionary_mut(node).and_then(|d| d.get_mut(b"Nums")) {
                    if let Some(Object::Array(a)) = nums.get_mut(i * 2 + 1) {
                        f(a);
                    }
                }
            }
            _ => {}
        }
        return;
    }
}

/// Reading-order touch-up (Acrobat's Reading Order tool): the tagged content inside `rect`
/// (page coordinates) becomes one new tag of type `typ`, put after the existing tags, so
/// drawing boxes one after another sets the reading order. `typ` "Artifact" marks the
/// content as decoration instead. Returns how many pieces of content moved.
pub fn retag_region(doc: &mut Document, page: u32, rect: [f64; 4], typ: &str) -> Result<usize> {
    use std::collections::HashSet;
    let bad = |s: &str| crate::error::GlyphbindError::InvalidArgument(s.into());
    let typ = typ.trim();
    if typ.is_empty() || typ.contains(char::is_whitespace) {
        return Err(bad("A tag type is one word, e.g. P, H1, Figure or Artifact"));
    }
    let page_id = *doc.get_pages().get(&page).ok_or_else(|| bad("No such page"))?;
    let r = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
    let inside = |b: [f64; 4]| {
        let (x, y) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]
    };
    // Which marked-content sequence each page operator is in.
    let ops = Content::decode(&doc.get_page_content(page_id)).map(|c| c.operations).unwrap_or_default();
    let op_mc = op_mcids(&ops);
    let mut set: HashSet<i64> = HashSet::new();
    for g in crate::text::page_glyphs(doc, page).unwrap_or_default() {
        if inside(g.bbox) {
            if let Some(m) = op_mc.get(g.op).copied().flatten() {
                set.insert(m);
            }
        }
    }
    for im in crate::text::page_images(doc, page).unwrap_or_default() {
        if let Some(op) = im.op_index.filter(|_| inside(im.bbox)) {
            if let Some(m) = op_mc.get(op).copied().flatten() {
                set.insert(m);
            }
        }
    }
    if set.is_empty() {
        return Err(bad("No tagged content in that area (tag the document first: Make accessible)"));
    }
    // Take those MCIDs out of the tags that hold them.
    let root = doc.catalog()?.get(b"StructTreeRoot").and_then(Object::as_reference).map_err(|_| bad("The document is not tagged"))?;
    let tree = tag_tree(doc);
    let mut emptied = Vec::new();
    for t in &tree {
        let Ok(d) = doc.get_dictionary(t.id) else { continue };
        let pg = d.get(b"Pg").and_then(Object::as_reference).ok();
        let kids = match d.get(b"K").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.clone(),
            Ok(o) => vec![o.clone()],
            Err(_) => continue,
        };
        let hit = |k: &Object| match k {
            Object::Integer(n) => pg == Some(page_id) && set.contains(n),
            Object::Dictionary(m) => m.get(b"MCID").and_then(Object::as_i64).is_ok_and(|n| set.contains(&n)) && m.get(b"Pg").and_then(Object::as_reference).ok().or(pg) == Some(page_id),
            _ => false,
        };
        if !kids.iter().any(hit) {
            continue;
        }
        let keep: Vec<Object> = kids.into_iter().filter(|k| !hit(k)).collect();
        if keep.is_empty() {
            emptied.push(t.id);
        }
        doc.get_dictionary_mut(t.id)?.set("K", Object::Array(keep));
    }
    // Tags left empty go (from the innermost out).
    for id in emptied.iter().rev() {
        let Some(parent) = doc.get_dictionary(*id).ok().and_then(|d| d.get(b"P").ok()).and_then(|p| p.as_reference().ok()) else { continue };
        if let Ok(pd) = doc.get_dictionary_mut(parent) {
            if let Ok(Object::Array(k)) = pd.get_mut(b"K") {
                k.retain(|o| *o != Object::Reference(*id));
            }
        }
        doc.objects.remove(id);
    }
    let key = doc.get_dictionary(page_id)?.get(b"StructParents").and_then(Object::as_i64).ok();
    let mut mcids: Vec<i64> = set.into_iter().collect();
    mcids.sort();
    if typ.eq_ignore_ascii_case("Artifact") {
        let n = remark_artifact(doc, page_id, &mcids.iter().copied().collect())?;
        if let Some(key) = key {
            with_parent_array(doc, key, |a| {
                for m in &mcids {
                    if let Some(slot) = a.get_mut(*m as usize) {
                        *slot = Object::Null;
                    }
                }
            });
        }
        return Ok(n);
    }
    // The new tag goes after the others, under the Document tag when there is one.
    // A single kid stays a reference (deref would open the Document tag itself).
    let root_kids = match doc.get_dictionary(root)?.get(b"K") {
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![Object::Reference(*r)],
        },
        Ok(Object::Array(a)) => a.clone(),
        Ok(o) => vec![o.clone()],
        Err(_) => vec![],
    };
    let parent = match root_kids.as_slice() {
        [Object::Reference(d)] if doc.get_dictionary(*d).is_ok_and(|d| d.get(b"S").ok().and_then(|s| s.as_name().ok()) == Some(b"Document")) => *d,
        _ => root,
    };
    let elem = doc.add_object(lopdf::Dictionary::from_iter(vec![
        ("Type", Object::Name(b"StructElem".to_vec())),
        ("S", Object::Name(typ.as_bytes().to_vec())),
        ("P", Object::Reference(parent)),
        ("Pg", Object::Reference(page_id)),
        ("K", Object::Array(mcids.iter().map(|m| Object::Integer(*m)).collect())),
    ]));
    let pd = doc.get_dictionary_mut(parent)?;
    let mut kids = match pd.get(b"K") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(o) => vec![o.clone()],
        Err(_) => vec![],
    };
    kids.push(Object::Reference(elem));
    pd.set("K", Object::Array(kids));
    if let Some(key) = key {
        with_parent_array(doc, key, |a| {
            for m in &mcids {
                let m = *m as usize;
                if a.len() <= m {
                    a.resize(m + 1, Object::Null);
                }
                a[m] = Object::Reference(elem);
            }
        });
    }
    Ok(mcids.len())
}

/// Changes a tag to an artifact (Acrobat's "Change Tag to Artifact"): what it holds stays on
/// the page, marked as decoration that screen readers skip, and the tag (with the tags inside
/// it) leaves the structure tree. Returns how many pieces of page content were re-marked.
pub fn tag_to_artifact(doc: &mut Document, id: ObjectId) -> Result<usize> {
    use std::collections::HashSet;
    let parent = doc.get_dictionary(id)?.get(b"P").and_then(Object::as_reference).map_err(|_| crate::error::GlyphbindError::InvalidArgument("The tag has no parent".into()))?;
    let mut elems = HashSet::new();
    let mut mcids: HashMap<ObjectId, HashSet<i64>> = HashMap::new();
    let first_pg = doc.get_dictionary(id)?.get(b"Pg").and_then(Object::as_reference).ok();
    let mut stack = vec![(id, first_pg)];
    while let Some((e, pg)) = stack.pop() {
        if !elems.insert(e) {
            continue;
        }
        let Ok(d) = doc.get_dictionary(e) else { continue };
        let pg = d.get(b"Pg").and_then(Object::as_reference).ok().or(pg);
        let kids = match d.get(b"K").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.clone(),
            Ok(o) => vec![o.clone()],
            Err(_) => vec![],
        };
        for k in kids {
            let (mcr, r) = match &k {
                Object::Integer(n) => {
                    if let Some(p) = pg {
                        mcids.entry(p).or_default().insert(*n);
                    }
                    continue;
                }
                Object::Reference(r) => (doc.get_dictionary(*r).ok().cloned(), Some(*r)),
                Object::Dictionary(d) => (Some(d.clone()), None),
                _ => continue,
            };
            let Some(kd) = mcr else { continue };
            if kd.has(b"S") {
                if let Some(r) = r {
                    stack.push((r, pg));
                }
            } else if let Ok(n) = kd.get(b"MCID").and_then(Object::as_i64) {
                if let Some(p) = kd.get(b"Pg").and_then(Object::as_reference).ok().or(pg) {
                    mcids.entry(p).or_default().insert(n);
                }
            }
        }
    }
    let mut changed = 0;
    for (page, set) in &mcids {
        changed += remark_artifact(doc, *page, set)?;
    }
    // Out of the parent's kids, and out of the parent tree.
    let pd = doc.get_dictionary_mut(parent)?;
    let kids: Vec<Object> = match pd.get(b"K") {
        Ok(Object::Array(a)) => a.iter().filter(|k| **k != Object::Reference(id)).cloned().collect(),
        Ok(o) if *o != Object::Reference(id) => vec![o.clone()],
        _ => vec![],
    };
    pd.set("K", Object::Array(kids));
    let tree = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(|o| deref(doc, o).as_dict().ok()).and_then(|r| r.get(b"ParentTree").ok()).cloned();
    let mut queue: Vec<ObjectId> = tree.iter().filter_map(|t| t.as_reference().ok()).collect();
    fn clear(o: &mut Object, gone: &HashSet<ObjectId>, queue: &mut Vec<ObjectId>) {
        match o {
            Object::Reference(r) if gone.contains(r) => *o = Object::Null,
            Object::Reference(r) => queue.push(*r),
            Object::Array(a) => a.iter_mut().for_each(|x| clear(x, gone, queue)),
            Object::Dictionary(d) => {
                for key in [b"Nums".as_slice(), b"Kids"] {
                    if let Ok(v) = d.get_mut(key) {
                        clear(v, gone, queue);
                    }
                }
            }
            _ => {}
        }
    }
    let mut done = HashSet::new();
    while let Some(n) = queue.pop() {
        if !done.insert(n) || elems.contains(&n) {
            continue;
        }
        let is_node = matches!(doc.get_object(n), Ok(Object::Array(_))) || doc.get_dictionary(n).is_ok_and(|d| (d.has(b"Nums") || d.has(b"Kids")) && !d.has(b"S"));
        if is_node {
            if let Ok(o) = doc.get_object_mut(n) {
                clear(o, &elems, &mut queue);
            }
        }
    }
    for e in elems {
        doc.objects.remove(&e);
    }
    Ok(changed)
}

/// Where the figures without alternate text are: (page, area in user space when the figure's
/// picture was found). Figure tags are paired, in order, with the figures found on their page.
pub fn figures_without_alt(doc: &Document) -> Vec<(u32, Option<[f64; 4]>)> {
    let figs = crate::figures::find_figures(doc);
    let mut used: HashMap<u32, usize> = HashMap::new();
    let mut out = Vec::new();
    for t in tag_tree(doc).into_iter().filter(|t| t.typ == "Figure") {
        let Some(page) = t.page else { continue };
        let i = used.entry(page).or_insert(0);
        let area = figs.iter().filter(|f| f.page == page).nth(*i).and_then(|f| f.area);
        *i += 1;
        if t.alt.as_deref().is_none_or(|a| a.trim().is_empty()) {
            out.push((page, area));
        }
    }
    out
}

#[cfg(test)]
mod figure_location_tests {
    use super::*;

    #[test]
    fn figures_without_alt_are_located() {
        // A tagged page with one figure tag and no alt text.
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        let mut png = Vec::new();
        image::RgbImage::from_pixel(20, 20, image::Rgb([200, 0, 0])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        crate::media::add_image(&mut doc, 1, (0.2, 0.1), (0.8, 0.5), &png).unwrap();
        crate::stamp::add_text_at(&mut doc, 1, 0.2, 0.6, "Fig. 1 Raman spectra of ringwoodite", &Default::default()).unwrap();
        crate::accessibility::auto_tag(&mut doc, "en").unwrap();
        let found = figures_without_alt(&doc);
        assert!(found.iter().all(|(p, _)| *p == 1), "{found:?}");
        if let Some((_, Some(b))) = found.first() {
            assert!(b[2] > b[0] && b[3] > b[1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_listed_retyped_and_removed_keeping_content() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &["Results".to_string(), "Ringwoodite grains are 2 um.".to_string()], &crate::stamp::TextStyle { size: 12.0, ..Default::default() }, 16.0).unwrap();
        crate::accessibility::auto_tag(&mut doc, "en").unwrap();
        let tree = tag_tree(&doc);
        assert!(!tree.is_empty());
        let p = tree.iter().find(|t| t.typ == "P" || t.typ.starts_with('H')).unwrap().clone();
        set_tag_type(&mut doc, p.id, "H2").unwrap();
        set_tag_alt(&mut doc, p.id, "Section heading").unwrap();
        let again = tag_tree(&doc);
        let n = again.iter().find(|t| t.id == p.id).unwrap();
        assert_eq!((n.typ.as_str(), n.alt.as_deref()), ("H2", Some("Section heading")));
        let before = full_check(&doc).iter().find(|r| r.rule == "Tagged content").unwrap().status;
        remove_tag(&mut doc, p.id).unwrap();
        assert!(tag_tree(&doc).iter().all(|t| t.id != p.id));
        assert_eq!(full_check(&doc).iter().find(|r| r.rule == "Tagged content").unwrap().status, before, "content stays tagged");
        assert!(set_tag_type(&mut doc, again[0].id, "two words").is_err());
    }

    #[test]
    fn tag_to_artifact_keeps_the_content_as_decoration() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &["Page 3 of 9".to_string(), "Olivine and ringwoodite.".to_string()], &crate::stamp::TextStyle { size: 12.0, ..Default::default() }, 16.0).unwrap();
        crate::accessibility::auto_tag(&mut doc, "en").unwrap();
        let before = crate::text::page_text(&doc, 1);
        let tags = tag_tree(&doc);
        let n = tags.len();
        let t = tags.iter().find(|t| t.children > 0 && t.depth > 0).unwrap().clone();
        assert!(tag_to_artifact(&mut doc, t.id).unwrap() >= 1);
        assert!(tag_tree(&doc).len() < n);
        assert!(tag_tree(&doc).iter().all(|x| x.id != t.id));
        let page = doc.get_pages()[&1];
        let content = String::from_utf8_lossy(&doc.get_page_content(page)).into_owned();
        assert!(content.contains("/Artifact BMC"), "{content}");
        assert_eq!(rule(&full_check(&doc), "Tagged content").status, Status::Passed);
        assert_eq!(crate::text::page_text(&doc, 1), before);
    }

    #[test]
    fn drawing_boxes_retags_content_in_that_order() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        let st = crate::stamp::TextStyle { size: 12.0, ..Default::default() };
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &["Abstract".to_string(), "Shock veins.".to_string()], &st, 16.0).unwrap();
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.8, &["Page 1".to_string()], &st, 16.0).unwrap();
        crate::accessibility::auto_tag(&mut doc, "en").unwrap();
        // The first line (top of the page) becomes a heading, put last in reading order.
        let g: Vec<_> = crate::text::page_glyphs(&doc, 1).unwrap();
        let a = g.iter().find(|x| x.text == "A").unwrap().bbox;
        let n = retag_region(&mut doc, 1, [a[0] - 2.0, a[1] - 2.0, a[0] + 60.0, a[3] + 2.0], "H1").unwrap();
        assert!(n >= 1);
        let tree = tag_tree(&doc);
        assert_eq!((tree.last().unwrap().typ.as_str(), tree.last().unwrap().depth), ("H1", 1));
        // The folio becomes an artifact.
        let p = g.iter().find(|x| x.text == "P").unwrap().bbox;
        assert!(retag_region(&mut doc, 1, [p[0] - 2.0, p[1] - 2.0, p[0] + 40.0, p[3] + 2.0], "Artifact").unwrap() >= 1);
        let content = String::from_utf8_lossy(&doc.get_page_content(doc.get_pages()[&1])).into_owned();
        assert!(content.contains("/Artifact BMC"));
        let r = full_check(&doc);
        assert_eq!(rule(&r, "Tagged content").status, Status::Passed);
        assert!(retag_region(&mut doc, 1, [0.0, 0.0, 1.0, 1.0], "P").is_err());
        assert_eq!(crate::text::page_text(&doc, 1).contains("Abstract"), true);
    }

    fn rule<'a>(r: &'a [RuleResult], name: &str) -> &'a RuleResult {
        r.iter().find(|x| x.rule == name).unwrap_or_else(|| panic!("no rule {name}"))
    }

    #[test]
    fn untagged_then_auto_tagged_then_fixed() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &["Shock veins in Katol".to_string(), "Olivine and ringwoodite.".to_string()], &crate::stamp::TextStyle { size: 12.0, ..Default::default() }, 16.0).unwrap();
        crate::forms::add_field(&mut doc, 1, (0.1, 0.5), (0.5, 0.56), crate::forms::NewField::Text, "Sample").unwrap();
        let r = full_check(&doc);
        assert_eq!(r.len(), 32);
        assert_eq!(rule(&r, "Tagged PDF").status, Status::Failed);
        assert_eq!(rule(&r, "Field descriptions").status, Status::Failed);
        assert_eq!(rule(&r, "Tab order").fix, Some(Fix::TabOrder));

        crate::accessibility::auto_tag(&mut doc, "en-GB").unwrap();
        let r = full_check(&doc);
        assert_eq!(rule(&r, "Tagged PDF").status, Status::Passed);
        assert_eq!(rule(&r, "Primary language").status, Status::Passed);
        assert_eq!(rule(&r, "Tagged content").status, Status::Passed, "{}", rule(&r, "Tagged content").detail);
        fix(&mut doc, Fix::TabOrder, "").unwrap();
        assert_eq!(rule(&full_check(&doc), "Tab order").status, Status::Passed);
        let html = report_html("test.pdf", &full_check(&doc));
        assert!(html.contains("<h2>Tables</h2>") && html.contains("Field descriptions"));
    }

    #[test]
    fn table_and_heading_rules() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        // StructTreeRoot → H1, H3 (skip), Table → TR(TD, TD), TR(TD)
        let mk = |doc: &mut Document, s: &str, kids: Vec<Object>| doc.add_object(lopdf::dictionary! { "Type" => "StructElem", "S" => Object::Name(s.as_bytes().to_vec()), "K" => kids });
        let td1 = mk(&mut doc, "TD", vec![Object::Integer(0)]);
        let td2 = mk(&mut doc, "TD", vec![Object::Integer(1)]);
        let td3 = mk(&mut doc, "TD", vec![Object::Integer(2)]);
        let tr1 = mk(&mut doc, "TR", vec![td1.into(), td2.into()]);
        let tr2 = mk(&mut doc, "TR", vec![td3.into()]);
        let table = mk(&mut doc, "Table", vec![tr1.into(), tr2.into()]);
        let h1 = mk(&mut doc, "H1", vec![Object::Integer(3)]);
        let h3 = mk(&mut doc, "H3", vec![Object::Integer(4)]);
        let root = doc.add_object(lopdf::dictionary! { "Type" => "StructTreeRoot", "K" => vec![h1.into(), h3.into(), table.into()] });
        let cat = doc.catalog_mut().unwrap();
        cat.set("StructTreeRoot", root);
        cat.set("MarkInfo", lopdf::dictionary! { "Marked" => true });
        let r = full_check(&doc);
        assert_eq!(rule(&r, "Headers").status, Status::Failed);
        assert_eq!(rule(&r, "Regularity").status, Status::Failed);
        assert_eq!(rule(&r, "Rows").status, Status::Passed);
        assert_eq!(rule(&r, "Appropriate nesting").status, Status::Failed);
        assert_eq!(rule(&r, "Summary").status, Status::Failed);
    }
}
