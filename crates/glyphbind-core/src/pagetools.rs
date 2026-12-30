//! Page clean-up tools (as in Stirling-PDF): blank pages, pages turned by their text,
//! separator sheets, cutting pages into a grid, one long page, and one paper size.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>


use lopdf::{Document, Object, ObjectId};

use crate::error::{GlyphbindError, Result};
use crate::inspect::deref;
use crate::impose::{finish, fit, prepared, sheet};
use crate::render::RenderSnapshot;

/// Share of dark pixels on a page rendered small (0 = white page).
fn ink_share(snap: &RenderSnapshot, page: u32) -> Result<f64> {
    let img = snap.render_page(page, 0.5)?;
    let dark = img.rgba.as_chunks::<4>().0.iter().filter(|p| (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000 < 200).count();
    Ok(dark as f64 / (img.width * img.height).max(1) as f64)
}

/// Pages with no text and almost no ink (`max_ink`, e.g. 0.002 = 0.2 % of the page dark):
/// blank, or only a little scanner dust.
pub fn blank_pages(doc: &Document, snap: &RenderSnapshot, max_ink: f64) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    for p in 1..=doc.get_pages().len() as u32 {
        if crate::text::page_text(doc, p).trim().chars().count() < 3 && ink_share(snap, p)? <= max_ink {
            out.push(p);
        }
    }
    Ok(out)
}

/// Deletes the blank pages; returns their numbers. A document that is all blank is refused.
pub fn remove_blank_pages(doc: &mut Document, max_ink: f64) -> Result<Vec<u32>> {
    let snap = RenderSnapshot::from_document(doc)?;
    let blank = blank_pages(doc, &snap, max_ink)?;
    if blank.len() == doc.get_pages().len() {
        return Err(GlyphbindError::InvalidArgument("Every page is blank".into()));
    }
    if !blank.is_empty() {
        crate::pages::delete_pages(doc, &blank)?;
    }
    Ok(blank)
}

/// Degrees a page must turn clockwise for its own text to read upright. None for a scan (the
/// text layer over one can be wrong, and "Downloaded from …" up its margin is no text of the
/// page), and where the text runs several ways.
fn turn_of_text(doc: &Document, page: u32) -> Option<i64> {
    let glyphs = crate::text::page_glyphs(doc, page).ok()?;
    let mut ways = [0usize; 4];
    let mut lines: [std::collections::BTreeSet<i64>; 4] = Default::default();
    for g in glyphs.iter().filter(|g| !g.invisible && g.text.chars().any(char::is_alphabetic)) {
        let way = ((g.dir.1.atan2(g.dir.0).to_degrees() / 90.0).round() as i64).rem_euclid(4) as usize;
        ways[way] += 1;
        let (x, y) = g.center();
        let across = if way.is_multiple_of(2) { y } else { x };
        lines[way].insert((across / 3.0).round() as i64);
    }
    let most = (0..4).max_by_key(|i| ways[*i])?;
    if ways[most] < 200 || lines[most].len() < 5 || ways[most] * 10 < ways.iter().sum::<usize>() * 8 {
        return None;
    }
    Some((most as i64 * 90 - crate::inspect::page_rotation(doc, *doc.get_pages().get(&page)?)).rem_euclid(360))
}

/// Turns pages whose text runs sideways or upside down so it reads upright. Returns (page, degrees
/// turned) for each page changed.
pub fn auto_rotate(doc: &mut Document) -> Result<Vec<(u32, i64)>> {
    let snap = RenderSnapshot::from_document(doc)?;
    let mut painter = snap.painter();
    let mut done = Vec::new();
    for p in 1..=doc.get_pages().len() as u32 {
        // (Reading a picture of the page takes a second or two.)
        let turn = match turn_of_text(doc, p) {
            Some(r) => Some(r),
            None => crate::reader::orientation(&crate::reader::Picture::from_page(&painter.page(p, 300.0 / 72.0)?))?,
        };
        if let Some(r) = turn.filter(|r| *r != 0) {
            crate::pages::rotate_page(doc, p, r)?;
            done.push((p, r));
        }
    }
    Ok(done)
}

/// Separator sheets: pages with a QR code whose text contains `marker` (case ignored), or,
/// with `blank`, blank pages too.
pub fn separator_pages(doc: &Document, marker: &str, blank: bool) -> Result<Vec<u32>> {
    let snap = RenderSnapshot::from_document(doc)?;
    let marker = marker.to_lowercase();
    let mut painter = snap.painter();
    let mut out = Vec::new();
    for p in 1..=doc.get_pages().len() as u32 {
        let img = painter.page(p, 150.0 / 72.0)?;
        let luma: Vec<u8> = img.rgba.as_chunks::<4>().0.iter().map(|px| ((px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000) as u8).collect();
        let qr = rxing::helpers::detect_in_luma(luma, img.width, img.height, Some(rxing::BarcodeFormat::QR_CODE)).ok().is_some_and(|r| r.getText().to_lowercase().contains(&marker));
        if qr || (blank && crate::text::page_text(doc, p).trim().is_empty() && ink_share(&snap, p)? <= 0.002) {
            out.push(p);
        }
    }
    Ok(out)
}

/// Splits at separator sheets (which are left out): the documents between them.
pub fn split_at_separators(doc: &Document, marker: &str, blank: bool) -> Result<Vec<Document>> {
    let seps = separator_pages(doc, marker, blank)?;
    let total = doc.get_pages().len() as u32;
    let mut out = Vec::new();
    let mut start = 1;
    for s in seps.iter().copied().chain([total + 1]) {
        if s > start {
            out.push(crate::pages::extract_page_range(doc, start, s - 1)?);
        }
        start = s + 1;
    }
    if out.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Only separator pages were found".into()));
    }
    Ok(out)
}

/// Cuts every page into `cols` × `rows` pieces, each a page of its own (left to right, top
/// to bottom), e.g. 2 × 1 to split scanned two-page spreads.
pub fn split_grid(doc: &Document, cols: u32, rows: u32) -> Result<Document> {
    if cols == 0 || rows == 0 || cols * rows > 100 || cols * rows == 1 {
        return Err(GlyphbindError::InvalidArgument("Choose 2 to 100 pieces per page".into()));
    }
    let (mut d, forms) = prepared(doc)?;
    let mut sheets = Vec::new();
    for (id, w, h) in forms {
        let (cw, ch) = (w / cols as f64, h / rows as f64);
        for r in 0..rows {
            for c in 0..cols {
                let (ox, oy) = (c as f64 * cw, h - (r + 1) as f64 * ch);
                let clip = format!("q 0 0 {cw:.3} {ch:.3} re W n\n");
                sheets.push(sheet(&mut d, cw, ch, &[(id, [1.0, 0.0, 0.0, 1.0, -ox, -oy])], &clip, "Q\n"));
            }
        }
    }
    finish(d, sheets)
}

/// All pages stacked into one tall page (for reading on screen or a web page).
pub fn single_long_page(doc: &Document) -> Result<Document> {
    let (mut d, forms) = prepared(doc)?;
    let w = forms.iter().fold(0.0f64, |a, f| a.max(f.1));
    let h: f64 = forms.iter().map(|f| f.2).sum();
    if h > 14_400.0 * 10.0 {
        return Err(GlyphbindError::InvalidArgument("Too long for one page".into()));
    }
    // ponytail: PDF pages above 200 inches (14 400 pt) are out of spec for some readers;
    // Acrobat shows them scaled. UserUnit could lift it if that matters.
    let mut y = h;
    let placed: Vec<_> = forms
        .iter()
        .map(|(id, fw, fh)| {
            y -= fh;
            (*id, [1.0, 0.0, 0.0, 1.0, (w - fw) / 2.0, y])
        })
        .collect();
    let s = sheet(&mut d, w, h, &placed, "", "");
    finish(d, vec![s])
}

/// Every page fitted (centred, aspect kept) onto paper of `size` points, e.g. A4.
pub fn scale_to_paper(doc: &Document, size: (f64, f64)) -> Result<Document> {
    if size.0 < 36.0 || size.1 < 36.0 {
        return Err(GlyphbindError::InvalidArgument("The paper is too small".into()));
    }
    let (mut d, forms) = prepared(doc)?;
    let real = |v: f64| Object::Real(v as f32);
    let old: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut maps = std::collections::HashMap::new();
    let mut links = Vec::new();
    for ((id, w, h), pid) in forms.into_iter().zip(&old) {
        // Landscape pages go on landscape paper.
        let (pw, ph) = if (w > h) != (size.0 > size.1) { (size.1, size.0) } else { size };
        let m = fit(w, h, 0.0, 0.0, pw, ph);
        // The new page takes the old one's place, so links and bookmarks still find it.
        let new = sheet(&mut d, pw, ph, &[(id, m)], "", "");
        let page = d.objects.remove(&new).unwrap_or(Object::Null);
        d.objects.insert(*pid, page);
        // From the old page's coordinates: the form's own matrix, then the fit.
        let f: Vec<f64> = d.get_object(id)?.as_stream()?.dict.get(b"Matrix")?.as_array()?.iter().filter_map(|v| v.as_float().ok()).map(f64::from).collect();
        let m = [f[0] * m[0], f[1] * m[3], f[2] * m[0], f[3] * m[3], f[4] * m[0] + m[4], f[5] * m[3] + m[5]];
        maps.insert(*pid, m);
        for a in crate::annotations::page_annots(doc, *pid) {
            let Ok(mut a) = deref(doc, &a).as_dict().cloned() else { continue };
            if a.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link") {
                continue;
            }
            for key in [b"Rect".as_slice(), b"QuadPoints"] {
                let Some(v) = a.get(key).ok().and_then(|v| deref(doc, v).as_array().ok()) else { continue };
                let v: Vec<f64> = v.iter().filter_map(|v| deref(doc, v).as_float().ok()).map(f64::from).collect();
                let v: Vec<Object> = v.chunks_exact(2).flat_map(|p| [real(m[0] * p[0] + m[2] * p[1] + m[4]), real(m[1] * p[0] + m[3] * p[1] + m[5])]).collect();
                a.set(key, v);
            }
            a.remove(b"P");
            a.remove(b"StructParent");
            links.push((*pid, d.add_object(a)));
        }
    }
    for pid in &old {
        let on: Vec<Object> = links.iter().filter(|l| l.0 == *pid).map(|l| l.1.into()).collect();
        if !on.is_empty() {
            d.get_dictionary_mut(*pid)?.set("Annots", on);
        }
    }
    let kept = doc.catalog()?;
    for key in [b"Outlines".as_slice(), b"Dests", b"OpenAction", b"PageLabels"] {
        if let Ok(v) = kept.get(key) {
            d.catalog_mut()?.set(key, v.clone());
        }
    }
    crate::outline::move_places(&mut d, &maps);
    finish(d, old)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_with(texts: &[&str]) -> Document {
        let mut doc = crate::pages::blank_document(300.0, 400.0);
        for p in 1..texts.len() as u32 {
            crate::pages::insert_blank_page(&mut doc, p, 300.0, 400.0).unwrap();
        }
        for (i, t) in texts.iter().enumerate() {
            if !t.is_empty() {
                crate::stamp::add_text_at(&mut doc, i as u32 + 1, 0.2, 0.5, t, &crate::stamp::TextStyle { size: 14.0, ..Default::default() }).unwrap();
            }
        }
        doc
    }

    #[test]
    fn blank_pages_go_and_separators_split() {
        let mut doc = doc_with(&["Chapter one", "", "Chapter two", ""]);
        assert_eq!(remove_blank_pages(&mut doc, 0.002).unwrap(), [2, 4]);
        assert_eq!(doc.get_pages().len(), 2);
        assert!(remove_blank_pages(&mut doc_with(&["", ""]), 0.002).is_err());
        // Blank separator sheets between three documents.
        let doc = doc_with(&["A1", "A2", "", "B1", "", "C1"]);
        let parts = split_at_separators(&doc, "split", true).unwrap();
        assert_eq!(parts.iter().map(|d| d.get_pages().len()).collect::<Vec<_>>(), [2, 1, 1]);
        // A QR separator sheet.
        let mut q = doc_with(&["X1", "", "Y1"]);
        crate::barcode::add_barcode_field_as(&mut q, 2, (0.2, 0.2), (0.8, 0.6), "sep", Some("GLYPHBIND SPLIT"), crate::barcode::Symbology::Qr).unwrap();
        crate::annotations::flatten(&mut q, true).unwrap();
        assert_eq!(separator_pages(&q, "split", false).unwrap(), [2]);
    }

    #[test]
    fn grid_long_page_and_paper() {
        let doc = doc_with(&["LEFT        RIGHT", "Second"]);
        let g = split_grid(&doc, 2, 1).unwrap();
        assert_eq!(g.get_pages().len(), 4);
        let mb = crate::inspect::page_box(&g, g.get_pages()[&1], b"MediaBox").unwrap();
        assert_eq!((mb[2] as i32, mb[3] as i32), (150, 400));
        let long = single_long_page(&doc).unwrap();
        assert_eq!(long.get_pages().len(), 1);
        let mb = crate::inspect::page_box(&long, long.get_pages()[&1], b"MediaBox").unwrap();
        assert_eq!((mb[2] as i32, mb[3] as i32), (300, 800));
        assert!(crate::text::page_text(&long, 1).contains("Second"));
        let a4 = scale_to_paper(&doc, (595.28, 841.89)).unwrap();
        let mb = crate::inspect::page_box(&a4, a4.get_pages()[&2], b"MediaBox").unwrap();
        assert_eq!((mb[2] as i32, mb[3] as i32), (595, 841));
        assert!(split_grid(&doc, 1, 1).is_err());
    }

    #[test]
    fn sideways_page_is_turned() {
        for turn in [0, 90, 180, 270] {
            turned_page_reads_upright(turn);
        }
    }

    fn turned_page_reads_upright(turn: i64) {
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        let lines: Vec<String> = (0..40).map(|i| format!("Line {i}: the olivine to ringwoodite transformation in shocked chondrites is a pressure indicator.")).collect();
        crate::stamp::add_text_block(&mut doc, 1, 0.08, 0.05, &lines, &crate::stamp::TextStyle { size: 10.0, ..Default::default() }, 18.0).unwrap();
        crate::pages::rotate_page(&mut doc, 1, turn).unwrap();
        // As a scan, and by its own text.
        let png = RenderSnapshot::from_document(&doc).unwrap().render_page(1, 200.0 / 72.0).unwrap().to_png().unwrap();
        let mut scan = crate::media::images_to_pdf(&[png]).unwrap();
        assert_eq!(turn_of_text(&scan, 1), None);
        assert_eq!(turn_of_text(&doc, 1), Some((360 - turn) % 360));
        for d in [&mut scan, &mut doc] {
            let r = auto_rotate(d).unwrap();
            assert_eq!(r, if turn == 0 { vec![] } else { vec![(1, 360 - turn)] });
        }
        // The publisher's note up the margin of a scan.
        let png = RenderSnapshot::from_document(&doc).unwrap().render_page(1, 200.0 / 72.0).unwrap().to_png().unwrap();
        let mut scan = crate::media::images_to_pdf(&[png]).unwrap();
        crate::pages::rotate_page(&mut scan, 1, 90).unwrap();
        crate::stamp::add_text_at(&mut scan, 1, 0.01, 0.01, &"Downloaded from the publisher's library, see the terms of use. ".repeat(5), &crate::stamp::TextStyle { size: 3.0, ..Default::default() }).unwrap();
        crate::pages::rotate_page(&mut scan, 1, 270).unwrap();
        assert_eq!(auto_rotate(&mut scan).unwrap(), vec![]);
    }
}
