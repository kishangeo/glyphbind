//! Article threads (Acrobat's Article tool and Articles panel): a chain of boxes, across
//! columns and pages, that a reader follows in order.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;

use lopdf::{dictionary, Document, Object, ObjectId};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref, encode_text_string};

/// One thread: its title and boxes (page, [x0, y0, x1, y1] in user space), in reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct Article {
    pub title: String,
    pub beads: Vec<(u32, [f64; 4])>,
}

fn threads(doc: &Document) -> Vec<Object> {
    match doc.catalog().ok().and_then(|c| c.get(b"Threads").ok()).map(|t| deref(doc, t)) {
        Some(Object::Array(a)) => a.clone(),
        _ => vec![],
    }
}

/// Every article thread, following each thread's beads from the first.
pub fn list_articles(doc: &Document) -> Vec<Article> {
    let pages: HashMap<ObjectId, u32> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let mut out = Vec::new();
    for t in threads(doc) {
        let Ok(td) = deref(doc, &t).as_dict() else { continue };
        let title = td.get(b"I").ok().and_then(|i| deref(doc, i).as_dict().ok()).and_then(|i| i.get(b"Title").ok()).and_then(|t| t.as_str().ok()).map(decode_text_string).unwrap_or_else(|| "Untitled article".into());
        let mut beads = Vec::new();
        let first = td.get(b"F").ok().and_then(|f| f.as_reference().ok());
        let mut cur = first;
        // A thread is circular: stop when it comes back to the first bead.
        for _ in 0..10_000 {
            let Some(id) = cur else { break };
            let Ok(b) = doc.get_dictionary(id) else { break };
            let page = b.get(b"P").ok().and_then(|p| p.as_reference().ok()).and_then(|p| pages.get(&p).copied());
            let r: Vec<f64> = b.get(b"R").ok().and_then(|r| deref(doc, r).as_array().ok()).map(|a| a.iter().filter_map(|v| v.as_float().ok().map(f64::from).or_else(|| v.as_i64().ok().map(|i| i as f64))).collect()).unwrap_or_default();
            if let (Some(p), [a, b2, c, d]) = (page, r.as_slice()) {
                beads.push((p, [a.min(*c), b2.min(*d), a.max(*c), b2.max(*d)]));
            }
            cur = b.get(b"N").ok().and_then(|n| n.as_reference().ok()).filter(|n| Some(*n) != first);
        }
        out.push(Article { title, beads });
    }
    out
}

/// Adds an article thread through the given boxes, in order.
pub fn add_article(doc: &mut Document, title: &str, boxes: &[(u32, [f64; 4])]) -> Result<()> {
    if boxes.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Draw at least one box for the article".into()));
    }
    let pages = doc.get_pages();
    let thread = doc.add_object(dictionary! { "Type" => "Thread", "I" => dictionary! { "Title" => encode_text_string(if title.trim().is_empty() { "Untitled article" } else { title.trim() }) } });
    let ids: Vec<ObjectId> = (0..boxes.len()).map(|_| doc.new_object_id()).collect();
    for (i, (page, r)) in boxes.iter().enumerate() {
        let pid = *pages.get(page).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No page {page}")))?;
        let n = ids[(i + 1) % ids.len()];
        let v = ids[(i + ids.len() - 1) % ids.len()];
        let mut bead = dictionary! { "Type" => "Bead", "P" => pid, "N" => n, "V" => v, "R" => r.iter().map(|x| Object::Real(*x as f32)).collect::<Vec<_>>() };
        if i == 0 {
            bead.set("T", thread);
        }
        doc.objects.insert(ids[i], Object::Dictionary(bead));
        let page = doc.get_dictionary_mut(pid)?;
        let mut b = match page.get(b"B") {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![],
        };
        b.push(Object::Reference(ids[i]));
        page.set("B", Object::Array(b));
    }
    doc.get_dictionary_mut(thread)?.set("F", ids[0]);
    let mut all = threads(doc);
    all.push(Object::Reference(thread));
    doc.catalog_mut()?.set("Threads", Object::Array(all));
    Ok(())
}

/// Removes the article at `index` (from [`list_articles`]) and its boxes.
pub fn remove_article(doc: &mut Document, index: usize) -> Result<()> {
    let mut all = threads(doc);
    if index >= all.len() {
        return Err(GlyphbindError::InvalidArgument("No such article".into()));
    }
    let t = all.remove(index);
    // Beads of this thread: follow N from F.
    let mut beads = Vec::new();
    if let Some(first) = deref(doc, &t).as_dict().ok().and_then(|d| d.get(b"F").ok()).and_then(|f| f.as_reference().ok()) {
        let mut cur = Some(first);
        while let Some(id) = cur {
            if beads.contains(&id) || beads.len() > 10_000 {
                break;
            }
            beads.push(id);
            cur = doc.get_dictionary(id).ok().and_then(|b| b.get(b"N").ok()).and_then(|n| n.as_reference().ok());
        }
    }
    for (_, pid) in doc.get_pages() {
        let page = doc.get_dictionary_mut(pid)?;
        if let Ok(Object::Array(b)) = page.get(b"B") {
            let keep: Vec<Object> = b.iter().filter(|o| o.as_reference().map_or(true, |r| !beads.contains(&r))).cloned().collect();
            if keep.is_empty() {
                page.remove(b"B");
            } else {
                page.set("B", Object::Array(keep));
            }
        }
    }
    let cat = doc.catalog_mut()?;
    if all.is_empty() {
        cat.remove(b"Threads");
    } else {
        cat.set("Threads", Object::Array(all));
    }
    doc.prune_objects();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn articles_are_added_followed_and_removed() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        crate::pages::insert_blank_page(&mut doc, 1, 600.0, 800.0).unwrap();
        // Left column, right column, then on to page 2.
        let boxes = [(1, [40.0, 40.0, 290.0, 760.0]), (1, [310.0, 40.0, 560.0, 760.0]), (2, [40.0, 400.0, 560.0, 760.0])];
        add_article(&mut doc, "Shock veins", &boxes).unwrap();
        add_article(&mut doc, "Methods", &[(2, [40.0, 40.0, 560.0, 380.0])]).unwrap();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let mut doc = Document::load_mem(&bytes).unwrap();
        let a = list_articles(&doc);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0], Article { title: "Shock veins".into(), beads: boxes.to_vec() });
        assert_eq!(a[1].beads.len(), 1);
        remove_article(&mut doc, 0).unwrap();
        let a = list_articles(&doc);
        assert_eq!((a.len(), a[0].title.as_str()), (1, "Methods"));
        let p1 = doc.get_pages()[&1];
        assert!(doc.get_dictionary(p1).unwrap().get(b"B").is_err(), "page 1's beads are gone");
        assert!(add_article(&mut doc, "x", &[]).is_err());
    }
}
