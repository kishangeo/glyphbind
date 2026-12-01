//! Export pages as TIFF (one multi-page file) and as PostScript / EPS (pages as
//! images at the chosen resolution, JPEG-compressed), for fax, press and layout
//! programs that want those formats.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use crate::error::{GlyphbindError, Result};
use crate::render::{RenderSnapshot, RenderedPage};

fn bad(msg: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

fn render(snapshot: &RenderSnapshot, page: u32, dpi: f32) -> Result<(RenderedPage, Vec<u8>)> {
    let img = snapshot.render_page(page, dpi / 72.0)?;
    let rgb: Vec<u8> = img.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    Ok((img, rgb))
}

/// The pages as one multi-page TIFF (RGB, Deflate-compressed) at `dpi`.
pub fn to_tiff(snapshot: &RenderSnapshot, pages: &[u32], dpi: f32) -> Result<Vec<u8>> {
    use tiff::encoder::{colortype, Compression, DeflateLevel, Rational, TiffEncoder};
    use tiff::tags::ResolutionUnit;
    let mut out = std::io::Cursor::new(Vec::new());
    let mut enc = TiffEncoder::new(&mut out).map_err(|e| bad(e.to_string()))?.with_compression(Compression::Deflate(DeflateLevel::default()));
    for &p in pages {
        let (img, rgb) = render(snapshot, p, dpi)?;
        let mut page = enc.new_image::<colortype::RGB8>(img.width, img.height).map_err(|e| bad(e.to_string()))?;
        let res = Rational { n: dpi.round() as u32, d: 1 };
        page.x_resolution(res.clone());
        page.y_resolution(res);
        page.resolution_unit(ResolutionUnit::Inch);
        page.write_data(&rgb).map_err(|e| bad(e.to_string()))?;
    }
    Ok(out.into_inner())
}

/// One page as a JPEG 2000 image (.jp2). `ratio` None = lossless; Some(r) = about r:1
/// compression with the irreversible 9/7 wavelet (Acrobat's quality levels).
pub fn to_jp2(snapshot: &RenderSnapshot, page: u32, dpi: f32, ratio: Option<f32>) -> Result<Vec<u8>> {
    let (img, rgb) = render(snapshot, page, dpi)?;
    let buf = image::RgbImage::from_raw(img.width, img.height, rgb).ok_or_else(|| bad("Bad page image"))?;
    let j = openjp2::Image::from_dynamic_image(&image::DynamicImage::ImageRgb8(buf));
    let mut params = openjp2::EncodeParameters::new().num_resolutions(6);
    if let Some(r) = ratio.filter(|r| *r > 1.0) {
        params = params.irreversible(true).layer_rate(r);
    }
    j.encode_jp2(params).map_err(|e| bad(format!("JPEG 2000: {e:?}")))
}

/// Adobe's ASCII85 encoding, ending with `~>`.
fn ascii85(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 5 / 4 + 80);
    let mut col = 0;
    let mut push = |s: &str, out: &mut String| {
        for c in s.chars() {
            out.push(c);
            col += 1;
            if col == 72 {
                out.push('\n');
                col = 0;
            }
        }
    };
    for chunk in data.chunks(4) {
        let mut b = [0u8; 4];
        b[..chunk.len()].copy_from_slice(chunk);
        let v = u32::from_be_bytes(b);
        if v == 0 && chunk.len() == 4 {
            push("z", &mut out);
            continue;
        }
        let mut digits = [0u8; 5];
        let mut n = v;
        for d in digits.iter_mut().rev() {
            *d = (n % 85) as u8 + b'!';
            n /= 85;
        }
        push(std::str::from_utf8(&digits[..chunk.len() + 1]).expect("ascii"), &mut out);
    }
    out.push_str("~>\n");
    out
}

/// The pages as PostScript (level 2), or as EPS when `eps` (one page only).
/// Each page is an image at `dpi`.
pub fn to_postscript(snapshot: &RenderSnapshot, pages: &[u32], dpi: f32, eps: bool) -> Result<Vec<u8>> {
    if pages.is_empty() {
        return Err(bad("No pages to export"));
    }
    if eps && pages.len() != 1 {
        return Err(bad("An EPS file holds one page: choose a single page"));
    }
    let mut body = String::new();
    let (mut max_w, mut max_h) = (0.0f64, 0.0f64);
    for (i, &p) in pages.iter().enumerate() {
        let (img, rgb) = render(snapshot, p, dpi)?;
        let (w, h) = (img.width as f64 * 72.0 / dpi as f64, img.height as f64 * 72.0 / dpi as f64);
        max_w = max_w.max(w);
        max_h = max_h.max(h);
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92).encode(&rgb, img.width, img.height, image::ExtendedColorType::Rgb8).map_err(|e| bad(e.to_string()))?;
        body.push_str(&format!("%%Page: {n} {n}\n", n = i + 1));
        if !eps {
            body.push_str(&format!("%%PageBoundingBox: 0 0 {} {}\n<< /PageSize [{w:.2} {h:.2}] >> setpagedevice\n", w.ceil(), h.ceil()));
        }
        body.push_str(&format!(
            "gsave\n{w:.3} {h:.3} scale\n/DeviceRGB setcolorspace\n<< /ImageType 1 /Width {iw} /Height {ih} /BitsPerComponent 8 /Decode [0 1 0 1 0 1] /ImageMatrix [{iw} 0 0 -{ih} 0 {ih}] /DataSource currentfile /ASCII85Decode filter /DCTDecode filter >> image\n",
            iw = img.width,
            ih = img.height
        ));
        body.push_str(&ascii85(&jpeg));
        body.push_str("grestore\n");
        if !eps {
            body.push_str("showpage\n");
        }
    }
    let mut out = String::from(if eps { "%!PS-Adobe-3.0 EPSF-3.0\n" } else { "%!PS-Adobe-3.0\n" });
    out.push_str(&format!("%%Creator: Glyphbind\n%%BoundingBox: 0 0 {} {}\n%%LanguageLevel: 2\n%%Pages: {}\n%%EndComments\n", max_w.ceil(), max_h.ceil(), pages.len()));
    out.push_str(&body);
    out.push_str("%%EOF\n");
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg2000_pages_decode_back() {
        let mut doc = crate::pages::blank_document(200.0, 100.0);
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.2, &["Katol L6".to_string()], &crate::stamp::TextStyle { size: 20.0, ..Default::default() }, 24.0).unwrap();
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        for ratio in [None, Some(20.0)] {
            let jp2 = to_jp2(&snap, 1, 72.0, ratio).unwrap();
            assert_eq!(&jp2[4..8], b"jP  ");
            let back = openjp2::Image::from_bytes(&jp2).unwrap();
            assert_eq!((back.width(), back.height()), (200, 100));
        }
    }

    #[test]
    fn ascii85_matches_the_reference() {
        // The classic example from the PostScript manual's encoding (spot-checked values).
        assert_eq!(ascii85(b"Man "), "9jqo^~>\n");
        assert_eq!(ascii85(&[0, 0, 0, 0]), "z~>\n");
        assert_eq!(ascii85(b"M"), "9`~>\n");
    }

    #[test]
    fn tiff_and_postscript_files() {
        let mut doc = crate::pages::blank_document(200.0, 100.0);
        crate::pages::insert_blank_page(&mut doc, 1, 100.0, 200.0).unwrap();
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let tiff = to_tiff(&snap, &[1, 2], 72.0).unwrap();
        let mut dec = tiff::decoder::Decoder::new(std::io::Cursor::new(&tiff)).unwrap();
        assert_eq!(dec.dimensions().unwrap(), (200, 100));
        assert!(dec.more_images());
        dec.next_image().unwrap();
        assert_eq!(dec.dimensions().unwrap(), (100, 200));

        let ps = String::from_utf8(to_postscript(&snap, &[1, 2], 72.0, false).unwrap()).unwrap();
        assert!(ps.starts_with("%!PS-Adobe-3.0\n") && ps.contains("%%Pages: 2") && ps.matches("showpage").count() == 2);
        let eps = String::from_utf8(to_postscript(&snap, &[2], 72.0, true).unwrap()).unwrap();
        assert!(eps.contains("EPSF-3.0") && eps.contains("%%BoundingBox: 0 0 100 200") && !eps.contains("showpage"));
        assert!(to_postscript(&snap, &[1, 2], 72.0, true).is_err());
    }
}
