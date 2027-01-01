use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{inherited_attr, page_rotation};
use crate::stamp::{page_frame, stamp_pages, Anchor, TextStyle};

/// Rotates a 1-based page by `delta_degrees` (normalized to 0, 90, 180, 270).
pub fn rotate_page(doc: &mut Document, page_number: u32, delta_degrees: i64) -> Result<i64> {
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    let page_id = *pages
        .get(&page_number)
        .ok_or(GlyphbindError::InvalidPage { page: page_number, total })?;

    let current = page_rotation(doc, page_id); // may be inherited from /Pages
    let updated = (current + delta_degrees).rem_euclid(360);
    doc.get_dictionary_mut(page_id)?
        .set("Rotate", Object::Integer(updated));
    Ok(updated)
}

/// Deletes a list of 1-based page numbers from the document.
pub fn delete_pages(doc: &mut Document, page_numbers: &[u32]) -> Result<()> {
    let total = doc.get_pages().len() as u32;
    if page_numbers.is_empty() {
        return Ok(());
    }
    let mut unique = page_numbers.to_vec();
    unique.sort_unstable();
    unique.dedup();
    for &p in &unique {
        if p == 0 || p > total {
            return Err(GlyphbindError::InvalidPage { page: p, total });
        }
    }
    if unique.len() as u32 >= total {
        return Err(GlyphbindError::InvalidArgument(
            "Cannot delete all pages from a PDF document".into(),
        ));
    }
    crate::carry::drop_pages(doc, &unique)?;
    doc.prune_objects();
    Ok(())
}

/// Rotates several 1-based pages by the same amount.
pub fn rotate_pages(doc: &mut Document, page_numbers: &[u32], delta_degrees: i64) -> Result<()> {
    for &p in page_numbers {
        rotate_page(doc, p, delta_degrees)?;
    }
    Ok(())
}

/// Parses a page-range string such as `"1-3, 5, 8-"` into sorted, unique page
/// numbers within `1..=total`. An empty string means every page.
pub fn parse_page_ranges(spec: &str, total: u32) -> Result<Vec<u32>> {
    let bad = || GlyphbindError::InvalidArgument(format!("Invalid page range \"{spec}\" (pages 1-{total})"));
    let mut out = Vec::new();
    if spec.trim().is_empty() {
        return Ok((1..=total).collect());
    }
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim(), b.trim()),
            None => (part, part),
        };
        let a: u32 = if a.is_empty() { 1 } else { a.parse().map_err(|_| bad())? };
        let b: u32 = if b.is_empty() { total } else { b.parse().map_err(|_| bad())? };
        if a == 0 || b < a || b > total {
            return Err(bad());
        }
        out.extend(a..=b);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// Copies a new document containing only `page_numbers` (in document order).
pub fn extract_pages(doc: &Document, page_numbers: &[u32]) -> Result<Document> {
    let total = doc.get_pages().len() as u32;
    if page_numbers.is_empty() {
        return Err(GlyphbindError::InvalidArgument("No pages selected".into()));
    }
    for &p in page_numbers {
        if p == 0 || p > total {
            return Err(GlyphbindError::InvalidPage { page: p, total });
        }
    }
    let mut cloned = doc.clone();
    let to_delete: Vec<u32> = (1..=total).filter(|p| !page_numbers.contains(p)).collect();
    if !to_delete.is_empty() {
        crate::carry::drop_pages(&mut cloned, &to_delete)?;
        cloned.prune_objects();
        // Close the gaps left by removed objects, so the file's object count is right.
        cloned.renumber_objects();
    }
    Ok(cloned)
}

/// Extracts a 1-based inclusive page range `[start..=end]` into a brand-new Document.
pub fn extract_page_range(doc: &Document, start: u32, end: u32) -> Result<Document> {
    let total = doc.get_pages().len() as u32;
    if start == 0 || end < start || end > total {
        return Err(GlyphbindError::InvalidArgument(format!(
            "Invalid page range {start}..={end} for a {total}-page document"
        )));
    }
    extract_pages(doc, &(start..=end).collect::<Vec<_>>())
}

/// Splits into consecutive chunks of `every` pages.
pub fn split_document(doc: &Document, every: u32) -> Result<Vec<Document>> {
    let total = doc.get_pages().len() as u32;
    if every == 0 {
        return Err(GlyphbindError::InvalidArgument("Pages per file must be at least 1".into()));
    }
    (1..=total)
        .step_by(every as usize)
        .map(|start| extract_page_range(doc, start, (start + every - 1).min(total)))
        .collect()
}

/// How Acrobat's Split divides a document.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SplitBy {
    /// Every n pages.
    Pages(u32),
    /// Files of at most this many bytes (a single larger page still gets its own file).
    Size(u64),
    /// One file per top-level bookmark; pages before the first one form their own file.
    Bookmarks,
}

/// Splits the document; each part comes with a name suffix ("part001", or the bookmark title).
pub fn split_by(doc: &Document, by: SplitBy) -> Result<Vec<(String, Document)>> {
    let total = doc.get_pages().len() as u32;
    let ranges: Vec<(String, u32, u32)> = match by {
        SplitBy::Pages(n) => return Ok(split_document(doc, n)?.into_iter().enumerate().map(|(i, d)| (format!("part{:03}", i + 1), d)).collect()),
        SplitBy::Size(max) => {
            if max < 1024 {
                return Err(GlyphbindError::InvalidArgument("The size limit is too small".into()));
            }
            // ponytail: a page's cost is its own saved size, so shared fonts count on every page
            // and parts come out smaller than the limit, never larger.
            let mut out = Vec::new();
            let (mut start, mut used) = (1, 0u64);
            for p in 1..=total {
                let mut bytes = Vec::new();
                extract_pages(doc, &[p])?.save_to(&mut bytes)?;
                let cost = bytes.len() as u64;
                if p > start && used + cost > max {
                    out.push((start, p - 1));
                    (start, used) = (p, 0);
                }
                used += cost;
            }
            out.push((start, total));
            out.into_iter().enumerate().map(|(i, (a, b))| (format!("part{:03}", i + 1), a, b)).collect()
        }
        SplitBy::Bookmarks => {
            let mut marks: Vec<(String, u32)> = crate::outline::list_bookmarks(doc).into_iter().filter(|b| b.level == 0).filter_map(|b| Some((b.title, b.page?))).collect();
            marks.sort_by_key(|m| m.1);
            marks.dedup_by_key(|m| m.1);
            if marks.is_empty() {
                return Err(GlyphbindError::InvalidArgument("The document has no top-level bookmarks to split at".into()));
            }
            let mut out = Vec::new();
            if marks[0].1 > 1 {
                out.push(("front".to_string(), 1, marks[0].1 - 1));
            }
            for (i, (title, p)) in marks.iter().enumerate() {
                let end = marks.get(i + 1).map(|m| m.1 - 1).unwrap_or(total);
                let clean: String = title.chars().map(|c| if c.is_alphanumeric() || " -_.,()".contains(c) { c } else { '_' }).collect();
                let clean: String = clean.trim().chars().take(60).collect();
                out.push((format!("{:02} {}", i + 1, if clean.is_empty() { "section" } else { &clean }), *p, end));
            }
            out
        }
    };
    ranges.into_iter().map(|(name, a, b)| Ok((name, extract_page_range(doc, a, b)?))).collect()
}

/// Page attributes a /Page may inherit from its /Pages ancestors (ISO 32000-1, Table 30).
const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// A copy of the page dictionary with every inherited attribute made explicit.
fn flattened_page(doc: &Document, page_id: ObjectId) -> Result<Dictionary> {
    let mut dict = doc.get_dictionary(page_id)?.clone();
    for key in INHERITABLE {
        if !dict.has(key) {
            if let Some(value) = inherited_attr(doc, page_id, key) {
                dict.set(key, value.clone());
            }
        }
    }
    Ok(dict)
}

/// Replaces the page tree with one flat /Pages node listing `order`. Pages not in
/// `order`, and the old tree nodes, become unreferenced and are pruned. Page labels go with
/// their pages; a new page after 60 is 60a.
pub(crate) fn rebuild_page_tree(doc: &mut Document, order: &[ObjectId]) -> Result<()> {
    if order.is_empty() {
        return Err(GlyphbindError::InvalidArgument("A PDF needs at least one page".into()));
    }
    let labels = crate::carry::numbers(doc).map(|l| {
        let old: std::collections::HashMap<ObjectId, usize> = page_ids(doc).into_iter().enumerate().map(|(i, id)| (id, i)).collect();
        let mut at = 0;
        order
            .iter()
            .map(|id| match old.get(id) {
                Some(i) => {
                    at = i + 1;
                    l[*i].clone()
                }
                None => crate::carry::between(doc, at),
            })
            .collect::<Vec<_>>()
    });
    let dicts = order
        .iter()
        .map(|id| flattened_page(doc, *id))
        .collect::<Result<Vec<_>>>()?;
    let pages_id = doc.new_object_id();
    for (id, mut dict) in order.iter().zip(dicts) {
        dict.set("Parent", pages_id);
        doc.objects.insert(*id, Object::Dictionary(dict));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(order.iter().map(|id| Object::Reference(*id)).collect())),
            ("Count", Object::Integer(order.len() as i64)),
        ])),
    );
    doc.catalog_mut()?.set("Pages", pages_id);
    if let Some(l) = labels {
        crate::carry::set_numbers(doc, &l)?;
    }
    doc.prune_objects();
    Ok(())
}

fn page_ids(doc: &Document) -> Vec<ObjectId> {
    doc.get_pages().into_values().collect()
}

/// Moves `page_numbers` (kept in their relative order) so they sit just before
/// page `before` (1-based, in the current numbering); `before = total + 1` moves
/// them to the end. Returns the new number of the first moved page.
pub fn move_pages(doc: &mut Document, page_numbers: &[u32], before: u32) -> Result<u32> {
    let ids = page_ids(doc);
    let total = ids.len() as u32;
    let mut moving: Vec<u32> = page_numbers.to_vec();
    moving.sort_unstable();
    moving.dedup();
    if moving.is_empty() || moving.iter().any(|&p| p == 0 || p > total) || before == 0 || before > total + 1 {
        return Err(GlyphbindError::InvalidArgument("Invalid page move".into()));
    }
    let insert_at = (1..before).filter(|p| !moving.contains(p)).count();
    let mut order: Vec<ObjectId> =
        (1..=total).filter(|p| !moving.contains(p)).map(|p| ids[p as usize - 1]).collect();
    let moved: Vec<ObjectId> = moving.iter().map(|&p| ids[p as usize - 1]).collect();
    order.splice(insert_at..insert_at, moved);
    rebuild_page_tree(doc, &order)?;
    Ok(insert_at as u32 + 1)
}

/// A new document with one empty `width` × `height` pt page.
pub fn blank_document(width: f64, height: f64) -> Document {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let content = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
    let page = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Page".to_vec())),
        ("Parent", Object::Reference(pages_id)),
        ("MediaBox", Object::Array(vec![0.into(), 0.into(), Object::Real(width as f32), Object::Real(height as f32)])),
        ("Resources", Object::Dictionary(Dictionary::new())),
        ("Contents", Object::Reference(content)),
    ]));
    doc.objects.insert(
        pages_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(vec![Object::Reference(page)])),
            ("Count", Object::Integer(1)),
        ])),
    );
    let catalog = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", Object::Reference(pages_id)),
    ]));
    doc.trailer.set("Root", catalog);
    doc
}

/// Inserts an empty page of `width` × `height` pt after page `after` (0 = at the start).
pub fn insert_blank_page(doc: &mut Document, after: u32, width: f64, height: f64) -> Result<()> {
    let mut order = page_ids(doc);
    if after as usize > order.len() {
        return Err(GlyphbindError::InvalidPage { page: after, total: order.len() as u32 });
    }
    let content = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
    let placeholder = doc.new_object_id();
    let page = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Page".to_vec())),
        ("Parent", Object::Reference(placeholder)),
        ("MediaBox", Object::Array(vec![0.into(), 0.into(), Object::Real(width as f32), Object::Real(height as f32)])),
        ("Resources", Object::Dictionary(Dictionary::new())),
        ("Contents", Object::Reference(content)),
    ]));
    order.insert(after as usize, page);
    rebuild_page_tree(doc, &order)
}

/// Inserts every page of `other` after page `after` (0 = at the start).
/// Their links, form fields, layers and page labels come along; `other`'s bookmarks and
/// attachments do not. Returns the number of pages inserted.
pub fn insert_document(doc: &mut Document, other: Document, after: u32) -> Result<usize> {
    insert(doc, other, after, None)
}

fn insert(doc: &mut Document, mut other: Document, after: u32, bookmarks: Option<&str>) -> Result<usize> {
    let mut order = page_ids(doc);
    if after as usize > order.len() {
        return Err(GlyphbindError::InvalidPage { page: after, total: order.len() as u32 });
    }
    crate::outline::free_names(&mut other, doc);
    other.renumber_objects_with(doc.max_id + 1);
    let marks = other.catalog().ok().and_then(|c| c.get(b"Outlines").ok()).and_then(|o| crate::inspect::deref(&other, o).as_dict().ok()).cloned().unwrap_or_default();
    let labels = match (crate::carry::numbers(doc), crate::carry::numbers(&other)) {
        (None, None) => None,
        (a, b) => {
            let mut l = a.unwrap_or_else(|| crate::carry::counted(order.len()));
            l.splice(after as usize..after as usize, b.unwrap_or_else(|| crate::carry::counted(other.get_pages().len())));
            Some(l)
        }
    };
    let bag = crate::carry::pack(&mut other, doc, bookmarks.is_some());
    let mut incoming = Vec::new();
    for page_id in page_ids(&other) {
        incoming.push((page_id, flattened_page(&other, page_id)?));
    }
    for (id, object) in std::mem::take(&mut other.objects) {
        match object.type_name().unwrap_or(b"") {
            b"Catalog" | b"Pages" | b"Page" => {} // (what nothing refers to is pruned below)
            _ => {
                doc.objects.insert(id, object);
            }
        }
    }
    let count = incoming.len();
    let new_ids: Vec<ObjectId> = incoming.iter().map(|(id, _)| *id).collect();
    let first_page = new_ids.first().copied();
    for (id, dict) in incoming {
        doc.objects.insert(id, Object::Dictionary(dict));
    }
    doc.max_id = doc.max_id.max(other.max_id);
    order.splice(after as usize..after as usize, new_ids);
    if let (Some(name), Some(page)) = (bookmarks, first_page) {
        crate::outline::append_bookmarks(doc, &marks, name, page)?;
        crate::carry::add_files(doc, &bag)?;
        crate::carry::add_tags(doc, &bag)?;
    }
    crate::carry::add_fields(doc, &bag)?;
    rebuild_page_tree(doc, &order)?;
    crate::carry::add_layers(doc, &bag)?;
    if let Some(l) = labels {
        crate::carry::set_numbers(doc, &l)?;
    }
    Ok(count)
}

/// Replaces pages `start..=end` with all pages of `other`.
pub fn replace_pages(doc: &mut Document, start: u32, end: u32, other: Document) -> Result<usize> {
    let total = doc.get_pages().len() as u32;
    if start == 0 || end < start || end > total {
        return Err(GlyphbindError::InvalidArgument(format!("Invalid page range {start}-{end}")));
    }
    let labels = crate::carry::numbers(doc);
    let n = insert_document(doc, other, end)?;
    delete_pages(doc, &(start..=end).collect::<Vec<u32>>())?;
    // As many as before: they stand for the old ones, also in number.
    if let Some(l) = labels.filter(|_| n as u32 == end - start + 1) {
        crate::carry::set_numbers(doc, &l)?;
    }
    Ok(n)
}

/// Merges multiple PDF files in order into a single Document.
///
/// Every page is re-parented under one flat /Pages root, so attributes it used to
/// inherit from its original tree are copied onto the page first. The first
/// input's catalog (forms, names) is kept; every input keeps its links, page labels and
/// bookmarks, the latter under one with the file's name.
pub fn merge_documents<P: AsRef<Path>>(inputs: &[P]) -> Result<Document> {
    let names: Vec<String> = inputs.iter().map(|p| p.as_ref().file_stem().unwrap_or_default().to_string_lossy().into_owned()).collect();
    merge_named(inputs, &names)
}

/// As [`merge_documents`], with the name of each file's bookmark.
pub(crate) fn merge_named<P: AsRef<Path>>(inputs: &[P], names: &[String]) -> Result<Document> {
    use crate::outline::append_bookmarks;
    if inputs.len() < 2 {
        return Err(GlyphbindError::InsufficientInputs { min: 2 });
    }
    let mut merged = Document::load(inputs[0].as_ref())?;
    let outlines = |d: &Document| d.catalog().ok().and_then(|c| c.get(b"Outlines").ok()).and_then(|o| crate::inspect::deref(d, o).as_dict().ok()).cloned().unwrap_or_default();
    if let (own, Some(page)) = (outlines(&merged), page_ids(&merged).first().copied()) {
        merged.catalog_mut()?.remove(b"Outlines");
        append_bookmarks(&mut merged, &own, &names[0], page)?;
    }
    for (path, name) in inputs[1..].iter().zip(&names[1..]) {
        let other = Document::load(path.as_ref())?;
        let at = merged.get_pages().len() as u32;
        insert(&mut merged, other, at, Some(name))?;
    }
    share_equal_parts(&mut merged);
    merged.renumber_objects();
    merged.compress();
    Ok(merged)
}

/// Fonts and pictures that are there more than once (a paper put together again from its pages brings
/// each as often as it has pages) become one that all pages use. Returns how many copies went.
pub(crate) fn share_equal_parts(doc: &mut Document) -> usize {
    use std::collections::{HashMap, HashSet};
    use std::hash::{Hash, Hasher};
    // The fonts and pictures with all they are made of; nothing that belongs to a page or the tags.
    let is = |o: &Object| match o {
        Object::Dictionary(d) => d.get(b"Type").and_then(Object::as_name).is_ok_and(|t| t == b"Font"),
        Object::Stream(s) => s.dict.get(b"Subtype").and_then(Object::as_name).is_ok_and(|t| t == b"Image"),
        _ => false,
    };
    fn refs(o: &Object, out: &mut Vec<ObjectId>) {
        match o {
            Object::Reference(id) => out.push(*id),
            Object::Array(a) => a.iter().for_each(|o| refs(o, out)),
            Object::Dictionary(d) => d.iter().for_each(|(_, o)| refs(o, out)),
            Object::Stream(s) => s.dict.iter().for_each(|(_, o)| refs(o, out)),
            _ => {}
        }
    }
    let mut todo: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| is(o)).map(|(id, _)| *id).collect();
    let mut parts: HashSet<ObjectId> = HashSet::new();
    while let Some(id) = todo.pop() {
        let Ok(o) = doc.get_object(id) else { continue };
        let dict = o.as_dict().or_else(|_| o.as_stream().map(|s| &s.dict)).ok();
        let other = |d: &Dictionary| d.has(b"StructParent") || d.has(b"StructParents") || d.has(b"Parent") || d.get(b"Type").and_then(Object::as_name).is_ok_and(|t| matches!(t, b"Page" | b"Pages" | b"Annot" | b"StructElem" | b"OCG" | b"OCMD" | b"Catalog"));
        if !dict.is_some_and(other) && parts.insert(id) {
            refs(o, &mut todo);
        }
    }
    let mut gone = 0;
    // From the inside out: with one font file the descriptors are equal, then the fonts.
    for _ in 0..8 {
        let mut first: HashMap<u64, ObjectId> = HashMap::new();
        let mut same: HashMap<ObjectId, ObjectId> = HashMap::new();
        for (id, o) in doc.objects.iter().filter(|(id, _)| parts.contains(id)) {
            let mut h = std::hash::DefaultHasher::new();
            match o {
                Object::Stream(s) => (format!("{:?}", s.dict), &s.content).hash(&mut h),
                o => format!("{o:?}").hash(&mut h),
            }
            match first.entry(h.finish()) {
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(*id);
                }
                std::collections::hash_map::Entry::Occupied(e) if doc.objects.get(e.get()) == Some(o) => {
                    same.insert(*id, *e.get());
                }
                _ => {}
            }
        }
        if same.is_empty() {
            break;
        }
        doc.traverse_objects(|o| {
            if let Object::Reference(id) = o {
                *id = same.get(id).copied().unwrap_or(*id);
            }
        });
        gone += same.len();
        for id in same.keys() {
            doc.objects.remove(id);
        }
    }
    gone
}

/// Trims each page's visible area by margins (pt) given in its *displayed*
/// orientation: `[left, bottom, right, top]`. Sets /CropBox.
pub fn crop_pages(doc: &mut Document, page_numbers: &[u32], margins: [f64; 4]) -> Result<usize> {
    let all = doc.get_pages();
    let total = all.len() as u32;
    let targets: Vec<u32> = if page_numbers.is_empty() { (1..=total).collect() } else { page_numbers.to_vec() };
    let [l, b, r, t] = margins;
    for p in &targets {
        let page_id = *all.get(p).ok_or(GlyphbindError::InvalidPage { page: *p, total })?;
        let (_, m, w, h) = page_frame(doc, page_id);
        if l + r >= w || b + t >= h {
            return Err(GlyphbindError::InvalidArgument(format!("Margins leave nothing of page {p}")));
        }
        let map = |u: f64, v: f64| (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
        let (ax, ay) = map(l, b);
        let (bx, by) = map(w - r, h - t);
        let cropbox = vec![ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)];
        doc.get_dictionary_mut(page_id)?
            .set("CropBox", Object::Array(cropbox.into_iter().map(|v| Object::Real(v as f32)).collect()));
    }
    Ok(targets.len())
}

/// Stamps sequential Bates numbers (e.g., `EXH-000001`) at the bottom-right of every
/// page's visible area (CropBox, else MediaBox), upright in the page's displayed orientation.
pub fn apply_bates_numbering(
    doc: &mut Document,
    prefix: &str,
    start_number: u64,
    zero_pad: usize,
) -> Result<usize> {
    stamp_pages(doc, &[], Anchor::BottomRight, &TextStyle::default(), |page, _| {
        format!("{}{:0width$}", prefix, start_number + page as u64 - 1, width = zero_pad)
    })
}

/// How the file opens in a PDF viewer (Document Properties → Initial View).
#[derive(Debug, Clone, PartialEq)]
pub struct InitialView {
    /// /PageLayout, one of LAYOUTS ("" = viewer default).
    pub layout: String,
    /// /PageMode, one of MODES ("" = viewer default; UseOutlines shows the bookmarks panel).
    pub mode: String,
    /// Page to open at (1-based).
    pub page: u32,
    /// "" = viewer default, "Fit", "FitH" (fit width), or a percentage such as "100".
    pub zoom: String,
    pub display_title: bool,
    pub hide_toolbar: bool,
    pub hide_menubar: bool,
    pub hide_window_ui: bool,
    pub fit_window: bool,
    pub center_window: bool,
}

pub const LAYOUTS: [&str; 7] = ["", "SinglePage", "OneColumn", "TwoColumnLeft", "TwoColumnRight", "TwoPageLeft", "TwoPageRight"];
pub const MODES: [&str; 6] = ["", "UseNone", "UseOutlines", "UseThumbs", "UseAttachments", "FullScreen"];

fn catalog_id(doc: &Document) -> Result<ObjectId> {
    doc.trailer.get(b"Root").and_then(Object::as_reference).map_err(|_| GlyphbindError::InvalidArgument("The file has no catalog".into()))
}

fn number(o: &Object) -> Option<f64> {
    o.as_float().map(f64::from).or_else(|_| o.as_i64().map(|i| i as f64)).ok()
}

/// The current initial-view settings.
pub fn initial_view(doc: &Document) -> InitialView {
    let cat = catalog_id(doc).ok().and_then(|id| doc.get_dictionary(id).ok());
    let name = |k: &[u8]| cat.and_then(|c| c.get(k).ok()).and_then(|o| o.as_name().ok()).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
    let prefs = cat.and_then(|c| c.get(b"ViewerPreferences").ok()).map(|o| crate::inspect::deref(doc, o)).and_then(|o| o.as_dict().ok());
    let flag = |k: &[u8]| prefs.and_then(|p| p.get(k).ok()).and_then(|o| o.as_bool().ok()).unwrap_or(false);
    let (mut page, mut zoom) = (1, String::new());
    if let Some(Ok(dest)) = cat.and_then(|c| c.get(b"OpenAction").ok()).map(|o| crate::inspect::deref(doc, o).as_array()) {
        let pages = doc.get_pages();
        if let Some(p) = dest.first().and_then(|o| o.as_reference().ok()).and_then(|r| pages.iter().find(|(_, id)| **id == r).map(|(n, _)| *n)) {
            page = p;
        }
        zoom = match dest.get(1).and_then(|o| o.as_name().ok()) {
            Some(b"Fit") => "Fit".into(),
            Some(b"FitH") => "FitH".into(),
            Some(b"XYZ") => dest.get(4).and_then(number).filter(|z| *z > 0.0).map(|z| format!("{}", (z * 100.0).round())).unwrap_or_default(),
            _ => String::new(),
        };
    }
    InitialView {
        layout: name(b"PageLayout"),
        mode: name(b"PageMode"),
        page,
        zoom,
        display_title: flag(b"DisplayDocTitle"),
        hide_toolbar: flag(b"HideToolbar"),
        hide_menubar: flag(b"HideMenubar"),
        hide_window_ui: flag(b"HideWindowUI"),
        fit_window: flag(b"FitWindow"),
        center_window: flag(b"CenterWindow"),
    }
}

/// Stores initial-view settings. An OpenAction that is a script or other action is
/// kept unless a page or zoom is chosen.
pub fn set_initial_view(doc: &mut Document, v: &InitialView) -> Result<()> {
    if !LAYOUTS.contains(&v.layout.as_str()) || !MODES.contains(&v.mode.as_str()) {
        return Err(GlyphbindError::InvalidArgument(format!("Unknown layout or mode: {} / {}", v.layout, v.mode)));
    }
    let pages = doc.get_pages();
    let target = *pages.get(&v.page).ok_or(GlyphbindError::InvalidPage { page: v.page, total: pages.len() as u32 })?;
    let zoom_dest = match v.zoom.trim() {
        "" => None,
        "Fit" => Some(vec![Object::Reference(target), Object::Name(b"Fit".to_vec())]),
        "FitH" => Some(vec![Object::Reference(target), Object::Name(b"FitH".to_vec()), Object::Null]),
        z => {
            let pct: f64 = z.trim_end_matches('%').trim().parse().map_err(|_| GlyphbindError::InvalidArgument(format!("Zoom must be Fit, FitH or a percentage, not {z}")))?;
            if !(1.0..=6400.0).contains(&pct) {
                return Err(GlyphbindError::InvalidArgument("Zoom must be between 1 and 6400 %".into()));
            }
            Some(vec![Object::Reference(target), Object::Name(b"XYZ".to_vec()), Object::Null, Object::Null, Object::Real((pct / 100.0) as f32)])
        }
    };
    let dest = zoom_dest.or_else(|| (v.page != 1).then(|| vec![Object::Reference(target), Object::Name(b"XYZ".to_vec()), Object::Null, Object::Null, Object::Null]));
    let cat_id = catalog_id(doc)?;
    let mut prefs = match doc.get_dictionary(cat_id)?.get(b"ViewerPreferences").map(|o| crate::inspect::deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    for (k, on) in [("DisplayDocTitle", v.display_title), ("HideToolbar", v.hide_toolbar), ("HideMenubar", v.hide_menubar), ("HideWindowUI", v.hide_window_ui), ("FitWindow", v.fit_window), ("CenterWindow", v.center_window)] {
        if on {
            prefs.set(k, Object::Boolean(true));
        } else {
            prefs.remove(k.as_bytes());
        }
    }
    let old_action_is_dest = matches!(doc.get_dictionary(cat_id)?.get(b"OpenAction").map(|o| crate::inspect::deref(doc, o)), Ok(Object::Array(_)));
    let cat = doc.get_dictionary_mut(cat_id)?;
    for (k, val) in [("PageLayout", &v.layout), ("PageMode", &v.mode)] {
        if val.is_empty() {
            cat.remove(k.as_bytes());
        } else {
            cat.set(k, Object::Name(val.as_bytes().to_vec()));
        }
    }
    if prefs.is_empty() {
        cat.remove(b"ViewerPreferences");
    } else {
        cat.set("ViewerPreferences", Object::Dictionary(prefs));
    }
    match dest {
        Some(d) => cat.set("OpenAction", Object::Array(d)),
        None if old_action_is_dest => {
            cat.remove(b"OpenAction");
        }
        None => {}
    }
    Ok(())
}

/// Page transition styles (/Trans /S) and their names; "R" is none.
pub const TRANSITIONS: [(&str, &str); 12] = [
    ("R", "None"),
    ("Fade", "Fade"),
    ("Dissolve", "Dissolve"),
    ("Wipe", "Wipe"),
    ("Push", "Push"),
    ("Cover", "Cover"),
    ("Uncover", "Uncover"),
    ("Split", "Split"),
    ("Box", "Box"),
    ("Blinds", "Blinds"),
    ("Glitter", "Glitter"),
    ("Fly", "Fly"),
];

/// How a page appears in full-screen mode, and when it moves on by itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    /// One of TRANSITIONS' codes.
    pub style: String,
    /// Seconds the effect lasts.
    pub duration: f32,
    /// Where it moves: 0 left to right, 90 bottom to top, 180 right to left, 270 top to bottom.
    pub direction: u16,
    /// Split and Blinds: horizontal (else vertical); Split and Box: inward (else outward).
    pub horizontal: bool,
    pub inward: bool,
    /// Go to the next page after this many seconds.
    pub advance: Option<f32>,
}

impl Default for Transition {
    fn default() -> Self {
        Self { style: "R".into(), duration: 1.0, direction: 0, horizontal: true, inward: true, advance: None }
    }
}

pub fn page_transition(doc: &Document, page: u32) -> Option<Transition> {
    let d = doc.get_dictionary(*doc.get_pages().get(&page)?).ok()?;
    let advance = d.get(b"Dur").ok().and_then(|o| o.as_float().ok()).filter(|v| *v > 0.0);
    let t = d.get(b"Trans").ok().and_then(|o| crate::inspect::deref(doc, o).as_dict().ok());
    if t.is_none() && advance.is_none() {
        return None;
    }
    let name = |k: &[u8]| t.and_then(|t| t.get(k).ok()).and_then(|o| o.as_name().ok()).map(|n| String::from_utf8_lossy(n).into_owned());
    Some(Transition {
        style: name(b"S").unwrap_or_else(|| "R".into()),
        duration: t.and_then(|t| t.get(b"D").ok()).and_then(|o| o.as_float().ok()).unwrap_or(1.0),
        direction: t.and_then(|t| t.get(b"Di").ok()).and_then(|o| o.as_i64().ok()).unwrap_or(0).clamp(0, 359) as u16,
        horizontal: name(b"Dm").is_none_or(|d| d == "H"),
        inward: name(b"M").is_none_or(|m| m == "I"),
        advance,
    })
}

/// Sets (or with `None` removes) the transition of each page in `pages`.
pub fn set_transition(doc: &mut Document, pages: &[u32], t: Option<&Transition>) -> Result<usize> {
    if let Some(t) = t {
        if !TRANSITIONS.iter().any(|(c, _)| *c == t.style) {
            return Err(GlyphbindError::InvalidArgument(format!("Unknown transition {}", t.style)));
        }
    }
    let ids = doc.get_pages();
    let mut n = 0;
    for p in pages {
        let id = *ids.get(p).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No page {p}")))?;
        let d = doc.get_dictionary_mut(id)?;
        d.remove(b"Trans");
        d.remove(b"Dur");
        if let Some(t) = t {
            if t.style != "R" {
                d.set("Trans", Object::Dictionary(Dictionary::from_iter(vec![
                    ("Type", Object::Name(b"Trans".to_vec())),
                    ("S", Object::Name(t.style.as_bytes().to_vec())),
                    ("D", Object::Real(t.duration.max(0.0))),
                    ("Di", Object::Integer(t.direction as i64)),
                    ("Dm", Object::Name(if t.horizontal { b"H".to_vec() } else { b"V".to_vec() })),
                    ("M", Object::Name(if t.inward { b"I".to_vec() } else { b"O".to_vec() })),
                ])));
            }
            if let Some(a) = t.advance.filter(|a| *a > 0.0) {
                d.set("Dur", Object::Real(a));
            }
        }
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod split_tests {
    use super::*;

    #[test]
    fn split_by_bookmarks_and_by_size() {
        let mut doc = blank_document(200.0, 200.0);
        for p in 1..6 {
            insert_blank_page(&mut doc, p, 200.0, 200.0).unwrap();
        }
        for id in page_ids(&doc) {
            doc.get_dictionary_mut(id).unwrap().set("Note", Object::string_literal("x".repeat(2000)));
        }
        // Six pages; chapters at pages 2 and 5.
        crate::outline::add_bookmark(&mut doc, "Chapter 1: Shock", 2).unwrap();
        crate::outline::add_bookmark(&mut doc, "Chapter 2: Raman/XRD", 5).unwrap();
        let parts = split_by(&doc, SplitBy::Bookmarks).unwrap();
        let got: Vec<(String, usize)> = parts.iter().map(|(n, d)| (n.clone(), d.get_pages().len())).collect();
        assert_eq!(got, [("front".to_string(), 1), ("01 Chapter 1_ Shock".to_string(), 3), ("02 Chapter 2_ Raman_XRD".to_string(), 2)]);
        assert!(split_by(&blank_document(100.0, 100.0), SplitBy::Bookmarks).is_err());
        // A limit of about two pages gives three files of two pages.
        let mut one = Vec::new();
        extract_pages(&doc, &[1]).unwrap().save_to(&mut one).unwrap();
        let parts = split_by(&doc, SplitBy::Size(one.len() as u64 * 2 + 500)).unwrap();
        assert_eq!(parts.iter().map(|(_, d)| d.get_pages().len()).collect::<Vec<_>>(), [2, 2, 2]);
        assert_eq!(split_by(&doc, SplitBy::Pages(4)).unwrap().len(), 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspect::{deref, page_box};
    use crate::stamp::display_to_user;

    #[test]
    fn initial_view_round_trips() {
        let mut doc = blank_document(200.0, 200.0);
        insert_blank_page(&mut doc, 1, 200.0, 200.0).unwrap();
        let mut v = initial_view(&doc);
        assert_eq!(v.page, 1);
        assert!(v.zoom.is_empty() && v.layout.is_empty());
        v.layout = "TwoPageRight".into();
        v.mode = "UseOutlines".into();
        v.zoom = "125%".into();
        v.page = 2;
        v.display_title = true;
        set_initial_view(&mut doc, &v).unwrap();
        let back = initial_view(&doc);
        assert_eq!((back.layout.as_str(), back.mode.as_str(), back.zoom.as_str(), back.page, back.display_title), ("TwoPageRight", "UseOutlines", "125", 2, true));
        v.zoom = "big".into();
        assert!(set_initial_view(&mut doc, &v).is_err());
        v.zoom.clear();
        v.layout.clear();
        v.page = 1;
        v.display_title = false;
        set_initial_view(&mut doc, &v).unwrap();
        let cat = doc.get_dictionary(catalog_id(&doc).unwrap()).unwrap();
        assert!(!cat.has(b"OpenAction") && !cat.has(b"PageLayout") && !cat.has(b"ViewerPreferences"));
    }

    /// Two pages whose object ids are out of reading order, with MediaBox and
    /// Resources (Font as an indirect dict) inherited from the /Pages root.
    fn sample_doc(media_box: [i64; 4], rotate: Option<i64>) -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let f1 = doc.add_object(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Font".to_vec())),
            ("Subtype", Object::Name(b"Type1".to_vec())),
            ("BaseFont", Object::Name(b"Courier".to_vec())),
        ]));
        let fonts = doc.add_object(Dictionary::from_iter(vec![("F1", Object::Reference(f1))]));
        let make_page = |doc: &mut Document, text: &str| {
            let c = doc.add_object(Stream::new(
                Dictionary::new(),
                format!("BT /F1 12 Tf 72 700 Td ({text}) Tj ET").into_bytes(),
            ));
            let mut d = Dictionary::from_iter(vec![
                ("Type", Object::Name(b"Page".to_vec())),
                ("Parent", Object::Reference(pages_id)),
                ("Contents", Object::Reference(c)),
            ]);
            if let Some(r) = rotate {
                d.set("Rotate", r);
            }
            doc.add_object(d)
        };
        let second = make_page(&mut doc, "SECOND");
        let first = make_page(&mut doc, "FIRST");
        let mbox: Vec<Object> = media_box.iter().map(|v| Object::Integer(*v)).collect();
        doc.objects.insert(
            pages_id,
            Object::Dictionary(Dictionary::from_iter(vec![
                ("Type", Object::Name(b"Pages".to_vec())),
                ("Kids", Object::Array(vec![first.into(), second.into()])),
                ("Count", Object::Integer(2)),
                ("MediaBox", Object::Array(mbox)),
                (
                    "Resources",
                    Object::Dictionary(Dictionary::from_iter(vec![(
                        "Font",
                        Object::Reference(fonts),
                    )])),
                ),
            ])),
        );
        let catalog = doc.add_object(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Catalog".to_vec())),
            ("Pages", Object::Reference(pages_id)),
        ]));
        doc.trailer.set("Root", catalog);
        doc
    }

    fn page_fonts(doc: &Document, page: ObjectId) -> Vec<Vec<u8>> {
        let Some(Object::Dictionary(res)) = inherited_attr(doc, page, b"Resources") else {
            panic!("page has no resources");
        };
        match deref(doc, res.get(b"Font").unwrap()) {
            Object::Dictionary(f) => f.iter().map(|(k, _)| k.clone()).collect(),
            other => panic!("Font is not a dict: {other:?}"),
        }
    }

    #[test]
    fn bates_keeps_inherited_and_indirect_fonts() {
        let mut doc = sample_doc([0, 0, 612, 792], None);
        assert_eq!(apply_bates_numbering(&mut doc, "EXH-", 7, 4).unwrap(), 2);
        for (n, id) in doc.get_pages() {
            let fonts = page_fonts(&doc, id);
            assert!(fonts.contains(&b"F1".to_vec()), "page {n} lost F1");
            assert!(fonts.contains(&b"F_GB".to_vec()), "page {n} has no stamp font");
            let text = doc.extract_text(&[n]).unwrap();
            assert!(text.contains(&format!("EXH-{:04}", 6 + n)), "page {n}: {text:?}");
        }
        // Original text survives, in reading order.
        assert!(doc.extract_text(&[1]).unwrap().contains("FIRST"));
        assert!(doc.extract_text(&[2]).unwrap().contains("SECOND"));
    }

    #[test]
    fn stamp_lands_inside_visible_box_for_every_rotation() {
        let bbox = [50.0, 100.0, 50.0 + 842.0, 100.0 + 595.0]; // offset A4 landscape
        for rot in [0, 90, 180, 270, -90, 450] {
            let (m, w, _) = display_to_user(bbox, rot);
            // Displayed bottom-right corner, inset by the margin.
            let (u, v) = (w - 24.0, 24.0);
            let (x, y) = (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
            assert!(
                x > bbox[0] && x < bbox[2] && y > bbox[1] && y < bbox[3],
                "rot {rot}: ({x}, {y}) outside box"
            );
            // Near the displayed bottom-right means near the matching user-space corner.
            let corner = match rot.rem_euclid(360) {
                90 => (bbox[2], bbox[3]),
                180 => (bbox[0], bbox[3]),
                270 => (bbox[0], bbox[1]),
                _ => (bbox[2], bbox[1]),
            };
            let dist = ((x - corner.0).powi(2) + (y - corner.1).powi(2)).sqrt();
            assert!(dist < 40.0, "rot {rot}: {dist} pt from expected corner");
        }
    }

    #[test]
    fn equal_fonts_and_pictures_are_kept_once() {
        use lopdf::dictionary;
        let mut doc = Document::with_version("1.5");
        let mut kids = Vec::new();
        for i in 0..3 {
            let file = doc.add_object(Stream::new(dictionary! { "Length1" => 5 }, b"glyfs".to_vec()));
            let descriptor = doc.add_object(dictionary! { "Type" => "FontDescriptor", "FontFile2" => file });
            let font = doc.add_object(dictionary! { "Type" => "Font", "BaseFont" => "Lucida", "FontDescriptor" => descriptor });
            // The third picture is another one, and the words of a page belong to that page alone.
            let picture = doc.add_object(Stream::new(dictionary! { "Subtype" => "Image", "Width" => 2 }, vec![7, if i == 2 { 9 } else { 8 }]));
            let words = doc.add_object(Stream::new(dictionary! {}, b"BT ET".to_vec()));
            kids.push(doc.add_object(dictionary! { "Type" => "Page", "Contents" => words, "Resources" => dictionary! { "Font" => dictionary! { "F" => font }, "XObject" => dictionary! { "I" => picture } } }));
        }
        let pages = doc.add_object(dictionary! { "Type" => "Pages", "Count" => 3, "Kids" => kids.iter().map(|k| (*k).into()).collect::<Vec<Object>>() });
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", root);
        // Two copies each of file, descriptor and font, and one picture.
        assert_eq!(share_equal_parts(&mut doc), 7);
        let of = |i: usize, kind: &[u8], name: &[u8]| doc.get_dictionary(kids[i]).unwrap().get(b"Resources").unwrap().as_dict().unwrap().get(kind).unwrap().as_dict().unwrap().get(name).unwrap().as_reference().unwrap();
        let words = |i: usize| doc.get_dictionary(kids[i]).unwrap().get(b"Contents").unwrap().as_reference().unwrap();
        assert!(of(0, b"Font", b"F") == of(2, b"Font", b"F") && of(0, b"XObject", b"I") == of(1, b"XObject", b"I"));
        assert!(of(0, b"XObject", b"I") != of(2, b"XObject", b"I") && words(0) != words(1));
        assert!(doc.objects.values().all(|o| {
            let mut ids = Vec::new();
            if let Ok(d) = o.as_dict() {
                ids.extend(d.iter().filter_map(|(_, v)| v.as_reference().ok()));
            }
            ids.iter().all(|id| doc.objects.contains_key(id))
        }));
    }

    #[test]
    fn merge_keeps_page_order_and_inherited_attributes() {
        let dir = std::env::temp_dir().join(format!("glyphbind-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pdf");
        let b = dir.join("b.pdf");
        sample_doc([0, 0, 612, 792], None).save(&a).unwrap();
        sample_doc([0, 0, 842, 595], Some(90)).save(&b).unwrap();

        let merged = merge_documents(&[&a, &b]).unwrap();
        std::fs::remove_dir_all(&dir).ok();

        let pages = merged.get_pages();
        assert_eq!(pages.len(), 4);
        for (n, want) in [(1, "FIRST"), (2, "SECOND"), (3, "FIRST"), (4, "SECOND")] {
            let text = merged.extract_text(&[n]).unwrap();
            assert!(text.contains(want), "page {n}: {text:?}");
        }
        let mbox = |n| page_box(&merged, pages[&n], b"MediaBox").unwrap();
        assert_eq!(mbox(1), [0.0, 0.0, 612.0, 792.0]);
        assert_eq!(mbox(3), [0.0, 0.0, 842.0, 595.0]);
        assert_eq!(page_rotation(&merged, pages[&1]), 0);
        assert_eq!(page_rotation(&merged, pages[&4]), 90);
        assert!(page_fonts(&merged, pages[&4]).contains(&b"F1".to_vec()));
    }

    #[test]
    fn delete_rejects_all_pages_even_with_duplicates() {
        let mut doc = sample_doc([0, 0, 612, 792], None);
        assert!(delete_pages(&mut doc, &[1, 2]).is_err());
        delete_pages(&mut doc, &[1, 1]).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
    }

    fn texts(doc: &Document) -> Vec<String> {
        (1..=doc.get_pages().len() as u32)
            .map(|n| doc.extract_text(&[n]).unwrap().trim().to_string())
            .collect()
    }

    #[test]
    fn organize_move_insert_replace_and_ranges() {
        assert_eq!(blank_document(595.0, 842.0).get_pages().len(), 1);
        let mut doc = blank_document(595.0, 842.0);
        assert_eq!(page_transition(&doc, 1), None);
        let t = Transition { style: "Push".into(), duration: 0.5, direction: 270, advance: Some(4.0), ..Default::default() };
        set_transition(&mut doc, &[1], Some(&t)).unwrap();
        assert_eq!(page_transition(&doc, 1), Some(t));
        set_transition(&mut doc, &[1], None).unwrap();
        assert_eq!(page_transition(&doc, 1), None);
        assert!(set_transition(&mut doc, &[1], Some(&Transition { style: "Spin".into(), ..Default::default() })).is_err());
        let mut doc = sample_doc([0, 0, 612, 792], None);
        insert_document(&mut doc, sample_doc([0, 0, 842, 595], Some(90)), 1).unwrap();
        assert_eq!(texts(&doc), ["FIRST", "FIRST", "SECOND", "SECOND"]);
        let pages = doc.get_pages();
        assert_eq!(page_rotation(&doc, pages[&2]), 90); // inherited attrs survive re-parenting
        assert!(page_fonts(&doc, pages[&3]).contains(&b"F1".to_vec()));

        // Move pages 3,4 to the front.
        assert_eq!(move_pages(&mut doc, &[4, 3], 1).unwrap(), 1);
        assert_eq!(texts(&doc), ["SECOND", "SECOND", "FIRST", "FIRST"]);
        // Move page 1 to the end.
        assert_eq!(move_pages(&mut doc, &[1], 5).unwrap(), 4);
        assert_eq!(texts(&doc), ["SECOND", "FIRST", "FIRST", "SECOND"]);

        insert_blank_page(&mut doc, 0, 300.0, 400.0).unwrap();
        assert_eq!(doc.get_pages().len(), 5);
        assert_eq!(page_box(&doc, doc.get_pages()[&1], b"MediaBox").unwrap(), [0.0, 0.0, 300.0, 400.0]);

        replace_pages(&mut doc, 1, 2, sample_doc([0, 0, 612, 792], None)).unwrap();
        assert_eq!(texts(&doc), ["FIRST", "SECOND", "FIRST", "FIRST", "SECOND"]);

        let parts = split_document(&doc, 3).unwrap();
        assert_eq!(parts.iter().map(|d| d.get_pages().len()).collect::<Vec<_>>(), [3, 2]);

        assert_eq!(parse_page_ranges("1-2, 4,2", 4).unwrap(), [1, 2, 4]);
        assert_eq!(parse_page_ranges("3-", 4).unwrap(), [3, 4]);
        assert_eq!(parse_page_ranges("", 2).unwrap(), [1, 2]);
        assert!(parse_page_ranges("0-2", 4).is_err());
        assert!(parse_page_ranges("5", 4).is_err());
        assert!(parse_page_ranges("x", 4).is_err());
    }

    #[test]
    fn crop_uses_displayed_margins() {
        let mut doc = sample_doc([0, 0, 600, 800], Some(90));
        // Displayed page is 800 wide x 600 tall; trim 10 from the displayed left only.
        crop_pages(&mut doc, &[1], [10.0, 0.0, 0.0, 0.0]).unwrap();
        let id = doc.get_pages()[&1];
        // Under /Rotate 90 the displayed left edge is user-space bottom (y0).
        assert_eq!(page_box(&doc, id, b"CropBox").unwrap(), [0.0, 10.0, 600.0, 800.0]);
        assert!(crop_pages(&mut doc, &[1], [400.0, 0.0, 400.0, 0.0]).is_err());
    }

    #[test]
    fn watermark_and_header_render_text() {
        use crate::stamp::{add_text_at, expand_template};
        let mut doc = sample_doc([0, 0, 612, 792], None);
        let style = TextStyle { size: 48.0, opacity: 0.3, angle_deg: 45.0, ..Default::default() };
        assert_eq!(stamp_pages(&mut doc, &[2], Anchor::Center, &style, |_, _| "DRAFT".into()).unwrap(), 1);
        stamp_pages(&mut doc, &[], Anchor::TopCenter, &TextStyle::default(), |p, t| expand_template("Page {page} of {total}", p, t)).unwrap();
        add_text_at(&mut doc, 1, 0.1, 0.1, "Kishan
Tiwari", &TextStyle::default()).unwrap();
        let t = texts(&doc);
        assert!(t[0].contains("Page 1 of 2") && t[0].contains("Kishan") && t[0].contains("FIRST"), "{:?}", t[0]);
        assert!(t[1].contains("DRAFT") && t[1].contains("Page 2 of 2") && !t[0].contains("DRAFT"));
    }
}
