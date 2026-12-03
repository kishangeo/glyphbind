//! Bookmarks (document outline) and embedded file attachments.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::{HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref, encode_text_string};

#[derive(Debug, Clone)]
pub struct BookmarkEntry {
    pub title: String,
    /// 0 = top level.
    pub level: usize,
    /// Target page, if the destination points into this document.
    pub page: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct Attachment {
    pub name: String,
    pub size: usize,
    /// The page of a file attached as a comment; None for document attachments.
    pub page: Option<u32>,
}

/// Files attached as comments (FileAttachment annotations): (page, annotation id, name, spec).
fn file_comments(doc: &Document) -> Vec<(u32, ObjectId, String, Object)> {
    let mut out = Vec::new();
    for (p, pid) in doc.get_pages() {
        let Ok(Object::Array(list)) = doc.get_dictionary(pid).and_then(|d| d.get(b"Annots")).map(|o| deref(doc, o).clone()) else { continue };
        for a in list {
            let Ok(id) = a.as_reference() else { continue };
            let Ok(d) = doc.get_dictionary(id) else { continue };
            if d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"FileAttachment") {
                continue;
            }
            let Ok(fs) = d.get(b"FS") else { continue };
            let name = deref(doc, fs).as_dict().ok().and_then(|f| f.get(b"UF").or_else(|_| f.get(b"F")).ok()).and_then(|n| n.as_str().ok()).map(decode_text_string).unwrap_or_else(|| "attachment".into());
            out.push((p, id, name, fs.clone()));
        }
    }
    out
}

/// Flattens a name tree (ISO 32000-1 §7.9.6) into (key, value) pairs.
fn name_tree(doc: &Document, node: &Object, out: &mut Vec<(Vec<u8>, Object)>, depth: usize) {
    let Object::Dictionary(d) = deref(doc, node) else { return };
    if depth > 32 {
        return;
    }
    if let Ok(Object::Array(names)) = d.get(b"Names").map(|o| deref(doc, o)) {
        for pair in names.chunks(2) {
            if let [Object::String(k, _), v] = pair {
                out.push((k.clone(), v.clone()));
            }
        }
    }
    if let Ok(Object::Array(kids)) = d.get(b"Kids").map(|o| deref(doc, o)) {
        for kid in kids {
            name_tree(doc, kid, out, depth + 1);
        }
    }
}

pub(crate) fn catalog_names(doc: &Document, key: &[u8]) -> Vec<(Vec<u8>, Object)> {
    let mut out = Vec::new();
    if let Ok(catalog) = doc.catalog() {
        if let Ok(Object::Dictionary(names)) = catalog.get(b"Names").map(|o| deref(doc, o)) {
            if let Ok(tree) = names.get(key) {
                name_tree(doc, tree, &mut out, 0);
            }
        }
    }
    out
}

/// The /Names /Dests tree as a map, read once on first use (a book can have thousands of
/// named destinations, looked up once per bookmark or link).
type DestNames = std::cell::OnceCell<HashMap<Vec<u8>, Object>>;

fn dest_page(doc: &Document, dest: &Object, pages: &HashMap<ObjectId, u32>, names: &DestNames, named: bool) -> Option<u32> {
    match deref(doc, dest) {
        Object::Array(a) => match a.first() {
            Some(Object::Reference(id)) => pages.get(id).copied(),
            _ => None,
        },
        Object::Dictionary(d) if named => dest_page(doc, d.get(b"D").ok()?, pages, names, false),
        Object::Name(n) | Object::String(n, _) if named => {
            let n = n.clone();
            // Named destination: PDF 1.1 /Dests dictionary, or the /Names /Dests tree.
            let old = doc
                .catalog()
                .ok()
                .and_then(|c| c.get(b"Dests").ok())
                .map(|o| deref(doc, o))
                .and_then(|o| o.as_dict().ok())
                .and_then(|d| d.get(&n).ok().cloned());
            let target = old.or_else(|| {
                let map = names.get_or_init(|| {
                    let mut m = HashMap::new();
                    for (k, v) in catalog_names(doc, b"Dests") {
                        m.entry(k).or_insert(v); // the first entry wins, as in a lookup
                    }
                    m
                });
                map.get(&n).cloned()
            })?;
            dest_page(doc, &target, pages, names, false).or_else(|| match deref(doc, &target) {
                Object::Dictionary(d) => dest_page(doc, d.get(b"D").ok()?, pages, names, false),
                _ => None,
            })
        }
        _ => None,
    }
}

/// Named destinations (Acrobat's Destinations panel): (name, page), sorted by name. Both the
/// /Names /Dests tree and the older /Dests dictionary are read.
pub fn list_destinations(doc: &Document) -> Vec<(String, Option<u32>)> {
    let pages: HashMap<ObjectId, u32> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let names = DestNames::new();
    let mut out: Vec<(String, Option<u32>)> = catalog_names(doc, b"Dests").into_iter().map(|(k, _)| (decode_text_string(&k), dest_page(doc, &Object::String(k, lopdf::StringFormat::Literal), &pages, &names, true))).collect();
    if let Some(d) = doc.catalog().ok().and_then(|c| c.get(b"Dests").ok()).and_then(|o| deref(doc, o).as_dict().ok()) {
        for (k, _) in d.iter() {
            let name = String::from_utf8_lossy(k).into_owned();
            if !out.iter().any(|(n, _)| *n == name) {
                out.push((name, dest_page(doc, &Object::Name(k.clone()), &pages, &names, true)));
            }
        }
    }
    out.sort();
    out
}

/// Adds (or moves) a named destination to the top of `page`, fitting the width.
pub fn add_destination(doc: &mut Document, name: &str, page: u32) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Give the destination a name".into()));
    }
    let pid = *doc.get_pages().get(&page).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No page {page}")))?;
    remove_destination(doc, name)?;
    let Object::String(key, _) = encode_text_string(name) else { unreachable!() };
    let mut entries = catalog_names(doc, b"Dests");
    entries.push((key, Object::Array(vec![Object::Reference(pid), Object::Name(b"FitH".to_vec()), Object::Null])));
    write_dests(doc, entries)
}

/// Removes a named destination (links to it stop working).
pub fn remove_destination(doc: &mut Document, name: &str) -> Result<()> {
    let entries: Vec<_> = catalog_names(doc, b"Dests").into_iter().filter(|(k, _)| decode_text_string(k) != name).collect();
    write_dests(doc, entries)?;
    let old = doc.catalog()?.get(b"Dests").ok().and_then(|o| o.as_reference().ok());
    match old {
        Some(id) => {
            if let Ok(d) = doc.get_dictionary_mut(id) {
                d.remove(name.as_bytes());
            }
        }
        None => {
            if let Ok(Object::Dictionary(d)) = doc.catalog_mut()?.get_mut(b"Dests") {
                d.remove(name.as_bytes());
            }
        }
    }
    Ok(())
}

fn write_dests(doc: &mut Document, mut entries: Vec<(Vec<u8>, Object)>) -> Result<()> {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let flat: Vec<Object> = entries.into_iter().flat_map(|(k, v)| [Object::String(k, lopdf::StringFormat::Literal), v]).collect();
    let mut names = match doc.catalog()?.get(b"Names").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    if flat.is_empty() {
        names.remove(b"Dests");
    } else {
        names.set("Dests", Object::Dictionary(Dictionary::from_iter(vec![("Names", Object::Array(flat))])));
    }
    doc.catalog_mut()?.set("Names", Object::Dictionary(names));
    Ok(())
}

/// The sections `page` is in, outermost first ("4 Results" › "4.2 Raman spectra"): for each
/// level, the last bookmark at or before the page, under the one chosen at the level above.
pub fn breadcrumb(list: &[BookmarkEntry], page: u32) -> Vec<BookmarkEntry> {
    let mut trail: Vec<BookmarkEntry> = Vec::new();
    for b in list {
        let Some(p) = b.page else { continue };
        if p > page {
            // Bookmarks are usually in page order; a later top-level one past the page ends it.
            if b.level == 0 {
                break;
            }
            continue;
        }
        if b.level > trail.len() {
            continue; // a child of a section that is not on the trail
        }
        trail.truncate(b.level);
        trail.push(b.clone());
    }
    trail
}

/// Every bookmark in reading order, with its nesting level and target page.
pub fn list_bookmarks(doc: &Document) -> Vec<BookmarkEntry> {
    let pages: HashMap<ObjectId, u32> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let mut out = Vec::new();
    let Ok(Object::Dictionary(outlines)) = doc.catalog().and_then(|c| c.get(b"Outlines")).map(|o| deref(doc, o)) else {
        return out;
    };
    let mut seen = HashSet::new();
    let names = DestNames::new();
    // Iterative walk: (next item, level); guards against cyclic /Next or /First links.
    let mut stack: Vec<(Option<ObjectId>, usize)> = vec![(outlines.get(b"First").and_then(Object::as_reference).ok(), 0)];
    while let Some((item, level)) = stack.pop() {
        let Some(id) = item else { continue };
        if !seen.insert(id) || out.len() > 10_000 {
            continue;
        }
        let Ok(d) = doc.get_dictionary(id) else { continue };
        let title = match d.get(b"Title").map(|o| deref(doc, o)) {
            Ok(Object::String(s, _)) => decode_text_string(s),
            _ => String::new(),
        };
        let page = d
            .get(b"Dest")
            .ok()
            .and_then(|dest| dest_page(doc, dest, &pages, &names, true))
            .or_else(|| {
                let action = deref(doc, d.get(b"A").ok()?).as_dict().ok()?;
                (action.get(b"S").ok()?.as_name().ok()? == b"GoTo")
                    .then(|| dest_page(doc, action.get(b"D").ok()?, &pages, &names, true))
                    .flatten()
            });
        out.push(BookmarkEntry { title, level, page });
        // Visit children before siblings.
        stack.push((d.get(b"Next").and_then(Object::as_reference).ok(), level));
        stack.push((d.get(b"First").and_then(Object::as_reference).ok(), level + 1));
    }
    out
}

/// Appends a top-level bookmark that opens `page`.
pub fn add_bookmark(doc: &mut Document, title: &str, page: u32) -> Result<()> {
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    let page_id = *pages.get(&page).ok_or(GlyphbindError::InvalidPage { page, total })?;

    let outlines_id = match doc.catalog()?.get(b"Outlines") {
        Ok(Object::Reference(id)) => *id,
        _ => {
            let id = doc.add_object(Dictionary::from_iter(vec![("Type", Object::Name(b"Outlines".to_vec())), ("Count", Object::Integer(0))]));
            doc.catalog_mut()?.set("Outlines", id);
            id
        }
    };
    let last = doc.get_dictionary(outlines_id)?.get(b"Last").and_then(Object::as_reference).ok();
    let mut item = Dictionary::from_iter(vec![
        ("Title", encode_text_string(title)),
        ("Parent", Object::Reference(outlines_id)),
        ("Dest", Object::Array(vec![Object::Reference(page_id), Object::Name(b"Fit".to_vec())])),
    ]);
    if let Some(prev) = last {
        item.set("Prev", prev);
    }
    let item_id = doc.add_object(item);
    if let Some(prev) = last {
        doc.get_dictionary_mut(prev)?.set("Next", item_id);
    }
    let outlines = doc.get_dictionary_mut(outlines_id)?;
    if last.is_none() {
        outlines.set("First", item_id);
    }
    outlines.set("Last", item_id);
    let count = outlines.get(b"Count").and_then(Object::as_i64).unwrap_or(0);
    outlines.set("Count", Object::Integer(count.abs() + 1));
    Ok(())
}

fn file_stream<'a>(doc: &'a Document, spec: &'a Object) -> Option<&'a Stream> {
    let spec = deref(doc, spec).as_dict().ok()?;
    let ef = deref(doc, spec.get(b"EF").ok()?).as_dict().ok()?;
    let f = ef.get(b"UF").or_else(|_| ef.get(b"F")).ok()?;
    deref(doc, f).as_stream().ok()
}

fn stream_data(s: &Stream) -> Vec<u8> {
    if s.dict.has(b"Filter") {
        s.decompressed_content().unwrap_or_else(|_| s.content.clone())
    } else {
        s.content.clone()
    }
}

/// Files embedded in the document (the /EmbeddedFiles name tree).
pub fn list_attachments(doc: &Document) -> Vec<Attachment> {
    catalog_names(doc, b"EmbeddedFiles")
        .into_iter()
        .map(|(k, v)| Attachment {
            name: decode_text_string(&k),
            size: file_stream(doc, &v).map(|s| stream_data(s).len()).unwrap_or(0),
            page: None,
        })
        .chain(file_comments(doc).into_iter().map(|(p, _, name, fs)| Attachment { size: file_stream(doc, &fs).map(|s| stream_data(s).len()).unwrap_or(0), name, page: Some(p) }))
        .collect()
}

/// The bytes of the attachment called `name`.
pub fn attachment_data(doc: &Document, name: &str) -> Result<Vec<u8>> {
    catalog_names(doc, b"EmbeddedFiles")
        .into_iter()
        .find(|(k, _)| decode_text_string(k) == name)
        .and_then(|(_, v)| file_stream(doc, &v).map(stream_data))
        .or_else(|| file_comments(doc).into_iter().find(|c| c.2 == name).and_then(|c| file_stream(doc, &c.3).map(stream_data)))
        .ok_or_else(|| GlyphbindError::InvalidArgument(format!("No attachment named {name}")))
}

/// Rewrites /EmbeddedFiles as one flat, sorted name tree.
fn write_embedded(doc: &mut Document, mut entries: Vec<(Vec<u8>, Object)>) -> Result<()> {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let flat: Vec<Object> = entries
        .into_iter()
        .flat_map(|(k, v)| [Object::String(k, lopdf::StringFormat::Literal), v])
        .collect();
    let mut names = match doc.catalog()?.get(b"Names").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    names.set("EmbeddedFiles", Object::Dictionary(Dictionary::from_iter(vec![("Names", Object::Array(flat))])));
    doc.catalog_mut()?.set("Names", Object::Dictionary(names));
    Ok(())
}

/// An embedded-file specification holding `data` as `name`.
pub(crate) fn embed_file(doc: &mut Document, name: &str, data: Vec<u8>) -> ObjectId {
    let size = data.len() as i64;
    let mut stream = Stream::new(
        Dictionary::from_iter(vec![
            ("Type", Object::Name(b"EmbeddedFile".to_vec())),
            ("Params", Object::Dictionary(Dictionary::from_iter(vec![("Size", Object::Integer(size))]))),
        ]),
        data,
    );
    let _ = stream.compress();
    let file = doc.add_object(stream);
    doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Filespec".to_vec())),
        ("F", encode_text_string(name)),
        ("UF", encode_text_string(name)),
        ("EF", Object::Dictionary(Dictionary::from_iter(vec![("F", Object::Reference(file)), ("UF", Object::Reference(file))]))),
    ]))
}

/// Embeds `data` as an attachment called `name` (replacing one of the same name).
pub fn add_attachment(doc: &mut Document, name: &str, data: Vec<u8>) -> Result<()> {
    let spec = embed_file(doc, name, data);
    let key = match encode_text_string(name) {
        Object::String(k, _) => k,
        _ => unreachable!(),
    };
    let mut entries: Vec<_> = catalog_names(doc, b"EmbeddedFiles").into_iter().filter(|(k, _)| decode_text_string(k) != name).collect();
    entries.push((key, Object::Reference(spec)));
    write_embedded(doc, entries)
}

pub fn remove_attachment(doc: &mut Document, name: &str) -> Result<()> {
    let entries: Vec<_> = catalog_names(doc, b"EmbeddedFiles").into_iter().filter(|(k, _)| decode_text_string(k) != name).collect();
    write_embedded(doc, entries)?;
    // Files attached as comments go with their comment.
    for (_, id, n, _) in file_comments(doc) {
        if n == name {
            let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
            for pid in pages {
                if let Ok(Object::Array(list)) = doc.get_dictionary(pid).and_then(|d| d.get(b"Annots")).map(|o| deref(doc, o).clone()) {
                    let keep: Vec<Object> = list.into_iter().filter(|o| o.as_reference().ok() != Some(id)).collect();
                    doc.get_dictionary_mut(pid)?.set("Annots", Object::Array(keep));
                }
            }
        }
    }
    doc.prune_objects();
    Ok(())
}

/// Numbering style of a page-label range (ISO 32000-1 §12.4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelStyle {
    Decimal,
    RomanUpper,
    RomanLower,
    LettersUpper,
    LettersLower,
    /// Prefix only, no number.
    None,
}

impl LabelStyle {
    pub const ALL: [LabelStyle; 6] =
        [LabelStyle::Decimal, LabelStyle::RomanLower, LabelStyle::RomanUpper, LabelStyle::LettersLower, LabelStyle::LettersUpper, LabelStyle::None];

    pub fn label(self) -> &'static str {
        match self {
            LabelStyle::Decimal => "1, 2, 3",
            LabelStyle::RomanUpper => "I, II, III",
            LabelStyle::RomanLower => "i, ii, iii",
            LabelStyle::LettersUpper => "A, B, C",
            LabelStyle::LettersLower => "a, b, c",
            LabelStyle::None => "prefix only",
        }
    }

    fn code(self) -> Option<&'static [u8]> {
        match self {
            LabelStyle::Decimal => Some(b"D"),
            LabelStyle::RomanUpper => Some(b"R"),
            LabelStyle::RomanLower => Some(b"r"),
            LabelStyle::LettersUpper => Some(b"A"),
            LabelStyle::LettersLower => Some(b"a"),
            LabelStyle::None => None,
        }
    }
}

/// One page-label range: from `first_page` (1-based) on, until the next range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelRange {
    pub first_page: u32,
    pub style: LabelStyle,
    pub prefix: String,
    pub start: u32,
}

fn roman(mut n: u32) -> String {
    let table = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    let mut s = String::new();
    for (v, r) in table {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

fn letters(n: u32) -> String {
    // a..z, then aa..zz, aaa.. (the PDF convention).
    let n = n.max(1) - 1;
    let ch = (b'a' + (n % 26) as u8) as char;
    ch.to_string().repeat((n / 26 + 1) as usize)
}

fn format_label(r: &LabelRange, n: u32) -> String {
    let body = match r.style {
        LabelStyle::Decimal => n.to_string(),
        LabelStyle::RomanLower => roman(n),
        LabelStyle::RomanUpper => roman(n).to_uppercase(),
        LabelStyle::LettersLower => letters(n),
        LabelStyle::LettersUpper => letters(n).to_uppercase(),
        LabelStyle::None => String::new(),
    };
    format!("{}{body}", r.prefix)
}

/// The document's page-label ranges (empty when pages are simply numbered 1, 2, 3…).
pub fn page_label_ranges(doc: &Document) -> Vec<LabelRange> {
    let Some(root) = doc.catalog().ok().and_then(|c| c.get(b"PageLabels").ok()) else { return vec![] };
    // Flatten the number tree.
    let mut nums = Vec::new();
    let mut stack = vec![root.clone()];
    let mut guard = 0;
    while let Some(node) = stack.pop() {
        guard += 1;
        let Ok(d) = deref(doc, &node).as_dict() else { continue };
        if guard > 1000 {
            break;
        }
        if let Ok(Object::Array(a)) = d.get(b"Nums").map(|o| deref(doc, o)) {
            nums.extend(a.chunks(2).filter_map(|p| match p {
                [k, v] => Some((k.as_i64().unwrap_or(0), deref(doc, v).clone())),
                _ => None,
            }));
        }
        if let Ok(Object::Array(k)) = d.get(b"Kids").map(|o| deref(doc, o)) {
            stack.extend(k.iter().cloned());
        }
    }
    nums.sort_by_key(|(k, _)| *k);
    nums.into_iter()
        .map(|(k, v)| {
            let d = v.as_dict().cloned().unwrap_or_default();
            let style = match d.get(b"S").and_then(Object::as_name) {
                Ok(b"D") => LabelStyle::Decimal,
                Ok(b"R") => LabelStyle::RomanUpper,
                Ok(b"r") => LabelStyle::RomanLower,
                Ok(b"A") => LabelStyle::LettersUpper,
                Ok(b"a") => LabelStyle::LettersLower,
                _ => LabelStyle::None,
            };
            let prefix = match d.get(b"P").map(|o| deref(doc, o)) {
                Ok(Object::String(s, _)) => decode_text_string(s),
                _ => String::new(),
            };
            let start = d.get(b"St").and_then(Object::as_i64).unwrap_or(1).max(1) as u32;
            LabelRange { first_page: k as u32 + 1, style, prefix, start }
        })
        .collect()
}

/// The label shown for every page (e.g. "i", "ii", "1", "A-1").
pub fn page_labels(doc: &Document) -> Vec<String> {
    let total = doc.get_pages().len() as u32;
    let ranges = page_label_ranges(doc);
    (1..=total)
        .map(|p| match ranges.iter().rev().find(|r| r.first_page <= p) {
            Some(r) => format_label(r, r.start + p - r.first_page),
            None => p.to_string(),
        })
        .collect()
}

/// Replaces the page labels. An empty list removes them (plain 1, 2, 3…).
pub fn set_page_labels(doc: &mut Document, ranges: &[LabelRange]) -> Result<()> {
    let total = doc.get_pages().len() as u32;
    let mut sorted = ranges.to_vec();
    sorted.sort_by_key(|r| r.first_page);
    sorted.dedup_by_key(|r| r.first_page);
    if sorted.iter().any(|r| r.first_page == 0 || r.first_page > total) {
        return Err(GlyphbindError::InvalidArgument("A label range starts outside the document".into()));
    }
    if sorted.is_empty() {
        doc.catalog_mut()?.remove(b"PageLabels");
        return Ok(());
    }
    if sorted[0].first_page != 1 {
        sorted.insert(0, LabelRange { first_page: 1, style: LabelStyle::Decimal, prefix: String::new(), start: 1 });
    }
    let mut nums = Vec::new();
    for r in sorted {
        let mut d = Dictionary::new();
        if let Some(code) = r.style.code() {
            d.set("S", Object::Name(code.to_vec()));
        }
        if !r.prefix.is_empty() {
            d.set("P", encode_text_string(&r.prefix));
        }
        if r.start != 1 {
            d.set("St", Object::Integer(r.start as i64));
        }
        nums.push(Object::Integer(r.first_page as i64 - 1));
        nums.push(Object::Dictionary(d));
    }
    doc.catalog_mut()?.set("PageLabels", Object::Dictionary(Dictionary::from_iter(vec![("Nums", Object::Array(nums))])));
    Ok(())
}


/// Document-level JavaScript (the /Names /JavaScript tree): (name, code).
pub fn list_javascript(doc: &Document) -> Vec<(String, String)> {
    catalog_names(doc, b"JavaScript")
        .into_iter()
        .map(|(k, v)| {
            let code = deref(doc, &v)
                .as_dict()
                .ok()
                .and_then(|a| a.get(b"JS").ok())
                .map(|js| match deref(doc, js) {
                    Object::String(s, _) => decode_text_string(s),
                    Object::Stream(st) => String::from_utf8_lossy(&stream_data(st)).into_owned(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            (decode_text_string(&k), code)
        })
        .collect()
}

fn write_tree(doc: &mut Document, key: &str, mut entries: Vec<(Vec<u8>, Object)>) -> Result<()> {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let flat: Vec<Object> = entries.into_iter().flat_map(|(k, v)| [Object::String(k, lopdf::StringFormat::Literal), v]).collect();
    let mut names = match doc.catalog()?.get(b"Names").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    if flat.is_empty() {
        names.remove(key.as_bytes());
    } else {
        names.set(key, Object::Dictionary(Dictionary::from_iter(vec![("Names", Object::Array(flat))])));
    }
    doc.catalog_mut()?.set("Names", Object::Dictionary(names));
    Ok(())
}

/// Adds or replaces the document script `name`. An empty `code` removes it.
/// What [`clean_links`] removed.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct LinkReport {
    pub links_removed: usize,
    pub bookmarks_removed: usize,
    pub destinations_removed: usize,
    pub destinations_kept: usize,
}

/// The destination of a link, bookmark or GoTo action, if it has one inside the file.
fn internal_dest(doc: &Document, d: &Dictionary) -> Option<Object> {
    if let Ok(dest) = d.get(b"Dest") {
        return Some(dest.clone());
    }
    let a = deref(doc, d.get(b"A").ok()?).as_dict().ok()?;
    (a.get(b"S").ok()?.as_name().ok()? == b"GoTo").then(|| a.get(b"D").ok().cloned()).flatten()
}

/// Acrobat's Optimizer "Discard … invalid bookmarks / invalid links / unused named
/// destinations": links and childless bookmarks that point nowhere are removed, and
/// named destinations nothing uses are dropped.
pub fn clean_links(doc: &mut Document) -> Result<LinkReport> {
    let pages: HashMap<ObjectId, u32> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let mut report = LinkReport::default();
    let names = DestNames::new();
    let valid = |doc: &Document, dest: &Object| dest_page(doc, dest, &pages, &names, true).is_some();

    // Links.
    for (_, page) in doc.get_pages() {
        let list: Vec<Object> = match doc.get_dictionary(page)?.get(b"Annots").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.clone(),
            _ => continue,
        };
        let kept: Vec<Object> = list
            .iter()
            .filter(|a| {
                let Ok(d) = deref(doc, a).as_dict() else { return true };
                if d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link".as_slice()) {
                    return true;
                }
                internal_dest(doc, d).is_none_or(|dest| valid(doc, &dest))
            })
            .cloned()
            .collect();
        if kept.len() != list.len() {
            report.links_removed += list.len() - kept.len();
            doc.get_dictionary_mut(page)?.set("Annots", Object::Array(kept));
        }
    }

    // Bookmarks: unlink childless ones that point nowhere.
    let mut items = Vec::new();
    if let Some(first) = doc.catalog().ok().and_then(|c| c.get(b"Outlines").ok()).and_then(|o| deref(doc, o).as_dict().ok()).and_then(|o| o.get(b"First").ok()).and_then(|f| f.as_reference().ok()) {
        let mut stack = vec![first];
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Ok(d) = doc.get_dictionary(id) else { continue };
            if let Ok(n) = d.get(b"Next").and_then(Object::as_reference) {
                stack.push(n);
            }
            if let Ok(c) = d.get(b"First").and_then(Object::as_reference) {
                stack.push(c);
            }
            let bad = !d.has(b"First") && internal_dest(doc, d).is_some_and(|dest| !valid(doc, &dest));
            if bad {
                items.push(id);
            }
        }
    }
    for id in items {
        let d = doc.get_dictionary(id)?.clone();
        let (prev, next, parent) = (d.get(b"Prev").and_then(Object::as_reference).ok(), d.get(b"Next").and_then(Object::as_reference).ok(), d.get(b"Parent").and_then(Object::as_reference).ok());
        if let Some(p) = prev {
            let pd = doc.get_dictionary_mut(p)?;
            match next {
                Some(n) => pd.set("Next", Object::Reference(n)),
                None => {
                    pd.remove(b"Next");
                }
            }
        }
        if let Some(n) = next {
            let nd = doc.get_dictionary_mut(n)?;
            match prev {
                Some(p) => nd.set("Prev", Object::Reference(p)),
                None => {
                    nd.remove(b"Prev");
                }
            }
        }
        if let Some(par) = parent {
            let pd = doc.get_dictionary_mut(par)?;
            if pd.get(b"First").and_then(Object::as_reference).ok() == Some(id) {
                match next {
                    Some(n) => pd.set("First", Object::Reference(n)),
                    None => {
                        pd.remove(b"First");
                    }
                }
            }
            if pd.get(b"Last").and_then(Object::as_reference).ok() == Some(id) {
                match prev {
                    Some(p) => pd.set("Last", Object::Reference(p)),
                    None => {
                        pd.remove(b"Last");
                    }
                }
            }
            if let Ok(c) = pd.get(b"Count").and_then(Object::as_i64) {
                pd.set("Count", Object::Integer(if c > 0 { c - 1 } else { (c + 1).min(0) }));
            }
        }
        doc.objects.remove(&id);
        report.bookmarks_removed += 1;
    }

    // Named destinations nothing points to.
    let entries = catalog_names(doc, b"Dests");
    if !entries.is_empty() {
        let mut used = std::collections::HashSet::new();
        for o in doc.objects.values() {
            let Ok(d) = o.as_dict() else { continue };
            if let Some(Object::Name(n) | Object::String(n, _)) = internal_dest(doc, d) {
                used.insert(n);
            }
            // Actions that are not annotations or bookmarks (OpenAction, page actions…).
            if d.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo".as_slice()) {
                if let Ok(Object::Name(n) | Object::String(n, _)) = d.get(b"D") {
                    used.insert(n.clone());
                }
            }
        }
        let kept: Vec<(Vec<u8>, Object)> = entries.iter().filter(|(k, _)| used.contains(k)).cloned().collect();
        report.destinations_removed = entries.len() - kept.len();
        report.destinations_kept = kept.len();
        if report.destinations_removed > 0 {
            write_tree(doc, "Dests", kept)?;
        }
    }
    Ok(report)
}

pub fn set_javascript(doc: &mut Document, name: &str, code: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(GlyphbindError::InvalidArgument("Give the script a name".into()));
    }
    let mut entries: Vec<_> = catalog_names(doc, b"JavaScript").into_iter().filter(|(k, _)| decode_text_string(k) != name).collect();
    if !code.trim().is_empty() {
        let action = doc.add_object(Dictionary::from_iter(vec![
            ("S", Object::Name(b"JavaScript".to_vec())),
            ("JS", encode_text_string(code)),
        ]));
        let key = match encode_text_string(name) {
            Object::String(k, _) => k,
            _ => unreachable!(),
        };
        entries.push((key, Object::Reference(action)));
    }
    write_tree(doc, "JavaScript", entries)?;
    doc.prune_objects();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_destinations_are_added_listed_and_removed() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        crate::pages::insert_blank_page(&mut doc, 1, 100.0, 100.0).unwrap();
        add_destination(&mut doc, "fig3", 2).unwrap();
        add_destination(&mut doc, "methods", 1).unwrap();
        add_destination(&mut doc, "fig3", 1).unwrap();
        assert_eq!(list_destinations(&doc), [("fig3".to_string(), Some(1)), ("methods".to_string(), Some(1))]);
        remove_destination(&mut doc, "methods").unwrap();
        assert_eq!(list_destinations(&doc).len(), 1);
        assert!(add_destination(&mut doc, " ", 1).is_err());
    }

    #[test]
    fn bookmarks_to_named_destinations_find_their_pages() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        for _ in 0..2 {
            crate::pages::insert_blank_page(&mut doc, 1, 100.0, 100.0).unwrap();
        }
        add_destination(&mut doc, "intro", 1).unwrap();
        add_destination(&mut doc, "results", 3).unwrap();
        for (title, name) in [("Intro", "intro"), ("Results", "results"), ("Gone", "missing")] {
            add_bookmark(&mut doc, title, 2).unwrap();
            let id = doc.objects.iter().find(|(_, o)| o.as_dict().ok().and_then(|d| d.get(b"Title").ok()).and_then(|t| t.as_str().ok()) == Some(title.as_bytes())).map(|(id, _)| *id).unwrap();
            doc.get_dictionary_mut(id).unwrap().set("Dest", Object::string_literal(name));
        }
        let pages: Vec<_> = list_bookmarks(&doc).into_iter().map(|b| (b.title, b.page)).collect();
        assert_eq!(pages, [("Intro".to_string(), Some(1)), ("Results".to_string(), Some(3)), ("Gone".to_string(), None)]);
    }

    #[test]
    fn invalid_links_bookmarks_and_unused_destinations_go() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        crate::pages::insert_blank_page(&mut doc, 1, 200.0, 200.0).unwrap();
        add_bookmark(&mut doc, "Good", 2).unwrap();
        add_bookmark(&mut doc, "Broken", 2).unwrap();
        let page1 = doc.get_pages()[&1];
        let ghost = doc.add_object(Dictionary::new()); // not a page
        // Make the second bookmark point at a missing page.
        let broken = doc.objects.iter().find(|(_, o)| o.as_dict().ok().and_then(|d| d.get(b"Title").ok()).and_then(|t| t.as_str().ok()) == Some(b"Broken".as_slice())).map(|(id, _)| *id).unwrap();
        let d = doc.get_dictionary_mut(broken).unwrap();
        d.remove(b"A");
        d.set("Dest", Object::Array(vec![Object::Reference(ghost), Object::Name(b"Fit".to_vec())]));
        // Links: one to a missing named destination, one to page 2.
        let good_dest = Object::Array(vec![Object::Reference(doc.get_pages()[&2]), Object::Name(b"Fit".to_vec())]);
        let l1 = doc.add_object(lopdf::dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "Dest" => Object::string_literal("nowhere") });
        let l2 = doc.add_object(lopdf::dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "Dest" => Object::string_literal("used") });
        doc.get_dictionary_mut(page1).unwrap().set("Annots", Object::Array(vec![Object::Reference(l1), Object::Reference(l2)]));
        write_tree(&mut doc, "Dests", vec![(b"used".to_vec(), good_dest.clone()), (b"spare".to_vec(), good_dest)]).unwrap();
        let r = clean_links(&mut doc).unwrap();
        assert_eq!((r.links_removed, r.bookmarks_removed, r.destinations_removed, r.destinations_kept), (1, 1, 1, 1), "{r:?}");
        let titles: Vec<String> = list_bookmarks(&doc).into_iter().map(|b| b.title).collect();
        assert_eq!(titles, ["Good"]);
        crate::save_bytes(&mut doc, true).unwrap();
    }

    #[test]
    fn page_labels_round_trip() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        for _ in 0..5 {
            crate::pages::insert_blank_page(&mut doc, 0, 100.0, 100.0).unwrap();
        }
        assert_eq!(page_labels(&doc), ["1", "2", "3", "4", "5", "6"]);
        set_page_labels(
            &mut doc,
            &[
                LabelRange { first_page: 1, style: LabelStyle::RomanLower, prefix: String::new(), start: 1 },
                LabelRange { first_page: 4, style: LabelStyle::Decimal, prefix: "S-".into(), start: 1 },
                LabelRange { first_page: 6, style: LabelStyle::LettersUpper, prefix: String::new(), start: 27 },
            ],
        )
        .unwrap();
        assert_eq!(page_labels(&doc), ["i", "ii", "iii", "S-1", "S-2", "AA"]);
        assert_eq!(page_label_ranges(&doc).len(), 3);
        set_page_labels(&mut doc, &[]).unwrap();
        assert_eq!(page_labels(&doc)[0], "1");
        assert_eq!(roman(1994), "mcmxciv");
    }
}

#[cfg(test)]
mod breadcrumb_tests {
    use super::*;

    fn b(title: &str, level: usize, page: u32) -> BookmarkEntry {
        BookmarkEntry { title: title.into(), level, page: Some(page) }
    }

    #[test]
    fn sections_containing_a_page() {
        let list = vec![b("1 Introduction", 0, 1), b("2 Methods", 0, 3), b("2.1 Raman", 1, 3), b("2.2 EBSD", 1, 6), b("2.2.1 Maps", 2, 7), b("3 Results", 0, 10), b("3.1 Shock", 1, 12)];
        let t = |p| breadcrumb(&list, p).into_iter().map(|e| e.title).collect::<Vec<_>>();
        assert_eq!(t(2), ["1 Introduction"]);
        assert_eq!(t(4), ["2 Methods", "2.1 Raman"]);
        assert_eq!(t(8), ["2 Methods", "2.2 EBSD", "2.2.1 Maps"]);
        assert_eq!(t(11), ["3 Results"]);
        assert_eq!(t(14), ["3 Results", "3.1 Shock"]);
        assert!(breadcrumb(&[], 3).is_empty());
        assert!(breadcrumb(&[b("Appendix", 0, 9)], 3).is_empty());
    }
}
