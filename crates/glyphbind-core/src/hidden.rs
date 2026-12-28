//! Copies of a page's text that no page shows: the tags' alternative text, bookmark titles and the
//! document's properties. Redaction takes them out too.
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use crate::inspect::{decode_text_string, encode_text_string};
use lopdf::{Document, Object, ObjectId};
use std::collections::HashSet;

/// What stands where a redacted word was in a hidden text.
const GAP: &str = "█";

/// Takes away the spoken text ("Alt", "ActualText", "E") of the tags whose content on `page` lost
/// something to a redaction (`marks`: the numbers of that marked content).
pub(crate) fn silence_tags(doc: &mut Document, page: ObjectId, marks: &HashSet<i64>) {
    if marks.is_empty() {
        return;
    }
    for id in crate::acccheck::tag_tree(doc).into_iter().map(|t| t.id) {
        let Ok(d) = doc.get_dictionary(id) else { continue };
        let pg = d.get(b"Pg").and_then(Object::as_reference).ok();
        let here = |p: Option<ObjectId>| p.is_none_or(|p| p == page);
        let holds = |k: &Object| match crate::inspect::deref(doc, k) {
            Object::Integer(n) => here(pg) && marks.contains(n),
            Object::Dictionary(m) => m.get(b"MCID").and_then(Object::as_i64).is_ok_and(|n| marks.contains(&n)) && here(m.get(b"Pg").and_then(Object::as_reference).ok().or(pg)),
            _ => false,
        };
        let hit = match d.get(b"K").map(|o| crate::inspect::deref(doc, o)) {
            Ok(Object::Array(a)) => a.iter().any(holds),
            Ok(o) => holds(o),
            Err(_) => false,
        };
        if let (true, Ok(d)) = (hit, doc.get_dictionary_mut(id)) {
            for key in [b"Alt".as_slice(), b"ActualText", b"E"] {
                d.remove(key);
            }
        }
    }
}

/// Patterns for those of `phrases` that no page shows any more.
fn gone(doc: &Document, phrases: &[String]) -> Vec<regex::Regex> {
    let plain = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let mut phrases: Vec<String> = phrases.iter().map(|p| plain(p)).filter(|p| p.chars().filter(|c| c.is_alphanumeric()).count() >= 3).collect();
    phrases.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    phrases.dedup();
    if phrases.is_empty() {
        return vec![];
    }
    let pages = crate::text::by_page(doc.get_pages().into_keys(), |p| plain(&crate::text::page_text(doc, p)));
    phrases.retain(|p| !pages.iter().any(|t| t.contains(p.as_str())));
    phrases.iter().filter_map(|p| regex::Regex::new(&format!("(?i){}", p.split(' ').map(regex::escape).collect::<Vec<_>>().join(r"\s+"))).ok()).collect()
}

/// Takes `phrases` that were redacted out of the hidden texts of the document. A phrase that a
/// page still shows (only one place of it was redacted) is no secret and stays, and so do single
/// letters and pairs. Returns how many texts were changed, and how many comments still have one of
/// the phrases: those are the reader's own words, shown on the page, and are only told of.
pub fn forget(doc: &mut Document, phrases: &[String]) -> (usize, usize) {
    let patterns = gone(doc, phrases);
    if patterns.is_empty() {
        return (0, 0);
    }
    let noted = crate::annotations::list_annotations(doc).iter().filter(|a| patterns.iter().any(|p| p.is_match(&a.contents))).count();
    let clean = |t: &str| {
        let new = patterns.iter().fold(t.to_string(), |t, re| re.replace_all(&t, GAP).into_owned());
        (new != t).then_some(new)
    };
    let info = doc.trailer.get(b"Info").and_then(Object::as_reference).ok();
    let mut n = 0;
    for (id, o) in doc.objects.iter_mut() {
        match o {
            Object::Dictionary(d) => {
                let tag = d.has(b"S") && d.has(b"P");
                let bookmark = d.has(b"Title") && d.has(b"Parent") && !d.has(b"Kids") && !d.has(b"FT");
                for (key, v) in d.iter_mut() {
                    let hidden = Some(*id) == info || bookmark && key == b"Title" || tag && matches!(key.as_slice(), b"Alt" | b"ActualText" | b"E" | b"T");
                    if let (true, Object::String(s, _)) = (hidden, &*v) {
                        if let Some(t) = clean(&decode_text_string(s)) {
                            *v = encode_text_string(&t);
                            n += 1;
                        }
                    }
                }
            }
            Object::Stream(s) if s.dict.get(b"Type").and_then(Object::as_name).is_ok_and(|t| t == b"Metadata") => {
                let data = s.get_plain_content().unwrap_or_else(|_| s.content.clone());
                if let Some(t) = std::str::from_utf8(&data).ok().and_then(clean) {
                    s.dict.remove(b"DecodeParms");
                    s.dict.remove(b"Filter");
                    s.set_content(t.into_bytes());
                    n += 1;
                }
            }
            _ => {}
        }
    }
    (n, noted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn a_redacted_name_leaves_the_hidden_texts() {
        let mut d = crate::pages::blank_document(400.0, 800.0);
        let content = "/P << /MCID 0 /ActualText (John Smith) >> BDC BT /F1 10 Tf 72 700 Td (John Smith) Tj ET EMC /P << /MCID 1 /ActualText (olivine) >> BDC BT /F1 10 Tf 72 600 Td (olivine) Tj ET EMC";
        let page = d.get_pages()[&1];
        let (content, font) = (d.add_object(lopdf::Stream::new(dictionary! {}, content.as_bytes().to_vec())), d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier" }));
        let p = d.get_dictionary_mut(page).unwrap();
        p.set("Contents", content);
        p.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
        let root = d.new_object_id();
        let mut tag = |mcid: i64, alt: &str| d.add_object(dictionary! { "Type" => "StructElem", "S" => "P", "P" => root, "Pg" => page, "K" => mcid, "Alt" => Object::string_literal(alt) });
        let (a, b, c) = (tag(0, "the first author"), tag(1, "a mineral"), tag(7, "Photo of John Smith and olivine"));
        d.objects.insert(root, dictionary! { "Type" => "StructTreeRoot", "K" => vec![a.into(), b.into(), c.into()] }.into());
        d.catalog_mut().unwrap().set("StructTreeRoot", root);
        crate::outline::add_bookmark(&mut d, "Letter to JOHN SMITH", 1).unwrap();
        crate::outline::add_bookmark(&mut d, "On olivine", 1).unwrap();
        let info = d.add_object(dictionary! { "Title" => Object::string_literal("John  Smith, olivine") });
        d.trailer.set("Info", info);
        let g = crate::text::page_glyphs(&d, 1).unwrap();
        let mark = crate::text::find_on_page(&g, "John Smith");
        crate::text::redact(&mut d, 1, &mark, None).unwrap();
        // The marked text goes with its letters, that of the other tag stays.
        let content = String::from_utf8_lossy(&d.get_page_content(page)).into_owned();
        assert!(!content.contains("John") && content.contains("olivine"), "{content}");
        assert!(!d.get_dictionary(a).unwrap().has(b"Alt") && d.get_dictionary(b).unwrap().has(b"Alt"));
        // "olivine" is still on the page.
        assert_eq!(forget(&mut d, &["John Smith".into(), "olivine".into(), "of".into()]), (3, 0));
        let titles: Vec<String> = crate::outline::list_bookmarks(&d).into_iter().map(|b| b.title).collect();
        assert_eq!(titles, ["Letter to █", "On olivine"]);
        assert_eq!(crate::inspect::extract_metadata(&d).title, "█, olivine");
    }
}
