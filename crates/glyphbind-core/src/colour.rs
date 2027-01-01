//! Colour conversion: turn a document into grayscale (text, vector art and images).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::{HashMap, HashSet};

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream};

use crate::error::Result;
use crate::inspect::deref;

fn num(o: &Object) -> f64 {
    match o {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => *r as f64,
        _ => 0.0,
    }
}

fn gray_from(values: &[f64]) -> f64 {
    match values.len() {
        3 => 0.299 * values[0] + 0.587 * values[1] + 0.114 * values[2],
        4 if values[..3].iter().all(|v| *v < 0.005) => 1.0 - values[3],
        // As bright as these inks look on the page.
        4 => {
            let inks: Vec<u8> = values.iter().map(|v| (v * 255.0).round() as u8).collect();
            gray_from(&crate::media::cmyk_to_rgb(&inks).iter().map(|v| *v as f64 / 255.0).collect::<Vec<_>>())
        }
        _ => values.first().copied().unwrap_or(0.0),
    }
}

/// What the names of resources (colour spaces, pictures, layers) mean to each page, form and
/// pattern: "Cs6" on one page may be quite another space on the next.
pub(crate) struct Names<T> {
    by: HashMap<ObjectId, HashMap<Vec<u8>, T>>,
    /// For streams without resources of their own, which take those of their page.
    any: HashMap<Vec<u8>, T>,
}

impl<T> Names<T> {
    pub(crate) fn get(&self, owner: ObjectId, name: &[u8]) -> Option<&T> {
        match self.by.get(&owner) {
            Some(own) => own.get(name),
            None => self.any.get(name),
        }
    }
}

/// The resources of one `kind` ("ColorSpace", "XObject") that `read` makes something of.
pub(crate) fn names_with<T: Clone>(doc: &Document, kind: &[u8], read: impl Fn(&Object) -> Option<T>) -> Names<T> {
    let named = |res: &Object| -> HashMap<Vec<u8>, T> {
        let cs = deref(doc, res).as_dict().ok().and_then(|r| r.get(kind).ok()).and_then(|o| deref(doc, o).as_dict().ok());
        cs.map(|cs| cs.iter().filter_map(|(name, v)| Some((name.clone(), read(v)?))).collect()).unwrap_or_default()
    };
    let mut by: HashMap<ObjectId, HashMap<Vec<u8>, T>> = HashMap::new();
    for (id, obj) in &doc.objects {
        if let Some(res) = obj.as_stream().ok().and_then(|s| s.dict.get(b"Resources").ok()) {
            by.insert(*id, named(res));
        }
    }
    for (_, id) in doc.get_pages() {
        if let Some(res) = crate::inspect::inherited_attr(doc, id, b"Resources") {
            by.insert(id, named(res));
        }
    }
    let any = by.values().flatten().map(|(k, v)| (k.clone(), v.clone())).collect();
    Names { by, any }
}

/// Number of components of every named colour space; Indexed, Separation, DeviceN, Pattern: 0, left alone.
fn named_spaces(doc: &Document) -> Names<usize> {
    names_with(doc, b"ColorSpace", |v| Some(space_components(doc, v)))
}

/// What colours are converted into.
struct To<'a> {
    space: &'static [u8],
    fill: &'static str,
    stroke: &'static str,
    /// Component counts of the source spaces that are converted.
    from: &'a [usize],
    conv: &'a dyn Fn(&[f64]) -> Vec<f64>,
}

/// Rewrites colour operators in one content stream into the target space.
fn map_ops(ops: Vec<Operation>, owner: ObjectId, spaces: &Names<usize>, to: &To) -> (Vec<Operation>, bool) {
    let mut changed = false;
    // Components of the current fill / stroke colour space (0 = leave its colours alone), saved by q / Q.
    let (mut fill_n, mut stroke_n) = (1usize, 1usize);
    let mut stack = Vec::new();
    let vals_of = |v: Vec<f64>| v.into_iter().map(|x| Object::Real(x.clamp(0.0, 1.0) as f32)).collect::<Vec<_>>();
    let conv = |n: usize, vals: &[f64]| (to.from.contains(&n) && vals.len() == n).then(|| vals_of((to.conv)(vals)));
    let out = ops
        .into_iter()
        .map(|op| {
            let vals: Vec<f64> = op.operands.iter().map(num).collect();
            // These choose the colour space as well: "0 1 1 0 k" may be followed by "0 0.5 0.4 0 sc".
            match op.operator.as_str() {
                "g" => fill_n = 1,
                "rg" => fill_n = 3,
                "k" => fill_n = 4,
                "G" => stroke_n = 1,
                "RG" => stroke_n = 3,
                "K" => stroke_n = 4,
                "q" => stack.push((fill_n, stroke_n)),
                "Q" => (fill_n, stroke_n) = stack.pop().unwrap_or((fill_n, stroke_n)),
                _ => {}
            }
            let new = match op.operator.as_str() {
                "g" => conv(1, &vals).map(|v| Operation::new(to.fill, v)),
                "G" => conv(1, &vals).map(|v| Operation::new(to.stroke, v)),
                "rg" => conv(3, &vals).map(|v| Operation::new(to.fill, v)),
                "k" => conv(4, &vals).map(|v| Operation::new(to.fill, v)),
                "RG" => conv(3, &vals).map(|v| Operation::new(to.stroke, v)),
                "K" => conv(4, &vals).map(|v| Operation::new(to.stroke, v)),
                "cs" | "CS" => {
                    let name = op.operands.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                    let n = match name {
                        b"DeviceRGB" => 3,
                        b"DeviceCMYK" => 4,
                        b"DeviceGray" => 1,
                        other => spaces.get(owner, other).copied().unwrap_or(0),
                    };
                    if op.operator == "cs" {
                        fill_n = n;
                    } else {
                        stroke_n = n;
                    }
                    to.from.contains(&n).then(|| Operation::new(&op.operator, vec![Object::Name(to.space.to_vec())]))
                }
                "sc" | "scn" => conv(fill_n, &vals).map(|v| Operation::new(&op.operator, v)),
                "SC" | "SCN" => conv(stroke_n, &vals).map(|v| Operation::new(&op.operator, v)),
                "BI" => match op.operands.first() {
                    Some(Object::Stream(img)) => inline_image(img, to).map(|s| Operation::new("BI", vec![Object::Stream(s)])),
                    _ => None,
                },
                _ => None,
            };
            match new {
                Some(n) => {
                    changed = true;
                    n
                }
                None => op,
            }
        })
        .collect();
    (out, changed)
}

/// An inline image (BI … ID … EI) with its pixels converted, if it is an 8-bit RGB or
/// CMYK image, uncompressed or Flate-compressed.
// ponytail: inline images with other filters (JPEG, LZW, ASCII), Decode arrays or other bit depths keep their colours.
fn inline_image(img: &Stream, to: &To) -> Option<Stream> {
    let d = &img.dict;
    let get = |short: &[u8], long: &[u8]| d.get(short).or_else(|_| d.get(long)).ok();
    if get(b"IM", b"ImageMask").and_then(|o| o.as_bool().ok()) == Some(true) || get(b"D", b"Decode").is_some() || get(b"DP", b"DecodeParms").is_some() {
        return None;
    }
    let n = match get(b"CS", b"ColorSpace")?.as_name().ok()? {
        b"RGB" | b"DeviceRGB" => 3,
        b"CMYK" | b"DeviceCMYK" => 4,
        _ => return None,
    };
    let (w, h, bpc) = (get(b"W", b"Width")?.as_i64().ok()?, get(b"H", b"Height")?.as_i64().ok()?, get(b"BPC", b"BitsPerComponent")?.as_i64().ok()?);
    if !to.from.contains(&n) || bpc != 8 || w <= 0 || h <= 0 {
        return None;
    }
    let data = match get(b"F", b"Filter") {
        None => img.content.clone(),
        Some(Object::Name(f)) if f == b"Fl" || f == b"FlateDecode" => {
            use std::io::Read;
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(&img.content[..]).read_to_end(&mut out).ok()?;
            out
        }
        _ => return None,
    };
    let px = (w as usize).checked_mul(h as usize)?;
    let pixels: Vec<u8> = data
        .get(..px.checked_mul(n)?)?
        .chunks(n)
        .flat_map(|p| (to.conv)(&p.iter().map(|v| *v as f64 / 255.0).collect::<Vec<_>>()).into_iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
        .collect();
    let mut dict = d.clone();
    for k in [b"F".as_slice(), b"Filter", b"CS", b"ColorSpace", b"Length"] {
        dict.remove(k);
    }
    dict.set("CS", Object::Name(to.space.to_vec()));
    Some(Stream::new(dict, pixels))
}

fn gray_ops(ops: Vec<Operation>, owner: ObjectId, spaces: &Names<usize>) -> (Vec<Operation>, bool) {
    map_ops(ops, owner, spaces, &To { space: b"DeviceGray", fill: "g", stroke: "G", from: &[3, 4], conv: &|v| vec![gray_from(v)] })
}

#[derive(Debug, Clone, Default)]
pub struct GrayReport {
    pub streams: usize,
    pub images: usize,
    /// Gradients (shadings) whose colours were converted.
    pub gradients: usize,
}

/// Number of colour components of a (non-indexed, non-spot) colour space; 0 otherwise.
fn space_components(doc: &Document, cs: &Object) -> usize {
    match deref(doc, cs) {
        Object::Name(n) if n == b"DeviceRGB" || n == b"CalRGB" => 3,
        Object::Name(n) if n == b"DeviceCMYK" => 4,
        Object::Name(n) if n == b"DeviceGray" || n == b"CalGray" => 1,
        Object::Array(a) => match a.first().and_then(|o| o.as_name().ok()) {
            Some(b"ICCBased") => a.get(1).and_then(|s| deref(doc, s).as_stream().ok()).and_then(|s| s.dict.get(b"N").ok()).and_then(|n| n.as_i64().ok()).unwrap_or(0) as usize,
            Some(b"CalRGB") => 3,
            Some(b"CalGray") => 1,
            _ => 0,
        },
        _ => 0,
    }
}

/// Whether a shading function can be converted: exponential (type 2) functions with
/// `n`-component end colours, or stitching (type 3) functions made of them.
fn function_convertible(doc: &Document, f: &Object, n: usize, depth: usize) -> bool {
    let Ok(d) = deref(doc, f).as_dict() else { return false }; // sampled / PostScript functions are streams
    match d.get(b"FunctionType").and_then(Object::as_i64) {
        Ok(2) => [b"C0".as_slice(), b"C1"].iter().all(|k| d.get(k).and_then(Object::as_array).is_ok_and(|a| a.len() == n)),
        Ok(3) => depth < 8 && d.get(b"Functions").and_then(Object::as_array).is_ok_and(|fs| !fs.is_empty() && fs.iter().all(|f| function_convertible(doc, f, n, depth + 1))),
        _ => false,
    }
}

/// Converts a function dictionary's colours in place; referenced sub-functions are queued.
fn convert_function(d: &mut lopdf::Dictionary, conv: &dyn Fn(&[f64]) -> Vec<f64>, queue: &mut Vec<ObjectId>) {
    d.remove(b"Range");
    for k in [b"C0".as_slice(), b"C1"] {
        if let Ok(Object::Array(a)) = d.get_mut(k) {
            let vals: Vec<f64> = a.iter().map(num).collect();
            *a = conv(&vals).into_iter().map(|v| Object::Real(v.clamp(0.0, 1.0) as f32)).collect();
        }
    }
    if let Ok(Object::Array(fs)) = d.get_mut(b"Functions") {
        for f in fs {
            match f {
                Object::Reference(id) => queue.push(*id),
                Object::Dictionary(sub) => convert_function(sub, conv, queue),
                _ => {}
            }
        }
    }
}

/// Converts the colours of every axial, radial and function-based gradient whose
/// colour space has one of the `from` component counts.
// ponytail: mesh gradients (shading types 4-7) and sampled / PostScript functions keep their colours; end colours are converted, so the blend between them follows the new space.
fn convert_shadings(doc: &mut Document, space: &[u8], from: &[usize], conv: &dyn Fn(&[f64]) -> Vec<f64>) -> usize {
    fn walk(o: &mut Object, doc: &Document, space: &[u8], from: &[usize], conv: &dyn Fn(&[f64]) -> Vec<f64>, queue: &mut Vec<ObjectId>, n: &mut usize) {
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &mut s.dict,
            Object::Array(a) => {
                a.iter_mut().for_each(|x| walk(x, doc, space, from, conv, queue, n));
                return;
            }
            _ => return,
        };
        if let Ok(kind) = d.get(b"ShadingType").and_then(Object::as_i64) {
            let comps = d.get(b"ColorSpace").map(|cs| space_components(doc, cs)).unwrap_or(0);
            let Ok(f) = d.get(b"Function").cloned() else { return };
            if !(1..=3).contains(&kind) || !from.contains(&comps) || !function_convertible(doc, &f, comps, 0) {
                return;
            }
            d.set("ColorSpace", Object::Name(space.to_vec()));
            if let Ok(Object::Array(bg)) = d.get_mut(b"Background") {
                let vals: Vec<f64> = bg.iter().map(num).collect();
                *bg = conv(&vals).into_iter().map(|v| Object::Real(v as f32)).collect();
            }
            match d.get_mut(b"Function") {
                Ok(Object::Reference(id)) => queue.push(*id),
                Ok(Object::Dictionary(fd)) => convert_function(fd, conv, queue),
                _ => {}
            }
            *n += 1;
            return;
        }
        for (_, v) in d.iter_mut() {
            walk(v, doc, space, from, conv, queue, n);
        }
    }
    let mut count = 0;
    let mut queue = Vec::new();
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        let mut obj = doc.objects[&id].clone();
        let mut n = 0;
        walk(&mut obj, doc, space, from, conv, &mut queue, &mut n);
        if n > 0 {
            doc.objects.insert(id, obj);
            count += n;
        }
    }
    let mut done = HashSet::new();
    while let Some(id) = queue.pop() {
        if done.insert(id) {
            if let Some(Object::Dictionary(d)) = doc.objects.get_mut(&id) {
                convert_function(d, conv, &mut queue);
            }
        }
    }
    count
}

/// Every content stream: each page's /Contents, every form XObject (incl. appearances) and tiling
/// pattern. `f` also gets the id of the page, form or pattern, whose resources the names are from.
pub(crate) fn rewrite_streams(doc: &mut Document, f: impl Fn(ObjectId, Vec<Operation>) -> (Vec<Operation>, bool)) -> Result<usize> {
    let mut streams: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut n = 0;
    for (_, pid) in doc.get_pages() {
        match doc.get_page_contents(pid)[..] {
            [] => {}
            [one] => {
                streams.insert(one, pid);
            }
            // A page in several streams is one text: they may be cut anywhere, inside an array of
            // letters too (that line was lost), and the graphics state goes on from one to the next.
            _ => {
                let Ok(content) = crate::content::decode(&doc.get_page_content(pid)) else { continue };
                let (ops, changed) = f(pid, content.operations);
                if changed {
                    crate::text::set_page_content(doc, pid, ops)?;
                    n += 1;
                }
            }
        }
    }
    for (id, obj) in &doc.objects {
        if let Ok(s) = obj.as_stream() {
            // Form XObjects (incl. annotation appearances) and tiling-pattern cells.
            if s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form".as_slice()) || s.dict.get(b"PatternType").and_then(Object::as_i64).ok() == Some(1) {
                streams.insert(*id, *id);
            }
        }
    }
    let mut streams: Vec<(ObjectId, ObjectId)> = streams.into_iter().collect();
    streams.sort();
    for (id, owner) in streams {
        let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { continue };
        let data = if s.dict.has(b"Filter") { s.decompressed_content().unwrap_or_else(|_| s.content.clone()) } else { s.content.clone() };
        let Ok(content) = crate::content::decode(&data) else { continue };
        let (ops, changed) = f(owner, content.operations);
        if !changed {
            continue;
        }
        let mut dict = s.dict.clone();
        dict.remove(b"Filter");
        dict.remove(b"DecodeParms");
        let mut st = Stream::new(dict, Content { operations: ops }.encode()?);
        let _ = st.compress();
        doc.objects.insert(id, Object::Stream(st));
        n += 1;
    }
    Ok(n)
}

fn image_ids(doc: &Document) -> Vec<ObjectId> {
    doc.objects
        .iter()
        .filter(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice()) && !s.dict.has(b"ImageMask")))
        .map(|(id, _)| *id)
        .collect()
}

/// Converts the whole document to grayscale: colour operators in page content,
/// form XObjects and annotation appearances, and colour images.
// ponytail: mesh gradients, and images and gradients in spot colours, keep theirs.
pub fn convert_to_grayscale(doc: &mut Document) -> Result<GrayReport> {
    spots_to_process(doc)?;
    let spaces = named_spaces(doc);
    let gradients = convert_shadings(doc, b"DeviceGray", &[3, 4], &|v| vec![gray_from(v)]);
    let mut report = GrayReport { streams: rewrite_streams(doc, |owner, ops| gray_ops(ops, owner, &spaces))?, images: 0, gradients };
    for id in image_ids(doc) {
        if crate::media::grayscale_image(doc, id)? {
            report.images += 1;
        }
    }
    Ok(report)
}

/// The colours of all text, line art and gradients put through `change`, as RGB.
// ponytail: a colour space chosen without a colour after it starts at black, not at white.
pub(crate) fn change_art(doc: &mut Document, change: impl Fn([f64; 3]) -> [f64; 3]) -> Result<usize> {
    spots_to_process(doc)?;
    let spaces = named_spaces(doc);
    let f = |v: &[f64]| -> Vec<f64> {
        change(match v {
            [r, g, b] => [*r, *g, *b],
            [c, m, y, k] => [c, m, y].map(|x| (1.0 - x) * (1.0 - k)),
            _ => [v.first().copied().unwrap_or(0.0); 3],
        })
        .to_vec()
    };
    let from = [1, 3, 4];
    convert_shadings(doc, b"DeviceRGB", &from, &f);
    let to = To { space: b"DeviceRGB", fill: "rg", stroke: "RG", from: &from, conv: &f };
    rewrite_streams(doc, |owner, ops| map_ops(ops, owner, &spaces, &to))
}

/// sRGB -> press CMYK through an ICC output profile (e.g. Coated FOGRA39), relative colorimetric.
pub fn cmyk_converter(icc: &[u8]) -> Result<impl Fn([u8; 3]) -> [u8; 4]> {
    use moxcms::{ColorProfile, Layout, TransformOptions};
    let err = |e: moxcms::CmsError| crate::error::GlyphbindError::InvalidArgument(format!("ICC profile: {e:?}"));
    let dst = ColorProfile::new_from_slice(icc).map_err(err)?;
    if dst.color_space != moxcms::DataColorSpace::Cmyk {
        return Err(crate::error::GlyphbindError::InvalidArgument("The profile is not a CMYK press profile".into()));
    }
    let t = ColorProfile::new_srgb().create_transform_8bit(Layout::Rgb, &dst, Layout::Rgba, TransformOptions::default()).map_err(err)?;
    Ok(move |rgb: [u8; 3]| {
        let mut out = [0u8; 4];
        let _ = t.transform(&rgb, &mut out);
        out
    })
}

/// Converts RGB colours (operators in all content streams, and RGB images) into
/// DeviceCMYK for the given press profile. Gray and CMYK colours are kept.
// ponytail: spot colours (kept on purpose: they print as their own ink) and mesh gradients keep their colours; palette images get a CMYK palette; JPEGs are re-stored Flate-compressed (no CMYK JPEG encoder).
pub fn convert_to_cmyk(doc: &mut Document, icc: &[u8]) -> Result<GrayReport> {
    let conv = cmyk_converter(icc)?;
    let spaces = named_spaces(doc);
    let f = |v: &[f64]| conv([v[0], v[1], v[2]].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)).iter().map(|c| *c as f64 / 255.0).collect();
    let to = To { space: b"DeviceCMYK", fill: "k", stroke: "K", from: &[3], conv: &f };
    let gradients = convert_shadings(doc, b"DeviceCMYK", &[3], &f);
    let mut report = GrayReport { streams: rewrite_streams(doc, |owner, ops| map_ops(ops, owner, &spaces, &to))?, images: 0, gradients };
    for id in image_ids(doc) {
        if crate::media::cmyk_image(doc, id, &conv)? {
            report.images += 1;
        }
    }
    Ok(report)
}

/// A spot ink (Separation or DeviceN colorant) and where it is used.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Ink {
    pub name: String,
    /// The process colour space it falls back to (DeviceCMYK, DeviceRGB…).
    pub alternate: String,
    pub pages: Vec<u32>,
}

/// The spot inks in the document (Acrobat's Ink Manager list), by name. Process inks
/// (cyan, magenta, yellow, black) are not listed; /All and /None are left out.
pub fn spot_inks(doc: &Document) -> Vec<Ink> {
    fn names_of(doc: &Document, cs: &Object, out: &mut Vec<(String, String)>) {
        let Ok(a) = crate::inspect::deref(doc, cs).as_array() else { return };
        let name = |o: &Object| crate::inspect::deref(doc, o).as_name().ok().map(|n| String::from_utf8_lossy(n).into_owned());
        let alt = a.get(2).and_then(|o| name(o).or_else(|| crate::inspect::deref(doc, o).as_array().ok().and_then(|x| x.first()).and_then(name))).unwrap_or_default();
        match a.first().and_then(name).as_deref() {
            Some("Separation") => out.extend(a.get(1).and_then(name).map(|n| (n, alt))),
            Some("DeviceN") => {
                if let Some(Ok(list)) = a.get(1).map(|o| crate::inspect::deref(doc, o).as_array()) {
                    out.extend(list.iter().filter_map(name).map(|n| (n, alt.clone())));
                }
            }
            Some("Indexed") => {
                if let Some(base) = a.get(1) {
                    names_of(doc, base, out);
                }
            }
            _ => {}
        }
    }
    /// Colour spaces in a resource dictionary and the forms / images it uses (depth-limited).
    fn scan(doc: &Document, res: &Object, depth: usize, out: &mut Vec<(String, String)>) {
        let Ok(res) = crate::inspect::deref(doc, res).as_dict() else { return };
        if let Ok(Ok(spaces)) = res.get(b"ColorSpace").map(|o| crate::inspect::deref(doc, o).as_dict()) {
            for (_, cs) in spaces.iter() {
                names_of(doc, cs, out);
            }
        }
        if depth == 0 {
            return;
        }
        if let Ok(Ok(xobjects)) = res.get(b"XObject").map(|o| crate::inspect::deref(doc, o).as_dict()) {
            for (_, x) in xobjects.iter() {
                if let Ok(s) = crate::inspect::deref(doc, x).as_stream() {
                    if let Ok(cs) = s.dict.get(b"ColorSpace") {
                        names_of(doc, cs, out);
                    }
                    if let Ok(r) = s.dict.get(b"Resources") {
                        scan(doc, r, depth - 1, out);
                    }
                }
            }
        }
    }
    let mut inks: Vec<Ink> = Vec::new();
    for (page, id) in doc.get_pages() {
        let mut found = Vec::new();
        if let Some(res) = crate::inspect::inherited_attr(doc, id, b"Resources") {
            scan(doc, res, 4, &mut found);
        }
        for (name, alternate) in found {
            if matches!(name.as_str(), "All" | "None" | "Cyan" | "Magenta" | "Yellow" | "Black") {
                continue;
            }
            match inks.iter_mut().find(|i| i.name == name) {
                Some(i) => {
                    if !i.pages.contains(&page) {
                        i.pages.push(page);
                    }
                }
                None => inks.push(Ink { name, alternate, pages: vec![page] }),
            }
        }
    }
    inks.sort_by(|a, b| a.name.cmp(&b.name));
    inks
}

/// A spot colour space found in the resources: its alternate (process) space and the
/// tint transform that gives the process values.
#[derive(Clone)]
struct SpotSpace {
    inputs: usize,
    alt: &'static str,
    tint: Object,
}

/// Separation / DeviceN spaces by resource name, whose alternate is a device space.
fn spot_spaces(doc: &Document) -> Names<SpotSpace> {
    names_with(doc, b"ColorSpace", |v| {
        let a = deref(doc, v).as_array().ok()?;
        let inputs = match a.first()?.as_name().ok()? {
            b"Separation" => 1,
            b"DeviceN" => deref(doc, a.get(1)?).as_array().ok()?.len(),
            _ => return None,
        };
        let alt = match space_components(doc, a.get(2)?) {
            1 => "g",
            3 => "rg",
            4 => "k",
            _ => return None,
        };
        Some(SpotSpace { inputs, alt, tint: deref(doc, a.get(3)?).clone() })
    })
}

/// What converting spot colours did.
#[derive(Debug, Clone, Default)]
pub struct SpotReport {
    pub streams: usize,
    pub inks: Vec<String>,
}

/// Prints spot colours (Separation and DeviceN, e.g. PANTONE inks) with process inks
/// instead, through each spot's own tint transform (Ink Manager → "Convert all spots to
/// process"), in page content, forms and patterns. Images and gradients drawn in spot
/// spaces keep them.
pub fn spots_to_process(doc: &mut Document) -> Result<SpotReport> {
    let spaces = spot_spaces(doc);
    let inks = spot_inks(doc).into_iter().map(|i| i.name).collect();
    if spaces.any.is_empty() {
        return Ok(SpotReport { streams: 0, inks });
    }
    let snapshot = doc.clone();
    let reals = |v: Vec<f64>| v.into_iter().map(|x| Object::Real(x.clamp(0.0, 1.0) as f32)).collect::<Vec<_>>();
    let streams = rewrite_streams(doc, |owner, ops| {
        let mut changed = false;
        // Current fill / stroke spot (None = some other space), saved by q / Q.
        let (mut fill, mut stroke): (Option<SpotSpace>, Option<SpotSpace>) = (None, None);
        let mut stack = Vec::new();
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            match op.operator.as_str() {
                "q" => stack.push((fill.clone(), stroke.clone())),
                "Q" => {
                    if let Some((f, s)) = stack.pop() {
                        fill = f;
                        stroke = s;
                    }
                }
                "cs" | "CS" => {
                    let spot = op.operands.first().and_then(|o| o.as_name().ok()).and_then(|n| spaces.get(owner, n)).cloned();
                    if let Some(sp) = &spot {
                        // Setting a spot space selects full tint (1.0 for every colorant).
                        if let Some(v) = crate::function::eval(&snapshot, &sp.tint, &vec![1.0; sp.inputs]) {
                            let o = if op.operator == "cs" { sp.alt.to_string() } else { sp.alt.to_uppercase() };
                            out.push(Operation::new(&o, reals(v)));
                            changed = true;
                            if op.operator == "cs" { fill = spot } else { stroke = spot }
                            continue;
                        }
                    }
                    if op.operator == "cs" { fill = None } else { stroke = None }
                }
                "sc" | "scn" | "SC" | "SCN" => {
                    let is_fill = op.operator.starts_with('s');
                    if let Some(sp) = if is_fill { &fill } else { &stroke } {
                        let tints: Vec<f64> = op.operands.iter().map(num).collect();
                        if let Some(v) = crate::function::eval(&snapshot, &sp.tint, &tints) {
                            let o = if is_fill { sp.alt.to_string() } else { sp.alt.to_uppercase() };
                            out.push(Operation::new(&o, reals(v)));
                            changed = true;
                            continue;
                        }
                    }
                }
                // Device colour operators leave the spot space.
                "g" | "rg" | "k" => fill = None,
                "G" | "RG" | "K" => stroke = None,
                _ => {}
            }
            out.push(op);
        }
        (out, changed)
    })?;
    Ok(SpotReport { streams, inks })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spot_colours_become_process() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        let tint = lopdf::Stream::new(lopdf::dictionary! { "FunctionType" => 4, "Domain" => vec![0.into(), 1.into()], "Range" => vec![0.into(), 1.into(), 0.into(), 1.into(), 0.into(), 1.into(), 0.into(), 1.into()] }, b"{dup 0 mul exch dup 0.6 mul exch dup 1 mul exch 0 mul}".to_vec());
        let tint = doc.add_object(tint);
        let cs = doc.add_object(Object::Array(vec![Object::Name(b"Separation".to_vec()), Object::Name(b"PANTONE 152 C".to_vec()), Object::Name(b"DeviceCMYK".to_vec()), Object::Reference(tint)]));
        let page = doc.get_pages()[&1];
        let c = doc.add_object(Stream::new(lopdf::Dictionary::new(), b"q /CS0 cs 0.5 scn 0 0 50 50 re f Q /CS0 CS 1 SCN 0 0 m 9 9 l S 0 g".to_vec()));
        let p = doc.get_dictionary_mut(page).unwrap();
        p.set("Contents", c);
        p.set("Resources", lopdf::dictionary! { "ColorSpace" => lopdf::dictionary! { "CS0" => cs } });
        let r = spots_to_process(&mut doc).unwrap();
        assert_eq!((r.streams, r.inks.clone()), (1, vec!["PANTONE 152 C".to_string()]));
        let s = doc.get_object(c).unwrap().as_stream().unwrap();
        let ops = Content::decode(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).unwrap().operations;
        let names: Vec<&str> = ops.iter().map(|o| o.operator.as_str()).collect();
        assert!(!names.iter().any(|n| ["cs", "scn", "CS", "SCN"].contains(n)), "{names:?}");
        let k: Vec<Vec<f64>> = ops.iter().filter(|o| o.operator == "k").map(|o| o.operands.iter().map(num).collect()).collect();
        assert_eq!(k.last().unwrap().iter().map(|v| (v * 100.0).round()).collect::<Vec<_>>(), [0.0, 30.0, 50.0, 0.0]);
        crate::render::RenderSnapshot::from_document(&doc).unwrap();
    }

    #[test]
    fn spot_inks_are_listed_with_their_pages() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        crate::pages::insert_blank_page(&mut doc, 1, 100.0, 100.0).unwrap();
        let tint = lopdf::dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "C0" => vec![0.into(), 0.into(), 0.into(), 0.into()], "C1" => vec![Object::Real(0.0), Object::Real(0.6), Object::Real(1.0), Object::Real(0.0)], "N" => 1 };
        let pantone = doc.add_object(Object::Array(vec![Object::Name(b"Separation".to_vec()), Object::Name(b"PANTONE 152 C".to_vec()), Object::Name(b"DeviceCMYK".to_vec()), Object::Dictionary(tint)]));
        let page2 = doc.get_pages()[&2];
        doc.get_dictionary_mut(page2).unwrap().set("Resources", lopdf::dictionary! { "ColorSpace" => lopdf::dictionary! { "CS0" => pantone } });
        let inks = spot_inks(&doc);
        assert_eq!(inks, vec![Ink { name: "PANTONE 152 C".into(), alternate: "DeviceCMYK".into(), pages: vec![2] }]);
    }

    #[test]
    fn press_inks_turn_as_grey_as_they_look() {
        assert_eq!(gray_from(&[0.0, 0.0, 0.0, 1.0]), 0.0);
        assert_eq!(gray_from(&[0.0; 4]), 1.0);
        assert!((gray_from(&[1.0, 0.87, 0.01, 0.0]) - 0.25).abs() < 0.03, "the blue of a journal's title bar");
    }

    #[test]
    fn everything_turns_gray() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.1, "Red title", &crate::stamp::TextStyle { size: 20.0, color: [0.9, 0.1, 0.1], ..Default::default() }).unwrap();
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 4, 4);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&[20, 200, 60].repeat(16)).unwrap();
        }
        crate::media::add_image(&mut doc, 1, (0.5, 0.5), (0.9, 0.9), &png).unwrap();
        crate::annotations::add_markup(&mut doc, 1, (0.1, 0.6), (0.4, 0.9), crate::annotations::Markup::Rectangle, [0.0, 0.0, 1.0], "", "").unwrap();
        let colourful = |d: &Document| {
            let img = crate::render::RenderSnapshot::from_document(d).unwrap().render_page(1, 1.0).unwrap();
            img.rgba.chunks(4).filter(|p| p[0].abs_diff(p[1]) > 12 || p[1].abs_diff(p[2]) > 12).count()
        };
        assert!(colourful(&doc) > 100);
        let r = convert_to_grayscale(&mut doc).unwrap();
        assert!(r.streams >= 2 && r.images == 1, "{r:?}");
        assert_eq!(colourful(&doc), 0, "colour left after conversion");
        assert!(crate::text::page_text(&doc, 1).contains("Red title"));
    }

    #[test]
    fn rgb_becomes_press_cmyk() {
        let Some((_, path)) = crate::standards::system_profiles().into_iter().next() else { return };
        let icc = std::fs::read(path).unwrap();
        let conv = cmyk_converter(&icc).unwrap();
        let (white, black, red) = (conv([255, 255, 255]), conv([0, 0, 0]), conv([255, 0, 0]));
        assert!(white.iter().all(|c| *c < 10), "white {white:?}");
        assert!(black[3] > 150, "black {black:?}");
        assert!(red[1] > 150 && red[2] > 150 && red[0] < 40, "red {red:?}");
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.1, "Red title", &crate::stamp::TextStyle { size: 20.0, color: [0.9, 0.1, 0.1], ..Default::default() }).unwrap();
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 4, 4);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&[20, 200, 60].repeat(16)).unwrap();
        }
        crate::media::add_image(&mut doc, 1, (0.5, 0.5), (0.9, 0.9), &png).unwrap();
        let r = convert_to_cmyk(&mut doc, &icc).unwrap();
        assert!(r.streams >= 1 && r.images == 1, "{r:?}");
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(!text.contains("/DeviceRGB"), "RGB left");
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        assert!(img.rgba.chunks(4).any(|p| p[1] as i32 > p[0] as i32 + 60), "green image no longer green");
    }

    /// A page filled with a red → green → blue axial gradient (stitched from two
    /// referenced exponential functions).
    fn gradient_page() -> Document {
        use lopdf::dictionary;
        let mut doc = crate::pages::blank_document(200.0, 100.0);
        let part = |doc: &mut Document, a: [f32; 3], b: [f32; 3]| {
            doc.add_object(dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "N" => 1, "C0" => a.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>(), "C1" => b.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>() })
        };
        let f1 = part(&mut doc, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let f2 = part(&mut doc, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let stitch = dictionary! { "FunctionType" => 3, "Domain" => vec![0.into(), 1.into()], "Functions" => vec![f1.into(), f2.into()], "Bounds" => vec![Object::Real(0.5)], "Encode" => vec![0.into(), 1.into(), 0.into(), 1.into()] };
        let shading = dictionary! { "ShadingType" => 2, "ColorSpace" => "DeviceRGB", "Coords" => vec![0.into(), 0.into(), 200.into(), 0.into()], "Function" => stitch, "Extend" => vec![true.into(), true.into()] };
        let page = doc.get_pages()[&1];
        let content = doc.add_object(Stream::new(lopdf::Dictionary::new(), b"q 0 0 200 100 re W n /Sh0 sh Q".to_vec()));
        let res = dictionary! { "Shading" => dictionary! { "Sh0" => shading } };
        let p = doc.get_dictionary_mut(page).unwrap();
        p.set("Contents", content);
        p.set("Resources", res);
        doc
    }

    #[test]
    fn gradients_convert() {
        let pixels = |d: &Document| crate::render::RenderSnapshot::from_document(d).unwrap().render_page(1, 1.0).unwrap();
        let colourful = |d: &Document| pixels(d).rgba.chunks(4).filter(|p| p[0].abs_diff(p[1]) > 12 || p[1].abs_diff(p[2]) > 12).count();
        let mut doc = gradient_page();
        assert!(colourful(&doc) > 10_000);
        let r = convert_to_grayscale(&mut doc).unwrap();
        assert_eq!(r.gradients, 1, "{r:?}");
        assert_eq!(colourful(&doc), 0, "gradient still in colour");
        // Not a flat fill: the gray still varies across the page.
        let img = pixels(&doc);
        let row: Vec<u8> = img.rgba.chunks(4).take(img.width as usize).map(|p| p[0]).collect();
        assert!(row.iter().max().unwrap() - row.iter().min().unwrap() > 40, "{row:?}");

        let Some((_, path)) = crate::standards::system_profiles().into_iter().next() else { return };
        let mut doc = gradient_page();
        assert_eq!(convert_to_cmyk(&mut doc, &std::fs::read(path).unwrap()).unwrap().gradients, 1);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        assert!(!String::from_utf8_lossy(&out).contains("/DeviceRGB"), "RGB left");
        let img = pixels(&doc);
        let px = |x: usize| &img.rgba[x * 4..x * 4 + 3];
        let (left, right) = (px(5), px(img.width as usize - 5));
        assert!(left[0] > 150 && left[2] < 100, "left still red: {left:?}");
        assert!(right[2] > 100 && right[0] < 100, "right still blue: {right:?}");
    }

    #[test]
    fn inline_images_convert() {
        let page = |doc: &mut Document| {
            let mut content = b"q 100 0 0 100 0 0 cm BI /W 2 /H 1 /BPC 8 /CS /RGB ID ".to_vec();
            content.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
            content.extend_from_slice(b"\nEI Q");
            let c = doc.add_object(Stream::new(lopdf::Dictionary::new(), content));
            let p = doc.get_pages()[&1];
            doc.get_dictionary_mut(p).unwrap().set("Contents", c);
        };
        let pixels = |d: &Document| crate::render::RenderSnapshot::from_document(d).unwrap().render_page(1, 1.0).unwrap();
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        page(&mut doc);
        let before = pixels(&doc);
        assert!(before.rgba[0] > 200 && before.rgba[2] < 60, "left half red: {:?}", &before.rgba[..4]);
        assert_eq!(convert_to_grayscale(&mut doc).unwrap().streams, 1);
        let after = pixels(&doc);
        assert!(after.rgba.chunks(4).all(|p| p[0].abs_diff(p[1]) <= 2 && p[1].abs_diff(p[2]) <= 2), "colour left");
        assert!(after.rgba[0] > 50 && after.rgba[0] < 110, "red → mid gray: {:?}", &after.rgba[..4]);

        let Some((_, path)) = crate::standards::system_profiles().into_iter().next() else { return };
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        page(&mut doc);
        assert_eq!(convert_to_cmyk(&mut doc, &std::fs::read(path).unwrap()).unwrap().streams, 1);
        let p = doc.get_pages()[&1];
        let text = String::from_utf8_lossy(&doc.get_page_content(p)).into_owned();
        assert!(text.contains("/CS /DeviceCMYK"), "{text}");
        let img = pixels(&doc);
        let (left, right) = (&img.rgba[..3], &img.rgba[(99 * 4)..(99 * 4 + 3)]);
        assert!(left[0] > 150 && left[2] < 100 && right[2] > 100 && right[0] < 100, "{left:?} {right:?}");
    }

    #[test]
    fn palette_images_convert() {
        let palette_image = |doc: &mut Document| {
            let space = Object::Array(vec![Object::Name(b"Indexed".to_vec()), Object::Name(b"DeviceRGB".to_vec()), 1.into(), Object::String(vec![255, 0, 0, 0, 255, 0], lopdf::StringFormat::Hexadecimal)]);
            doc.add_object(Stream::new(lopdf::dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 2, "Height" => 1, "BitsPerComponent" => 8, "ColorSpace" => space }, vec![0, 1]))
        };
        // Grayscale: the palette becomes gray, the pixel indexes stay.
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        let id = palette_image(&mut doc);
        assert_eq!(convert_to_grayscale(&mut doc).unwrap().images, 1);
        let s = doc.get_object(id).unwrap().as_stream().unwrap();
        let cs = s.dict.get(b"ColorSpace").unwrap().as_array().unwrap();
        assert_eq!((cs[1].as_name().unwrap(), cs[3].as_str().unwrap(), &s.content), (b"DeviceGray".as_slice(), [76u8, 149].as_slice(), &vec![0u8, 1]));
        // CMYK: the palette becomes CMYK, the pixel indexes stay.
        let Some((_, path)) = crate::standards::system_profiles().into_iter().next() else { return };
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        let id = palette_image(&mut doc);
        assert_eq!(convert_to_cmyk(&mut doc, &std::fs::read(path).unwrap()).unwrap().images, 1);
        let s = doc.get_object(id).unwrap().as_stream().unwrap();
        let cs = s.dict.get(b"ColorSpace").unwrap().as_array().unwrap();
        assert_eq!(cs[1].as_name().unwrap(), b"DeviceCMYK");
        let lut = cs[3].as_str().unwrap();
        assert_eq!(lut.len(), 8);
        assert!(lut[1] > 150 && lut[2] > 150 && lut[0] < 40, "red entry {:?}", &lut[..4]);
        assert_eq!(s.content, vec![0, 1]);
    }

    #[test]
    fn cmyk_and_named_spaces() {
        let spaces = Names { by: HashMap::new(), any: HashMap::from([(b"CS0".to_vec(), 3usize)]) };
        let ops = vec![
            Operation::new("k", vec![0.into(), 0.into(), 0.into(), 1.into()]),
            Operation::new("cs", vec![Object::Name(b"CS0".to_vec())]),
            Operation::new("sc", vec![1.into(), 0.into(), 0.into()]),
        ];
        let (out, changed) = gray_ops(ops, (1, 0), &spaces);
        assert!(changed);
        assert_eq!(out[0].operator, "g");
        assert_eq!(num(&out[0].operands[0]), 0.0);
        assert_eq!(out[1].operands[0].as_name().unwrap(), b"DeviceGray");
        assert!((num(&out[2].operands[0]) - 0.299).abs() < 1e-6);
    }

    /// "k" chooses the colour space for the "sc" after it; Q brings the old one back; a page cut
    /// into streams inside an array keeps its line; one name is two spaces on two pages.
    #[test]
    fn spaces_streams_and_pages_are_told_apart() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        crate::pages::insert_blank_page(&mut doc, 1, 100.0, 100.0).unwrap();
        let mut set = |page: u32, parts: &[&str], space: &str| {
            let ids: Vec<Object> = parts.iter().map(|p| doc.add_object(Stream::new(lopdf::Dictionary::new(), p.as_bytes().to_vec())).into()).collect();
            let pid = doc.get_pages()[&page];
            let p = doc.get_dictionary_mut(pid).unwrap();
            p.set("Contents", ids);
            p.set("Resources", lopdf::dictionary! { "ColorSpace" => lopdf::dictionary! { "Cs1" => Object::Name(space.as_bytes().to_vec()) } });
        };
        set(1, &["0 1 1 0 k q 0 0 0 0 sc 0 g 0.5 sc Q 0 0 0 0.5 sc BT [(Ring) 5", "(woodite)] TJ ET 0 0 0 0.25 sc"], "DeviceRGB");
        set(2, &["/Cs1 cs 0 0 0 0 sc"], "DeviceCMYK");
        convert_to_grayscale(&mut doc).unwrap();
        let ops = |page: u32| crate::content::decode(&doc.get_page_content(doc.get_pages()[&page])).unwrap().operations;
        let sc = |page: u32| ops(page).iter().filter(|o| o.operator == "sc").map(|o| o.operands.iter().map(num).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(sc(1), [vec![1.0], vec![0.5], vec![0.5], vec![0.75]]);
        assert_eq!(sc(2), [vec![1.0]]);
        assert_eq!(ops(1).iter().find(|o| o.operator == "TJ").unwrap().operands[0].as_array().unwrap().len(), 3);
    }
}
