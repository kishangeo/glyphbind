//! Editing tools (as in Stirling-PDF): overlay another PDF, recolour or invert, remove every
//! image, a "scanned" look, unlock read-only fields, uncompress, repair a damaged file,
//! split a photo scan into its photos, and a file name from the content.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::{HashMap, HashSet};

use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::error::{GlyphbindError, Result};
use crate::inspect::deref;

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

/// Places `other`'s pages over (`foreground`) or under each page, fitted to the page;
/// `repeat` cycles through `other`'s pages, otherwise its page 1 goes on every page.
/// Letterheads, form backgrounds, "draft" layers. Returns how many pages got one.
pub fn overlay_pdf(doc: &mut Document, other: &Document, foreground: bool, repeat: bool) -> Result<usize> {
    let mut src = other.clone();
    let src_pages: Vec<ObjectId> = src.get_pages().into_values().collect();
    if src_pages.is_empty() {
        return Err(bad("The overlay PDF has no pages"));
    }
    let forms: Vec<(ObjectId, f64, f64)> = src_pages.iter().map(|p| crate::impose::page_form(&mut src, *p)).collect::<Result<_>>()?;
    let mut map = HashMap::new();
    let none = HashMap::new();
    let copied: Vec<(ObjectId, f64, f64)> = forms
        .iter()
        .map(|(id, w, h)| match crate::annotations::copy_into(doc, &src, &Object::Reference(*id), &mut map, &none, 0) {
            Object::Reference(r) => Ok((r, *w, *h)),
            _ => Err(bad("Could not copy the overlay")),
        })
        .collect::<Result<_>>()?;
    let pages = doc.get_pages();
    for (i, (n, pid)) in pages.iter().enumerate() {
        let (form, w, h) = if repeat { copied[i % copied.len()] } else { copied[0] };
        let (pw, ph) = crate::stamp::page_display_size(doc, *n)?;
        let m = crate::impose::fit(w, h, 0.0, 0.0, pw, ph);
        // The page's displayed frame → user space, so rotated pages get it upright too.
        let (_, ops, mut res) = crate::text::page_content(doc, *n)?;
        let name = format!("GBov{}", form.0);
        let mut xo = match res.get(b"XObject").map(|o| deref(doc, o)) {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        xo.set(name.as_bytes().to_vec(), Object::Reference(form));
        res.set("XObject", Object::Dictionary(xo));
        let (_, to_user, _, _) = crate::stamp::page_frame(doc, *pid);
        let r = |v: f64| Object::Real(v as f32);
        let draw = vec![
            Operation::new("q", vec![]),
            Operation::new("cm", to_user.iter().map(|v| r(*v)).collect()),
            Operation::new("cm", m.iter().map(|v| r(*v)).collect()),
            Operation::new("Do", vec![Object::Name(name.into_bytes())]),
            Operation::new("Q", vec![]),
        ];
        let mut new_ops = Vec::new();
        if foreground {
            new_ops.push(Operation::new("q", vec![]));
            new_ops.extend(ops);
            new_ops.push(Operation::new("Q", vec![]));
            new_ops.extend(draw);
        } else {
            new_ops.extend(draw);
            new_ops.extend(ops);
        }
        doc.get_dictionary_mut(*pid)?.set("Resources", Object::Dictionary(res));
        crate::text::set_page_content(doc, *pid, new_ops)?;
    }
    Ok(pages.len())
}

/// Puts a rectangle of `bg` behind each page's content.
fn page_background(doc: &mut Document, bg: [f32; 3]) -> Result<()> {
    for (n, pid) in doc.get_pages() {
        let (_, ops, _) = crate::text::page_content(doc, n)?;
        let b = crate::inspect::page_box(doc, pid, b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let r = |v: f64| Object::Real(v as f32);
        let mut new = vec![
            Operation::new("q", vec![]),
            Operation::new("rg", bg.iter().map(|v| Object::Real(*v)).collect()),
            Operation::new("re", vec![r(b[0]), r(b[1]), r(b[2] - b[0]), r(b[3] - b[1])]),
            Operation::new("f", vec![]),
            Operation::new("Q", vec![]),
        ];
        new.extend(ops);
        crate::text::set_page_content(doc, pid, new)?;
    }
    Ok(())
}

/// What is drawn in the default black gets a colour too.
fn default_colour(doc: &mut Document, c: [f32; 3]) -> Result<()> {
    let set = |op: &str| Operation::new(op, c.iter().map(|v| Object::Real(*v)).collect());
    for (_, pid) in doc.get_pages() {
        let mut ops = crate::content::decode(&doc.get_page_content(pid)).map_err(|e| bad(e.to_string()))?.operations;
        ops.splice(0..0, [set("rg"), set("RG")]);
        crate::text::set_page_content(doc, pid, ops)?;
    }
    Ok(())
}

/// High-contrast recolouring (Stirling's "replace colours"): text and drawing in `fg` on a
/// `bg` background; pictures stay as they are. White becomes `bg` and light shades stay near
/// it: a shaded table all in `fg` was a block without its numbers.
pub fn recolour(doc: &mut Document, fg: [f32; 3], bg: [f32; 3]) -> Result<usize> {
    let n = crate::colour::change_art(doc, |[r, g, b]| {
        let dark = ((1.0 - (0.299 * r + 0.587 * g + 0.114 * b)) * 1.5).clamp(0.0, 1.0);
        std::array::from_fn(|i| bg[i] as f64 + (fg[i] - bg[i]) as f64 * dark)
    })?;
    default_colour(doc, fg)?;
    page_background(doc, bg)?;
    Ok(n)
}

/// Inverts the document's colours (white on black), pictures included.
pub fn invert_colours(doc: &mut Document) -> Result<usize> {
    let n = crate::colour::change_art(doc, |c| c.map(|v| 1.0 - v))?;
    default_colour(doc, [1.0; 3])?;
    // (A soft mask says how much of a picture shows, not its colours.)
    let masks: HashSet<ObjectId> = doc.objects.values().filter_map(|o| o.as_stream().ok()?.dict.get(b"SMask").ok()?.as_reference().ok()).collect();
    // Pictures: a reversed /Decode array inverts them without touching their data.
    let images: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice()))).map(|(id, _)| *id).filter(|id| !masks.contains(id)).collect();
    for id in images {
        let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else { continue };
        if s.dict.has(b"ImageMask") {
            continue;
        }
        // Turning a palette's numbers round would mix its colours up: the palette itself is inverted.
        if let Some(space) = crate::media::palette_through(doc, s, "DeviceRGB", &|p| p.map(|v| 255 - v).to_vec()) {
            if let Ok(Object::Stream(s)) = doc.get_object_mut(id) {
                s.dict.set("ColorSpace", space);
            }
            continue;
        }
        let known = s.dict.get(b"ColorSpace").ok().and_then(|cs| crate::media::components(doc, cs));
        let Ok(Object::Stream(s)) = doc.get_object_mut(id) else { continue };
        let comps = match known {
            Some(n) => n,
            _ if s.dict.get(b"Filter").ok().and_then(|f| f.as_name().ok()) == Some(b"JPXDecode".as_slice()) => continue,
            _ => 3,
        };
        let old: Vec<f32> = s.dict.get(b"Decode").and_then(Object::as_array).map(|a| a.iter().filter_map(|v| v.as_float().ok()).collect()).unwrap_or_else(|_| (0..comps).flat_map(|_| [0.0, 1.0]).collect());
        // chunks_exact: a broken Decode array of odd length must not crash the app.
        let new: Vec<Object> = old.chunks_exact(2).flat_map(|p| [Object::Real(p[1]), Object::Real(p[0])]).collect();
        s.dict.set("Decode", Object::Array(new));
    }
    page_background(doc, [0.0, 0.0, 0.0])?;
    Ok(n)
}

/// Removes every picture (image XObjects and inline images) from the pages. Returns how
/// many drawings were removed.
pub fn remove_all_images(doc: &mut Document) -> Result<usize> {
    let pictures = crate::colour::names_with(doc, b"XObject", |o| deref(doc, o).as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice())).then_some(()));
    let removed = std::cell::Cell::new(0);
    crate::colour::rewrite_streams(doc, |owner, ops| {
        let before = ops.len();
        let out: Vec<Operation> = ops.into_iter().filter(|op| !(op.operator == "BI" || (op.operator == "Do" && op.operands.first().and_then(|n| n.as_name().ok()).is_some_and(|n| pictures.get(owner, n).is_some())))).collect();
        removed.set(removed.get() + before - out.len());
        let changed = out.len() != before;
        (out, changed)
    })?;
    doc.prune_objects();
    Ok(removed.get())
}

/// Makes the document look photocopied: each page becomes a slightly turned, gray, grainy
/// picture (and loses its text). Some offices ask for "a scan".
pub fn scanner_effect(doc: &Document, dpi: f32, seed: u32) -> Result<Document> {
    let snap = crate::render::RenderSnapshot::from_document(doc)?;
    let mut painter = snap.painter();
    let mut out: Option<Document> = None;
    let mut seed = seed.max(1);
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for p in 1..=doc.get_pages().len() as u32 {
        let (pw, ph) = crate::stamp::page_display_size(doc, p)?;
        let img = painter.page(p, dpi / 72.0)?;
        let (w, h) = (img.width, img.height);
        // A small turn (±0.6°), toner a touch gray, paper a touch dark, grain.
        let angle = ((rnd() % 1200) as f64 / 1000.0 - 0.6).to_radians();
        let (s, c) = angle.sin_cos();
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let gray: Vec<u8> = img.rgba.as_chunks::<4>().0.iter().map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect();
        let mut px = vec![0u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f64 - cx, y as f64 - cy);
                let (sx, sy) = ((c * dx + s * dy + cx).round(), (-s * dx + c * dy + cy).round());
                let v = if sx >= 0.0 && sy >= 0.0 && (sx as u32) < w && (sy as u32) < h { gray[(sy as u32 * w + sx as u32) as usize] } else { 235 };
                let v = 22.0 + v as f64 * (232.0 - 22.0) / 255.0 + ((rnd() % 25) as f64 - 12.0);
                px[(y * w + x) as usize] = v.clamp(0.0, 255.0) as u8;
            }
        }
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 70).encode(&px, w, h, image::ExtendedColorType::L8).map_err(|e| bad(e.to_string()))?;
        let d = out.get_or_insert_with(|| crate::pages::blank_document(pw, ph));
        if p > 1 {
            crate::pages::insert_blank_page(d, p - 1, pw, ph)?;
        }
        crate::media::add_image(d, p, (0.0, 0.0), (1.0, 1.0), &jpg)?;
    }
    out.ok_or_else(|| bad("The document has no pages"))
}

/// Clears the read-only flag of every form field (Stirling's "unlock forms"). Returns how
/// many fields were unlocked.
pub fn unlock_fields(doc: &mut Document) -> Result<usize> {
    let ids: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| o.as_dict().is_ok_and(|d| d.has(b"FT") || d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget".as_slice()))).map(|(id, _)| *id).collect();
    let mut n = 0;
    for id in ids {
        let d = doc.get_dictionary_mut(id)?;
        if let Ok(ff) = d.get(b"Ff").and_then(Object::as_i64) {
            if ff & 1 != 0 {
                d.set("Ff", Object::Integer(ff & !1));
                n += 1;
            }
        }
    }
    Ok(n)
}

/// Every stream stored uncompressed and objects outside object streams, so the file can
/// be read in a text editor. Returns how many streams were decompressed.
pub fn uncompress(doc: &mut Document) -> usize {
    let n = doc.objects.values().filter(|o| o.as_stream().is_ok_and(|s| s.dict.has(b"Filter"))).count();
    doc.decompress();
    n
}

/// Reads a damaged PDF (broken cross-reference table, wrong offsets, cut-off end) by finding
/// every object in the file and rebuilding the table, and the list of pages where that is lost.
/// Returns the document and whether it needed repair.
pub fn repair(bytes: &[u8]) -> Result<(Document, bool)> {
    use regex::bytes::Regex;
    // A file cut off inside a stream: end it there, so what is left of it can be read.
    let find = |b: &[u8], what: &[u8]| b.windows(what.len()).rposition(|w| w == what);
    let tail = &bytes[find(bytes, b"endobj").unwrap_or(0)..];
    let cut = find(tail, b"stream").is_some_and(|i| !tail[..i].ends_with(b"end")) && find(tail, b"startxref").is_none();
    let ended;
    let bytes = if cut {
        ended = [bytes, b"\nendstream\nendobj\n"].concat();
        &ended[..]
    } else {
        bytes
    };
    if let Ok(mut d) = Document::load_mem(bytes) {
        if d.is_encrypted() {
            return Err(GlyphbindError::PasswordRequired);
        }
        if pages_whole(&d) {
            let repaired = d.xref_recovery.is_some();
            if repaired {
                keep_missing_numbers(&mut d);
            }
            return Ok((d, repaired));
        }
    }
    // Every "N G obj" at a line start, last one of a number winning (incremental updates).
    let re = Regex::new(r"(?m)(?:^|[\r\n\s])(\d{1,10})\s+(\d{1,5})\s+obj\b").unwrap();
    let mut offsets: std::collections::BTreeMap<u32, (u16, usize)> = Default::default();
    // Where a number first stands in the file, and its place in a compressed stream there: the
    // order of the pages if their list is lost.
    let mut first: HashMap<u32, (usize, usize)> = HashMap::new();
    for c in re.captures_iter(bytes) {
        let (Some(n), Some(g)) = (std::str::from_utf8(&c[1]).ok().and_then(|s| s.parse().ok()), std::str::from_utf8(&c[2]).ok().and_then(|s| s.parse().ok())) else { continue };
        let at = c.get(1).unwrap().start();
        offsets.insert(n, (g, at));
        first.entry(n).or_insert((at, 0));
    }
    if offsets.is_empty() {
        return Err(bad("No PDF objects found: this is not a PDF, or too little of it is left"));
    }
    // The catalog, if it is not compressed, and what opens an encrypted file.
    let cat_re = Regex::new(r"/Type\s*/Catalog\b").unwrap();
    let mut sorted: Vec<(u32, u16, usize)> = offsets.iter().map(|(n, (g, o))| (*n, *g, *o)).collect();
    sorted.sort_by_key(|s| s.2);
    let root = sorted.iter().enumerate().rev().find(|(i, s)| cat_re.is_match(&bytes[s.2..sorted.get(i + 1).map_or(bytes.len(), |n| n.2)]));
    let last = |re: &str| Regex::new(re).unwrap().captures_iter(bytes).last().map(|c| c[1].to_vec());
    let mut extra = root.map(|(_, (n, g, _))| format!("/Root {n} {g} R ").into_bytes()).unwrap_or_default();
    match last(r"/Encrypt\s+(\d+\s+\d+\s+R)\b") {
        Some(e) => {
            extra.extend([b"/Encrypt ", &e[..], b" "].concat());
            if let Some(id) = last(r"(?s-u)/ID\s*(\[\s*(?:<[0-9A-Fa-f\s]*>|\((?:\\.|[^\\)])*\))\s*(?:<[0-9A-Fa-f\s]*>|\((?:\\.|[^\\)])*\))\s*\])") {
                extra.extend([b"/ID ", &id[..], b" "].concat());
            }
        }
        None if Regex::new(r"/Filter\s*/Standard\b").unwrap().is_match(bytes) => return Err(bad("The file is encrypted, and the part needed to read it is missing")),
        None => {}
    }
    // Rebuild: the original bytes, then a fresh table and trailer pointing at them.
    let mut out = bytes.to_vec();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let size = offsets.keys().max().copied().unwrap_or(0) + 1;
    let xref = out.len();
    out.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for n in 1..size {
        match offsets.get(&n) {
            Some((g, o)) => out.extend(format!("{o:010} {g:05} n \n").as_bytes()),
            None => out.extend(b"0000000000 65535 f \n"),
        }
    }
    out.extend([format!("trailer\n<< /Size {size} ").as_bytes(), &extra, format!(">>\nstartxref\n{xref}\n%%EOF\n").as_bytes()].concat());
    let mut doc = Document::load_mem(&out).map_err(|e| bad(format!("Could not repair it: {e}")))?;
    if doc.is_encrypted() {
        return Err(GlyphbindError::PasswordRequired);
    }
    // Objects packed into compressed streams (PDF 1.5 and later).
    let mut packs: Vec<(usize, ObjectId)> = doc.objects.iter().filter(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.has_type(b"ObjStm"))).filter_map(|(id, _)| Some((offsets.get(&id.0)?.1, *id))).collect();
    packs.sort();
    for (at, id) in packs {
        let Some(pack) = doc.objects.remove(&id).and_then(|o| lopdf::ObjectStream::new(o.as_stream().ok()?).ok()) else { continue };
        for (i, (oid, o)) in pack.objects.into_iter().enumerate() {
            first.entry(oid.0).and_modify(|f| *f = (*f).min((at, i + 1))).or_insert((at, i + 1));
            if offsets.get(&oid.0).is_none_or(|(_, top)| *top < at) {
                doc.objects.insert(oid, o);
                doc.max_id = doc.max_id.max(oid.0);
            }
        }
    }
    doc.objects.retain(|_, o| !o.as_stream().is_ok_and(|s| s.dict.has_type(b"XRef")));
    let of_type = |doc: &Document, t: &[u8]| {
        let mut ids: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| o.as_dict().is_ok_and(|d| d.has_type(t))).map(|(id, _)| *id).collect();
        ids.sort_by_key(|id| first.get(&id.0).copied().unwrap_or((usize::MAX, 0)));
        ids
    };
    if doc.catalog().is_err() {
        let id = of_type(&doc, b"Catalog").pop().unwrap_or_else(|| doc.add_object(lopdf::dictionary! { "Type" => "Catalog" }));
        doc.trailer.set("Root", id);
    }
    keep_missing_numbers(&mut doc);
    if !pages_whole(&doc) {
        let all = of_type(&doc, b"Page");
        let listed: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let gone: Vec<ObjectId> = listed.iter().filter(|id| !doc.objects.contains_key(id)).copied().collect();
        if all.len() > listed.len() - gone.len() {
            list_pages(&mut doc, &all)?;
        } else if !gone.is_empty() {
            // Pages that are only named in the list: empty ones, so the others keep their numbers.
            for id in gone {
                let content = doc.new_object_id();
                doc.objects.insert(id, lopdf::dictionary! { "Type" => "Page", "Contents" => content }.into());
            }
            list_pages(&mut doc, &listed)?;
        }
    }
    let n = doc.get_pages().len();
    if n == 0 {
        return Err(bad("No pages are left in it"));
    }
    if lost_pages(&doc).len() == n {
        return Err(bad(format!("Nothing of what stood on its {n} page{} is left in it", if n == 1 { "" } else { "s" })));
    }
    Ok((doc, true))
}

/// New objects must not take the number of one that is missing: a page would show them.
fn keep_missing_numbers(doc: &mut Document) {
    let top = std::cell::Cell::new(doc.max_id);
    doc.traverse_objects(|o| {
        if let Object::Reference(id) = o {
            top.set(top.get().max(id.0));
        }
    });
    doc.max_id = top.get();
}

/// Whether the list of pages leads to pages only, with none missing.
fn pages_whole(doc: &Document) -> bool {
    fn walk(doc: &Document, o: &Object, depth: usize) -> Option<usize> {
        let d = deref(doc, o).as_dict().ok()?;
        match d.get(b"Kids").map(|k| deref(doc, k)) {
            Ok(Object::Array(kids)) if depth < 64 => kids.iter().map(|k| walk(doc, k, depth + 1)).sum(),
            Ok(_) => None,
            Err(_) => (!d.has_type(b"Pages")).then_some(1),
        }
    }
    doc.catalog().ok().and_then(|c| walk(doc, c.get(b"Pages").ok()?, 0)).is_some_and(|n| n > 0)
}

/// A new list of these pages, each with what it had from the old one.
fn list_pages(doc: &mut Document, pages: &[ObjectId]) -> Result<()> {
    let size = pages.iter().find_map(|p| crate::inspect::inherited_attr(doc, *p, b"MediaBox").cloned()).unwrap_or_else(|| vec![0.into(), 0.into(), 595.into(), 842.into()].into());
    let list = doc.new_object_id();
    for p in pages {
        let own: Vec<(&[u8], Option<Object>)> = [&b"Resources"[..], b"MediaBox", b"CropBox", b"Rotate"].map(|k| (k, crate::inspect::inherited_attr(doc, *p, k).cloned())).into();
        let d = doc.get_dictionary_mut(*p)?;
        for (k, v) in own {
            if let Some(v) = v.or_else(|| (k == b"MediaBox").then(|| size.clone())) {
                if !d.has(k) {
                    d.set(k, v);
                }
            }
        }
        d.set("Parent", list);
    }
    let kids: Vec<Object> = pages.iter().map(|p| (*p).into()).collect();
    doc.objects.insert(list, lopdf::dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids }.into());
    doc.catalog_mut()?.set("Pages", list);
    Ok(())
}

/// Pages that show nothing because their content is not in the file (after [`repair`]).
pub fn lost_pages(doc: &Document) -> Vec<u32> {
    let gone = |o: &Object| matches!(o, Object::Reference(id) if !doc.objects.contains_key(id));
    let lost = |id: &ObjectId| match doc.get_dictionary(*id).and_then(|d| d.get(b"Contents")) {
        Ok(Object::Array(parts)) => !parts.is_empty() && parts.iter().all(gone),
        Ok(o) => gone(o),
        Err(_) => false,
    };
    doc.get_pages().iter().filter(|(_, id)| lost(id)).map(|(n, _)| *n).collect()
}

/// What to tell the reader of a repaired file.
pub fn repair_note(doc: &Document) -> String {
    let (n, lost) = (doc.get_pages().len(), lost_pages(doc).len());
    let s = if n == 1 { "" } else { "s" };
    let again = "because the rest of the file is missing. Download or copy it again if you can";
    // Some files say at their start how many pages there should be.
    let all = doc.linearization.as_ref().map_or(0, |l| l.page_count as usize);
    match lost {
        0 if all > n => format!("is damaged: only {n} of {all} pages found, {again}"),
        0 => format!("was damaged and has been repaired: {n} page{s}. Check that none is missing"),
        _ => format!("is damaged: {n}{} page{s} found, {lost} of them empty, {again}", if all > n { format!(" of {all}") } else { String::new() }),
    }
}

/// Several photos scanned together on one page: each photo's box, found against the
/// scanner lid's background, as (x0, y0, x1, y1) in pixels of `img`.
pub fn find_photos(img: &crate::render::RenderedPage) -> Vec<[u32; 4]> {
    // Work on a small grid: cells that differ from the background colour.
    let cell = (img.width.max(img.height) / 200).max(1);
    let (gw, gh) = (img.width.div_ceil(cell), img.height.div_ceil(cell));
    let px = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        [img.rgba[i] as i32, img.rgba[i + 1] as i32, img.rgba[i + 2] as i32]
    };
    // Background = the median colour of the border.
    let mut border: Vec<[i32; 3]> = (0..img.width).flat_map(|x| [px(x, 0), px(x, img.height - 1)]).chain((0..img.height).flat_map(|y| [px(0, y), px(img.width - 1, y)])).collect();
    border.sort_by_key(|c| c[0] + c[1] + c[2]);
    let bg = border[border.len() / 2];
    let mut fg = vec![false; (gw * gh) as usize];
    for gy in 0..gh {
        for gx in 0..gw {
            let (mut diff, mut n) = (0, 0);
            for y in (gy * cell..((gy + 1) * cell).min(img.height)).step_by(((cell / 3).max(1)) as usize) {
                for x in (gx * cell..((gx + 1) * cell).min(img.width)).step_by(((cell / 3).max(1)) as usize) {
                    let c = px(x, y);
                    diff += ((c[0] - bg[0]).abs() + (c[1] - bg[1]).abs() + (c[2] - bg[2]).abs() > 60) as i32;
                    n += 1;
                }
            }
            fg[(gy * gw + gx) as usize] = diff * 3 > n;
        }
    }
    // Connected regions of the grid (4-neighbours).
    let mut seen = vec![false; fg.len()];
    let mut boxes = Vec::new();
    for start in 0..fg.len() {
        if !fg[start] || seen[start] {
            continue;
        }
        let (mut b, mut count, mut stack) = ([u32::MAX, u32::MAX, 0, 0], 0, vec![start]);
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (x, y) = (i as u32 % gw, i as u32 / gw);
            count += 1;
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                if nx < gw && ny < gh {
                    let j = (ny * gw + nx) as usize;
                    if fg[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        // Photos are big; specks and dust are not.
        if count as u32 * 100 >= gw * gh {
            boxes.push([b[0] * cell, b[1] * cell, ((b[2] + 1) * cell).min(img.width), ((b[3] + 1) * cell).min(img.height)]);
        }
    }
    boxes
}

/// The photos on a scanned page, as PNG pictures.
pub fn extract_photos(snap: &crate::render::RenderSnapshot, page: u32, dpi: f32) -> Result<Vec<Vec<u8>>> {
    let img = snap.render_page(page, dpi / 72.0)?;
    find_photos(&img)
        .into_iter()
        .map(|b| {
            let f = |v: u32, n: u32| v as f64 / n as f64;
            let (w, h, rgb) = img.crop((f(b[0], img.width), f(b[1], img.height)), (f(b[2], img.width), f(b[3], img.height))).ok_or_else(|| bad("Empty photo"))?;
            let mut png = Vec::new();
            image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| bad("Bad picture"))?.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| bad(e.to_string()))?;
            Ok(png)
        })
        .collect()
}

/// A file name from the content: the paper's title, else the Title in the document properties
/// if it looks real, else the largest text on page 1. Safe for Windows file names.
pub fn suggested_name(doc: &Document) -> Option<String> {
    let meta = crate::inspect::extract_metadata(doc).title;
    let looks_real = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count() >= 6 && !["microsoft ", "untitled", "doi:"].iter().any(|p| t.to_lowercase().starts_with(p)) && (t.contains(' ') || !t.contains('_')) && !t.to_lowercase().ends_with(".pdf") && !t.to_lowercase().ends_with(".doc");
    let title = if let Some(t) = crate::reference::guess_title(doc) {
        t
    } else if looks_real(&meta) {
        meta
    } else {
        let glyphs = crate::text::page_glyphs(doc, 1).ok()?;
        let lines = crate::text::reading_glyph_lines(&glyphs);
        // The lines in the biggest type (within 5 %), joined.
        let size = |l: &Vec<&crate::text::Glyph>| l.iter().map(|g| g.size).fold(0.0f64, f64::max);
        let max = lines.iter().filter(|l| l.iter().filter(|g| g.text.chars().any(char::is_alphabetic)).count() >= 3).map(size).fold(0.0f64, f64::max);
        if max <= 0.0 {
            return None;
        }
        lines.iter().filter(|l| size(l) >= max * 0.95).map(|l| crate::text::group_lines(l).into_iter().map(|t| t.text).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" ")
    };
    // "Shock melts in Martian meteorites: Implications" → "… meteorites - Implications"; "H5/6" → "H5-6".
    let title = title.replace(": ", " - ").replace('/', "-");
    let clean: String = title.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    // At most 120 characters, cut between words.
    let mut short = String::new();
    for w in clean.split(' ') {
        if short.chars().count() + w.chars().count() + 1 > 120 {
            // Not ending in "implications for the".
            while let Some((rest, last)) = short.rsplit_once(' ') {
                if !matches!(last, "a" | "an" | "the" | "of" | "for" | "from" | "and" | "or" | "in" | "on" | "at" | "to" | "by" | "with" | "as" | "its" | "their" | "-") {
                    break;
                }
                short = rest.to_string();
            }
            break;
        }
        if !short.is_empty() {
            short.push(' ');
        }
        short.push_str(w);
    }
    let clean = if short.is_empty() { clean.chars().take(120).collect() } else { short };
    let clean = clean.trim_end_matches(['.', ',', ' ']).to_string();
    // (Fonts that cannot be read give signs, not words.)
    let letters = clean.chars().filter(|c| c.is_alphanumeric()).count();
    (letters >= 3 && letters * 2 > clean.chars().filter(|c| !c.is_whitespace()).count()).then_some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_doc(lines: &[&str]) -> Document {
        let mut doc = crate::pages::blank_document(300.0, 400.0);
        let mut y = 0.1;
        for l in lines {
            crate::stamp::add_text_at(&mut doc, 1, 0.1, y, l, &crate::stamp::TextStyle { size: if y < 0.15 { 20.0 } else { 9.0 }, ..Default::default() }).unwrap();
            y += 0.1;
        }
        doc
    }

    #[test]
    fn overlay_recolour_invert_and_images() {
        let mut doc = text_doc(&["Body text"]);
        let mut letterhead = crate::pages::blank_document(300.0, 400.0);
        crate::stamp::add_text_at(&mut letterhead, 1, 0.1, 0.8, "LETTERHEAD", &Default::default()).unwrap();
        assert_eq!(overlay_pdf(&mut doc, &letterhead, false, false).unwrap(), 1);
        let t = crate::text::page_text(&doc, 1);
        assert!(t.contains("LETTERHEAD") && t.contains("Body text"), "{t}");
        let snap = |d: &Document| crate::render::RenderSnapshot::from_document(d).unwrap().render_page(1, 0.5).unwrap();
        let mut inv = text_doc(&["Dark"]);
        invert_colours(&mut inv).unwrap();
        let r = snap(&inv);
        assert!(r.rgba[0] < 30, "background turned black");
        let mut rc = text_doc(&["Dark"]);
        recolour(&mut rc, [1.0, 1.0, 0.0], [0.0, 0.0, 0.4]).unwrap();
        let r = snap(&rc);
        assert!(r.rgba[2] > 80 && r.rgba[0] < 30, "blue background");
        // Images go.
        let mut png = Vec::new();
        image::RgbImage::from_pixel(10, 10, image::Rgb([200, 0, 0])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut im = text_doc(&["x"]);
        crate::media::add_image(&mut im, 1, (0.2, 0.2), (0.5, 0.5), &png).unwrap();
        assert_eq!(remove_all_images(&mut im).unwrap(), 1);
        assert!(crate::media::page_images(&im, 1).unwrap().is_empty());
        // A drawing on page 2 that has the name of the picture on page 1 stays.
        let mut im = text_doc(&["x"]);
        crate::pages::insert_blank_page(&mut im, 1, 300.0, 300.0).unwrap();
        let form = im.add_object(lopdf::Stream::new(lopdf::dictionary! { "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 9.into(), 9.into()], "Resources" => Dictionary::new() }, b"0 0 9 9 re f".to_vec()));
        crate::media::add_image(&mut im, 1, (0.2, 0.2), (0.5, 0.5), &png).unwrap();
        let name = String::from_utf8(crate::media::page_images(&im, 1).unwrap()[0].name.clone()).unwrap();
        let draw = im.add_object(lopdf::Stream::new(Dictionary::new(), format!("/{name} Do").into_bytes()));
        let p2 = im.get_pages()[&2];
        let page = im.get_dictionary_mut(p2).unwrap();
        page.set("Contents", draw);
        page.set("Resources", lopdf::dictionary! { "XObject" => lopdf::dictionary! { name.as_str() => form } });
        assert_eq!(remove_all_images(&mut im).unwrap(), 1);
        assert!(String::from_utf8_lossy(&im.get_page_content(p2)).contains("Do"));
    }

    #[test]
    fn unlock_uncompress_repair_and_name() {
        let mut doc = text_doc(&["Shock metamorphism of the Katol chondrite", "by Kishan Tiwari"]);
        crate::forms::add_field(&mut doc, 1, (0.1, 0.6), (0.5, 0.7), crate::forms::NewField::Text, "a").unwrap();
        let f = crate::forms::list_fields(&doc).remove(0);
        let mut p = crate::forms::field_props(&doc, &f);
        p.read_only = true;
        crate::forms::set_field_props(&mut doc, &f, &p).unwrap();
        assert_eq!(unlock_fields(&mut doc).unwrap(), 1);
        assert_eq!(suggested_name(&doc).as_deref(), Some("Shock metamorphism of the Katol chondrite"));
        uncompress(&mut doc);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("Katol"), "plain text in the file");
        // Break the cross-reference table: wrong offsets and no startxref.
        let cut = bytes.windows(4).rposition(|w| w == b"xref").unwrap();
        let mut broken = bytes[..cut].to_vec();
        broken.extend(b"xref\n0 1\ngarbage\n");
        // lopdf recovers some damage itself; either way the pages come back.
        let (fixed, _) = repair(&broken).unwrap();
        assert_eq!(fixed.get_pages().len(), 1);
        assert!(crate::text::page_text(&fixed, 1).contains("Katol"));
        assert!(repair(b"hello").is_err());
        // Garbage in front shifts every offset and the table is gone: rebuilt from the objects.
        let mut shifted = b"%PDF-1.7
%junk junk junk junk
".to_vec();
        shifted.extend(&bytes[..cut]);
        if Document::load_mem(&shifted).map(|d| d.get_pages().is_empty()).unwrap_or(true) {
            let (fixed, repaired) = repair(&shifted).unwrap();
            assert!(repaired && crate::text::page_text(&fixed, 1).contains("Katol"));
        }
    }

    #[test]
    fn pages_that_are_only_named_stay_empty() {
        let head = "%PDF-1.4\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n2 0 obj\n<</Type/Pages/Count 3/Kids[3 0 R 5 0 R 7 0 R]/MediaBox[0 0 200 300]>>\nendobj\n3 0 obj\n<</Type/Page/Parent 2 0 R/Contents 4 0 R>>\nendobj\n";
        let rest = "4 0 obj\n<</Length 3>>\nstream\nq Q\nendstream\nendobj\n5 0 obj\n<</Type/Page/Parent 2 0 R/Contents 6 0 R>>\nendobj\n";
        let (mut d, repaired) = repair(format!("{head}{rest}").as_bytes()).unwrap();
        assert!(repaired);
        assert_eq!((d.get_pages().len(), lost_pages(&d)), (3, vec![2, 3]));
        assert!(repair_note(&d).contains("3 pages found, 2 of them empty"), "{}", repair_note(&d));
        assert_eq!(crate::stamp::page_display_size(&d, 3).unwrap(), (200.0, 300.0));
        // What is added later is not taken for the content that is missing.
        for _ in 0..8 {
            d.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), b"0 0 9 9 re f".to_vec()));
        }
        assert_eq!(lost_pages(&d), [2, 3]);
        // With the content of all pages gone there is nothing to open.
        assert!(repair(head.as_bytes()).err().unwrap().to_string().contains("Nothing of what stood on its 3 pages"));
    }

    #[test]
    fn cut_off_file_gives_the_pages_it_still_has() {
        let mut doc = crate::pages::blank_document(300.0, 400.0);
        for n in 1..=2 {
            crate::pages::insert_blank_page(&mut doc, n, 300.0, 400.0).unwrap();
        }
        for n in 1..=3 {
            let lines: Vec<String> = (0..12).map(|i| format!("Page {n}, line {i}: olivine, ringwoodite and wadsleyite {}", n * 7919 + i * 104729)).collect();
            crate::stamp::add_text_block(&mut doc, n, 0.05, 0.05, &lines, &crate::stamp::TextStyle { size: 9.0, ..Default::default() }, 12.0).unwrap();
        }
        let whole = |d: &Document| (1..=3).all(|n| crate::text::page_text(d, n).starts_with(&format!("Page {n}, line 0")));
        let find = |b: &[u8], w: &[u8]| b.windows(w.len()).rposition(|x| x == w).unwrap();
        // Objects in compressed streams, and the index at the end gone.
        let packed = crate::save_bytes(&mut doc.clone(), true).unwrap();
        assert!(find(&packed, b"/ObjStm") > 0);
        let (d, repaired) = repair(&packed[..find(&packed, b"/XRef") - 40]).unwrap();
        assert!(repaired && whole(&d) && lost_pages(&d).is_empty());
        // The list of pages gone: they come in the order of the file, with their size.
        let mut plain = crate::save_bytes(&mut doc.clone(), false).unwrap();
        let at = find(&plain, b"/Kids");
        plain[at + 1..at + 5].copy_from_slice(b"Gone");
        let (d, repaired) = repair(&plain).unwrap();
        assert!(repaired && whole(&d));
        assert_eq!(crate::inspect::page_box(&d, d.get_pages()[&3], b"MediaBox"), Some([0.0, 0.0, 300.0, 400.0]));
        // Opened like any other file; the damaged one is not written over by a plain Save.
        let f = std::env::temp_dir().join(format!("glyphbind-cut-{}.pdf", std::process::id()));
        std::fs::write(&f, &packed[..find(&packed, b"/XRef") - 40]).unwrap();
        let s = crate::DocumentSession::open(&f).unwrap();
        std::fs::remove_file(&f).unwrap();
        assert!(s.repaired && whole(&s.document) && repair_note(&s.document).contains("3 pages"));
        // The content of a page gone.
        let id = doc.get_pages()[&2];
        for c in doc.get_page_contents(id) {
            doc.objects.remove(&c);
        }
        assert_eq!(lost_pages(&doc), vec![2]);
        assert!(repair_note(&doc).contains("1 of them empty"));
    }

    #[test]
    fn photos_are_found_and_scan_look_is_made() {
        // A gray "lid" with two coloured photos.
        let (w, h) = (400u32, 300u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let c = if (20..150).contains(&x) && (30..200).contains(&y) { [200, 60, 40] } else if (220..380).contains(&x) && (100..280).contains(&y) { [30, 90, 160] } else { [235, 235, 235] };
                rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        let img = crate::render::RenderedPage { width: w, height: h, rgba, scale: 1.0 };
        let mut b = find_photos(&img);
        b.sort();
        assert_eq!(b.len(), 2, "{b:?}");
        assert!(b[0][0] <= 20 && b[0][2] >= 148 && b[1][0] <= 222 && b[1][3] >= 278, "{b:?}");
        let s = scanner_effect(&text_doc(&["Copy"]), 50.0, 7).unwrap();
        assert_eq!(s.get_pages().len(), 1);
        assert_eq!(crate::media::page_images(&s, 1).unwrap().len(), 1);
    }

    /// Papers choose colours with "cs … scn", and leave body text in the default black: both
    /// stayed black on the black page.
    #[test]
    fn inverted_text_can_be_read() {
        let mut doc = crate::pages::blank_document(100.0, 100.0);
        let pid = doc.get_pages()[&1];
        let c = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), b"10 10 20 20 re f /DeviceCMYK cs 0 0 0 1 scn 50 10 20 20 re f 0 g 10 50 20 20 re f".to_vec()));
        doc.get_dictionary_mut(pid).unwrap().set("Contents", c);
        invert_colours(&mut doc).unwrap();
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let at = |x: u32, y: u32| img.rgba[((100 - y) * img.width + x) as usize * 4];
        assert_eq!([at(20, 20), at(60, 20), at(20, 60), at(80, 80)], [255, 255, 255, 0]);
    }
}
