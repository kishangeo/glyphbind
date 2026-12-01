//! Barcode (QR code) form fields, as Acrobat's Prepare Form barcode field: the code
//! holds the form's data (field names and values, tab-delimited) and is redrawn when
//! the data changes, so a returned paper copy can be read back by a scanner. A barcode
//! can also hold fixed text, e.g. a DOI or web address on a poster.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use qrcode::{Color, EcLevel, QrCode};

use crate::error::{GlyphbindError, Result};
use crate::forms::{add_field, list_fields, FieldKind, NewField};
use crate::inspect::encode_text_string;

/// Marks a barcode field: /GBBarcode /Form (form data) or the fixed text it encodes.
const MARK: &[u8] = b"GBBarcode";

fn bad(msg: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

/// The QR modules of `data` (row by row, true = dark) and the side length.
pub fn qr_modules(data: &str) -> Result<(Vec<bool>, usize)> {
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M)
        .or_else(|_| QrCode::with_error_correction_level(data.as_bytes(), EcLevel::L))
        .map_err(|_| bad(format!("Too much data for one QR code ({} bytes; about 2,900 fit)", data.len())))?;
    Ok((code.to_colors().into_iter().map(|c| c == Color::Dark).collect(), code.width()))
}

/// The barcode symbologies Acrobat's barcode fields offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbology {
    Qr,
    DataMatrix,
    Pdf417,
}

impl Symbology {
    pub const ALL: [Symbology; 3] = [Symbology::Qr, Symbology::DataMatrix, Symbology::Pdf417];

    pub fn label(self) -> &'static str {
        match self {
            Symbology::Qr => "QR code",
            Symbology::DataMatrix => "Data Matrix",
            Symbology::Pdf417 => "PDF417",
        }
    }

    pub fn from_name(s: &str) -> Option<Symbology> {
        match s.to_ascii_lowercase().replace([' ', '-'], "").as_str() {
            "qr" | "qrcode" => Some(Symbology::Qr),
            "datamatrix" | "dm" => Some(Symbology::DataMatrix),
            "pdf417" => Some(Symbology::Pdf417),
            _ => None,
        }
    }

    fn key(self) -> &'static [u8] {
        match self {
            Symbology::Qr => b"QRCode",
            Symbology::DataMatrix => b"DataMatrix",
            Symbology::Pdf417 => b"PDF417",
        }
    }
}

/// A code's modules: row by row (row 0 at the top, true = dark), its columns and rows, and
/// how tall a row is in module widths (PDF417 rows are 3 modules high).
pub fn modules(sym: Symbology, data: &str) -> Result<(Vec<bool>, usize, usize, f64)> {
    match sym {
        Symbology::Qr => qr_modules(data).map(|(d, n)| (d, n, n, 1.0)),
        Symbology::DataMatrix => {
            let code = datamatrix::DataMatrix::encode(data.as_bytes(), datamatrix::SymbolList::default()).map_err(|_| bad(format!("Too much data for one Data Matrix ({} bytes; about 1,500 fit)", data.len())))?;
            let bm = code.bitmap();
            let (w, h) = (bm.width(), bm.height());
            let mut dark = vec![false; w * h];
            for (x, y) in bm.pixels() {
                dark[y * w + x] = true;
            }
            Ok((dark, w, h, 1.0))
        }
        Symbology::Pdf417 => {
            // rxing (a port of ZXing) chooses the rows and columns; error correction level 2.
            let mut enc = rxing::pdf417::encoder::PDF417::new();
            enc.generateBarcodeLogic(data, 2).map_err(|e| bad(format!("PDF417: {e}")))?;
            // getMatrix lists the rows bottom first (ZXing's writer flips them back).
            let mut m = enc.getBarcodeMatrix().as_ref().ok_or_else(|| bad("PDF417: no code"))?.getMatrix();
            m.reverse();
            let (rows, cols) = (m.len(), m.first().map_or(0, |r| r.len()));
            Ok((m.into_iter().flatten().map(|v| v != 0).collect(), cols, rows, 3.0))
        }
    }
}

/// Appearance drawing a code of `data` centred in a w × h box (white background, quiet zone).
fn code_appearance(sym: Symbology, data: &str, w: f64, h: f64) -> Result<String> {
    let (dark, cols, rows, row_h) = modules(sym, data)?;
    let quiet = if sym == Symbology::Qr { 8.0 } else { 4.0 };
    let m = (w / (cols as f64 + quiet)).min(h / (rows as f64 * row_h + quiet));
    let (x0, y0) = ((w - m * cols as f64) / 2.0, (h - m * row_h * rows as f64) / 2.0);
    let mut ap = format!("1 g 0 0 {w:.3} {h:.3} re f 0 g");
    for row in 0..rows {
        let mut col = 0;
        while col < cols {
            if !dark[row * cols + col] {
                col += 1;
                continue;
            }
            let start = col;
            while col < cols && dark[row * cols + col] {
                col += 1;
            }
            // Row 0 is the top of the code.
            ap.push_str(&format!(" {:.3} {:.3} {:.3} {:.3} re", x0 + start as f64 * m, y0 + (rows - 1 - row) as f64 * m * row_h, (col - start) as f64 * m, m * row_h));
        }
    }
    ap.push_str(" f");
    Ok(ap)
}

fn symbology_of(doc: &Document, id: ObjectId) -> Symbology {
    match doc.get_dictionary(id).ok().and_then(|d| d.get(b"GBSymbology").ok()).and_then(|o| o.as_name().ok()) {
        Some(b"DataMatrix") => Symbology::DataMatrix,
        Some(b"PDF417") => Symbology::Pdf417,
        _ => Symbology::Qr,
    }
}

/// The form's data as a barcode holds it: field names on the first line and their
/// values on the second, tab-separated (barcode, signature and button fields left out).
pub fn form_data_text(doc: &Document) -> String {
    let fields: Vec<_> = list_fields(doc).into_iter().filter(|f| !matches!(f.kind, FieldKind::Signature | FieldKind::PushButton) && !is_barcode(doc, f.id)).collect();
    let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
    format!("{}\n{}", fields.iter().map(|f| clean(&f.name)).collect::<Vec<_>>().join("\t"), fields.iter().map(|f| clean(&f.value)).collect::<Vec<_>>().join("\t"))
}

fn is_barcode(doc: &Document, id: ObjectId) -> bool {
    doc.get_dictionary(id).is_ok_and(|d| d.has(MARK))
}

/// Draws `data` into the barcode field `id` and stores it as the field's value.
fn set_barcode(doc: &mut Document, id: ObjectId, data: &str) -> Result<()> {
    let rect: Vec<f64> = doc.get_dictionary(id)?.get(b"Rect").and_then(Object::as_array)?.iter().map(|v| v.as_float().map(f64::from).or_else(|_| v.as_i64().map(|i| i as f64)).unwrap_or(0.0)).collect();
    let (w, h) = ((rect[2] - rect[0]).abs(), (rect[3] - rect[1]).abs());
    let ap = code_appearance(symbology_of(doc, id), data, w, h)?;
    let form = doc.add_object(Stream::new(
        Dictionary::from_iter(vec![
            ("Type", Object::Name(b"XObject".to_vec())),
            ("Subtype", Object::Name(b"Form".to_vec())),
            ("BBox", Object::Array(vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)])),
        ]),
        ap.into_bytes(),
    ));
    let d = doc.get_dictionary_mut(id)?;
    d.set("V", encode_text_string(data));
    d.set("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(form))])));
    Ok(())
}

/// Adds a barcode field between two page-fraction corners. With `fixed` it holds that
/// text; without, the form's data, kept up to date by [`update_form_barcodes`].
pub fn add_barcode_field(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), name: &str, fixed: Option<&str>) -> Result<()> {
    add_barcode_field_as(doc, page, from, to, name, fixed, Symbology::Qr)
}

/// [`add_barcode_field`] in a chosen symbology (QR code, Data Matrix or PDF417).
pub fn add_barcode_field_as(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), name: &str, fixed: Option<&str>, sym: Symbology) -> Result<()> {
    if fixed.is_some_and(|t| t.trim().is_empty()) {
        return Err(bad("Type the text for the barcode"));
    }
    add_field(doc, page, from, to, NewField::Text, name)?;
    let id = list_fields(doc).into_iter().find(|f| f.name == name.trim()).map(|f| f.id).ok_or_else(|| bad("The field was not created"))?;
    {
        let d = doc.get_dictionary_mut(id)?;
        d.set("Ff", Object::Integer(1)); // read-only: the code is generated, not typed
        d.set(MARK, match fixed {
            Some(t) => encode_text_string(t.trim()),
            None => Object::Name(b"Form".to_vec()),
        });
        d.set("GBSymbology", Object::Name(sym.key().to_vec()));
        d.set("TU", encode_text_string(&if fixed.is_some() { sym.label().to_string() } else { format!("{} of this form's data", sym.label()) }));
    }
    let data = fixed.map(|t| t.trim().to_string()).unwrap_or_else(|| form_data_text(doc));
    set_barcode(doc, id, &data)
}

/// Redraws every form-data barcode with the current field values. Returns how many.
pub fn update_form_barcodes(doc: &mut Document) -> Result<usize> {
    let ids: Vec<ObjectId> = list_fields(doc).into_iter().map(|f| f.id).filter(|id| doc.get_dictionary(*id).ok().and_then(|d| d.get(MARK).ok()).and_then(|m| m.as_name().ok()) == Some(b"Form".as_slice())).collect();
    if ids.is_empty() {
        return Ok(0);
    }
    let data = form_data_text(doc);
    for id in &ids {
        // Unchanged data: leave the drawing alone.
        let current = list_fields(doc).into_iter().find(|f| f.id == *id).map(|f| f.value).unwrap_or_default();
        if current != data {
            set_barcode(doc, *id, &data)?;
        }
    }
    Ok(ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drawn_code_matches_its_modules_and_follows_the_form() {
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        add_field(&mut doc, 1, (0.1, 0.1), (0.6, 0.18), NewField::Text, "Sample").unwrap();
        add_barcode_field(&mut doc, 1, (0.5, 0.4), (0.9, 0.8), "Data code", None).unwrap();
        add_barcode_field(&mut doc, 1, (0.05, 0.5), (0.3, 0.75), "DOI", Some("https://doi.org/10.1186/s40645-025-00721-7")).unwrap();
        // Data Matrix and PDF417 codes decode back to their text.
        let (dm, w, _, _) = modules(Symbology::DataMatrix, "Katol L6, NWA 7031").unwrap();
        assert_eq!(datamatrix::DataMatrix::decode(&dm, w).unwrap(), b"Katol L6, NWA 7031");
        let (p, cols, rows, rh) = modules(Symbology::Pdf417, "Katol L6, NWA 7031").unwrap();
        assert_eq!((p.len(), rh), (cols * rows, 3.0));
        // Drawn 3 px per module (rows 9 px high) with a margin, a reader decodes it.
        let (mw, mh) = (cols * 3 + 60, rows * 9 + 60);
        let mut luma = vec![255u8; mw * mh];
        for y in 0..mh - 60 {
            for x in 0..mw - 60 {
                if p[(y / 9) * cols + x / 3] {
                    luma[(y + 30) * mw + x + 30] = 0;
                }
            }
        }
        let r = rxing::helpers::detect_in_luma(luma, mw as u32, mh as u32, Some(rxing::BarcodeFormat::PDF_417)).unwrap();
        assert_eq!(r.getText(), "Katol L6, NWA 7031");
        add_barcode_field_as(&mut doc, 1, (0.05, 0.8), (0.6, 0.95), "Label", Some("Katol L6"), Symbology::Pdf417).unwrap();
        assert!(list_fields(&doc).iter().any(|f| f.name == "Label" && f.value == "Katol L6"));

        let field = list_fields(&doc).into_iter().find(|f| f.name == "Sample").unwrap();
        crate::forms::set_field_value(&mut doc, &field, "Katol L6").unwrap();
        assert_eq!(update_form_barcodes(&mut doc).unwrap(), 1);
        let code = list_fields(&doc).into_iter().find(|f| f.name == "Data code").unwrap();
        assert_eq!(code.value, "Sample\nKatol L6");

        // Read the modules back from the rendered page and compare with the encoder's.
        let r: Vec<f64> = doc.get_dictionary(code.id).unwrap().get(b"Rect").unwrap().as_array().unwrap().iter().map(|v| v.as_float().unwrap() as f64).collect();
        crate::annotations::flatten(&mut doc, true).unwrap();
        let snap = crate::render::RenderSnapshot::from_document(&doc).unwrap();
        let scale = 4.0;
        let img = snap.render_page(1, scale).unwrap();
        let (dark, n) = qr_modules("Sample\nKatol L6").unwrap();
        // The field box in pixels (the page is 400 pt high; pixel rows run down).
        let s = scale as f64;
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        let m = w.min(h) / (n as f64 + 8.0);
        let (bx, by) = ((r[0] + (w - m * n as f64) / 2.0 - 4.0 * m) * s, (400.0 - r[3] + (h - m * n as f64) / 2.0 - 4.0 * m) * s);
        let m = m * s;
        let mut wrong = 0;
        for row in 0..n {
            for col in 0..n {
                let x = (bx + (4.0 + col as f64 + 0.5) * m) as usize;
                let y = (by + (4.0 + row as f64 + 0.5) * m) as usize;
                let px = img.rgba[(y * img.width as usize + x) * 4];
                if (px < 128) != dark[row * n + col] {
                    wrong += 1;
                }
            }
        }
        assert_eq!(wrong, 0, "{n}×{n} modules");
        assert!(qr_modules(&"x".repeat(5000)).is_err());
    }
}

