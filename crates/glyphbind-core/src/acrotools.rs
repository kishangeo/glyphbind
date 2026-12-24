//! Remaining Acrobat commands: page templates, Import as Layer, the optimizer's "discard"
//! options, removing pictures hidden under others, and the transparency flattener preview.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::content::Operation;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref, encode_text_string};

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

fn templates(doc: &Document) -> Vec<(Vec<u8>, Object)> {
    crate::outline::catalog_names(doc, b"Templates")
}

fn write_templates(doc: &mut Document, mut entries: Vec<(Vec<u8>, Object)>) -> Result<()> {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let flat: Vec<Object> = entries.into_iter().flat_map(|(k, v)| [Object::String(k, lopdf::StringFormat::Literal), v]).collect();
    let mut names = match doc.catalog()?.get(b"Names").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    if flat.is_empty() {
        names.remove(b"Templates");
    } else {
        names.set("Templates", dictionary! { "Names" => flat });
    }
    doc.catalog_mut()?.set("Names", Object::Dictionary(names));
    Ok(())
}

/// Names of the document's hidden page templates (Acrobat's Page Templates).
pub fn list_templates(doc: &Document) -> Vec<String> {
    templates(doc).into_iter().map(|(k, _)| decode_text_string(&k)).collect()
}

/// Makes `page` a hidden template called `name`: it leaves the page sequence and can be
/// added again (spawned) any number of times, e.g. a continuation sheet of a form.
pub fn make_template(doc: &mut Document, page: u32, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad("Give the template a name"));
    }
    if doc.get_pages().len() < 2 {
        return Err(bad("A document needs at least one page besides the template"));
    }
    if list_templates(doc).iter().any(|t| t == name) {
        return Err(bad(format!("There is already a template called {name}")));
    }
    let pid = *doc.get_pages().get(&page).ok_or_else(|| bad(format!("No page {page}")))?;
    // A self-contained copy of the page (inherited attributes made explicit), kept apart.
    let mut copy = doc.get_dictionary(pid)?.clone();
    for k in [b"Resources".as_slice(), b"MediaBox", b"CropBox", b"Rotate"] {
        if !copy.has(k) {
            if let Some(v) = crate::inspect::inherited_attr(doc, pid, k) {
                copy.set(k, v.clone());
            }
        }
    }
    copy.set("Type", Object::Name(b"Template".to_vec()));
    copy.remove(b"Parent");
    let tid = doc.add_object(copy);
    // Listed first, so removing the page does not prune the template's content.
    let Object::String(key, _) = encode_text_string(name) else { unreachable!() };
    let mut t = templates(doc);
    t.push((key, Object::Reference(tid)));
    write_templates(doc, t)?;
    crate::pages::delete_pages(doc, &[page])
}

/// Adds a copy of the template `name` as a new page after page `after` (0 = first).
pub fn spawn_template(doc: &mut Document, name: &str, after: u32) -> Result<u32> {
    let tid = templates(doc).into_iter().find(|(k, _)| decode_text_string(k) == name).and_then(|(_, v)| v.as_reference().ok()).ok_or_else(|| bad(format!("No template called {name}")))?;
    let mut page = doc.get_dictionary(tid)?.clone();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.remove(b"Annots"); // fields would be shared with the template; Acrobat renames them
    let new_id = doc.add_object(page);
    // Into the page tree, after `after`.
    let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let pos = (after as usize).min(ids.len());
    let mut order = ids.clone();
    order.insert(pos, new_id);
    crate::pages::rebuild_page_tree(doc, &order)?;
    Ok(pos as u32 + 1)
}

/// Removes a template (pages already spawned from it stay).
pub fn remove_template(doc: &mut Document, name: &str) -> Result<()> {
    let t: Vec<_> = templates(doc).into_iter().filter(|(k, _)| decode_text_string(k) != name).collect();
    write_templates(doc, t)?;
    doc.prune_objects();
    Ok(())
}

/// Acrobat's Import as Layer: page `other_page` of `other` drawn on `page` (fitted, centred,
/// in front) as a new layer called `layer`, which the Layers panel can show or hide.
pub fn import_as_layer(doc: &mut Document, page: u32, other: &Document, other_page: u32, layer: &str) -> Result<()> {
    let one = crate::pages::extract_pages(other, &[other_page])?;
    let before: std::collections::HashSet<ObjectId> = doc.get_pages().into_values().collect();
    crate::edittools::overlay_pdf(doc, &one, true, false).map(|_| ())?;
    let _ = before;
    // The overlay is the last q … Do … Q block on every page; keep it on `page` only, and
    // wrap it in the new layer's marked content.
    let ocg = doc.add_object(dictionary! { "Type" => "OCG", "Name" => encode_text_string(if layer.trim().is_empty() { "Imported" } else { layer.trim() }) });
    for (n, pid) in doc.get_pages() {
        let (_, mut ops, mut res) = crate::text::page_content(doc, n)?;
        let start = ops.iter().rposition(|o| o.operator == "q").unwrap_or(0);
        let block: Vec<Operation> = ops.split_off(start);
        if n == page {
            let mut props = match res.get(b"Properties").map(|o| deref(doc, o)) {
                Ok(Object::Dictionary(d)) => d.clone(),
                _ => Dictionary::new(),
            };
            let tag = format!("GBoc{}", ocg.0);
            props.set(tag.as_bytes().to_vec(), Object::Reference(ocg));
            res.set("Properties", Object::Dictionary(props));
            ops.push(Operation::new("BDC", vec![Object::Name(b"OC".to_vec()), Object::Name(tag.into_bytes())]));
            ops.extend(block);
            ops.push(Operation::new("EMC", vec![]));
            doc.get_dictionary_mut(pid)?.set("Resources", Object::Dictionary(res));
        }
        crate::text::set_page_content(doc, pid, ops)?;
    }
    // Register the layer, visible.
    let mut ocp = match doc.catalog()?.get(b"OCProperties").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => dictionary! { "OCGs" => Vec::<Object>::new(), "D" => dictionary! { "ON" => Vec::<Object>::new(), "Order" => Vec::<Object>::new() } },
    };
    let push = |d: &mut Dictionary, k: &[u8]| {
        let mut a = match d.get(k) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![],
        };
        a.push(Object::Reference(ocg));
        d.set(k, Object::Array(a));
    };
    push(&mut ocp, b"OCGs");
    let mut dd = match ocp.get(b"D").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    push(&mut dd, b"ON");
    push(&mut dd, b"Order");
    ocp.set("D", Object::Dictionary(dd));
    doc.catalog_mut()?.set("OCProperties", Object::Dictionary(ocp));
    doc.prune_objects();
    Ok(())
}

/// What the optimizer's discard options removed.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct DiscardReport {
    pub thumbnails: usize,
    pub alternate_images: usize,
    pub object_data: usize,
}

/// The optimizer's "discard" options: embedded page thumbnails (/Thumb), alternate images
/// (/Alternates) and application object data (/PieceInfo, e.g. Illustrator or AutoCAD data).
pub fn discard_extras(doc: &mut Document) -> DiscardReport {
    let mut r = DiscardReport::default();
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        let dict = match doc.objects.get_mut(&id) {
            Some(Object::Dictionary(d)) => d,
            Some(Object::Stream(s)) => &mut s.dict,
            _ => continue,
        };
        if dict.remove(b"Thumb").is_some() {
            r.thumbnails += 1;
        }
        if dict.remove(b"Alternates").is_some() {
            r.alternate_images += 1;
        }
        if dict.remove(b"PieceInfo").is_some() {
            r.object_data += 1;
        }
    }
    doc.prune_objects();
    r
}

/// Removes pictures completely hidden under a later, opaque picture on the same page (the
/// optimizer's "remove overlapping objects" for images, common in re-scanned files).
/// Returns how many were removed.
pub fn remove_covered_images(doc: &mut Document) -> Result<usize> {
    let mut removed = 0;
    for page in 1..=doc.get_pages().len() as u32 {
        loop {
            let imgs = crate::media::page_images(doc, page)?;
            let opaque = |i: &crate::text::PlacedImage| i.id.and_then(|id| doc.get_object(id).ok()).and_then(|o| o.as_stream().ok()).is_some_and(|s| !s.dict.has(b"SMask") && !s.dict.has(b"Mask") && !s.dict.has(b"ImageMask"));
            let inside = |a: [f64; 4], b: [f64; 4]| a[0] >= b[0] - 0.5 && a[1] >= b[1] - 0.5 && a[2] <= b[2] + 0.5 && a[3] <= b[3] + 0.5;
            let hidden = imgs.iter().enumerate().find(|(i, a)| a.op_index.is_some() && imgs[i + 1..].iter().any(|b| b.op_index.is_some() && b.solid && opaque(b) && inside(a.shown, b.shown)));
            let Some((_, a)) = hidden else { break };
            crate::media::delete_image(doc, page, a.op_index.unwrap())?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// The transparency flattener preview: what on a page uses transparency (soft-masked
/// pictures, opacity below 1, blend modes) and so would be flattened for print.
/// Returns boxes of transparent pictures, and whether any other content is transparent.
pub fn transparency_areas(doc: &Document, page: u32) -> Result<(Vec<[f64; 4]>, bool)> {
    let boxes: Vec<[f64; 4]> = crate::media::page_images(doc, page)?
        .into_iter()
        .filter(|i| i.id.and_then(|id| doc.get_object(id).ok()).and_then(|o| o.as_stream().ok()).is_some_and(|s| s.dict.has(b"SMask") || s.dict.has(b"SMaskInData")))
        .map(|i| i.bbox)
        .collect();
    // Graphics states with opacity, a soft mask or a blend mode, used on the page.
    let (_, ops, res) = crate::text::page_content(doc, page)?;
    let gs = match res.get(b"ExtGState").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    let transparent = |d: &Dictionary| {
        let low = |k: &[u8]| d.get(k).ok().and_then(|v| v.as_float().ok()).is_some_and(|v| v < 0.999);
        let bm = d.get(b"BM").ok().and_then(|b| b.as_name().ok()).is_some_and(|b| b != b"Normal" && b != b"Compatible");
        let sm = d.get(b"SMask").ok().is_some_and(|m| m.as_name().ok() != Some(b"None".as_slice()));
        low(b"ca") || low(b"CA") || bm || sm
    };
    let other = ops.iter().any(|o| o.operator == "gs" && o.operands.first().and_then(|n| n.as_name().ok()).and_then(|n| gs.get(n).ok()).and_then(|g| deref(doc, g).as_dict().ok()).is_some_and(transparent));
    Ok((boxes, other))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(n: u32) -> Document {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        for p in 1..n {
            crate::pages::insert_blank_page(&mut doc, p, 300.0, 300.0).unwrap();
        }
        for p in 1..=n {
            crate::stamp::add_text_at(&mut doc, p, 0.1, 0.5, &format!("Sheet {p}"), &Default::default()).unwrap();
        }
        doc
    }

    #[test]
    fn templates_are_made_and_spawned() {
        let mut doc = pages(3);
        make_template(&mut doc, 3, "Continuation").unwrap();
        assert_eq!(doc.get_pages().len(), 2);
        assert_eq!(list_templates(&doc), ["Continuation"]);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let mut doc = Document::load_mem(&bytes).unwrap();
        assert_eq!(spawn_template(&mut doc, "Continuation", 2).unwrap(), 3);
        assert_eq!(spawn_template(&mut doc, "Continuation", 3).unwrap(), 4);
        assert_eq!(doc.get_pages().len(), 4);
        assert!(crate::text::page_text(&doc, 4).contains("Sheet 3"));
        remove_template(&mut doc, "Continuation").unwrap();
        assert!(list_templates(&doc).is_empty());
        assert!(make_template(&mut pages(1), 1, "x").is_err());
    }

    #[test]
    fn layer_import_discard_hidden_images_and_transparency() {
        let mut doc = pages(2);
        let mut other = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_at(&mut other, 1, 0.1, 0.9, "Sheet 1", &Default::default()).unwrap();
        import_as_layer(&mut doc, 2, &other, 1, "Stamp").unwrap();
        assert!(crate::layers::list_layers(&doc).iter().any(|l| l.name == "Stamp"));
        let t2 = crate::text::page_text(&doc, 2);
        let ops = crate::text::page_content(&doc, 2).unwrap().1.iter().map(|o| o.operator.clone()).collect::<Vec<_>>().join(" ");
        assert!(t2.contains("Sheet 1"), "{t2:?} / {ops}");
        assert!(!crate::text::page_text(&doc, 1).contains("Sheet 1Sheet 1"));
        // Discard options.
        let id = doc.get_pages()[&1];
        doc.get_dictionary_mut(id).unwrap().set("PieceInfo", dictionary! { "Illustrator" => dictionary! {} });
        assert_eq!(discard_extras(&mut doc).object_data, 1);
        // A picture fully under another is removed; a partly covered one stays.
        let mut png = Vec::new();
        image::RgbImage::from_pixel(4, 4, image::Rgb([9, 9, 9])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut d = pages(1);
        crate::media::add_image(&mut d, 1, (0.3, 0.3), (0.4, 0.4), &png).unwrap();
        crate::media::add_image(&mut d, 1, (0.2, 0.2), (0.6, 0.6), &png).unwrap();
        crate::media::add_image(&mut d, 1, (0.5, 0.5), (0.9, 0.9), &png).unwrap();
        assert_eq!(remove_covered_images(&mut d).unwrap(), 1);
        assert_eq!(crate::media::page_images(&d, 1).unwrap().len(), 2);
        let (boxes, other) = transparency_areas(&d, 1).unwrap();
        assert!(boxes.is_empty() && !other);
        // Nor is one removed that shows beside a cropped picture, or through a pale one.
        for (before, stays) in [("", 1), ("0 0 20 20 re W n", 2), ("0 0 m 90 0 l 0 90 l h W n", 2), ("/Pale gs", 2)] {
            let mut d = pages(1);
            crate::media::add_image(&mut d, 1, (0.3, 0.3), (0.4, 0.4), &png).unwrap();
            crate::media::add_image(&mut d, 1, (0.2, 0.2), (0.6, 0.6), &png).unwrap();
            let (id, mut ops, mut res) = crate::text::page_content(&d, 1).unwrap();
            res.set("ExtGState", dictionary! { "Pale" => dictionary! { "ca" => 0.5 } });
            d.get_dictionary_mut(id).unwrap().set("Resources", res);
            let last = ops.iter().rposition(|o| o.operator == "Do").unwrap();
            ops.splice(last..last, lopdf::content::Content::decode(before.as_bytes()).unwrap().operations);
            // (The clip is given in points: before the picture's own matrix.)
            let cm = ops[..last].iter().rposition(|o| o.operator == "cm").unwrap();
            let matrix = ops.remove(cm);
            let at = ops.iter().rposition(|o| o.operator == "Do").unwrap();
            ops.insert(at, matrix);
            crate::text::set_page_content(&mut d, id, ops).unwrap();
            remove_covered_images(&mut d).unwrap();
            assert_eq!(crate::media::page_images(&d, 1).unwrap().len(), stays, "{before}");
        }
    }
}
