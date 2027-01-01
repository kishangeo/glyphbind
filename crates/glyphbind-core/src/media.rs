//! Images: place JPEG/PNG images on pages and build PDFs from images.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inherited_attr};

fn bad(msg: &str) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

/// Width, height and colour components from a JPEG's SOF marker.
fn jpeg_info(data: &[u8]) -> Option<(u32, u32, u8, bool)> {
    let mut i = 2;
    let mut adobe = false;
    while i + 9 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        if marker == 0xEE && data.get(i + 4..i + 9) == Some(b"Adobe") {
            adobe = true;
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            let h = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            let w = u16::from_be_bytes([data[i + 7], data[i + 8]]) as u32;
            return Some((w, h, data[i + 9], adobe));
        }
        i += 2 + len;
    }
    None
}

fn flate(data: Vec<u8>, dict: Dictionary) -> Stream {
    let mut s = Stream::new(dict, data);
    let _ = s.compress();
    s
}

fn image_dict(w: u32, h: u32, cs: &str) -> Dictionary {
    Dictionary::from_iter(vec![
        ("Type", Object::Name(b"XObject".to_vec())),
        ("Subtype", Object::Name(b"Image".to_vec())),
        ("Width", Object::Integer(w as i64)),
        ("Height", Object::Integer(h as i64)),
        ("ColorSpace", Object::Name(cs.as_bytes().to_vec())),
        ("BitsPerComponent", Object::Integer(8)),
    ])
}

/// Adds a JPEG or PNG as an image XObject. Returns its id and pixel size.
pub fn embed_image(doc: &mut Document, data: &[u8]) -> Result<(ObjectId, u32, u32)> {
    let turned = upright(data);
    let data = turned.as_deref().unwrap_or(data);
    if data.starts_with(&[0xFF, 0xD8]) {
        let (w, h, comps, adobe) = jpeg_info(data).ok_or_else(|| bad("Unreadable JPEG"))?;
        let cs = match comps {
            1 => "DeviceGray",
            3 => "DeviceRGB",
            4 => "DeviceCMYK",
            _ => return Err(bad("Unsupported JPEG colour format")),
        };
        let mut dict = image_dict(w, h, cs);
        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        if comps == 4 && adobe {
            // Adobe-written CMYK JPEGs store inverted values.
            dict.set("Decode", Object::Array([1, 0, 1, 0, 1, 0, 1, 0].map(Object::Integer).to_vec()));
        }
        let id = doc.add_object(Stream::new(dict, data.to_vec()));
        return Ok((id, w, h));
    }
    if data.starts_with(b"\x89PNG") {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|e| bad(&format!("Unreadable PNG: {e}")))?;
        let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad("PNG too large"))?];
        let info = reader.next_frame(&mut buf).map_err(|e| bad(&format!("Unreadable PNG: {e}")))?;
        buf.truncate(info.buffer_size());
        let (w, h) = (info.width, info.height);
        let (color, alpha): (Vec<u8>, Option<Vec<u8>>) = match info.color_type {
            png::ColorType::Rgb => (buf, None),
            png::ColorType::Grayscale => (buf, None),
            png::ColorType::Rgba => (
                buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
                Some(buf.chunks_exact(4).map(|p| p[3]).collect()),
            ),
            png::ColorType::GrayscaleAlpha => (buf.chunks_exact(2).map(|p| p[0]).collect(), Some(buf.chunks_exact(2).map(|p| p[1]).collect())),
            png::ColorType::Indexed => return Err(bad("Unsupported PNG palette")),
        };
        let cs = if matches!(info.color_type, png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha) { "DeviceGray" } else { "DeviceRGB" };
        let mut dict = image_dict(w, h, cs);
        if let Some(a) = alpha.filter(|a| a.iter().any(|v| *v != 255)) {
            let smask = doc.add_object(flate(a, image_dict(w, h, "DeviceGray")));
            dict.set("SMask", Object::Reference(smask));
        }
        let id = doc.add_object(flate(color, dict));
        return Ok((id, w, h));
    }
    Err(bad("Only JPEG and PNG images are supported"))
}

/// Draws `ops` (user space) over a page, with extra XObjects in its resources.
pub(crate) fn append_raw(doc: &mut Document, page_id: ObjectId, xobjects: &[(String, ObjectId)], ops: String) -> Result<()> {
    let mut res = match inherited_attr(doc, page_id, b"Resources").map(|o| deref(doc, o)) {
        Some(Object::Dictionary(r)) => r.clone(),
        _ => Dictionary::new(),
    };
    let mut xo = match res.get(b"XObject").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(x)) => x.clone(),
        _ => Dictionary::new(),
    };
    for (name, id) in xobjects {
        xo.set(name.as_bytes().to_vec(), Object::Reference(*id));
    }
    res.set("XObject", Object::Dictionary(xo));
    let existing: Vec<Object> = match doc.get_dictionary(page_id)?.get(b"Contents") {
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(arr)) => arr.clone(),
            _ => vec![Object::Reference(*r)],
        },
        Ok(Object::Array(arr)) => arr.clone(),
        _ => vec![],
    };
    let save = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let tail = doc.add_object(Stream::new(Dictionary::new(), format!("\nQ\n{ops}").into_bytes()));
    let mut contents = vec![Object::Reference(save)];
    contents.extend(existing);
    contents.push(Object::Reference(tail));
    let page = doc.get_dictionary_mut(page_id)?;
    page.set("Contents", Object::Array(contents));
    page.set("Resources", Object::Dictionary(res));
    Ok(())
}

/// Places an image inside the box between two page-fraction corners, keeping its
/// aspect ratio. The image stays upright as the page is displayed.
pub fn add_image(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), data: &[u8]) -> Result<()> {
    add_image_with_opacity(doc, page, from, to, data, 1.0)
}

/// `add_image` see-through: `opacity` 0–1 (below 1 the image is an overlay, e.g. an EBSD map
/// over the BSE image of the same area, lined up by moving and resizing it).
pub fn add_image_with_opacity(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), data: &[u8], opacity: f64) -> Result<()> {
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    let page_id = *pages.get(&page).ok_or(GlyphbindError::InvalidPage { page, total })?;
    let (img, w, h) = embed_image(doc, data)?;
    let (_, m, pw, ph) = crate::stamp::page_frame(doc, page_id);
    // Work in displayed coordinates (origin bottom-left), then map with the page matrix.
    let (u0, u1) = (from.0.min(to.0) * pw, from.0.max(to.0) * pw);
    let (v0, v1) = ((1.0 - from.1.max(to.1)) * ph, (1.0 - from.1.min(to.1)) * ph);
    let (bw, bh) = (u1 - u0, v1 - v0);
    if bw < 4.0 || bh < 4.0 {
        return Err(bad("Drag out the area for the image"));
    }
    let scale = (bw / w as f64).min(bh / h as f64);
    let (iw, ih) = (w as f64 * scale, h as f64 * scale);
    let (x, y) = (u0 + (bw - iw) / 2.0, v0 + (bh - ih) / 2.0);
    let name = format!("GBim{}", img.0);
    // A see-through image gets its own transparency setting in the page's resources (drawn
    // straight on the page, so Select image can still move and resize it).
    let gs = (opacity < 1.0).then(|| format!("GBgs{}", img.0));
    let ops = format!(
        "q {} {} {} {} {} {} cm {}{iw:.3} 0 0 {ih:.3} {x:.3} {y:.3} cm /{name} Do Q
",
        m[0], m[1], m[2], m[3], m[4], m[5],
        gs.as_ref().map(|g| format!("/{g} gs ")).unwrap_or_default()
    );
    append_raw(doc, page_id, &[(name, img)], ops)?;
    if let Some(g) = gs {
        let a = Object::Real(opacity.clamp(0.0, 1.0) as f32);
        let state = Dictionary::from_iter(vec![("Type", Object::Name(b"ExtGState".to_vec())), ("ca", a.clone()), ("CA", a)]);
        let mut ext = match doc.get_dictionary(page_id)?.get(b"Resources").and_then(Object::as_dict).and_then(|r| r.get(b"ExtGState")).map(|o| deref(doc, o).clone()) {
            Ok(Object::Dictionary(d)) => d,
            _ => Dictionary::new(),
        };
        ext.set(g.into_bytes(), Object::Dictionary(state));
        if let Ok(Object::Dictionary(res)) = doc.get_dictionary_mut(page_id)?.get_mut(b"Resources") {
            res.set("ExtGState", Object::Dictionary(ext));
        }
    }
    Ok(())
}

/// A phone stores a photo as the camera sees it, with a note how to turn it (EXIF) that a PDF does
/// not know: the photo turned that way. None when it is upright already.
fn upright(data: &[u8]) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut d = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(data)).ok()?;
    let turn = d.orientation().ok().filter(|t| *t != image::metadata::Orientation::NoTransforms)?;
    let mut img = image::DynamicImage::from_decoder(d).ok()?;
    img.apply_orientation(turn);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode_image(&img).ok()?;
    Some(out)
}

/// A new PDF with one page per image (96 dpi, so photos are not huge).
pub fn images_to_pdf(images: &[Vec<u8>]) -> Result<Document> {
    image_pages(images, |_| 0.75)
}

/// A new PDF with one page per photographed sheet, as long as A4 paper.
pub fn photos_to_pdf(photos: &[Vec<u8>]) -> Result<Document> {
    image_pages(photos, |longest| 842.0 / longest as f64)
}

/// `size` gives the points a pixel is on the page, from the longer side of the picture.
fn image_pages(images: &[Vec<u8>], size: impl Fn(u32) -> f64) -> Result<Document> {
    if images.is_empty() {
        return Err(bad("No images given"));
    }
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for data in images {
        let (img, w, h) = embed_image(&mut doc, data)?;
        let pt = size(w.max(h).max(1));
        let (pw, ph) = (w as f64 * pt, h as f64 * pt);
        let content = doc.add_object(Stream::new(Dictionary::new(), format!("q {pw:.3} 0 0 {ph:.3} 0 0 cm /Im0 Do Q").into_bytes()));
        let page = doc.add_object(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Page".to_vec())),
            ("Parent", Object::Reference(pages_id)),
            ("MediaBox", Object::Array(vec![0.into(), 0.into(), Object::Real(pw as f32), Object::Real(ph as f32)])),
            (
                "Resources",
                Object::Dictionary(Dictionary::from_iter(vec![(
                    "XObject",
                    Object::Dictionary(Dictionary::from_iter(vec![("Im0", Object::Reference(img))])),
                )])),
            ),
            ("Contents", Object::Reference(content)),
        ]));
        kids.push(Object::Reference(page));
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(kids)),
            ("Count", Object::Integer(count)),
        ])),
    );
    let catalog = doc.add_object(Dictionary::from_iter(vec![("Type", Object::Name(b"Catalog".to_vec())), ("Pages", Object::Reference(pages_id))]));
    doc.trailer.set("Root", catalog);
    Ok(doc)
}

// ---------------------------------------------------------------------------
// Editing images that are already on a page.

use crate::text::{invert, mat_mul, page_content, set_page_content, PlacedImage};
pub use crate::text::page_images;
use lopdf::content::Operation;

fn editable(doc: &Document, page: u32, op_index: usize) -> Result<(ObjectId, Vec<Operation>, Dictionary, PlacedImage)> {
    let img = page_images(doc, page)?
        .into_iter()
        .find(|i| i.op_index == Some(op_index))
        .ok_or_else(|| bad("That image is inside a graphics group and cannot be edited directly"))?;
    let (id, ops, res) = page_content(doc, page)?;
    Ok((id, ops, res, img))
}

/// Lines up an overlay image with the picture under it from two features seen on both:
/// `clicks` are page fractions, in order: feature A on the overlay, A underneath, feature B on
/// the overlay, B underneath. The overlay is the topmost movable image under the first click;
/// it is moved and scaled evenly (not rotated) so both features meet. Returns the scale used.
pub fn align_image(doc: &mut Document, page: u32, clicks: [(f64, f64); 4]) -> Result<f64> {
    let u: Vec<(f64, f64)> = clicks.iter().map(|(x, y)| crate::stamp::page_frac_to_user(doc, page, *x, *y)).collect::<Result<_>>()?;
    let (a_ov, a_base, b_ov, b_base) = (u[0], u[1], u[2], u[3]);
    let inside = |b: &[f64; 4], p: (f64, f64)| p.0 >= b[0] && p.0 <= b[2] && p.1 >= b[1] && p.1 <= b[3];
    let img = crate::text::page_images(doc, page)?
        .into_iter()
        .rev()
        .find(|i| i.op_index.is_some() && inside(&i.bbox, a_ov))
        .ok_or_else(|| bad("Click a feature on the overlay image first"))?;
    let d = |p: (f64, f64), q: (f64, f64)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
    let (dov, dbase) = (d(a_ov, b_ov), d(a_base, b_base));
    if dov < 1.0 || dbase < 1.0 {
        return Err(bad("Choose two features further apart"));
    }
    let s = dbase / dov;
    let map = |p: (f64, f64)| (a_base.0 + s * (p.0 - a_ov.0), a_base.1 + s * (p.1 - a_ov.1));
    let (p0, p1) = (map((img.bbox[0], img.bbox[1])), map((img.bbox[2], img.bbox[3])));
    move_image(doc, page, img.op_index.unwrap(), [p0.0.min(p1.0), p0.1.min(p1.1), p0.0.max(p1.0), p0.1.max(p1.1)])?;
    Ok(s)
}

/// Moves / resizes an image so it fills `new_bbox` (user space), keeping any
/// rotation or mirroring it had.
pub fn move_image(doc: &mut Document, page: u32, op_index: usize, new_bbox: [f64; 4]) -> Result<()> {
    let (_, _, _, img) = editable(doc, page, op_index)?;
    let o = img.bbox;
    let (ow, oh) = (o[2] - o[0], o[3] - o[1]);
    if ow <= 0.0 || oh <= 0.0 || new_bbox[2] - new_bbox[0] < 1.0 || new_bbox[3] - new_bbox[1] < 1.0 {
        return Err(bad("The image would be too small"));
    }
    let (sx, sy) = ((new_bbox[2] - new_bbox[0]) / ow, (new_bbox[3] - new_bbox[1]) / oh);
    // S maps the old box onto the new one in user space.
    transform_image(doc, page, op_index, [sx, 0.0, 0.0, sy, new_bbox[0] - o[0] * sx, new_bbox[1] - o[1] * sy])
}

/// Flips and quarter turns of an image (Acrobat's Edit → image flip / rotate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageTurn {
    FlipHorizontal,
    FlipVertical,
    Clockwise,
    CounterClockwise,
}

/// Flips or turns one image drawing about its centre.
pub fn turn_image(doc: &mut Document, page: u32, op_index: usize, turn: ImageTurn) -> Result<()> {
    let (_, _, _, img) = editable(doc, page, op_index)?;
    let b = img.bbox;
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let s = match turn {
        ImageTurn::FlipHorizontal => [-1.0, 0.0, 0.0, 1.0, 2.0 * cx, 0.0],
        ImageTurn::FlipVertical => [1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * cy],
        ImageTurn::Clockwise => [0.0, -1.0, 1.0, 0.0, cx - cy, cy + cx],
        ImageTurn::CounterClockwise => [0.0, 1.0, -1.0, 0.0, cx + cy, cy - cx],
    };
    transform_image(doc, page, op_index, s)
}

/// Applies the user-space transform `s` to one image drawing: the extra `cm` must turn
/// CTM into CTM×S, i.e. M = CTM × S × CTM⁻¹.
fn transform_image(doc: &mut Document, page: u32, op_index: usize, s: [f64; 6]) -> Result<()> {
    let (pid, mut ops, _, img) = editable(doc, page, op_index)?;
    let inv = invert(&img.ctm).ok_or_else(|| bad("Degenerate image placement"))?;
    let m = mat_mul(&mat_mul(&img.ctm, &s), &inv);
    let do_op = ops[op_index].clone();
    let cm = Operation::new("cm", m.iter().map(|v| Object::Real(*v as f32)).collect());
    ops.splice(op_index..=op_index, [Operation::new("q", vec![]), cm, do_op, Operation::new("Q", vec![])]);
    set_page_content(doc, pid, ops)
}

/// Removes one image drawing from a page.
pub fn delete_image(doc: &mut Document, page: u32, op_index: usize) -> Result<()> {
    let (pid, mut ops, _, _) = editable(doc, page, op_index)?;
    ops.remove(op_index);
    set_page_content(doc, pid, ops)?;
    doc.prune_objects();
    Ok(())
}

/// Swaps an image for a JPEG/PNG file, in the same place and size.
pub fn replace_image(doc: &mut Document, page: u32, op_index: usize, data: &[u8]) -> Result<()> {
    let (pid, mut ops, mut res, _) = editable(doc, page, op_index)?;
    let (new_id, _, _) = embed_image(doc, data)?;
    let name = format!("GBim{}", new_id.0);
    let mut xo = match res.get(b"XObject").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(x)) => x.clone(),
        _ => Dictionary::new(),
    };
    xo.set(name.as_bytes().to_vec(), Object::Reference(new_id));
    res.set("XObject", Object::Dictionary(xo));
    ops[op_index].operands = vec![Object::Name(name.into_bytes())];
    doc.get_dictionary_mut(pid)?.set("Resources", Object::Dictionary(res));
    set_page_content(doc, pid, ops)?;
    doc.prune_objects();
    Ok(())
}

fn stream_filters(s: &Stream) -> Vec<Vec<u8>> {
    match s.dict.get(b"Filter") {
        Ok(Object::Name(n)) => vec![n.clone()],
        Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_name().ok().map(<[u8]>::to_vec)).collect(),
        _ => vec![],
    }
}

/// CMYK samples (0 = no ink) as the colours the page shows. The plain formula, (1 - C)(1 - K), is far too
/// dark and garish for that, so these lie between the colours that PDFium shows for the 5 × 5 × 5 × 5
/// mixtures of 0, 25, 50, 75 and 100 % of each ink.
pub(crate) fn cmyk_to_rgb(data: &[u8]) -> Vec<u8> {
    static SHOWN: &[u8; 1875] = include_bytes!("../assets/cmyk.bin");
    let colour = |inks: &[u8; 4]| {
        if *inks == [0; 4] {
            return [255; 3];
        }
        let at = inks.map(|v| (v as usize * 4 / 255).min(3)); // the step below, and how far above it:
        let above: [f32; 4] = std::array::from_fn(|j| inks[j] as f32 * 4.0 / 255.0 - at[j] as f32);
        let mut rgb = [0.5f32; 3];
        for corner in 0..16 {
            let (mut i, mut share) = (0, 1.0);
            for (j, step) in [375, 75, 15, 3].into_iter().enumerate() {
                let up = corner >> j & 1;
                i += (at[j] + up) * step;
                share *= if up == 1 { above[j] } else { 1.0 - above[j] };
            }
            for (c, v) in rgb.iter_mut().enumerate() {
                *v += share * SHOWN[i + c] as f32;
            }
        }
        rgb.map(|v| v as u8)
    };
    data.as_chunks::<4>().0.iter().flat_map(colour).collect()
}

/// The colour space of a palette image with its colours (as RGB) put through `conv` into `space`:
/// the pixels stay as they are, whatever their depth. None for other images.
pub(crate) fn palette_through(doc: &Document, s: &Stream, space: &str, conv: &dyn Fn([u8; 3]) -> Vec<u8>) -> Option<Object> {
    let (_, palette) = color_info(doc, s)?;
    let colours: Vec<u8> = palette?.as_chunks::<3>().0.iter().flat_map(|p| conv(*p)).collect();
    let hival = deref(doc, s.dict.get(b"ColorSpace").ok()?).as_array().ok()?.get(2)?.clone();
    Some(Object::Array(vec![Object::Name(b"Indexed".to_vec()), Object::Name(space.as_bytes().to_vec()), hival, Object::String(colours, lopdf::StringFormat::Hexadecimal)]))
}

/// A CMYK JPEG's samples as stored (0 = no ink), four a pixel; None for other JPEGs.
fn cmyk_jpeg(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let mut d = zune_jpeg::JpegDecoder::new(ZCursor::new(data));
    d.decode_headers().ok()?;
    let space = d.input_colorspace()?;
    if d.info()?.components != 4 {
        return None;
    }
    d.set_options(DecoderOptions::default().jpeg_set_out_colorspace(space));
    let mut px = d.decode().ok()?;
    if space == ColorSpace::YCCK {
        for c in px.chunks_exact_mut(4) {
            let (y, cb, cr) = (c[0] as f32, c[1] as f32, c[2] as f32);
            c[0] = (434.456 - y - 1.402 * cr) as u8;
            c[1] = (119.541 - y + 0.344 * cb + 0.714 * cr) as u8;
            c[2] = (481.816 - y - 1.772 * cb) as u8;
        }
    }
    let (w, h) = d.dimensions()?;
    Some((w as u32, h as u32, px))
}

/// Number of colour components of an image's colour space, and an RGB palette for /Indexed.
fn color_info(doc: &Document, s: &Stream) -> Option<(usize, Option<Vec<u8>>)> {
    let cs = deref(doc, s.dict.get(b"ColorSpace").ok()?);
    match cs {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" => Some((1, None)),
            b"DeviceRGB" | b"CalRGB" => Some((3, None)),
            b"DeviceCMYK" => Some((4, None)),
            _ => None,
        },
        Object::Array(a) => match a.first().and_then(|o| o.as_name().ok()) {
            Some(b"ICCBased") => {
                let n = deref(doc, a.get(1)?).as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok()? as usize;
                Some((n, None))
            }
            Some(b"Indexed") => {
                let base = match deref(doc, a.get(1)?) {
                    Object::Name(n) if n == b"DeviceRGB" || n == b"CalRGB" => 3,
                    Object::Name(n) if n == b"DeviceGray" || n == b"CalGray" => 1,
                    Object::Name(n) if n == b"DeviceCMYK" => 4,
                    Object::Array(b) if b.first().and_then(|o| o.as_name().ok()) == Some(b"CalRGB") => 3,
                    Object::Array(b) if b.first().and_then(|o| o.as_name().ok()) == Some(b"ICCBased") => {
                        deref(doc, b.get(1)?).as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok()? as usize
                    }
                    _ => return None,
                };
                let lookup = match deref(doc, a.get(3)?) {
                    Object::String(b, _) => b.clone(),
                    Object::Stream(st) => st.decompressed_content().unwrap_or_else(|_| st.content.clone()),
                    _ => return None,
                };
                let rgb: Vec<u8> = match base {
                    3 => lookup,
                    4 => cmyk_to_rgb(&lookup),
                    _ => lookup.iter().flat_map(|g| [*g, *g, *g]).collect(),
                };
                Some((1, Some(rgb)))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Gives `dict`, an image made anew from the pixels of `s`, its colour space: the profile it had,
/// if the pixels are still its samples (micrographs with a "Dot Gain 20%" profile come out darker
/// without it).
fn set_space(doc: &Document, s: &Stream, dict: &mut Dictionary, ch: u8) {
    let jpx = stream_filters(s).last().is_some_and(|f| f == b"JPXDecode");
    if jpx || !matches!(color_info(doc, s), Some((n, None)) if n == ch as usize) {
        dict.set("ColorSpace", Object::Name(if ch == 1 { b"DeviceGray".to_vec() } else { b"DeviceRGB".to_vec() }));
    }
}

/// The decode parameters of a stream's last filter.
fn last_parms<'a>(doc: &'a Document, s: &'a Stream) -> Option<&'a Dictionary> {
    match s.dict.get(b"DecodeParms").ok().map(|o| deref(doc, o)) {
        Some(Object::Dictionary(d)) => Some(d),
        Some(Object::Array(a)) => a.last().and_then(|o| deref(doc, o).as_dict().ok()),
        _ => None,
    }
}

/// JPEG 2000, JBIG2 and CCITT fax images (hayro's decoders), as gray or RGB.
fn decode_special(doc: &Document, s: &Stream, filter: &[u8], w: u32, h: u32) -> Result<(u32, u32, u8, Vec<u8>)> {
    let parms = last_parms(doc, s);
    let inverted = s.dict.get(b"Decode").and_then(Object::as_array).ok().and_then(|d| d.first()).and_then(|v| v.as_float().ok()) == Some(1.0);
    let finish = |mut px: Vec<u8>| {
        if inverted {
            px.iter_mut().for_each(|v| *v = 255 - *v);
        }
        Ok((w, h, 1u8, px))
    };
    match filter {
        b"JPXDecode" => {
            let img = hayro_jpeg2000::Image::new(&s.content, &hayro_jpeg2000::DecodeSettings::default()).map_err(|e| bad(&format!("JPEG 2000: {e:?}")))?;
            let (iw, ih, alpha) = (img.width(), img.height(), img.has_alpha());
            let n = img.color_space().num_channels() as usize;
            let mut ctx = hayro_jpeg2000::DecoderContext::default();
            let data = img.decode(&mut ctx).map_err(|e| bad(&format!("JPEG 2000: {e:?}")))?.data_u8();
            let stride = n + alpha as usize;
            let px: Vec<u8> = match n {
                1 => data.chunks_exact(stride).map(|p| p[0]).collect(),
                3 => data.chunks_exact(stride).flat_map(|p| [p[0], p[1], p[2]]).collect(),
                4 => data.chunks_exact(stride).flat_map(|p| { let k = 255 - p[3] as u32; [p[0], p[1], p[2]].map(|c| ((255 - c as u32) * k / 255) as u8) }).collect(),
                _ => return Err(bad("JPEG 2000 image with an unusual colour space")),
            };
            Ok((iw, ih, if n == 1 { 1 } else { 3 }, px))
        }
        b"JBIG2Decode" => {
            let settings = hayro_jbig2::DecodeSettings::default();
            let globals = parms.and_then(|p| p.get(b"JBIG2Globals").ok()).and_then(|g| deref(doc, g).as_stream().ok()).map(|g| g.decompressed_content().unwrap_or_else(|_| g.content.clone()));
            let globals = globals.map(|g| hayro_jbig2::Globals::new(&g, &settings)).transpose().map_err(|e| bad(&format!("JBIG2: {e:?}")))?;
            let page = hayro_jbig2::Page::new_embedded(&s.content, globals.as_ref(), &settings).map_err(|e| bad(&format!("JBIG2: {e:?}")))?;
            struct Gray(Vec<u8>, usize);
            impl hayro_jbig2::Decoder for Gray {
                fn push_pixel(&mut self, black: bool) {
                    if black && self.1 < self.0.len() {
                        self.0[self.1] = 0;
                    }
                    self.1 += 1;
                }
                fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
                    let end = (self.1 + chunk_count as usize * 8).min(self.0.len());
                    if black && self.1 < end {
                        self.0[self.1..end].fill(0);
                    }
                    self.1 += chunk_count as usize * 8;
                }
                fn next_line(&mut self) {}
            }
            let (pw, ph) = (page.width(), page.height());
            let mut g = Gray(vec![255; pw as usize * ph as usize], 0);
            page.decode(&mut g).map_err(|e| bad(&format!("JBIG2: {e:?}")))?;
            // The image's own size wins; the JBIG2 page is cropped or padded white.
            let px = (0..h as usize).flat_map(|y| (0..w as usize).map(move |x| (y, x))).map(|(y, x)| if y < ph as usize && x < pw as usize { g.0[y * pw as usize + x] } else { 255 }).collect();
            finish(px)
        }
        _ => {
            let get_i = |k: &[u8], d: i64| parms.and_then(|p| p.get(k).ok()).and_then(|v| v.as_i64().ok()).unwrap_or(d);
            let get_b = |k: &[u8], d: bool| parms.and_then(|p| p.get(k).ok()).and_then(|v| v.as_bool().ok()).unwrap_or(d);
            let k = get_i(b"K", 0);
            let columns = get_i(b"Columns", 1728) as u32;
            let settings = hayro_ccitt::DecodeSettings {
                columns,
                rows: h,
                end_of_block: get_b(b"EndOfBlock", true),
                end_of_line: get_b(b"EndOfLine", false),
                rows_are_byte_aligned: get_b(b"EncodedByteAlign", false),
                encoding: if k < 0 { hayro_ccitt::EncodingMode::Group4 } else if k == 0 { hayro_ccitt::EncodingMode::Group3_1D } else { hayro_ccitt::EncodingMode::Group3_2D },
                strict: false,
            };
            struct Rows(Vec<u8>, u32);
            impl hayro_ccitt::Decoder for Rows {
                fn push_row(&mut self, changes: &[u32]) {
                    let mut row = vec![255u8; self.1 as usize];
                    for pair in changes.chunks(2) {
                        let end = pair.get(1).copied().unwrap_or(self.1) as usize;
                        let end = end.min(row.len());
                        row[(pair[0] as usize).min(end)..end].fill(0);
                    }
                    self.0.extend(row);
                }
            }
            let mut rows = Rows(Vec::new(), columns);
            let mut ctx = hayro_ccitt::DecoderContext::new(settings);
            // A damaged tail still leaves the rows decoded so far.
            let _ = hayro_ccitt::decode(&s.content, &mut rows, &mut ctx);
            if rows.0.is_empty() {
                return Err(bad("The fax image could not be decoded"));
            }
            let mut px = rows.0;
            if get_b(b"BlackIs1", false) {
                px.iter_mut().for_each(|v| *v = 255 - *v);
            }
            let px = (0..h as usize).flat_map(|y| (0..w as usize).map(move |x| (y, x))).map(|(y, x)| if x < columns as usize { px.get(y * columns as usize + x).copied().unwrap_or(255) } else { 255 }).collect();
            finish(px)
        }
    }
}

/// An image packed twice (a fax scan written as ASCII85 text, a deflated JPEG) with the outer
/// packing taken off. None when there is none, or it cannot be read.
fn unpacked(doc: &Document, s: &Stream) -> Option<Stream> {
    let filters = stream_filters(s);
    let (last, outer) = filters.split_last()?;
    if outer.is_empty() || !matches!(last.as_slice(), b"DCTDecode" | b"JPXDecode" | b"JBIG2Decode" | b"CCITTFaxDecode") {
        return None;
    }
    let mut wrap = Stream::new(Dictionary::new(), s.content.clone());
    wrap.dict.set("Filter", outer.iter().map(|f| Object::Name(f.clone())).collect::<Vec<_>>());
    if let Some(Object::Array(p)) = s.dict.get(b"DecodeParms").ok().map(|o| deref(doc, o)) {
        wrap.dict.set("DecodeParms", p.iter().take(outer.len()).map(|o| deref(doc, o).clone()).collect::<Vec<_>>());
    }
    let mut dict = s.dict.clone();
    dict.set("Filter", Object::Name(last.clone()));
    match last_parms(doc, s).cloned() {
        Some(p) => dict.set("DecodeParms", p),
        None => drop(dict.remove(b"DecodeParms")),
    }
    Some(Stream::new(dict, wrap.decompressed_content().ok()?))
}

/// The colour space of an image drawn in one ink (`/Separation`): 0 is no ink there, not black.
fn one_ink<'a>(doc: &'a Document, s: &'a Stream) -> Option<&'a Vec<Object>> {
    deref(doc, s.dict.get(b"ColorSpace").ok()?).as_array().ok().filter(|a| a.first().and_then(|o| o.as_name().ok()) == Some(b"Separation"))
}

/// Decodes an image XObject to 8-bit RGB (or gray) pixels: (width, height, channels, data).
fn decode_pixels(doc: &Document, s: &Stream) -> Result<(u32, u32, u8, Vec<u8>)> {
    // JPEG 2000 brings its own colours.
    if stream_filters(s).last().is_some_and(|f| f == b"JPXDecode") {
        return decode_samples(doc, s);
    }
    let unsupported = || bad("Unsupported image colour space");
    let Some(ink) = one_ink(doc, s) else {
        // The samples of these are no gray or RGB values: such an image is left as it is.
        let space = s.dict.get(b"ColorSpace").ok().and_then(|c| deref(doc, c).as_array().ok()).and_then(|a| a.first()?.as_name().ok());
        if matches!(space, Some(b"DeviceN" | b"Lab")) {
            return Err(unsupported());
        }
        return decode_samples(doc, s);
    };
    // What each amount of ink looks like.
    let (alt, tint) = ink.get(2).zip(ink.get(3)).ok_or_else(unsupported)?;
    let n = components(doc, alt).ok_or_else(unsupported)?;
    let mut shades: Vec<[u8; 3]> = Vec::with_capacity(256);
    for v in 0..256 {
        let c = crate::function::eval(doc, tint, &[v as f64 / 255.0]).filter(|c| c.len() == n).ok_or_else(unsupported)?;
        let c: Vec<u8> = c.iter().map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        shades.push(match c[..] {
            [g] => [g; 3],
            [r, g, b] if !matches!(deref(doc, alt), Object::Array(a) if a.first().and_then(|o| o.as_name().ok()) == Some(b"Lab")) => [r, g, b],
            [0, 0, 0, k] => [255 - k; 3], // black ink alone stays a gray picture
            [_, _, _, _] => cmyk_to_rgb(&c).try_into().map_err(|_| unsupported())?,
            _ => return Err(unsupported()),
        });
    }
    let (w, h, ch, px) = decode_samples(doc, s)?;
    if ch != 1 {
        return Err(unsupported());
    }
    Ok(match shades.iter().all(|c| c[0] == c[1] && c[1] == c[2]) {
        true => (w, h, 1, px.iter().map(|v| shades[*v as usize][0]).collect()),
        false => (w, h, 3, px.iter().flat_map(|v| shades[*v as usize]).collect()),
    })
}

/// [`decode_pixels`] with the amounts of ink as they are stored in an image of one ink.
fn decode_samples(doc: &Document, s: &Stream) -> Result<(u32, u32, u8, Vec<u8>)> {
    let inner = unpacked(doc, s);
    let s = inner.as_ref().unwrap_or(s);
    let w = s.dict.get(b"Width").and_then(Object::as_i64).unwrap_or(0) as u32;
    let h = s.dict.get(b"Height").and_then(Object::as_i64).unwrap_or(0) as u32;
    let filters = stream_filters(s);
    // /Decode [1 0 …]: the samples count the other way round.
    let turned = s.dict.get(b"Decode").and_then(Object::as_array).ok().and_then(|d| d.first()).and_then(|v| v.as_float().ok()) == Some(1.0);
    let turn = |mut px: Vec<u8>| {
        if turned {
            px.iter_mut().for_each(|v| *v = 255 - *v);
        }
        px
    };
    if filters.last().map(|f| f.as_slice()) == Some(b"DCTDecode") {
        if let Some((w, h, px)) = cmyk_jpeg(&s.content) {
            return Ok((w, h, 3, cmyk_to_rgb(&turn(px))));
        }
        let img = image::load_from_memory_with_format(&s.content, image::ImageFormat::Jpeg).map_err(|e| bad(&format!("JPEG: {e}")))?;
        return Ok(match img.color().channel_count() {
            1 => (img.width(), img.height(), 1, turn(img.into_luma8().into_raw())),
            _ => (img.width(), img.height(), 3, turn(img.into_rgb8().into_raw())),
        });
    }
    if let Some(f) = filters.last().filter(|f| matches!(f.as_slice(), b"JPXDecode" | b"JBIG2Decode" | b"CCITTFaxDecode")) {
        if filters.len() > 1 {
            return Err(bad("This image's filter chain is not supported for this"));
        }
        return decode_special(doc, s, f, w, h);
    }
    let bpc = s.dict.get(b"BitsPerComponent").and_then(Object::as_i64).unwrap_or(8);
    let space = color_info(doc, s).or_else(|| one_ink(doc, s).map(|_| (1, None)));
    if bpc == 1 && matches!(space, Some((1, None))) {
        // One bit per pixel, rows padded to whole bytes; 1 is white unless /Decode [1 0].
        let data = if filters.is_empty() { s.content.clone() } else { s.decompressed_content().map_err(|e| bad(&format!("{e}")))? };
        let inverted = s.dict.get(b"Decode").and_then(Object::as_array).ok().and_then(|d| d.first()).and_then(|v| v.as_float().ok()) == Some(1.0);
        let row = (w as usize).div_ceil(8);
        if data.len() < row * h as usize {
            return Err(bad("Image data is truncated"));
        }
        let px = (0..h as usize).flat_map(|y| (0..w as usize).map(move |x| (y, x))).map(|(y, x)| if ((data[y * row + x / 8] >> (7 - x % 8)) & 1 == 1) != inverted { 255 } else { 0 }).collect();
        return Ok((w, h, 1, px));
    }
    if bpc != 8 {
        return Err(bad("Only 8-bit images are supported for this"));
    }
    let data = if filters.is_empty() { s.content.clone() } else { s.decompressed_content().map_err(|e| bad(&format!("{e}")))? };
    let (n, palette) = space.ok_or_else(|| bad("Unsupported image colour space"))?;
    // In usize, so a bogus Width/Height cannot overflow; such an image fails the length check.
    let px = w as usize * h as usize;
    if data.len() < px.saturating_mul(n) {
        return Err(bad("Image data is truncated"));
    }
    Ok(match (n, palette) {
        (1, Some(pal)) => (w, h, 3, data[..px].iter().flat_map(|i| pal.get(*i as usize * 3..*i as usize * 3 + 3).unwrap_or(&[0, 0, 0]).to_vec()).collect()),
        (1, None) => (w, h, 1, turn(data[..px].to_vec())),
        (3, _) => (w, h, 3, turn(data[..px * 3].to_vec())),
        (4, _) => (w, h, 3, cmyk_to_rgb(&turn(data[..px * 4].to_vec()))),
        _ => return Err(bad("Unsupported image colour space")),
    })
}

/// An image with some of its area blanked, and its masks blanked the same way.
pub(crate) struct Blanked {
    pub image: Stream,
    pub masks: Vec<(&'static str, Stream)>,
}

/// An inline image as an ordinary image XObject: full key, filter and colour space names.
pub(crate) fn inline_to_xobject(doc: &Document, img: &Stream, res: &Dictionary) -> Stream {
    const KEYS: [(&[u8], &str); 9] = [(b"BPC", "BitsPerComponent"), (b"CS", "ColorSpace"), (b"D", "Decode"), (b"DP", "DecodeParms"), (b"F", "Filter"), (b"H", "Height"), (b"IM", "ImageMask"), (b"I", "Interpolate"), (b"W", "Width")];
    const NAMES: [(&[u8], &str); 11] = [(b"AHx", "ASCIIHexDecode"), (b"A85", "ASCII85Decode"), (b"LZW", "LZWDecode"), (b"Fl", "FlateDecode"), (b"RL", "RunLengthDecode"), (b"CCF", "CCITTFaxDecode"), (b"DCT", "DCTDecode"), (b"G", "DeviceGray"), (b"RGB", "DeviceRGB"), (b"CMYK", "DeviceCMYK"), (b"I", "Indexed")];
    fn long(o: &Object) -> Object {
        match o {
            Object::Name(n) => Object::Name(NAMES.iter().find(|(s, _)| s == n).map_or(n.clone(), |(_, l)| l.as_bytes().to_vec())),
            Object::Array(a) => Object::Array(a.iter().map(long).collect()),
            o => o.clone(),
        }
    }
    let mut dict = lopdf::dictionary! { "Type" => "XObject", "Subtype" => "Image" };
    for (k, v) in img.dict.iter() {
        let key = KEYS.iter().find(|(s, _)| s == k).map_or(k.clone(), |(_, l)| l.as_bytes().to_vec());
        let mut v = long(v);
        // A colour space may be named in the page's resources.
        if let (b"ColorSpace", Object::Name(n)) = (key.as_slice(), &v) {
            if let Some(cs) = res.get(b"ColorSpace").ok().and_then(|o| deref(doc, o).as_dict().ok()).and_then(|d| d.get(n).ok()) {
                v = cs.clone();
            }
        }
        dict.set(key, v);
    }
    if dict.has(b"ImageMask") && !dict.has(b"BitsPerComponent") {
        dict.set("BitsPerComponent", 1);
    }
    Stream::new(dict, img.content.clone())
}

/// A copy of `s` (drawn with the matrix `ctm`) whose pixels under `rects` (page user space) are
/// replaced by the colour around them. None when the image cannot be decoded or re-encoded.
pub(crate) fn blank_areas(doc: &Document, s: &Stream, ctm: &[f64; 6], rects: &[[f64; 4]]) -> Option<Blanked> {
    let mut masks = Vec::new();
    for key in ["SMask", "Mask"] {
        if let Some(Object::Stream(m)) = s.dict.get(key.as_bytes()).ok().map(|o| deref(doc, o)) {
            masks.push((key, blank_pixels(doc, m, ctm, rects, Some(if key == "SMask" { 0 } else { 255 }))?));
        }
    }
    let stencil = s.dict.get(b"ImageMask").and_then(Object::as_bool).unwrap_or(false);
    Some(Blanked { image: blank_pixels(doc, s, ctm, rects, stencil.then_some(255))?, masks })
}

/// `value`: what the blanked samples become (255 = not painted in a stencil mask, 0 = see-through
/// in a soft mask); None takes the most common colour just outside each area.
fn blank_pixels(doc: &Document, s: &Stream, ctm: &[f64; 6], rects: &[[f64; 4]], value: Option<u8>) -> Option<Stream> {
    let filters = stream_filters(s);
    let last = filters.last().map(Vec::as_slice);
    let bilevel = matches!(last, Some(b"CCITTFaxDecode" | b"JBIG2Decode"));
    let mut dict = s.dict.clone();
    for k in [b"Filter".as_slice(), b"DecodeParms", b"Metadata", b"Alternates", b"PieceInfo", b"OPI"] {
        dict.remove(k);
    }
    // The samples as stored: `n` per pixel, one byte each, with the bits they came from.
    let (w, h, n, bits, mut px) = if bilevel || matches!(last, Some(b"DCTDecode" | b"JPXDecode")) {
        // (A fax image keeps its colour space, and so its samples.)
        let (w, h, n, px) = if bilevel { decode_samples(doc, s) } else { decode_pixels(doc, s) }.ok()?;
        dict.remove(b"Decode"); // already applied
        if !bilevel && (last == Some(b"JPXDecode") || color_info(doc, s).is_none_or(|(c, _)| c != n as usize)) {
            if last == Some(b"JPXDecode") && color_info(doc, s).is_some_and(|(_, p)| p.is_some()) {
                return None; // palette indices inside JPEG 2000
            }
            dict.set("ColorSpace", Object::Name(if n == 1 { b"DeviceGray".to_vec() } else { b"DeviceRGB".to_vec() }));
        }
        (w as usize, h as usize, n as usize, if bilevel { 1 } else { 8 }, px)
    } else {
        let int = |k: &[u8]| s.dict.get(k).ok().and_then(|o| deref(doc, o).as_i64().ok());
        let (w, h) = (usize::try_from(int(b"Width")?).ok()?, usize::try_from(int(b"Height")?).ok()?);
        let stencil = s.dict.get(b"ImageMask").and_then(Object::as_bool).unwrap_or(false);
        let bits = if stencil { 1 } else { int(b"BitsPerComponent").unwrap_or(8) as usize };
        let n = if stencil { 1 } else { components(doc, s.dict.get(b"ColorSpace").ok()?)? };
        let data = if filters.is_empty() { s.content.clone() } else { s.decompressed_content().ok()? };
        let row = w.checked_mul(n)?.checked_mul(bits)?.div_ceil(8);
        if !matches!(bits, 1 | 2 | 4 | 8) || w == 0 || data.len() < row.checked_mul(h)? {
            return None;
        }
        let mut px = Vec::with_capacity(w * h * n);
        for r in data.chunks_exact(row).take(h) {
            px.extend((0..w * n).map(|i| if bits == 8 { r[i] } else { r[i * bits / 8] >> (8 - bits - i * bits % 8) & ((1 << bits) - 1) }));
        }
        // "255" means "not painted": the sample value 1, or 0 when /Decode turns them round.
        let inverted = s.dict.get(b"Decode").and_then(Object::as_array).ok().and_then(|d| d.first()).and_then(|v| v.as_float().ok()) == Some(1.0);
        if bits == 1 && n == 1 {
            px.iter_mut().for_each(|v| *v = if (*v == 1) != (inverted && value.is_some()) { 255 } else { 0 });
        }
        if value.is_some() && inverted {
            if bits != 1 {
                return None;
            }
            dict.remove(b"Decode");
        }
        (w, h, n, bits, px)
    };
    if px.len() < w * h * n || w == 0 || h == 0 {
        return None;
    }

    // Page point of a pixel's corner, and back.
    let det = ctm[0] * ctm[3] - ctm[1] * ctm[2];
    if det.abs() < 1e-9 {
        return None;
    }
    let pixel = |x: f64, y: f64| {
        let (x, y) = (x - ctm[4], y - ctm[5]);
        let (u, v) = ((x * ctm[3] - y * ctm[2]) / det, (y * ctm[0] - x * ctm[1]) / det);
        (u * w as f64, (1.0 - v) * h as f64)
    };
    for r in rects {
        let c = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|(x, y)| pixel(x, y));
        let range = |v: [f64; 4], max: usize| {
            let (lo, hi) = (v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(f64::MIN, f64::max));
            (lo.floor().clamp(0.0, max as f64) as usize, hi.ceil().clamp(0.0, max as f64) as usize)
        };
        // ponytail: on a tilted image the area's whole bounding box is blanked, a little too much rather than too little.
        let ((x0, x1), (y0, y1)) = (range(c.map(|p| p.0), w), range(c.map(|p| p.1), h));
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let colour: Vec<u8> = match value {
            Some(v) => vec![v; n],
            None => {
                let (l, t, rt, b) = (x0.saturating_sub(1), y0.saturating_sub(1), x1.min(w - 1), y1.min(h - 1));
                let edge = (l..=rt).flat_map(|x| [(x, t), (x, b)]).chain((t..=b).flat_map(|y| [(l, y), (rt, y)])).filter(|(x, y)| !(x0..x1).contains(x) || !(y0..y1).contains(y));
                let mut seen: std::collections::HashMap<Vec<u8>, usize> = std::collections::HashMap::new();
                for (x, y) in edge {
                    *seen.entry(px[(y * w + x) * n..][..n].to_vec()).or_default() += 1;
                }
                seen.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0))).map_or(vec![px[0]; n], |m| m.0)
            }
        };
        for y in y0..y1 {
            for p in px[(y * w + x0) * n..(y * w + x1) * n].chunks_exact_mut(n) {
                p.copy_from_slice(&colour);
            }
        }
    }

    dict.set("Width", w as i64);
    dict.set("Height", h as i64);
    dict.set("BitsPerComponent", bits as i64);
    if last == Some(b"DCTDecode") {
        let mut out = Vec::new();
        let kind = if n == 1 { image::ExtendedColorType::L8 } else { image::ExtendedColorType::Rgb8 };
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode(&px, w as u32, h as u32, kind).ok()?;
        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        return Some(Stream::new(dict, out));
    }
    if bits == 1 && n == 1 {
        if bilevel && w <= u16::MAX as usize {
            let mut enc = fax::encoder::Encoder::new(fax::VecWriter::new());
            for row in px.chunks_exact(w) {
                let _ = enc.encode_line(row.iter().map(|v| if *v == 0 { fax::Color::Black } else { fax::Color::White }), w as u16);
            }
            let Ok(writer) = enc.finish();
            dict.set("Filter", Object::Name(b"CCITTFaxDecode".to_vec()));
            dict.set("DecodeParms", lopdf::dictionary! { "K" => -1, "Columns" => w as i64, "Rows" => h as i64, "BlackIs1" => false });
            return Some(Stream::new(dict, writer.finish()));
        }
        px.iter_mut().for_each(|v| *v = (*v != 0) as u8);
    }
    let data = if bits == 8 {
        px
    } else {
        px.chunks_exact(w * n).flat_map(|r| r.chunks(8 / bits).map(|c| c.iter().enumerate().fold(0u8, |a, (i, v)| a | v << (8 - bits - i * bits)))).collect()
    };
    Some(flate(data, dict))
}

/// Samples per pixel of any colour space.
/// Samples per pixel of an image in this colour space.
pub(crate) fn components(doc: &Document, cs: &Object) -> Option<usize> {
    match deref(doc, cs) {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" => Some(1),
            b"DeviceRGB" | b"CalRGB" => Some(3),
            b"DeviceCMYK" => Some(4),
            _ => None,
        },
        Object::Array(a) => match a.first()?.as_name().ok()? {
            b"ICCBased" => deref(doc, a.get(1)?).as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok().map(|n| n as usize),
            b"Indexed" | b"Separation" | b"CalGray" => Some(1),
            b"CalRGB" | b"Lab" => Some(3),
            b"DeviceN" => deref(doc, a.get(1)?).as_array().ok().map(Vec::len),
            _ => components(doc, a.first()?),
        },
        _ => None,
    }
}

/// The image as a file: its original JPEG bytes when it is a JPEG, else a PNG.
/// Returns the bytes and the file extension.
pub fn extract_image(doc: &Document, id: ObjectId) -> Result<(Vec<u8>, &'static str)> {
    let s = doc.get_object(id)?.as_stream().map_err(|_| bad("Not an image"))?;
    let filters = stream_filters(s);
    if filters == [b"DCTDecode".to_vec()] && color_info(doc, s).map(|c| c.0) != Some(4) && (one_ink(doc, s).is_none() || decode_pixels(doc, s).is_err()) {
        return Ok((s.content.clone(), "jpg"));
    }
    if filters == [b"JPXDecode".to_vec()] {
        return Ok((s.content.clone(), "jp2"));
    }
    let (w, h, ch, data) = decode_pixels(doc, s)?;
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(if ch == 1 { png::ColorType::Grayscale } else { png::ColorType::Rgb });
    e.set_depth(png::BitDepth::Eight);
    let mut wr = e.write_header().map_err(|e| bad(&e.to_string()))?;
    wr.write_image_data(&data).map_err(|e| bad(&e.to_string()))?;
    wr.finish().map_err(|e| bad(&e.to_string()))?;
    Ok((out, "png"))
}

#[derive(Debug, Clone, Default)]
pub struct DownsampleReport {
    pub images: usize,
    pub bytes_before: usize,
    pub bytes_after: usize,
    /// Of the two-tone images, how many went to JBIG2 (the rest to CCITT G4).
    pub jbig2: usize,
}

/// Resamples images drawn at more than `max_dpi` down to `max_dpi` (photos are
/// re-encoded as JPEG at `quality`; lossless images stay lossless). Images
/// that would not get smaller are left alone.
pub fn downsample_images(doc: &mut Document, max_dpi: f64, quality: u8) -> Result<DownsampleReport> {
    // Largest size each image is drawn at, in points.
    let mut largest: std::collections::HashMap<ObjectId, (f64, f64)> = std::collections::HashMap::new();
    for page in 1..=doc.get_pages().len() as u32 {
        for img in page_images(doc, page)? {
            if let Some(id) = img.id {
                // Lengths of the image's own axes on the page (handles rotation).
                let c = img.ctm;
                let (w, h) = ((c[0] * c[0] + c[1] * c[1]).sqrt(), (c[2] * c[2] + c[3] * c[3]).sqrt());
                let e = largest.entry(id).or_insert((0.0, 0.0));
                *e = (e.0.max(w), e.1.max(h));
            }
        }
    }
    let mut report = DownsampleReport::default();
    for (id, (wpt, hpt)) in largest {
        let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { continue };
        let (pw, ph) = (s.dict.get(b"Width").and_then(Object::as_i64).unwrap_or(0) as f64, s.dict.get(b"Height").and_then(Object::as_i64).unwrap_or(0) as f64);
        if wpt <= 0.0 || hpt <= 0.0 || pw < 16.0 || ph < 16.0 {
            continue;
        }
        let dpi = (pw / (wpt / 72.0)).min(ph / (hpt / 72.0));
        if dpi <= max_dpi * 1.15 || s.dict.has(b"ImageMask") {
            continue;
        }
        let was_jpeg = stream_filters(s).last().map(|f| f.as_slice()) == Some(b"DCTDecode");
        // (A picture in one ink stays in that ink, so its tones stay exactly the same.)
        let ink = one_ink(doc, s).is_some();
        let Ok((w, h, ch, data)) = (if ink { decode_samples(doc, s) } else { decode_pixels(doc, s) }) else { continue };
        let scale = max_dpi / dpi;
        let (nw, nh) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
        let resized: Vec<u8> = if ch == 1 {
            let buf = image::GrayImage::from_raw(w, h, data).ok_or_else(|| bad("bad image"))?;
            image::imageops::resize(&buf, nw, nh, image::imageops::FilterType::Triangle).into_raw()
        } else {
            let buf = image::RgbImage::from_raw(w, h, data).ok_or_else(|| bad("bad image"))?;
            image::imageops::resize(&buf, nw, nh, image::imageops::FilterType::Triangle).into_raw()
        };
        let old_len = s.content.len();
        let mut dict = s.dict.clone();
        dict.remove(b"DecodeParms");
        dict.remove(b"Decode");
        dict.set("Width", Object::Integer(nw as i64));
        dict.set("Height", Object::Integer(nh as i64));
        dict.set("BitsPerComponent", Object::Integer(8));
        if !ink {
            set_space(doc, s, &mut dict, ch);
        }
        let new_stream = if was_jpeg {
            let mut out = Vec::new();
            let color = if ch == 1 { image::ExtendedColorType::L8 } else { image::ExtendedColorType::Rgb8 };
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode(&resized, nw, nh, color).map_err(|e| bad(&e.to_string()))?;
            dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
            Stream::new(dict, out)
        } else {
            dict.remove(b"Filter");
            let mut st = Stream::new(dict, resized);
            let _ = st.compress();
            st
        };
        if new_stream.content.len() < old_len {
            report.images += 1;
            report.bytes_before += old_len;
            report.bytes_after += new_stream.content.len();
            doc.objects.insert(id, Object::Stream(new_stream));
        }
    }
    Ok(report)
}

/// Black and white with CCITT Group 4 compression (Acrobat's monochrome image option),
/// which makes text scans several times smaller. Images that are already two-tone are
/// always converted; with `scans`, also gray or colour images that cover at least half a
/// page (scanned pages), thresholded at their own Otsu level, unless there is a photo or a
/// coloured figure on that page: it would become black blobs. Small pictures are left alone,
/// and nothing is replaced unless it gets smaller.
pub fn monochrome_images(doc: &mut Document, scans: bool) -> Result<DownsampleReport> {
    // Largest share of a page each image covers.
    let mut cover: std::collections::HashMap<ObjectId, f64> = std::collections::HashMap::new();
    for (page, pid) in doc.get_pages() {
        let mb = crate::stamp::page_frame(doc, pid).0;
        let area = ((mb[2] - mb[0]) * (mb[3] - mb[1])).abs().max(1.0);
        for img in page_images(doc, page)? {
            if let Some(id) = img.id {
                let b = img.bbox;
                let share = ((b[2] - b[0]) * (b[3] - b[1])).abs() / area;
                let e = cover.entry(id).or_insert(0.0);
                *e = e.max(share);
            }
        }
    }
    let mut report = DownsampleReport::default();
    for (id, share) in cover {
        let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { continue };
        if s.dict.has(b"ImageMask") || s.dict.has(b"SMask") || stream_filters(s).iter().any(|f| f == b"CCITTFaxDecode" || f == b"JBIG2Decode") {
            continue;
        }
        let Ok((w, h, ch, data)) = decode_pixels(doc, s) else { continue };
        if w > u16::MAX as u32 || w < 8 || h < 8 {
            continue;
        }
        let figure = scans && share >= 0.5 && has_figure(&data, w as usize, ch as usize);
        let gray: Vec<u8> = if ch == 1 { data } else { data.chunks_exact(3).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect() };
        let two_tone = gray.iter().filter(|v| **v > 40 && **v < 215).count() * 100 < gray.len();
        // A scanned text page is mostly paper and ink; a photo is not, and stays as it is.
        let mostly = gray.iter().filter(|v| **v < 64 || **v > 192).count() * 10 >= gray.len() * 9;
        if !two_tone && !(scans && share >= 0.5 && mostly && !figure) {
            continue;
        }
        let t = if two_tone { 128 } else { otsu(&gray) };
        let mut enc = fax::encoder::Encoder::new(fax::VecWriter::new());
        for row in gray.chunks_exact(w as usize) {
            let _ = enc.encode_line(row.iter().map(|v| if *v < t { fax::Color::Black } else { fax::Color::White }), w as u16);
        }
        let Ok(writer) = enc.finish();
        let g4 = writer.finish();
        // JBIG2 as well; the smaller of the two is kept.
        let bits: Vec<bool> = gray.iter().map(|v| *v < t).collect();
        let jb = crate::jbig2::encode_generic(&bits, w, h);
        let use_jbig2 = jb.len() < g4.len();
        let packed = if use_jbig2 { jb } else { g4 };
        let old_len = s.content.len();
        if packed.len() >= old_len {
            continue;
        }
        let mut dict = s.dict.clone();
        for k in [b"Decode".as_slice(), b"DecodeParms", b"Filter", b"Intent"] {
            dict.remove(k);
        }
        dict.set("BitsPerComponent", 1);
        dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        if use_jbig2 {
            dict.set("Filter", Object::Name(b"JBIG2Decode".to_vec()));
            report.jbig2 += 1;
        } else {
            dict.set("Filter", Object::Name(b"CCITTFaxDecode".to_vec()));
            dict.set("DecodeParms", lopdf::dictionary! { "K" => -1, "Columns" => w as i64, "Rows" => h as i64, "BlackIs1" => false });
        }
        report.images += 1;
        report.bytes_before += old_len;
        report.bytes_after += packed.len();
        doc.objects.insert(id, Object::Stream(Stream::new(dict, packed)));
    }
    Ok(report)
}

/// Whether at least one part in 200 of a scanned page is a photo or a coloured figure: squares with
/// more middle tones and strong colours than paper and ink. (Lines of text are mostly paper.)
fn has_figure(px: &[u8], w: usize, ch: usize) -> bool {
    let side = (w / 50).max(8);
    let toned = |p: &[u8]| {
        let (lo, hi) = (*p.iter().min().unwrap_or(&0), *p.iter().max().unwrap_or(&0));
        hi - lo > 90 || (64..=192).contains(&((lo as u16 + hi as u16) / 2))
    };
    let (mut squares, mut toned_squares) = (0, 0);
    for band in px.chunks_exact(w * ch * side) {
        for x in (0..w / side).map(|i| i * side) {
            let n = band.chunks_exact(w * ch).flat_map(|row| row[x * ch..(x + side) * ch].chunks_exact(ch)).filter(|p| toned(p)).count();
            squares += 1;
            toned_squares += (n * 2 > side * side) as usize;
        }
    }
    toned_squares * 200 >= squares.max(1)
}

/// Otsu's threshold of a gray image.
pub(crate) fn otsu(gray: &[u8]) -> u8 {
    let mut hist = [0u64; 256];
    for v in gray {
        hist[*v as usize] += 1;
    }
    let total = gray.len() as f64;
    let sum: f64 = hist.iter().enumerate().map(|(i, n)| i as f64 * *n as f64).sum();
    let (mut wb, mut sb, mut best, mut t) = (0.0, 0.0, 0.0, 128u8);
    for (i, n) in hist.iter().enumerate() {
        wb += *n as f64;
        if wb == 0.0 || wb == total {
            continue;
        }
        sb += i as f64 * *n as f64;
        let (mb, mf) = (sb / wb, (sum - sb) / (total - wb));
        let between = wb * (total - wb) * (mb - mf).powi(2);
        if between > best {
            best = between;
            t = i as u8 + 1;
        }
    }
    t
}

/// Converts one image XObject to grayscale (re-encoded like the original:
/// JPEG stays JPEG). Returns false when it was gray already or cannot be decoded.
pub fn grayscale_image(doc: &mut Document, id: ObjectId) -> Result<bool> {
    let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { return Ok(false) };
    if let Some(space) = palette_through(doc, s, "DeviceGray", &|p| vec![((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8]) {
        if let Ok(Object::Stream(s)) = doc.get_object_mut(id) {
            s.dict.set("ColorSpace", space);
        }
        return Ok(true);
    }
    let was_jpeg = stream_filters(s).last().map(|f| f.as_slice()) == Some(b"DCTDecode");
    let Ok((w, h, ch, data)) = decode_pixels(doc, s) else { return Ok(false) };
    if ch == 1 {
        return Ok(false);
    }
    let gray: Vec<u8> = data.chunks_exact(3).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect();
    let mut dict = s.dict.clone();
    dict.remove(b"DecodeParms");
    dict.remove(b"Decode");
    dict.set("BitsPerComponent", Object::Integer(8));
    dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
    let st = if was_jpeg {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode(&gray, w, h, image::ExtendedColorType::L8).map_err(|e| bad(&e.to_string()))?;
        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        Stream::new(dict, out)
    } else {
        dict.remove(b"Filter");
        let mut st = Stream::new(dict, gray);
        let _ = st.compress();
        st
    };
    doc.objects.insert(id, Object::Stream(st));
    Ok(true)
}

/// Re-encodes an RGB image as DeviceCMYK through `conv`; RGB palette images get a
/// CMYK palette (pixels unchanged). Gray, CMYK and unsupported images are left alone.
/// Returns whether the image changed.
pub fn cmyk_image(doc: &mut Document, id: ObjectId, conv: &dyn Fn([u8; 3]) -> [u8; 4]) -> Result<bool> {
    let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { return Ok(false) };
    // color_info gives palettes as RGB; only RGB-based palettes are converted (gray stays gray).
    let rgb_base = |o: &Object| match deref(doc, o) {
        Object::Name(n) => n == b"DeviceRGB" || n == b"CalRGB",
        Object::Array(b) => b.first().and_then(|o| o.as_name().ok()) == Some(b"ICCBased") && b.get(1).and_then(|o| deref(doc, o).as_stream().ok()).and_then(|st| st.dict.get(b"N").ok()?.as_i64().ok()) == Some(3),
        _ => false,
    };
    let indexed_rgb = matches!(s.dict.get(b"ColorSpace").map(|o| deref(doc, o)), Ok(Object::Array(a)) if a.first().and_then(|o| o.as_name().ok()) == Some(b"Indexed") && a.get(1).is_some_and(rgb_base));
    if let Some((1, Some(palette))) = color_info(doc, s).filter(|_| indexed_rgb) {
        let hival = (palette.len() / 3).saturating_sub(1) as i64;
        let cmyk: Vec<u8> = palette.as_chunks::<3>().0.iter().flat_map(|p| conv([p[0], p[1], p[2]])).collect();
        let space = Object::Array(vec![Object::Name(b"Indexed".to_vec()), Object::Name(b"DeviceCMYK".to_vec()), Object::Integer(hival), Object::String(cmyk, lopdf::StringFormat::Hexadecimal)]);
        if let Ok(Object::Stream(s)) = doc.get_object_mut(id) {
            s.dict.set("ColorSpace", space);
        }
        return Ok(true);
    }
    let is_jpeg = stream_filters(s).last().map(|f| f.as_slice()) == Some(b"DCTDecode");
    let rgb_space = match s.dict.get(b"ColorSpace").map(|o| crate::inspect::deref(doc, o)) {
        Ok(Object::Name(n)) => n == b"DeviceRGB" || n == b"CalRGB",
        Ok(Object::Array(a)) => matches!(a.first().and_then(|o| o.as_name().ok()), Some(b"ICCBased" | b"CalRGB")) && color_info(doc, s).is_some_and(|(n, p)| n == 3 && p.is_none()),
        _ => is_jpeg, // JPEGs may omit it; decode_pixels tells us the channel count
    };
    if !rgb_space {
        return Ok(false);
    }
    let Ok((_, _, 3, data)) = decode_pixels(doc, s) else { return Ok(false) };
    let cmyk: Vec<u8> = data.chunks_exact(3).flat_map(|p| conv([p[0], p[1], p[2]])).collect();
    let mut dict = s.dict.clone();
    for k in [b"DecodeParms".as_slice(), b"Decode", b"Filter"] {
        dict.remove(k);
    }
    dict.set("BitsPerComponent", Object::Integer(8));
    dict.set("ColorSpace", Object::Name(b"DeviceCMYK".to_vec()));
    let mut st = Stream::new(dict, cmyk);
    let _ = st.compress();
    doc.objects.insert(id, Object::Stream(st));
    Ok(true)
}

/// Cleans up scanned pages: lightens near-white background to pure white and
/// removes isolated dark specks, in every image drawn on the page.
/// Returns how many images were cleaned.
pub fn clean_scan(doc: &mut Document, page: u32, whiten_above: u8, despeckle: bool) -> Result<usize> {
    let mut ids: Vec<ObjectId> = page_images(doc, page)?.into_iter().filter_map(|i| i.id).collect();
    ids.sort();
    ids.dedup();
    let mut cleaned = 0;
    for id in ids {
        let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { continue };
        let was_jpeg = stream_filters(s).last().map(|f| f.as_slice()) == Some(b"DCTDecode");
        let Ok((w, h, ch, mut data)) = decode_pixels(doc, s) else { continue };
        let ch = ch as usize;
        let (wu, hu) = (w as usize, h as usize);
        let lum = |d: &[u8], i: usize| -> u32 { if ch == 1 { d[i] as u32 } else { (d[i * 3] as u32 * 3 + d[i * 3 + 1] as u32 * 6 + d[i * 3 + 2] as u32) / 10 } };
        let set = |d: &mut [u8], i: usize, v: u8| {
            if ch == 1 {
                d[i] = v;
            } else {
                d[i * 3..i * 3 + 3].fill(v);
            }
        };
        let mut changed = false;
        for i in 0..wu * hu {
            if lum(&data, i) >= whiten_above as u32 && lum(&data, i) < 255 {
                set(&mut data, i, 255);
                changed = true;
            }
        }
        if despeckle {
            let dark = |d: &[u8], i: usize| lum(d, i) < 128;
            let snapshot = data.clone();
            for y in 0..hu {
                for x in 0..wu {
                    let i = y * wu + x;
                    if !dark(&snapshot, i) {
                        continue;
                    }
                    // A dark pixel with no dark neighbours is a speck.
                    let mut neighbours = 0;
                    for (dx, dy) in [(-1i64, -1i64), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                        let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                        if nx >= 0 && ny >= 0 && (nx as usize) < wu && (ny as usize) < hu && dark(&snapshot, ny as usize * wu + nx as usize) {
                            neighbours += 1;
                        }
                    }
                    if neighbours == 0 {
                        set(&mut data, i, 255);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            continue;
        }
        let mut dict = s.dict.clone();
        dict.remove(b"DecodeParms");
        dict.remove(b"Decode");
        dict.set("BitsPerComponent", Object::Integer(8));
        set_space(doc, s, &mut dict, ch as u8);
        let new_stream = if was_jpeg {
            let mut out = Vec::new();
            let color = if ch == 1 { image::ExtendedColorType::L8 } else { image::ExtendedColorType::Rgb8 };
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode(&data, w, h, color).map_err(|e| bad(&e.to_string()))?;
            dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
            Stream::new(dict, out)
        } else {
            dict.remove(b"Filter");
            let mut st = Stream::new(dict, data);
            let _ = st.compress();
            st
        };
        doc.objects.insert(id, Object::Stream(new_stream));
        cleaned += 1;
    }
    Ok(cleaned)
}

#[cfg(test)]
mod ccitt_tests {
    use super::*;

    #[test]
    fn images_flip_and_turn_about_their_centre() {
        let mut png = Vec::new();
        image::RgbImage::from_fn(40, 20, |x, _| if x < 20 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) }).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        add_image(&mut doc, 1, (0.25, 0.25), (0.75, 0.5), &png).unwrap();
        let left_red = |doc: &Document| {
            let r = crate::render::RenderSnapshot::from_document(doc).unwrap().render_page(1, 1.0).unwrap();
            let at = |x: u32, y: u32| { let i = ((y * r.width + x) * 4) as usize; (r.rgba[i], r.rgba[i + 2]) };
            at(r.width / 2 - 50, r.height * 3 / 8).0 > 200
        };
        assert!(left_red(&doc));
        let op = page_images(&doc, 1).unwrap()[0].op_index.unwrap();
        turn_image(&mut doc, 1, op, ImageTurn::FlipHorizontal).unwrap();
        assert!(!left_red(&doc), "red moved to the right");
        let img = page_images(&doc, 1).unwrap().remove(0);
        let (w0, h0) = (img.bbox[2] - img.bbox[0], img.bbox[3] - img.bbox[1]);
        turn_image(&mut doc, 1, img.op_index.unwrap(), ImageTurn::Clockwise).unwrap();
        let img2 = page_images(&doc, 1).unwrap().remove(0);
        assert!(((img2.bbox[2] - img2.bbox[0]) - h0).abs() < 0.5 && ((img2.bbox[3] - img2.bbox[1]) - w0).abs() < 0.5, "{:?}", img2.bbox);
        assert!(((img2.bbox[0] + img2.bbox[2]) - (img.bbox[0] + img.bbox[2])).abs() < 0.5, "same centre");
    }

    #[test]
    fn scans_become_g4_and_still_look_the_same() {
        // A "scanned page": black text-like bars on white, as an 8-bit gray Flate image.
        let (w, h) = (800u32, 1000u32);
        // Paper and ink with scanner noise, which Flate compresses badly.
        let mut seed = 12345u32;
        let mut px: Vec<u8> = (0..w * h).map(|_| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            240 + (seed >> 16) as u8 % 15
        }).collect();
        for y in (100..900).step_by(40) {
            for yy in y..y + 12 {
                for x in 80..720 {
                    if (x / 9) % 3 != 0 {
                        px[(yy * w + x) as usize] = (x % 17) as u8;
                    }
                }
            }
        }
        let mut png = Vec::new();
        image::GrayImage::from_raw(w, h, px).unwrap().write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut doc = crate::pages::blank_document(400.0, 500.0);
        add_image(&mut doc, 1, (0.0, 0.0), (1.0, 1.0), &png).unwrap();
        let before = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let r = monochrome_images(&mut doc, false).unwrap();
        assert_eq!(r.images, 1);
        assert!(r.bytes_after * 3 < r.bytes_before, "{r:?}");
        let after = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let diff = before.rgba.iter().zip(&after.rgba).filter(|(a, b)| (**a as i32 - **b as i32).abs() > 60).count();
        assert!(diff * 100 < before.rgba.len(), "{diff} of {} differ", before.rgba.len());
        // A 1-bit image reads back as the same pixels.
        let id = page_images(&doc, 1).unwrap()[0].id.unwrap();
        let s = doc.get_object(id).unwrap().as_stream().unwrap().clone();
        assert!(matches!(s.dict.get(b"Filter").unwrap().as_name().unwrap(), b"CCITTFaxDecode" | b"JBIG2Decode"));
        assert_eq!(monochrome_images(&mut doc, true).unwrap().images, 0, "already G4");
        // The G4 image decodes back to the thresholded bars (and exports as PNG).
        let (dw, dh, ch, back) = decode_pixels(&doc, &s).unwrap();
        assert_eq!((dw, dh, ch), (w, h, 1));
        assert_eq!(back[(100 * w + 90) as usize], 0, "ink");
        assert_eq!(back[(50 * w + 90) as usize], 255, "paper");
        assert_eq!(extract_image(&doc, id).unwrap().1, "png");
    }

    #[test]
    fn a_scan_with_a_figure_keeps_its_colours() {
        // Lines of text on gray-edged paper; the second page has a small coloured figure too.
        for figure in [false, true] {
            let img = image::RgbImage::from_fn(800, 1000, |x, y| {
                let noise = (x * 7919 % 31 + y * 104_729 % 37) as u8 % 9;
                image::Rgb(if figure && (600..700).contains(&x) && (500..600).contains(&y) { [220, 120 + noise, 30] } else if y % 40 < 12 && x % 9 < 6 && (80..720).contains(&x) { [if x % 9 == 0 { 120 } else { 30 }; 3] } else { [240 + noise; 3] })
            });
            let mut png = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            let mut doc = images_to_pdf(&[png]).unwrap();
            assert_eq!(monochrome_images(&mut doc, true).unwrap().images, usize::from(!figure), "figure: {figure}");
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn press_inks_look_as_on_the_page() {
        // Paper, the solid inks, two of them together, and a brown between the steps of the table.
        let shown = |c: [u8; 4]| cmyk_to_rgb(&c);
        assert_eq!([[0, 0, 0, 0], [255, 0, 0, 0], [0, 255, 0, 0], [0, 0, 255, 0], [0, 255, 255, 0], [0, 0, 0, 255]].map(shown), [vec![255, 255, 255], vec![0, 174, 239], vec![236, 0, 140], vec![255, 242, 0], vec![237, 29, 36], vec![35, 31, 32]]);
        let brown = shown([80, 140, 200, 60]);
        assert!(brown[0] > brown[1] && brown[1] > brown[2] && (130..160).contains(&brown[0]), "{brown:?}");
    }

    #[test]
    fn pictures_in_one_ink_keep_their_look() {
        use lopdf::dictionary;
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        // Light on the left (little ink), dark on the right, as a JPEG and as plain samples.
        let ink = image::GrayImage::from_fn(400, 400, |x, _| image::Luma([if x < 200 { 20 } else { 230 }]));
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 95).encode(&ink, 400, 400, image::ExtendedColorType::L8).unwrap();
        let tint = dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "N" => 1, "C0" => vec![0.into(); 4], "C1" => vec![0.into(), 0.into(), 0.into(), 1.into()] };
        let space = Object::Array(vec!["Separation".into(), "Black".into(), "DeviceCMYK".into(), tint.into()]);
        let dict = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 400, "Height" => 400, "BitsPerComponent" => 8, "ColorSpace" => space };
        let mut packed = dict.clone();
        packed.set("Filter", "DCTDecode");
        for s in [Stream::new(packed, jpg), Stream::new(dict, ink.into_raw())] {
            let id = doc.add_object(s.clone());
            let look = |doc: &Document, s: &Stream| {
                let (w, h, ch, px) = decode_pixels(doc, s).unwrap();
                assert_eq!(ch, 1);
                (px[(h / 2 * w + w / 4) as usize], px[(h / 2 * w + w * 3 / 4) as usize])
            };
            let (a, b) = look(&doc, &s);
            assert!(a.abs_diff(235) < 4 && b.abs_diff(25) < 4, "{a} {b}");
            // The saved picture and one with an area taken out look the same.
            let (file, _) = extract_image(&doc, id).unwrap();
            let file = image::load_from_memory(&file).unwrap().into_luma8();
            assert!(file.get_pixel(100, 200).0[0] > 230 && file.get_pixel(300, 200).0[0] < 30);
            let cut = blank_pixels(&doc, &s, &[400.0, 0.0, 0.0, 400.0, 0.0, 0.0], &[[0.0, 0.0, 40.0, 40.0]], None).unwrap();
            let (a, b) = look(&doc, &cut);
            assert!(a > 230 && b < 30, "{a} {b}");
        }
    }

    #[test]
    fn overlay_lines_up_from_two_features() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let mut png = Vec::new();
        image::RgbImage::from_pixel(10, 10, image::Rgb([20, 200, 20])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        // Overlay at x 0.1..0.3 (square page area 120 pt wide).
        add_image_with_opacity(&mut doc, 1, (0.1, 0.1), (0.3, 0.25), &png, 0.5).unwrap();
        let before = crate::text::page_images(&doc, 1).unwrap()[0].bbox;
        // Features: on the overlay at its left-top corner and right-top corner; underneath, the
        // same features twice as far apart, further right and down.
        let (w, _) = (before[2] - before[0], before[3] - before[1]);
        let fx = |x: f64| x / 600.0;
        let fy = |y: f64| 1.0 - y / 800.0;
        let a_ov = (fx(before[0] + 1.0), fy(before[3] - 1.0));
        let b_ov = (fx(before[2] - 1.0), fy(before[3] - 1.0));
        let a_base = (fx(300.0), fy(400.0));
        let b_base = (fx(300.0 + 2.0 * (w - 2.0)), fy(400.0));
        let s = align_image(&mut doc, 1, [a_ov, a_base, b_ov, b_base]).unwrap();
        assert!((s - 2.0).abs() < 1e-6, "{s}");
        let after = crate::text::page_images(&doc, 1).unwrap()[0].bbox;
        assert!((after[2] - after[0] - 2.0 * w).abs() < 0.5, "{before:?} {after:?}");
        assert!((after[0] - (300.0 - 2.0)).abs() < 0.5, "{after:?}");
        assert!(align_image(&mut doc, 1, [(0.9, 0.9), a_base, b_ov, b_base]).is_err());
    }

    #[test]
    fn see_through_image_stays_movable() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let mut png = Vec::new();
        image::RgbImage::from_pixel(4, 4, image::Rgb([200, 30, 30])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        add_image_with_opacity(&mut doc, 1, (0.1, 0.1), (0.5, 0.5), &png, 0.5).unwrap();
        let id = *doc.get_pages().get(&1).unwrap();
        let res = doc.get_dictionary(id).unwrap().get(b"Resources").unwrap().as_dict().unwrap();
        let gs = res.get(b"ExtGState").unwrap().as_dict().unwrap();
        assert_eq!(gs.iter().next().unwrap().1.as_dict().unwrap().get(b"ca").unwrap().as_float().unwrap(), 0.5);
        // Still an ordinary placed image: Select image can move it.
        assert_eq!(crate::text::page_images(&doc, 1).unwrap().len(), 1);
        let snap = crate::render::RenderSnapshot::from_document(&doc).unwrap();
        assert!(snap.render_page(1, 0.5).is_ok());
    }
    use super::*;

    #[test]
    fn downsampling_shrinks_oversized_images() {
        // A 600x600 photo shown 72 pt wide = 600 dpi; and a JPEG of the same.
        let mut jpeg = Vec::new();
        let px: Vec<u8> = (0..600u32 * 600).flat_map(|i| [(i % 251) as u8, (i / 600 % 241) as u8, 90]).collect();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95).encode(&px, 600, 600, image::ExtendedColorType::Rgb8).unwrap();
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_image(&mut doc, 1, (0.0, 0.0), (0.24, 0.24), &jpeg).unwrap();
        let before = page_images(&doc, 1).unwrap()[0].clone();
        assert_eq!(before.width, 600);
        let r = downsample_images(&mut doc, 150.0, 75).unwrap();
        assert_eq!(r.images, 1);
        assert!(r.bytes_after * 4 < r.bytes_before, "{r:?}");
        let after = page_images(&doc, 1).unwrap()[0].clone();
        assert_eq!(after.width, 150);
        assert_eq!(after.bbox.map(|v| v.round()), before.bbox.map(|v| v.round()), "placement changed");
        crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        // Already-small images are left alone.
        assert_eq!(downsample_images(&mut doc, 150.0, 75).unwrap().images, 0);
    }

    /// A micrograph with a profile of its own keeps it, or its grays would look different.
    #[test]
    fn colour_profiles_stay() {
        let mut jpeg = Vec::new();
        let px: Vec<u8> = (0..600u32 * 600).map(|i| (i % 600 * 255 / 600) as u8).collect();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95).encode(&px, 600, 600, image::ExtendedColorType::L8).unwrap();
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        add_image(&mut doc, 1, (0.0, 0.0), (0.24, 0.24), &jpeg).unwrap();
        let id = page_images(&doc, 1).unwrap()[0].id.unwrap();
        let profile = doc.add_object(Stream::new(lopdf::dictionary! { "N" => 1 }, vec![0; 200]));
        let own = Object::Array(vec!["ICCBased".into(), profile.into()]);
        doc.get_object_mut(id).unwrap().as_stream_mut().unwrap().dict.set("ColorSpace", own.clone());
        assert_eq!(downsample_images(&mut doc, 150.0, 75).unwrap().images, 1);
        assert_eq!(clean_scan(&mut doc, 1, 200, false).unwrap(), 1);
        let d = &doc.get_object(id).unwrap().as_stream().unwrap().dict;
        assert_eq!((d.get(b"ColorSpace").unwrap(), d.get(b"Width").unwrap()), (&own, &Object::Integer(150)));
    }

    fn png_rgba(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().unwrap();
        let px: Vec<u8> = (0..w * h).flat_map(|i| if i % 2 == 0 { [200, 0, 0, 255] } else { [200, 0, 0, 128] }).collect();
        wr.write_image_data(&px).unwrap();
        wr.finish().unwrap();
        out
    }

    #[test]
    fn images_become_pages_and_render() {
        let doc = images_to_pdf(&[png_rgba(40, 20)]).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 2.0).unwrap();
        assert_eq!((img.width, img.height), (60, 30));
        assert!(img.rgba[0] > 150 && img.rgba[1] < 120, "{:?}", &img.rgba[..4]);
    }

    #[test]
    fn image_placed_inside_dragged_box() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        add_image(&mut doc, 1, (0.0, 0.0), (0.5, 0.5), &png_rgba(10, 10)).unwrap();
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let px = |x: u32, y: u32| img.rgba[((y * img.width + x) * 4) as usize];
        assert!(px(50, 50) < 250, "image missing in top-left quarter"); // tinted red
        assert_eq!(px(150, 150), 255, "image leaked outside its box");
        let imgs = page_images(&doc, 1).unwrap();
        assert_eq!(imgs.len(), 1);
        let b = imgs[0].bbox;
        assert!((b[0] - 0.0).abs() < 0.01 && (b[3] - 200.0).abs() < 0.01 && (b[2] - 100.0).abs() < 0.01, "{b:?}");

        // Move it to the bottom-right quarter.
        move_image(&mut doc, 1, imgs[0].op_index.unwrap(), [110.0, 10.0, 190.0, 90.0]).unwrap();
        let moved = page_images(&doc, 1).unwrap();
        let nb = moved[0].bbox;
        assert!((nb[0] - 110.0).abs() < 0.01 && (nb[1] - 10.0).abs() < 0.01 && (nb[2] - 190.0).abs() < 0.01, "{nb:?}");
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let px = |x: u32, y: u32| img.rgba[((y * img.width + x) * 4) as usize];
        assert_eq!(px(50, 50), 255, "old place still painted");
        assert!(px(150, 150) < 250, "image not at its new place");

        // Extract gives a PNG of the original pixels.
        let (png, ext) = extract_image(&doc, moved[0].id.unwrap()).unwrap();
        assert_eq!((ext, &png[1..4]), ("png", b"PNG".as_slice()));

        // Replace, then delete.
        replace_image(&mut doc, 1, moved[0].op_index.unwrap(), &png_rgba(4, 4)).unwrap();
        let r = page_images(&doc, 1).unwrap();
        assert_eq!((r.len(), r[0].width), (1, 4));
        delete_image(&mut doc, 1, r[0].op_index.unwrap()).unwrap();
        assert!(page_images(&doc, 1).unwrap().is_empty());

        let jpeg = [0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, 0, 30, 0, 40, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(jpeg_info(&jpeg), Some((40, 30, 3, false)));
    }

    #[test]
    fn scan_cleanup_whitens_and_despeckles() {
        // 20x20 grey "paper" (230) with one isolated speck and a solid 3x3 dark block.
        let (w, h) = (20u32, 20u32);
        let mut px = vec![230u8; (w * h) as usize];
        px[5 * 20 + 5] = 0; // speck
        for y in 10..13 {
            for x in 10..13 {
                px[y * 20 + x] = 0; // real mark
            }
        }
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, w, h);
            e.set_color(png::ColorType::Grayscale);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&px).unwrap();
        }
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        add_image(&mut doc, 1, (0.0, 0.0), (1.0, 1.0), &png).unwrap();
        assert_eq!(clean_scan(&mut doc, 1, 200, true).unwrap(), 1);
        let id = page_images(&doc, 1).unwrap()[0].id.unwrap();
        let (_, _, _, data) = decode_pixels(&doc, doc.get_object(id).unwrap().as_stream().unwrap()).unwrap();
        assert_eq!(data[0], 255, "background not whitened");
        assert_eq!(data[5 * 20 + 5], 255, "speck kept");
        assert_eq!(data[11 * 20 + 11], 0, "real mark removed");
    }
}
