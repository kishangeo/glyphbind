//! Page clean-up tools (as in Stirling-PDF): blank pages, pages turned by their text,
//! separator sheets, cutting pages into a grid, one long page, and one paper size.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::Path;

use lopdf::Document;

use crate::error::{GlyphbindError, Result};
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

/// Tesseract's orientation detection: degrees the page must turn clockwise to read upright.
fn osd_rotation(tesseract: &Path, png: &[u8]) -> Option<i64> {
    let dir = std::env::temp_dir().join(format!("glyphbind-osd-{}-{}", std::process::id(), png.len()));
    std::fs::create_dir_all(&dir).ok()?;
    let img = dir.join("page.png");
    std::fs::write(&img, png).ok()?;
    let mut cmd = std::process::Command::new(tesseract);
    cmd.arg(&img).arg("stdout").args(["--psm", "0", "-l", "osd"]);
    crate::ocr::with_tessdata(&mut cmd);
    crate::ocr::hide_window(&mut cmd);
    let out = cmd.output().ok();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out?.stdout).into_owned();
    let conf: f64 = text.lines().find_map(|l| l.strip_prefix("Orientation confidence:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
    let rot: i64 = text.lines().find_map(|l| l.strip_prefix("Rotate:")).and_then(|v| v.trim().parse().ok())?;
    // Low confidence (pictures, little text): leave the page alone.
    (conf >= 5.0).then_some(rot)
}

/// Turns pages whose text runs sideways or upside down so it reads upright (read both
/// ways; Tesseract's orientation detection when it is given). Returns (page, degrees turned) for each page changed.
pub fn auto_rotate(doc: &mut Document, tesseract: &Path) -> Result<Vec<(u32, i64)>> {
    let snap = RenderSnapshot::from_document(doc)?;
    let mut done = Vec::new();
    for p in 1..=doc.get_pages().len() as u32 {
        // 300 dpi grayscale: at 150 dpi in colour Tesseract's confidence was low and a
        // sparse page could come out upside down.
        let img = snap.render_page(p, 300.0 / 72.0)?;
        let luma: Vec<u8> = img.rgba.as_chunks::<4>().0.iter().map(|px| ((px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000) as u8).collect();
        if crate::ocr::is_built_in(tesseract) {
            if let Some(r) = crate::reader::orientation(&crate::reader::Picture::from_page(&img))?.filter(|r| *r != 0) {
                crate::pages::rotate_page(doc, p, r)?;
                done.push((p, r));
            }
            continue;
        }
        let mut png = Vec::new();
        image::GrayImage::from_raw(img.width, img.height, luma).ok_or_else(|| GlyphbindError::InvalidArgument("Bad page picture".into()))?.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?;
        if let Some(r) = osd_rotation(tesseract, &png).filter(|r| r % 360 != 0) {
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
    let mut out = Vec::new();
    for p in 1..=doc.get_pages().len() as u32 {
        let img = snap.render_page(p, 150.0 / 72.0)?;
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
    let mut sheets = Vec::new();
    for (id, w, h) in forms {
        // Landscape pages go on landscape paper.
        let (pw, ph) = if (w > h) != (size.0 > size.1) { (size.1, size.0) } else { size };
        let m = fit(w, h, 0.0, 0.0, pw, ph);
        sheets.push(sheet(&mut d, pw, ph, &[(id, m)], "", ""));
    }
    finish(d, sheets)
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
            turned_page_reads_upright(crate::ocr::built_in(), turn);
        }
    }

    #[test]
    #[ignore = "needs Tesseract with osd.traineddata"]
    fn sideways_page_is_turned_by_tesseract() {
        turned_page_reads_upright(crate::ocr::find_tesseract().unwrap(), 90);
    }

    fn turned_page_reads_upright(tess: std::path::PathBuf, turn: i64) {
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        let lines: Vec<String> = (0..40).map(|i| format!("Line {i}: the olivine to ringwoodite transformation in shocked chondrites is a pressure indicator.")).collect();
        crate::stamp::add_text_block(&mut doc, 1, 0.08, 0.05, &lines, &crate::stamp::TextStyle { size: 10.0, ..Default::default() }, 18.0).unwrap();
        crate::pages::rotate_page(&mut doc, 1, turn).unwrap();
        let r = auto_rotate(&mut doc, &tess).unwrap();
        assert_eq!(r, if turn == 0 { vec![] } else { vec![(1, 360 - turn)] });
    }
}
