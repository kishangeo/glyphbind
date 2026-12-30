//! Layers (optional content): listing them, showing or hiding them, and flattening
//! them (Acrobat's Layers panel → Flatten Layers: hidden layers' content is removed,
//! the rest stays as ordinary content).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::{HashMap, HashSet};

use lopdf::{Document, Object, ObjectId};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Layer {
    pub id: ObjectId,
    pub name: String,
    /// Shown when the document opens.
    pub visible: bool,
    /// Its visibility cannot be changed in viewers.
    pub locked: bool,
}

fn properties(doc: &Document) -> Option<&lopdf::Dictionary> {
    doc.catalog().ok()?.get(b"OCProperties").ok().map(|o| deref(doc, o))?.as_dict().ok()
}

fn refs(doc: &Document, o: Option<&Object>) -> Vec<ObjectId> {
    match o.map(|o| deref(doc, o)) {
        Some(Object::Array(a)) => a.iter().filter_map(|x| x.as_reference().ok()).collect(),
        _ => vec![],
    }
}

/// The document's layers, in their listed order.
pub fn list_layers(doc: &Document) -> Vec<Layer> {
    let Some(p) = properties(doc) else { return vec![] };
    let d = p.get(b"D").ok().and_then(|o| deref(doc, o).as_dict().ok());
    let base_off = d.and_then(|d| d.get(b"BaseState").ok()).and_then(|o| o.as_name().ok()) == Some(b"OFF".as_slice());
    let on = refs(doc, d.and_then(|d| d.get(b"ON").ok()));
    let off = refs(doc, d.and_then(|d| d.get(b"OFF").ok()));
    let locked = refs(doc, d.and_then(|d| d.get(b"Locked").ok()));
    refs(doc, p.get(b"OCGs").ok())
        .into_iter()
        .map(|id| {
            let name = doc.get_dictionary(id).ok().and_then(|g| g.get(b"Name").ok()).and_then(|n| n.as_str().ok()).map(decode_text_string).unwrap_or_else(|| format!("Layer {}", id.0));
            let visible = if base_off { on.contains(&id) } else { !off.contains(&id) };
            Layer { id, name, visible, locked: locked.contains(&id) }
        })
        .collect()
}

/// Shows or hides a layer in the document's default view.
pub fn set_layer_visible(doc: &mut Document, id: ObjectId, visible: bool) -> Result<()> {
    let props = properties(doc).ok_or_else(|| GlyphbindError::InvalidArgument("The document has no layers".into()))?.clone();
    let mut d = match props.get(b"D").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => lopdf::Dictionary::new(),
    };
    let base_off = d.get(b"BaseState").ok().and_then(|o| o.as_name().ok()) == Some(b"OFF".as_slice());
    let mut on = refs(doc, d.get(b"ON").ok());
    let mut off = refs(doc, d.get(b"OFF").ok());
    on.retain(|x| *x != id);
    off.retain(|x| *x != id);
    if visible && base_off {
        on.push(id);
    }
    if !visible && !base_off {
        off.push(id);
    }
    d.set("ON", Object::Array(on.into_iter().map(Object::Reference).collect()));
    d.set("OFF", Object::Array(off.into_iter().map(Object::Reference).collect()));
    let mut props = props;
    props.set("D", Object::Dictionary(d));
    match doc.catalog()?.get(b"OCProperties") {
        Ok(Object::Reference(r)) => {
            let r = *r;
            doc.objects.insert(r, Object::Dictionary(props));
        }
        _ => doc.catalog_mut()?.set("OCProperties", Object::Dictionary(props)),
    }
    Ok(())
}

/// Whether an /OC entry (a layer or a membership dictionary) is hidden.
fn oc_hidden(doc: &Document, oc: &Object, hidden: &HashSet<ObjectId>) -> bool {
    match oc {
        Object::Reference(r) if hidden.contains(r) => true,
        _ => match deref(doc, oc).as_dict() {
            // Membership: hidden when its layers say so (AnyOn, the default: all hidden).
            Ok(d) if d.get(b"Type").ok().and_then(|t| t.as_name().ok()) == Some(b"OCMD".as_slice()) => {
                let layers = match d.get(b"OCGs").map(|o| deref(doc, o)) {
                    Ok(Object::Array(a)) => a.iter().filter_map(|x| x.as_reference().ok()).collect::<Vec<_>>(),
                    Ok(_) => d.get(b"OCGs").ok().and_then(|o| o.as_reference().ok()).into_iter().collect(),
                    Err(_) => vec![],
                };
                let policy = d.get(b"P").ok().and_then(|p| p.as_name().ok()).unwrap_or(b"AnyOn");
                let off = |id: &ObjectId| hidden.contains(id);
                !layers.is_empty()
                    && match policy {
                        b"AllOn" => layers.iter().any(off),
                        b"AnyOff" => !layers.iter().any(off),
                        b"AllOff" => !layers.iter().all(off),
                        _ => layers.iter().all(off),
                    }
            }
            _ => false,
        },
    }
}

/// Flattens the layers: content of hidden layers is removed, the visible content stays
/// as ordinary content and the layers themselves go. Returns how many pieces of hidden
/// content (marked sequences, forms, images, annotations) were removed.
// ponytail: /Properties names are taken document-wide (like the colour converter); two
// pages giving one name to different layers would be mixed up.
pub fn flatten_layers(doc: &mut Document) -> Result<usize> {
    let hidden: HashSet<ObjectId> = list_layers(doc).into_iter().filter(|l| !l.visible).map(|l| l.id).collect();
    // Resource names of marked-content properties and of XObjects that are hidden.
    let mut hidden_props: HashSet<Vec<u8>> = HashSet::new();
    let mut hidden_xobjects: HashSet<Vec<u8>> = HashSet::new();
    let mut hidden_ids: HashSet<ObjectId> = HashSet::new();
    let mut names: HashMap<Vec<u8>, Object> = HashMap::new();
    for (id, obj) in &doc.objects {
        let Some(d) = obj.as_dict().ok().or_else(|| obj.as_stream().ok().map(|s| &s.dict)) else { continue };
        if let Ok(oc) = d.get(b"OC") {
            if oc_hidden(doc, oc, &hidden) {
                hidden_ids.insert(*id);
            }
        }
        let holders = [Some(d), d.get(b"Resources").ok().and_then(|r| deref(doc, r).as_dict().ok())];
        for res in holders.into_iter().flatten() {
            if let Ok(Ok(p)) = res.get(b"Properties").map(|o| deref(doc, o).as_dict()) {
                for (k, v) in p.iter() {
                    names.insert(k.clone(), v.clone());
                }
            }
        }
    }
    for (k, v) in &names {
        if oc_hidden(doc, v, &hidden) {
            hidden_props.insert(k.clone());
        }
    }
    for obj in doc.objects.values() {
        let Some(d) = obj.as_dict().ok().or_else(|| obj.as_stream().ok().map(|s| &s.dict)) else { continue };
        let holders = [Some(d), d.get(b"Resources").ok().and_then(|r| deref(doc, r).as_dict().ok())];
        for res in holders.into_iter().flatten() {
            if let Ok(Ok(x)) = res.get(b"XObject").map(|o| deref(doc, o).as_dict()) {
                for (k, v) in x.iter() {
                    if v.as_reference().is_ok_and(|r| hidden_ids.contains(&r)) {
                        hidden_xobjects.insert(k.clone());
                    }
                }
            }
        }
    }
    let removed = std::cell::Cell::new(0usize);
    crate::colour::rewrite_streams(doc, |_, ops| {
        let mut out = Vec::with_capacity(ops.len());
        let mut skip_depth = 0usize; // > 0 while inside hidden marked content
        let mut changed = false;
        for op in ops {
            match op.operator.as_str() {
                "BDC" | "BMC" if skip_depth > 0 => {
                    skip_depth += 1;
                    continue;
                }
                "EMC" if skip_depth > 0 => {
                    skip_depth -= 1;
                    continue;
                }
                _ if skip_depth > 0 => continue,
                "BDC" => {
                    let is_oc = op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"OC".as_slice());
                    let hidden_here = is_oc
                        && match op.operands.get(1) {
                            Some(Object::Name(n)) => hidden_props.contains(n),
                            // ponytail: inline membership dictionaries are rare and kept.
                            _ => false,
                        };
                    if hidden_here {
                        skip_depth = 1;
                        changed = true;
                        removed.set(removed.get() + 1);
                        continue;
                    }
                }
                "Do"
                    if op.operands.first().and_then(|o| o.as_name().ok()).is_some_and(|n| hidden_xobjects.contains(n)) => {
                        changed = true;
                        removed.set(removed.get() + 1);
                        continue;
                    }
                _ => {}
            }
            out.push(op);
        }
        (out, changed)
    })?;
    // Hidden annotations go; the rest lose their layer.
    for (_, page) in doc.get_pages() {
        let list: Vec<Object> = match doc.get_dictionary(page)?.get(b"Annots").map(|o| deref(doc, o)) {
            Ok(Object::Array(a)) => a.clone(),
            _ => continue,
        };
        let kept: Vec<Object> = list.iter().filter(|a| !a.as_reference().is_ok_and(|r| hidden_ids.contains(&r))).cloned().collect();
        if kept.len() != list.len() {
            removed.set(removed.get() + list.len() - kept.len());
            doc.get_dictionary_mut(page)?.set("Annots", Object::Array(kept));
        }
    }
    for obj in doc.objects.values_mut() {
        match obj {
            Object::Dictionary(d) => {
                d.remove(b"OC");
            }
            Object::Stream(s) => {
                s.dict.remove(b"OC");
            }
            _ => {}
        }
    }
    doc.catalog_mut()?.remove(b"OCProperties");
    Ok(removed.get())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};

    fn layered() -> (Document, ObjectId, ObjectId) {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        let a = doc.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal("Sample map") });
        let b = doc.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal("Annotations layer") });
        let page = doc.get_pages()[&1];
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let c = doc.add_object(Stream::new(lopdf::Dictionary::new(), b"/OC /L1 BDC BT /F1 12 Tf 10 100 Td (Visible text) Tj ET EMC /OC /L2 BDC BT /F1 12 Tf 10 50 Td (Hidden text) Tj ET EMC".to_vec()));
        let p = doc.get_dictionary_mut(page).unwrap();
        p.set("Contents", c);
        p.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font }, "Properties" => dictionary! { "L1" => a, "L2" => b } });
        doc.catalog_mut().unwrap().set("OCProperties", dictionary! { "OCGs" => vec![a.into(), b.into()], "D" => dictionary! { "OFF" => vec![b.into()] } });
        (doc, a, b)
    }

    #[test]
    fn layers_are_listed_toggled_and_flattened() {
        let (mut doc, a, b) = layered();
        let l = list_layers(&doc);
        assert_eq!(l.iter().map(|x| (x.name.as_str(), x.visible)).collect::<Vec<_>>(), [("Sample map", true), ("Annotations layer", false)]);
        set_layer_visible(&mut doc, a, false).unwrap();
        set_layer_visible(&mut doc, b, true).unwrap();
        assert_eq!(list_layers(&doc).iter().map(|x| x.visible).collect::<Vec<_>>(), [false, true]);
        set_layer_visible(&mut doc, a, true).unwrap();
        // The page view follows: the hidden layer's text is not drawn.
        let ink = |doc: &Document| crate::render::RenderSnapshot::from_document(doc).unwrap().render_page(1, 1.0).unwrap().rgba.chunks(4).filter(|p| p[0] < 128).count();
        let with_b = ink(&doc);
        set_layer_visible(&mut doc, b, false).unwrap();
        assert!(ink(&doc) < with_b, "hiding a layer hides its content");
        assert_eq!(flatten_layers(&mut doc).unwrap(), 1);
        let text = crate::text::page_text(&doc, 1);
        assert!(text.contains("Visible text") && !text.contains("Hidden text"), "{text}");
        assert!(list_layers(&doc).is_empty());
        crate::render::RenderSnapshot::from_document(&doc).unwrap();
    }
}
