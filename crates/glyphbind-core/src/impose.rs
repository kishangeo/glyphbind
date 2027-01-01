//! Print layouts from Acrobat's Print dialog, made as a new PDF: several pages per sheet
//! (N-up), booklets for saddle stitching, and posters tiled over several sheets.
//! Comments and form fields are drawn in first, as Acrobat prints "Document and markups".
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inherited_attr, page_box};

/// A page as a Form XObject drawn upright from (0, 0): (form, width, height).
pub(crate) fn page_form(doc: &mut Document, pid: ObjectId) -> Result<(ObjectId, f64, f64)> {
    let b = page_box(doc, pid, b"CropBox").or_else(|| page_box(doc, pid, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let [x0, y0, x1, y1] = [b[0].min(b[2]), b[1].min(b[3]), b[0].max(b[2]), b[1].max(b[3])];
    let rot = inherited_attr(doc, pid, b"Rotate").and_then(|r| r.as_i64().ok()).unwrap_or(0).rem_euclid(360);
    let (w, h) = (x1 - x0, y1 - y0);
    // Maps the box onto (0, 0)–(width, height) as the page is displayed.
    let (m, size) = match rot {
        90 => ([0.0, -1.0, 1.0, 0.0, -y0, x1], (h, w)),
        180 => ([-1.0, 0.0, 0.0, -1.0, x1, y1], (w, h)),
        270 => ([0.0, 1.0, -1.0, 0.0, y1, -x0], (h, w)),
        _ => ([1.0, 0.0, 0.0, 1.0, -x0, -y0], (w, h)),
    };
    let content = doc.get_page_content(pid);
    let resources = inherited_attr(doc, pid, b"Resources").cloned().unwrap_or_else(|| Object::Dictionary(lopdf::Dictionary::new()));
    let real = |v: &[f64]| Object::Array(v.iter().map(|x| Object::Real(*x as f32)).collect());
    let mut s = Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => real(&[x0, y0, x1, y1]), "Matrix" => real(&m), "Resources" => resources }, content);
    let _ = s.compress();
    Ok((doc.add_object(s), size.0, size.1))
}

/// A sheet drawing forms: each (form, a, b, c, d, e, f) placed with that matrix, plus extra
/// content (clips, borders, labels) before and after.
pub(crate) fn sheet(doc: &mut Document, w: f64, h: f64, placed: &[(ObjectId, [f64; 6])], pre: &str, post: &str) -> ObjectId {
    let mut xo = lopdf::Dictionary::new();
    let mut ops = String::from(pre);
    for (i, (id, m)) in placed.iter().enumerate() {
        xo.set(format!("P{i}"), Object::Reference(*id));
        ops.push_str(&format!("q {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm /P{i} Do Q\n", m[0], m[1], m[2], m[3], m[4], m[5]));
    }
    ops.push_str(post);
    let content = doc.add_object(Stream::new(lopdf::Dictionary::new(), ops.into_bytes()));
    let font = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" };
    doc.add_object(dictionary! {
        "Type" => "Page",
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)],
        "Resources" => dictionary! { "XObject" => xo, "Font" => dictionary! { "Lbl" => font } },
        "Contents" => content,
    })
}

/// A copy with markups drawn in, its pages as forms, and nothing pointing at the old pages.
pub(crate) fn prepared(doc: &Document) -> Result<(Document, Vec<(ObjectId, f64, f64)>)> {
    let mut d = doc.clone();
    crate::annotations::flatten(&mut d, true)?;
    let pids: Vec<ObjectId> = d.get_pages().into_values().collect();
    let forms = pids.into_iter().map(|p| page_form(&mut d, p)).collect::<Result<Vec<_>>>()?;
    let cat = d.catalog_mut()?;
    for k in [b"Outlines".as_slice(), b"Dests", b"StructTreeRoot", b"AcroForm", b"OpenAction", b"PageLabels", b"MarkInfo"] {
        cat.remove(k);
    }
    Ok((d, forms))
}

/// The links, bookmarks and named places of `doc` on the new sheets. `drawn`: page of `doc`
/// (from 0), the sheet it is on, and the matrix its form was drawn with there.
pub(crate) fn keep_places(d: &mut Document, doc: &Document, forms: &[(ObjectId, f64, f64)], drawn: &[(usize, ObjectId, [f64; 6])]) -> Result<()> {
    let real = |v: f64| Object::Real(v as f32);
    let old: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut maps: std::collections::HashMap<ObjectId, Vec<crate::outline::Place>> = Default::default();
    for (i, page, m) in drawn {
        let (form, _, h) = forms[*i];
        // From the old page's coordinates: the form's own matrix, then the one it is drawn with.
        let f: Vec<f64> = d.get_object(form)?.as_stream()?.dict.get(b"Matrix")?.as_array()?.iter().filter_map(|v| v.as_float().ok()).map(f64::from).collect();
        let corner = (m[4], m[5] + h * m[3]);
        let m = [f[0] * m[0], f[1] * m[3], f[2] * m[0], f[3] * m[3], f[4] * m[0] + m[4], f[5] * m[3] + m[5]];
        let size = page_box(d, *page, b"MediaBox").map_or((0.0, 0.0), |b| (b[2], b[3]));
        let mut links = Vec::new();
        for a in crate::annotations::page_annots(doc, old[*i]) {
            let Ok(mut a) = deref(doc, &a).as_dict().cloned() else { continue };
            if a.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link") {
                continue;
            }
            let mut here = true;
            for key in [b"Rect".as_slice(), b"QuadPoints"] {
                let Some(v) = a.get(key).ok().and_then(|v| deref(doc, v).as_array().ok()) else { continue };
                let v: Vec<f64> = v.iter().filter_map(|v| deref(doc, v).as_float().ok()).map(f64::from).collect();
                let v: Vec<f64> = v.chunks_exact(2).flat_map(|p| [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]).collect();
                if key == b"Rect" && v.len() == 4 {
                    here = (0.0..=2.0 * size.0).contains(&(v[0] + v[2])) && (0.0..=2.0 * size.1).contains(&(v[1] + v[3]));
                }
                a.set(key, v.into_iter().map(real).collect::<Vec<_>>());
            }
            a.remove(b"P");
            a.remove(b"StructParent");
            if here {
                links.push(Object::from(d.add_object(a)));
            }
        }
        if !links.is_empty() {
            let page = d.get_dictionary_mut(*page)?;
            let mut all = page.get(b"Annots").and_then(Object::as_array).cloned().unwrap_or_default();
            all.extend(links);
            page.set("Annots", all);
        }
        let whole = drawn.iter().filter(|o| o.0 == *i || o.1 == *page).count() == 1;
        maps.entry(old[*i]).or_default().push(crate::outline::Place { page: *page, m, size, corner, whole });
    }
    // Page numbers and the opening view stay where every page is still one.
    let keys = [b"Outlines".as_slice(), b"Dests", b"OpenAction", b"PageLabels"];
    let same = drawn.len() == old.len() && maps.values().flatten().all(|p| p.whole);
    for key in &keys[..if same { 4 } else { 2 }] {
        if let Ok(v) = doc.catalog()?.get(key) {
            d.catalog_mut()?.set(*key, v.clone());
        }
    }
    crate::outline::move_places(d, &maps);
    Ok(())
}

pub(crate) fn finish(mut d: Document, sheets: Vec<ObjectId>) -> Result<Document> {
    crate::pages::rebuild_page_tree(&mut d, &sheets)?;
    Ok(d)
}

/// Scale and offset that fit a w × h page centred in a box.
pub(crate) fn fit(w: f64, h: f64, bx: f64, by: f64, bw: f64, bh: f64) -> [f64; 6] {
    let s = (bw / w).min(bh / h);
    [s, 0.0, 0.0, s, bx + (bw - w * s) / 2.0, by + (bh - h * s) / 2.0]
}

/// `cols` × `rows` pages per sheet, left to right then down, on sheets of `sheet_size`
/// (None: the first page's size, turned to suit the grid). `border` draws a thin frame.
pub fn n_up(doc: &Document, cols: u32, rows: u32, sheet_size: Option<(f64, f64)>, border: bool) -> Result<Document> {
    if cols == 0 || rows == 0 || cols * rows > 64 {
        return Err(GlyphbindError::InvalidArgument("Choose 1 to 64 pages per sheet".into()));
    }
    let (mut d, forms) = prepared(doc)?;
    let (pw, ph) = (forms[0].1, forms[0].2);
    // Without a given size: the page's size, turned if the grid is wider than tall.
    let (mut sw, mut sh) = sheet_size.unwrap_or((pw.min(ph), pw.max(ph)));
    let landscape = (cols as f64 * pw) > (rows as f64 * ph);
    if (landscape && sw < sh) || (!landscape && sw > sh) {
        (sw, sh) = (sh, sw);
    }
    let (margin, gap) = (18.0, 6.0);
    let cw = (sw - 2.0 * margin - gap * (cols - 1) as f64) / cols as f64;
    let ch = (sh - 2.0 * margin - gap * (rows - 1) as f64) / rows as f64;
    let (mut sheets, mut drawn) = (Vec::new(), Vec::new());
    for chunk in forms.chunks((cols * rows) as usize) {
        let mut placed = Vec::new();
        let mut frames = String::new();
        for (i, (id, w, h)) in chunk.iter().enumerate() {
            let (c, r) = (i as u32 % cols, i as u32 / cols);
            let (bx, by) = (margin + c as f64 * (cw + gap), sh - margin - (r + 1) as f64 * ch - r as f64 * gap);
            let m = fit(*w, *h, bx, by, cw, ch);
            if border {
                frames.push_str(&format!("q 0.5 w 0 G {:.3} {:.3} {:.3} {:.3} re S Q\n", m[4], m[5], w * m[0], h * m[3]));
            }
            placed.push((*id, m));
        }
        let (page, first) = (sheet(&mut d, sw, sh, &placed, "", &frames), sheets.len() * (cols * rows) as usize);
        drawn.extend(placed.iter().enumerate().map(|(i, p)| (first + i, page, p.1)));
        sheets.push(page);
    }
    keep_places(&mut d, doc, &forms, &drawn)?;
    finish(d, sheets)
}

/// A saddle-stitched booklet: two pages side by side on each sheet side, ordered so the
/// printed, folded stack reads in order. Blank pages pad the count to a multiple of four.
/// Print the result double-sided, flipping on the short edge.
pub fn booklet(doc: &Document) -> Result<Document> {
    let (mut d, forms) = prepared(doc)?;
    let (pw, ph) = forms.iter().fold((0.0f64, 0.0f64), |a, f| (a.0.max(f.1), a.1.max(f.2)));
    let n = forms.len().div_ceil(4) * 4;
    let (mut sheets, mut drawn) = (Vec::new(), Vec::new());
    for s in 0..n / 4 {
        // Front: last and first; back: second and second-to-last.
        for (l, r) in [(n - 1 - 2 * s, 2 * s), (2 * s + 1, n - 2 - 2 * s)] {
            let on: Vec<_> = [(l, 0.0), (r, pw)].iter().filter_map(|(i, x)| forms.get(*i).map(|(id, w, h)| (*i, *id, fit(*w, *h, *x, 0.0, pw, ph)))).collect();
            let placed: Vec<_> = on.iter().map(|p| (p.1, p.2)).collect();
            let page = sheet(&mut d, 2.0 * pw, ph, &placed, "", "");
            drawn.extend(on.iter().map(|p| (p.0, page, p.2)));
            sheets.push(page);
        }
    }
    keep_places(&mut d, doc, &forms, &drawn)?;
    finish(d, sheets)
}

/// A poster: each page enlarged by `scale` and tiled over sheets of `tile` size with
/// `overlap` points shared between neighbours, each tile labelled for assembly.
pub fn poster(doc: &Document, scale: f64, tile: (f64, f64), overlap: f64) -> Result<Document> {
    if !(0.1..=50.0).contains(&scale) || overlap < 0.0 || overlap * 2.0 >= tile.0.min(tile.1) {
        return Err(GlyphbindError::InvalidArgument("Use a scale of 0.1 to 50 and an overlap under half the sheet".into()));
    }
    let (mut d, forms) = prepared(doc)?;
    let (tw, th) = tile;
    let (stepx, stepy) = (tw - overlap, th - overlap);
    let (mut sheets, mut drawn) = (Vec::new(), Vec::new());
    for (pi, (id, w, h)) in forms.iter().enumerate() {
        let (bw, bh) = (w * scale, h * scale);
        let cols = ((bw - overlap) / stepx).ceil().max(1.0) as usize;
        let rows = ((bh - overlap) / stepy).ceil().max(1.0) as usize;
        for r in 0..rows {
            for c in 0..cols {
                // Tiles run from the top-left of the enlarged page.
                let (ox, oy) = (c as f64 * stepx, bh - th - r as f64 * stepy);
                let label = format!("BT /Lbl 7 Tf 0.4 g 4 4 Td (Page {} - row {} of {}, column {} of {}) Tj ET\n", pi + 1, r + 1, rows, c + 1, cols);
                let clip = format!("q 0 0 {tw:.3} {th:.3} re W n\n");
                let m = [scale, 0.0, 0.0, scale, -ox, -oy];
                let page = sheet(&mut d, tw, th, &[(*id, m)], &clip, &format!("Q\n{label}"));
                drawn.push((pi, page, m));
                sheets.push(page);
            }
        }
    }
    keep_places(&mut d, doc, &forms, &drawn)?;
    finish(d, sheets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(n: u32) -> Document {
        let mut doc = crate::pages::blank_document(300.0, 400.0);
        for p in 1..n {
            crate::pages::insert_blank_page(&mut doc, p, 300.0, 400.0).unwrap();
        }
        let style = crate::stamp::TextStyle::default();
        for p in 1..=n {
            crate::stamp::add_text_at(&mut doc, p, 0.4, 0.5, &format!("PAGE{p}"), &style).unwrap();
        }
        doc
    }

    fn words(doc: &Document, page: u32) -> String {
        crate::text::page_text(doc, page).split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn n_up_booklet_and_poster() {
        let doc = numbered(5);
        let four = n_up(&doc, 2, 2, None, true).unwrap();
        assert_eq!(four.get_pages().len(), 2);
        let t = words(&four, 1);
        assert!(["PAGE1", "PAGE2", "PAGE3", "PAGE4"].iter().all(|w| t.contains(w)), "{t}");
        assert!(words(&four, 2).contains("PAGE5"));
        // Two-up turns the sheet to landscape.
        let two = n_up(&doc, 2, 1, Some((595.0, 842.0)), false).unwrap();
        let mb = crate::inspect::page_box(&two, two.get_pages()[&1], b"MediaBox").unwrap();
        assert_eq!((mb[2] as i32, mb[3] as i32), (842, 595));

        // 5 pages → 8: sheet 1 front = 8 (blank) | 1, back = 2 | 7 (blank); sheet 2 front = 6 | 3.
        let b = booklet(&doc).unwrap();
        assert_eq!(b.get_pages().len(), 4);
        assert_eq!(words(&b, 1), "PAGE1");
        assert_eq!(words(&b, 2), "PAGE2");
        assert_eq!(words(&b, 3), "PAGE3");
        assert_eq!(words(&b, 4), "PAGE4 PAGE5");

        // A 300 × 400 page at 200 % over 300 × 400 tiles with no overlap = 2 × 2 tiles.
        let p = poster(&extract(&doc, 1), 2.0, (300.0, 400.0), 0.0).unwrap();
        assert_eq!(p.get_pages().len(), 4);
        assert!(words(&p, 1).contains("row 1 of 2, column 1 of 2"));
        let px = crate::render::RenderSnapshot::from_document(&p).unwrap().render_page(3, 0.5).unwrap();
        assert!(px.rgba.iter().any(|v| *v < 128), "the bottom-left tile shows part of the text");
        assert!(poster(&doc, 2.0, (100.0, 100.0), 60.0).is_err());
    }

    fn extract(doc: &Document, p: u32) -> Document {
        crate::pages::extract_pages(doc, &[p]).unwrap()
    }
}
