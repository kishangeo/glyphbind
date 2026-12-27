//! What belongs to a file as a whole and must follow its pages when they are combined, inserted,
//! moved, extracted or deleted: page labels, form fields, layers and attachments.
//! (Links and bookmarks: see `outline`.)
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::{HashMap, HashSet};

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};

use crate::error::Result;
use crate::inspect::{decode_text_string, deref, encode_text_string};
use crate::layers::{list_layers, set_layer_visible, Layer};
use crate::outline::{catalog_names, each_object, page_label_ranges, page_labels, set_page_labels, write_embedded, LabelRange, LabelStyle};

/// The label of every page (`first_page` is not used), or None when pages simply count 1, 2, 3…
pub(crate) fn numbers(doc: &Document) -> Option<Vec<LabelRange>> {
    let ranges = page_label_ranges(doc);
    if ranges.is_empty() || (ranges.len() == 1 && ranges[0] == plain(1)) {
        return None;
    }
    let count = doc.get_pages().len() as u32;
    Some((1..=count).map(|p| ranges.iter().rev().find(|r| r.first_page <= p).map_or(LabelRange { start: p, ..plain(p) }, |r| LabelRange { start: r.start + p - r.first_page, ..r.clone() })).collect())
}

/// The label of page 1, or of a run that begins at `first_page`, in a file without labels.
fn plain(first_page: u32) -> LabelRange {
    LabelRange { first_page, style: LabelStyle::Decimal, prefix: String::new(), start: 1 }
}

/// 1, 2, 3… for `count` pages.
pub(crate) fn counted(count: usize) -> Vec<LabelRange> {
    (1..=count as u32).map(|start| LabelRange { start, ..plain(1) }).collect()
}

/// The label of a page put in after page `after` (0 = first): 60a after 60.
pub(crate) fn between(doc: &Document, after: usize) -> LabelRange {
    let before = after.checked_sub(1).and_then(|i| page_labels(doc).into_iter().nth(i)).unwrap_or_else(|| "0".into());
    LabelRange { style: LabelStyle::None, prefix: format!("{before}a"), ..plain(1) }
}

/// Writes one label per page.
pub(crate) fn set_numbers(doc: &mut Document, labels: &[LabelRange]) -> Result<()> {
    let mut ranges: Vec<LabelRange> = Vec::new();
    for (i, l) in labels.iter().enumerate() {
        let goes_on = i > 0 && {
            let b = &labels[i - 1];
            (b.style, &b.prefix) == (l.style, &l.prefix) && (l.style == LabelStyle::None || l.start == b.start + 1)
        };
        if !goes_on {
            ranges.push(LabelRange { first_page: i as u32 + 1, ..l.clone() });
        }
    }
    set_page_labels(doc, &ranges)
}

/// Deletes pages (1-based, valid): the rest keep their labels, bookmarks to what went go, and the form no longer lists the
/// fields of the pages that went (their values stayed in the file).
pub(crate) fn drop_pages(doc: &mut Document, gone: &[u32]) -> Result<()> {
    let labels = numbers(doc);
    let widgets: HashSet<ObjectId> = doc.get_pages().into_iter().filter(|(n, _)| gone.contains(n)).flat_map(|(_, id)| crate::annotations::page_annots(doc, id)).filter_map(|a| a.as_reference().ok()).collect();
    doc.delete_pages(gone);
    crate::outline::drop_dead_bookmarks(doc)?;
    if let Some(l) = labels {
        let left: Vec<LabelRange> = l.into_iter().enumerate().filter(|(i, _)| !gone.contains(&(*i as u32 + 1))).map(|(_, l)| l).collect();
        set_numbers(doc, &left)?;
    }
    if widgets.is_empty() {
        return Ok(());
    }
    let Some(mut form) = form_of(doc) else { return Ok(()) };
    let mut lost = widgets;
    let fields = living(doc, form.get(b"Fields").ok().cloned(), &mut lost, 0);
    form.set("Fields", fields);
    if let Ok(Object::Array(order)) = form.get(b"CO").map(|o| deref(doc, o).clone()) {
        form.set("CO", order.into_iter().filter(|o| o.as_reference().map_or(true, |r| !lost.contains(&r))).collect::<Vec<_>>());
    }
    put_form(doc, form)
}

/// The fields of `list` that still have a place on a page; the others go into `lost`.
fn living(doc: &mut Document, list: Option<Object>, lost: &mut HashSet<ObjectId>, depth: usize) -> Vec<Object> {
    let Some(Object::Array(list)) = list.map(|l| deref(doc, &l).clone()) else { return vec![] };
    list.into_iter()
        .filter(|o| {
            let Ok(id) = o.as_reference() else { return true };
            if lost.contains(&id) || depth > 32 {
                return !lost.contains(&id);
            }
            let Some(kids) = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Kids").ok()).cloned() else { return true };
            let had = deref(doc, &kids).as_array().map_or(0, Vec::len);
            let left = living(doc, Some(kids), lost, depth + 1);
            if left.is_empty() && had > 0 {
                lost.insert(id);
                return false;
            }
            if left.len() != had {
                if let Ok(d) = doc.get_dictionary_mut(id) {
                    d.set("Kids", left);
                }
            }
            true
        })
        .collect()
}

fn form_of(doc: &Document) -> Option<Dictionary> {
    deref(doc, doc.catalog().ok()?.get(b"AcroForm").ok()?).as_dict().ok().cloned()
}

fn put_form(doc: &mut Document, form: Dictionary) -> Result<()> {
    match doc.catalog()?.get(b"AcroForm").and_then(Object::as_reference) {
        Ok(id) => {
            doc.objects.insert(id, Object::Dictionary(form));
        }
        Err(_) => doc.catalog_mut()?.set("AcroForm", Object::Dictionary(form)),
    }
    Ok(())
}

/// What a file brings along besides its pages, read from it (already renumbered) before its
/// catalog goes.
pub(crate) struct Baggage {
    form: Option<Dictionary>,
    layers: Vec<Layer>,
    files: Vec<(Vec<u8>, Object)>,
    /// The root of its tags and their number tree, already counted on from this file's.
    tags: Option<(Dictionary, Vec<(i64, Object)>)>,
}

/// Collects it. In pages copied within one file, the layers stay the ones the file has. The tags
/// come along with a `whole` file.
pub(crate) fn pack(other: &mut Document, doc: &Document, whole: bool) -> Baggage {
    let mut layers = list_layers(other);
    if crate::outline::same_file(other, doc) {
        let own: HashMap<String, ObjectId> = list_layers(doc).into_iter().map(|l| (l.name, l.id)).collect();
        let known: HashMap<ObjectId, ObjectId> = layers.iter().filter_map(|l| Some((l.id, *own.get(&l.name)?))).collect();
        layers.retain(|l| !known.contains_key(&l.id));
        if !known.is_empty() {
            for o in other.objects.values_mut() {
                each_object(o, &mut |o| {
                    if let Object::Reference(r) = o {
                        *r = *known.get(r).unwrap_or(r);
                    }
                });
            }
        }
    }
    // The first number free here, also past those pages may still carry from tags long gone.
    let after = whole.then(|| {
        let root = tag_root(doc).map(|r| r.1).unwrap_or_default();
        let listed = numbered(doc, root.get(b"ParentTree").ok()).into_iter().map(|n| n.0 + 1);
        let carried = doc.objects.values().filter_map(|o| o.as_dict().ok().or_else(|| o.as_stream().ok().map(|s| &s.dict))).flat_map(|d| [d.get(b"StructParents"), d.get(b"StructParent")]).filter_map(|n| Some(n.ok()?.as_i64().ok()? + 1));
        listed.chain(carried).chain(root.get(b"ParentTreeNextKey").and_then(Object::as_i64)).max().unwrap_or(0)
    });
    let tags = after.and_then(|after| {
        let (_, root) = tag_root(other)?;
        let tree = numbered(other, root.get(b"ParentTree").ok()).into_iter().map(|(n, o)| (n + after, o)).collect();
        Some((after, root, tree))
    });
    // A place in the tags left behind would be read as a place in this file's.
    for o in other.objects.values_mut() {
        if let Object::Dictionary(d) | Object::Stream(lopdf::Stream { dict: d, .. }) = o {
            for key in ["StructParents", "StructParent"] {
                match (d.get(key.as_bytes()).and_then(Object::as_i64), &tags) {
                    (Ok(n), Some((after, ..))) => d.set(key, n + after),
                    _ => {
                        d.remove(key.as_bytes());
                    }
                }
            }
        }
    }
    Baggage { form: form_of(other), layers, files: catalog_names(other, b"EmbeddedFiles"), tags: tags.map(|(_, root, tree)| (root, tree)) }
}

fn tag_root(doc: &Document) -> Option<(ObjectId, Dictionary)> {
    let id = doc.catalog().ok()?.get(b"StructTreeRoot").ok()?.as_reference().ok()?;
    Some((id, doc.get_dictionary(id).ok()?.clone()))
}

/// The entries of a number tree.
fn numbered(doc: &Document, tree: Option<&Object>) -> Vec<(i64, Object)> {
    let mut out = Vec::new();
    let mut stack: Vec<&Object> = tree.into_iter().collect();
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if node.as_reference().is_ok_and(|id| !seen.insert(id)) {
            continue;
        }
        let Ok(d) = deref(doc, node).as_dict() else { continue };
        let list = |k: &[u8]| d.get(k).ok().and_then(|o| deref(doc, o).as_array().ok());
        out.extend(list(b"Nums").into_iter().flat_map(|a| a.chunks_exact(2)).filter_map(|p| Some((p[0].as_i64().ok()?, p[1].clone()))));
        stack.extend(list(b"Kids").into_iter().flatten());
    }
    out.sort_by_key(|e| e.0);
    out
}

/// Combining tagged files: the tags (headings, tables, alternative texts, reading order) of this
/// one follow those already there. (With an untagged file among them the result does not call
/// itself tagged, but what the others have is kept.)
pub(crate) fn add_tags(doc: &mut Document, bag: &Baggage) -> Result<()> {
    let Some((from, tree)) = &bag.tags else { return Ok(()) };
    let (id, mut root) = match tag_root(doc) {
        Some(r) => r,
        None => {
            let id = doc.new_object_id();
            doc.catalog_mut()?.set("StructTreeRoot", id);
            (id, dictionary! { "Type" => "StructTreeRoot" })
        }
    };
    let kids = |doc: &Document, r: &Dictionary| match r.get(b"K") {
        Ok(k) => match (k, deref(doc, k)) {
            (_, Object::Array(a)) => a.clone(),
            (k, _) => vec![k.clone()],
        },
        Err(_) => vec![],
    };
    let new = kids(doc, from);
    for k in &new {
        if let Some(d) = k.as_reference().ok().and_then(|k| doc.get_dictionary_mut(k).ok()) {
            d.set("P", id);
        }
    }
    let mut all = kids(doc, &root);
    all.extend(new);
    root.set("K", all);
    let mut nums = numbered(doc, root.get(b"ParentTree").ok());
    nums.extend(tree.iter().cloned());
    root.set("ParentTreeNextKey", nums.iter().map(|n| n.0 + 1).max().unwrap_or(0));
    let nums: Vec<Object> = nums.into_iter().flat_map(|(n, o)| [n.into(), o]).collect();
    root.set("ParentTree", doc.add_object(dictionary! { "Nums" => nums }));
    // What the files call their own kinds of tags.
    for key in ["RoleMap", "ClassMap"] {
        let dict = |r: &Dictionary| r.get(key.as_bytes()).ok().and_then(|o| deref(doc, o).as_dict().ok()).cloned().unwrap_or_default();
        let (mut ours, theirs) = (dict(&root), dict(from));
        for (k, v) in theirs.iter().filter(|(k, _)| !dict(&root).has(k)) {
            ours.set(k.clone(), v.clone());
        }
        if !ours.is_empty() {
            root.set(key, ours);
        }
    }
    doc.objects.insert(id, Object::Dictionary(root));
    Ok(())
}

/// Before the pages go in: makes the fields on them fields of this file. A name already taken
/// here gets a number, or the two would become one field with one value.
pub(crate) fn add_fields(doc: &mut Document, bag: &Baggage) -> Result<()> {
    let Some(from) = &bag.form else { return Ok(()) };
    let list = |doc: &Document, f: &Dictionary, k: &[u8]| f.get(k).ok().and_then(|o| deref(doc, o).as_array().ok()).cloned().unwrap_or_default();
    // A signature does not survive in another file: it stays as a picture.
    let new: Vec<ObjectId> = list(doc, from, b"Fields")
        .iter()
        .filter_map(|o| o.as_reference().ok())
        .filter(|id| doc.get_dictionary(*id).is_ok_and(|d| !(d.has(b"V") && d.get(b"FT").and_then(Object::as_name).ok() == Some(b"Sig"))))
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    let mut form = form_of(doc).unwrap_or_default();
    let mut fields = list(doc, &form, b"Fields");
    let name = |doc: &Document, id: ObjectId| doc.get_dictionary(id).ok().and_then(|d| d.get(b"T").ok()).and_then(|t| deref(doc, t).as_str().ok()).map(decode_text_string);
    let mut taken: HashSet<String> = fields.iter().filter_map(|o| name(doc, o.as_reference().ok()?)).collect();
    // The form's own text settings, where they differ, go to the fields that relied on them.
    let rely: Vec<(&[u8], Object)> = [b"DA".as_slice(), b"Q"].into_iter().filter_map(|k| Some((k, from.get(k).ok()?.clone()))).filter(|(k, v)| form.get(k).ok() != Some(v)).collect();
    for id in new {
        if let Some(n) = name(doc, id) {
            let mut free = n.clone();
            let mut i = 2;
            while !taken.insert(free.clone()) {
                free = format!("{n}_{i}");
                i += 1;
            }
            if free != n {
                doc.get_dictionary_mut(id)?.set("T", encode_text_string(&free));
            }
        }
        let d = doc.get_dictionary_mut(id)?;
        for (k, v) in &rely {
            if !d.has(k) {
                d.set(k.to_vec(), v.clone());
            }
        }
        fields.push(id.into());
    }
    form.set("Fields", fields);
    let mut order = list(doc, &form, b"CO");
    order.extend(list(doc, from, b"CO"));
    if !order.is_empty() {
        form.set("CO", order);
    }
    if from.get(b"NeedAppearances").and_then(Object::as_bool).unwrap_or(false) {
        form.set("NeedAppearances", true);
    }
    // Fonts and the like the fields are written with.
    let dict = |doc: &Document, d: Option<&Object>| d.and_then(|o| deref(doc, o).as_dict().ok()).cloned().unwrap_or_default();
    let mut res = dict(doc, form.get(b"DR").ok());
    for (kind, theirs) in dict(doc, from.get(b"DR").ok()).iter() {
        match deref(doc, theirs) {
            Object::Dictionary(t) => {
                let mut ours = dict(doc, res.get(kind).ok());
                for (k, v) in t.iter() {
                    if !ours.has(k) {
                        ours.set(k.clone(), v.clone());
                    }
                }
                res.set(kind.clone(), ours);
            }
            o if !res.has(kind) => res.set(kind.clone(), o.clone()),
            _ => {}
        }
    }
    if !res.is_empty() {
        form.set("DR", res);
    }
    put_form(doc, form)
}

/// After the pages are in (and unused objects gone): registers their layers, or what was hidden
/// in its own file would show here.
pub(crate) fn add_layers(doc: &mut Document, bag: &Baggage) -> Result<()> {
    let used: Vec<&Layer> = bag.layers.iter().filter(|l| doc.objects.contains_key(&l.id)).collect();
    if used.is_empty() {
        return Ok(());
    }
    let dict = |doc: &Document, d: Option<&Object>| d.and_then(|o| deref(doc, o).as_dict().ok()).cloned().unwrap_or_default();
    let mut props = dict(doc, doc.catalog()?.get(b"OCProperties").ok());
    let mut view = dict(doc, props.get(b"D").ok());
    let ids = |l: &[&Layer]| l.iter().map(|l| Object::Reference(l.id)).collect::<Vec<_>>();
    let locked: Vec<&Layer> = used.iter().filter(|l| l.locked).copied().collect();
    // A file without an order of its own lists its layers as they come.
    let ordered = view.has(b"Order") || !props.has(b"OCGs");
    let push = |d: &mut Dictionary, key: &str, more: Vec<Object>| {
        if !more.is_empty() {
            let mut list = d.get(key.as_bytes()).ok().and_then(|o| deref(doc, o).as_array().ok()).cloned().unwrap_or_default();
            list.extend(more);
            d.set(key, list);
        }
    };
    push(&mut props, "OCGs", ids(&used));
    push(&mut view, "Order", if ordered { ids(&used) } else { vec![] });
    push(&mut view, "Locked", ids(&locked));
    props.set("D", view);
    let at = doc.catalog()?.get(b"OCProperties").and_then(Object::as_reference);
    match at {
        Ok(id) => {
            doc.objects.insert(id, Object::Dictionary(props));
        }
        Err(_) => doc.catalog_mut()?.set("OCProperties", Object::Dictionary(props)),
    }
    for l in used {
        set_layer_visible(doc, l.id, l.visible)?;
    }
    Ok(())
}

/// Combining whole files: their attachments come along, "data (2).csv" where the name is taken.
pub(crate) fn add_files(doc: &mut Document, bag: &Baggage) -> Result<()> {
    if bag.files.is_empty() {
        return Ok(());
    }
    let mut all = catalog_names(doc, b"EmbeddedFiles");
    let mut taken: HashSet<String> = all.iter().map(|(k, _)| decode_text_string(k)).collect();
    for (key, file) in &bag.files {
        let name = decode_text_string(key);
        let (stem, ext) = name.rsplit_once('.').map_or((name.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
        let mut free = name.clone();
        let mut i = 2;
        while !taken.insert(free.clone()) {
            free = format!("{stem} ({i}){ext}");
            i += 1;
        }
        let Object::String(key, _) = encode_text_string(&free) else { continue };
        all.push((key, file.clone()));
    }
    write_embedded(doc, all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::*;

    /// Four pages labelled from `first`; page 2 has the field "name", page 3 a hidden layer; one attachment.
    fn paper(tag: &str, first: u32) -> Document {
        let mut doc = blank_document(200.0, 300.0);
        for _ in 0..3 {
            insert_blank_page(&mut doc, 1, 200.0, 300.0).unwrap();
        }
        let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let field = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("name"), "V" => Object::string_literal(tag), "Rect" => vec![10.into(), 10.into(), 90.into(), 30.into()] });
        doc.get_dictionary_mut(ids[1]).unwrap().set("Annots", vec![Object::Reference(field)]);
        let layer = doc.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal(tag) });
        doc.get_dictionary_mut(ids[2]).unwrap().set("Resources", dictionary! { "Properties" => dictionary! { "L" => layer } });
        let c = doc.catalog_mut().unwrap();
        c.set("AcroForm", dictionary! { "Fields" => vec![Object::Reference(field)], "DA" => Object::string_literal(format!("/{tag} 9 Tf")) });
        c.set("OCProperties", dictionary! { "OCGs" => vec![Object::Reference(layer)], "D" => dictionary! { "OFF" => vec![Object::Reference(layer)] } });
        crate::outline::add_attachment(&mut doc, "data.csv", tag.as_bytes().to_vec()).unwrap();
        doc.trailer.set("ID", vec![Object::string_literal(tag), Object::string_literal(tag)]);
        set_page_labels(&mut doc, &[LabelRange { start: first, ..plain(1) }]).unwrap();
        doc
    }

    fn fields(d: &Document) -> Vec<(String, String)> {
        crate::forms::list_fields(d).into_iter().map(|f| (f.name, f.value)).collect()
    }

    fn layers(d: &Document) -> Vec<(String, bool)> {
        list_layers(d).into_iter().map(|l| (l.name, l.visible)).collect()
    }

    #[test]
    fn combined_files_keep_fields_layers_and_attachments() {
        let dir = std::env::temp_dir().join(format!("gb-carry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = [("a", 59), ("b", 7)].map(|(t, n)| {
            let f = dir.join(format!("{t}.pdf"));
            paper(t, n).save(&f).unwrap();
            f
        });
        let m = merge_documents(&files).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(fields(&m), [("name".into(), "a".into()), ("name_2".into(), "b".into())]);
        assert_eq!(layers(&m), [("a".into(), false), ("b".into(), false)]);
        assert_eq!(crate::outline::attachment_data(&m, "data.csv").unwrap(), b"a");
        assert_eq!(crate::outline::attachment_data(&m, "data (2).csv").unwrap(), b"b");
        assert_eq!(page_labels(&m), ["59", "60", "61", "62", "7", "8", "9", "10"]);
    }

    #[test]
    fn combined_files_keep_their_tags() {
        // A page whose one picture is tagged with an alternative text.
        let tagged = |alt: &str| {
            let mut d = blank_document(200.0, 300.0);
            let page = *d.get_pages().values().next().unwrap();
            let root = d.new_object_id();
            let fig = d.add_object(dictionary! { "Type" => "StructElem", "S" => "Figure", "P" => root, "Pg" => page, "K" => 0, "Alt" => Object::string_literal(alt) });
            d.objects.insert(root, dictionary! { "Type" => "StructTreeRoot", "K" => fig, "ParentTree" => dictionary! { "Nums" => vec![0.into(), Object::Array(vec![fig.into()])] } }.into());
            d.get_dictionary_mut(page).unwrap().set("StructParents", 0);
            d.catalog_mut().unwrap().set("StructTreeRoot", root);
            d
        };
        for (first, want) in [(tagged("one"), vec!["one", "two"]), (blank_document(200.0, 300.0), vec!["two"])] {
            let mut d = first;
            let mut other = tagged("two");
            let bag = {
                other.renumber_objects_with(d.max_id + 1);
                pack(&mut other, &d, true)
            };
            d.max_id = other.max_id;
            d.objects.extend(other.objects);
            add_tags(&mut d, &bag).unwrap();
            let (id, root) = tag_root(&d).unwrap();
            let tree = numbered(&d, root.get(b"ParentTree").ok());
            let alts: Vec<String> = tree.iter().map(|(_, o)| {
                let fig = d.get_dictionary(o.as_array().unwrap()[0].as_reference().unwrap()).unwrap();
                assert_eq!(fig.get(b"P").unwrap().as_reference().unwrap(), id);
                decode_text_string(fig.get(b"Alt").unwrap().as_str().unwrap())
            }).collect();
            assert_eq!(alts, want);
            assert_eq!(root.get(b"K").unwrap().as_array().unwrap().len(), want.len());
            // The page finds its own tags by its number.
            let n = d.get_dictionary(bag.tags.as_ref().unwrap().1[0].1.as_array().unwrap()[0].as_reference().unwrap()).unwrap().get(b"Pg").unwrap().as_reference().unwrap();
            assert_eq!(d.get_dictionary(n).unwrap().get(b"StructParents").unwrap().as_i64().unwrap(), tree.last().unwrap().0);
        }
    }

    #[test]
    fn pages_keep_their_labels_and_only_their_own_fields() {
        let mut doc = paper("a", 59);
        for (t, p) in [("one", 1), ("three", 3)] {
            crate::outline::add_bookmark(&mut doc, t, p).unwrap();
        }
        let two = extract_pages(&doc, &[3, 4]).unwrap();
        assert_eq!(page_labels(&two), ["61", "62"]);
        let marks: Vec<_> = crate::outline::list_bookmarks(&two).into_iter().map(|b| (b.title, b.page)).collect();
        assert_eq!(marks, [("three".to_string(), Some(1))]);
        assert!(fields(&two).is_empty(), "the value of a page that is not there");
        assert_eq!(fields(&extract_pages(&doc, &[2]).unwrap()).len(), 1);
        let mut d = doc.clone();
        delete_pages(&mut d, &[1, 3]).unwrap();
        assert_eq!(page_labels(&d), ["60", "62"]);
        insert_blank_page(&mut d, 1, 200.0, 300.0).unwrap();
        assert_eq!(page_labels(&d), ["60", "60a", "62"]);
        move_pages(&mut d, &[3], 1).unwrap();
        assert_eq!(page_labels(&d), ["62", "60", "60a"]);
        // Copied within the file: the page's own label, layer and a field of its own.
        let mut d = doc.clone();
        insert_document(&mut d, extract_pages(&doc, &[2, 3]).unwrap(), 4).unwrap();
        assert_eq!(page_labels(&d), ["59", "60", "61", "62", "60", "61"]);
        assert_eq!(layers(&d), [("a".into(), false)]);
        assert_eq!(fields(&d).len(), 2);
        // A page replaced by a better one keeps its label.
        let mut d = doc.clone();
        replace_pages(&mut d, 2, 2, blank_document(200.0, 300.0)).unwrap();
        assert_eq!(page_labels(&d), ["59", "60", "61", "62"]);
        assert!(fields(&d).is_empty());
        // Without labels nothing is written.
        let mut d = blank_document(200.0, 300.0);
        insert_blank_page(&mut d, 1, 200.0, 300.0).unwrap();
        delete_pages(&mut d, &[1]).unwrap();
        assert!(page_label_ranges(&d).is_empty());
    }
}
