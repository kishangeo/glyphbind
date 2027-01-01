//! PDF/A-2b conversion (ISO 19005-2, level B): fixes what can be fixed
//! automatically and reports what cannot. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Dictionary, Document, Object, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::deref;

#[derive(Debug, Clone, Default)]
pub struct PdfaReport {
    /// What was changed.
    pub fixed: Vec<String>,
    /// Remaining violations; empty means the file should validate as PDF/A-2b.
    pub problems: Vec<String>,
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Font names that are used but not embedded.
pub fn unembedded_fonts(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    for obj in doc.objects.values() {
        let Ok(d) = obj.as_dict() else { continue };
        if d.get(b"Type").and_then(Object::as_name).ok() != Some(b"Font".as_slice()) {
            continue;
        }
        let sub = d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
        if sub == b"Type3" || sub == b"Type0" {
            continue; // Type 3 glyphs are content; Type 0 is checked through its descendant
        }
        let embedded = d
            .get(b"FontDescriptor")
            .ok()
            .and_then(|o| deref(doc, o).as_dict().ok())
            .is_some_and(|fd| fd.has(b"FontFile") || fd.has(b"FontFile2") || fd.has(b"FontFile3"));
        if !embedded {
            let name = d.get(b"BaseFont").and_then(|o| deref(doc, o).as_name()).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// An annotation that must have an appearance and has none. (Links, pop-ups and those of no size,
/// such as an invisible signature, need none.)
fn lacks_appearance(d: &Dictionary) -> bool {
    let no_size = d.get(b"Rect").and_then(Object::as_array).is_ok_and(|r| r.len() == 4 && r[0].as_float().ok() == r[2].as_float().ok() && r[1].as_float().ok() == r[3].as_float().ok());
    d.has(b"Rect") && !d.has(b"AP") && !no_size && !matches!(d.get(b"Subtype").and_then(Object::as_name), Ok(b"Popup" | b"Link"))
}

fn is_lzw(s: &Stream) -> bool {
    match s.dict.get(b"Filter") {
        Ok(Object::Name(x)) => x == b"LZWDecode",
        Ok(Object::Array(a)) => a.iter().any(|v| v.as_name().ok() == Some(b"LZWDecode")),
        _ => false,
    }
}

/// Takes LZW off a stream: what lies under it ("LZWDecode DCTDecode", a JPEG) stays, all else becomes Flate.
fn drop_lzw(s: &mut Stream) -> bool {
    let list = |k: &[u8]| match s.dict.get(k) {
        Ok(Object::Array(a)) => a.clone(),
        Ok(o) => vec![o.clone()],
        Err(_) => vec![],
    };
    let (filters, parms) = (list(b"Filter"), list(b"DecodeParms"));
    let Some(n) = filters.iter().rposition(|f| f.as_name().ok() == Some(b"LZWDecode")) else { return false };
    let outer = lopdf::dictionary! { "Filter" => filters[..=n].to_vec(), "DecodeParms" => parms.iter().take(n + 1).cloned().collect::<Vec<_>>() };
    let Ok(data) = Stream::new(outer, s.content.clone()).decompressed_content() else { return false };
    s.set_plain_content(data);
    if n + 1 == filters.len() {
        let _ = s.compress();
    } else {
        s.dict.set("Filter", filters[n + 1..].to_vec());
        if parms.len() > n + 1 {
            s.dict.set("DecodeParms", parms[n + 1..].to_vec());
        }
    }
    true
}

/// Checks a file against the main PDF/A-2b rules (ISO 19005-2, level b) without changing
/// it. Returns the problems found; empty means it passes these checks.
/// ponytail: the rules a converter can break most often, not all 140-odd of veraPDF's;
/// a file that passes here can still fail a full validator on rarer clauses.
pub fn check_pdfa(doc: &Document) -> Vec<String> {
    let mut p = Vec::new();
    if doc.is_encrypted() {
        p.push("Encrypted (6.1.3: no encryption)".to_string());
    }
    if !doc.trailer.has(b"ID") {
        p.push("No file identifier in the trailer (6.1.3)".into());
    }
    let cat = match doc.catalog() {
        Ok(c) => c,
        Err(_) => return vec!["No document catalog".into()],
    };
    // Metadata: XMP stream with pdfaid part 2 and conformance B (or A/U).
    let xmp = cat.get(b"Metadata").ok().and_then(|m| deref(doc, m).as_stream().ok()).map(|s| String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned());
    match &xmp {
        None => p.push("No XMP metadata (6.6.2)".into()),
        Some(x) => {
            let part = x.contains("pdfaid:part>2<") || x.contains("pdfaid:part=\"2\"");
            let conf = ["B", "U", "A"].iter().any(|c| x.contains(&format!("pdfaid:conformance>{c}<")) || x.contains(&format!("pdfaid:conformance=\"{c}\"")));
            if !part || !conf {
                p.push("The XMP metadata does not declare PDF/A-2 (pdfaid:part and conformance) (6.6.4)".into());
            }
        }
    }
    // Output intent with an ICC profile when device colours are used.
    let intent_ok = cat.get(b"OutputIntents").ok().and_then(|o| deref(doc, o).as_array().ok()).is_some_and(|a| {
        a.iter().any(|i| deref(doc, i).as_dict().is_ok_and(|d| d.get(b"S").ok().and_then(|s| s.as_name().ok()) == Some(b"GTS_PDFA1".as_slice()) && d.has(b"DestOutputProfile")))
    });
    if !intent_ok {
        p.push("No PDF/A output intent with an ICC profile (6.2.3)".into());
    }
    // Fonts embedded.
    for f in unembedded_fonts(doc) {
        p.push(format!("Font not embedded: {f} (6.2.11.4)"));
    }
    // No JavaScript, launch, sound or movie actions; no LZW; no external streams.
    let mut js = false;
    let mut lzw = false;
    let mut external = false;
    let mut no_ap = 0;
    let mut no_print = 0;
    for o in doc.objects.values() {
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => {
                lzw |= is_lzw(s);
                external |= s.dict.has(b"F") && !s.dict.has(b"Type");
                &s.dict
            }
            _ => continue,
        };
        if let Ok(Object::Name(n)) = d.get(b"S") {
            js |= matches!(n.as_slice(), b"JavaScript" | b"Launch" | b"Sound" | b"Movie" | b"ResetForm" | b"ImportData" | b"Rendition");
        }
        if d.get(b"Type").ok().and_then(|t| t.as_name().ok()) == Some(b"Annot".as_slice()) || d.has(b"Subtype") && d.has(b"Rect") {
            let sub = d.get(b"Subtype").ok().and_then(|s| s.as_name().ok()).unwrap_or(b"");
            if sub != b"Popup" && sub != b"Link" && !sub.is_empty() && d.has(b"Rect") {
                if lacks_appearance(d) {
                    no_ap += 1;
                }
                if d.get(b"F").ok().and_then(|f| f.as_i64().ok()).unwrap_or(0) & 4 == 0 {
                    no_print += 1;
                }
            }
        }
    }
    if js || cat.get(b"Names").ok().and_then(|n| deref(doc, n).as_dict().ok()).is_some_and(|n| n.has(b"JavaScript")) {
        p.push("JavaScript or other forbidden actions (6.5.1, 6.6.1)".into());
    }
    if lzw {
        p.push("LZW compression (6.1.7.2)".into());
    }
    if external {
        p.push("Streams stored in external files (6.1.7.1)".into());
    }
    if no_ap > 0 {
        p.push(format!("{no_ap} annotation(s) without an appearance (6.3.3)"));
    }
    if no_print > 0 {
        p.push(format!("{no_print} annotation(s) not set to print (6.3.2)"));
    }
    if !crate::outline::list_attachments(doc).is_empty() {
        p.push("Embedded files: PDF/A-2 allows only PDF/A attachments; check each one (6.8)".into());
    }
    if cat.get(b"AcroForm").ok().and_then(|a| deref(doc, a).as_dict().ok()).is_some_and(|a| a.get(b"NeedAppearances").ok().and_then(|v| v.as_bool().ok()) == Some(true)) {
        p.push("Form NeedAppearances is true (6.4.1)".into());
    }
    p
}

/// Converts in place to PDF/A-2b as far as possible.
pub fn convert_to_pdfa2b(doc: &mut Document) -> Result<PdfaReport> {
    let mut r = PdfaReport::default();
    if doc.is_encrypted() {
        return Err(GlyphbindError::InvalidArgument("Remove the password protection first (PDF/A forbids encryption)".into()));
    }

    // 1. No JavaScript, launch or other active content.
    let s = crate::security::sanitize_document(doc, false);
    if s.removed_javascript_entries + s.removed_action_triggers > 0 {
        r.fixed.push(format!("Removed {} script(s) and {} automatic action(s)", s.removed_javascript_entries, s.removed_action_triggers));
    }
    // PDF/A-2 only allows embedded files that are themselves PDF/A; drop attachments.
    let attachments = crate::outline::list_attachments(doc).len();
    if attachments > 0 {
        for a in crate::outline::list_attachments(doc) {
            crate::outline::remove_attachment(doc, &a.name)?;
        }
        r.fixed.push(format!("Removed {attachments} attachment(s) (not allowed in PDF/A-2b)"));
    }

    // 2. Annotations must print, must not be hidden, and need appearances.
    let mut flagged = 0;
    let mut no_ap = 0;
    for obj in doc.objects.values_mut() {
        let Object::Dictionary(d) = obj else { continue };
        if d.get(b"Type").and_then(Object::as_name).ok() != Some(b"Annot".as_slice()) {
            continue;
        }
        let sub = d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"").to_vec();
        let f = d.get(b"F").and_then(Object::as_i64).unwrap_or(0);
        let nf = (f | 4) & !(1 | 2 | 32); // Print on; Invisible, Hidden, NoView off
        if nf != f && sub != b"Popup" {
            d.set("F", Object::Integer(nf));
            flagged += 1;
        }
        if lacks_appearance(d) {
            no_ap += 1;
        }
    }
    if flagged > 0 {
        r.fixed.push(format!("Set {flagged} annotation(s) to print"));
    }
    if no_ap > 0 {
        r.problems.push(format!("{no_ap} annotation(s) have no appearance (flatten or delete them)"));
    }
    if let Ok(Object::Dictionary(form)) = doc.catalog()?.get(b"AcroForm").map(|o| deref(doc, o).clone()) {
        if form.get(b"NeedAppearances").and_then(Object::as_bool).unwrap_or(false) {
            r.problems.push("Form fields need regenerated appearances (fill or flatten them)".into());
        }
    }

    // 3. Output intent with an embedded sRGB profile, or with the one a print file has already
    // (all intents of a file must share one profile).
    let mut intents = doc.catalog()?.get(b"OutputIntents").ok().and_then(|o| deref(doc, o).as_array().ok()).cloned().unwrap_or_default();
    let profiles: Vec<(bool, Object)> = intents.iter().filter_map(|i| deref(doc, i).as_dict().ok()).filter_map(|d| Some((d.get(b"S").and_then(Object::as_name).ok() == Some(b"GTS_PDFA1".as_slice()), d.get(b"DestOutputProfile").ok()?.clone()))).collect();
    if let (Some((_, profile)), false) = (profiles.first(), profiles.iter().any(|p| p.0)) {
        intents.push(Object::Dictionary(lopdf::dictionary! { "Type" => "OutputIntent", "S" => "GTS_PDFA1", "OutputConditionIdentifier" => Object::string_literal("Custom"), "Info" => Object::string_literal("The print profile of this file"), "DestOutputProfile" => profile.clone() }));
        doc.catalog_mut()?.set("OutputIntents", Object::Array(intents));
        r.fixed.push("Added a PDF/A output intent with the file's own colour profile".into());
    } else if profiles.is_empty() {
        let icc = moxcms::ColorProfile::new_srgb().encode().map_err(|e| GlyphbindError::InvalidArgument(format!("ICC profile: {e:?}")))?;
        let mut st = Stream::new(Dictionary::from_iter(vec![("N", Object::Integer(3))]), icc);
        let _ = st.compress();
        let icc_id = doc.add_object(st);
        let intent = Dictionary::from_iter(vec![
            ("Type", Object::Name(b"OutputIntent".to_vec())),
            ("S", Object::Name(b"GTS_PDFA1".to_vec())),
            ("OutputConditionIdentifier", Object::string_literal("sRGB IEC61966-2.1")),
            ("Info", Object::string_literal("sRGB IEC61966-2.1")),
            ("DestOutputProfile", Object::Reference(icc_id)),
        ]);
        doc.catalog_mut()?.set("OutputIntents", Object::Array(vec![Object::Dictionary(intent)]));
        r.fixed.push("Added an sRGB output intent".into());
    }

    // 4. XMP metadata identifying the file as PDF/A-2b, matching the Info dictionary.
    let meta = crate::inspect::extract_metadata(doc);
    let packet = format!(
        r#"<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:pdf="http://ns.adobe.com/pdf/1.3/" xmlns:xmp="http://ns.adobe.com/xap/1.0/">
<pdfaid:part>2</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance>
<dc:format>application/pdf</dc:format>{}{}
<pdf:Producer>{}</pdf:Producer>{}
</rdf:Description></rdf:RDF></x:xmpmeta>
<?xpacket end="w"?>"#,
        if meta.title.is_empty() { String::new() } else { format!("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>", xml(&meta.title)) },
        if meta.author.is_empty() { String::new() } else { format!("<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>", xml(&meta.author)) },
        xml(&meta.producer),
        if meta.creator.is_empty() { String::new() } else { format!("<xmp:CreatorTool>{}</xmp:CreatorTool>", xml(&meta.creator)) },
    );
    let xmp = doc.add_object(Stream::new(
        Dictionary::from_iter(vec![("Type", Object::Name(b"Metadata".to_vec())), ("Subtype", Object::Name(b"XML".to_vec()))]),
        packet.into_bytes(),
    ));
    doc.catalog_mut()?.set("Metadata", Object::Reference(xmp));
    // Info entries with no XMP counterpart would have to match it; drop dates we did not write.
    if let Ok(Object::Reference(info_id)) = doc.trailer.get(b"Info").cloned() {
        if let Ok(info) = doc.get_dictionary_mut(info_id) {
            info.remove(b"CreationDate");
            info.remove(b"ModDate");
        }
    }
    r.fixed.push("Wrote PDF/A-2b identification metadata (XMP)".into());

    // 5. File identifier and version.
    if !doc.trailer.has(b"ID") {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?;
        let s = Object::String(id.to_vec(), lopdf::StringFormat::Hexadecimal);
        doc.trailer.set("ID", Object::Array(vec![s.clone(), s]));
        r.fixed.push("Added a file identifier".into());
    }
    doc.version = "1.7".into();

    // 6. LZW compression becomes Flate.
    let lzw = doc.objects.values_mut().filter_map(|o| o.as_stream_mut().ok()).filter(|s| is_lzw(s)).map(drop_lzw).filter(|done| *done).count();
    if lzw > 0 {
        r.fixed.push(format!("Compressed {lzw} LZW stream(s) anew"));
    }

    // 7. Fonts, and what cannot be fixed here.
    let embed = crate::fonts::embed_missing_fonts(doc);
    if !embed.embedded.is_empty() {
        r.fixed.push(format!("Embedded installed fonts: {}", embed.embedded.join(", ")));
    }
    let fonts = unembedded_fonts(doc);
    if !fonts.is_empty() {
        r.problems.push(format!("Fonts not embedded: {} (not installed on this computer, or their licence forbids embedding)", fonts.join(", ")));
    }
    Ok(r)
}


/// Colour space of an ICC profile from its header: number of components.
pub fn icc_components(icc: &[u8]) -> Option<i64> {
    match icc.get(16..20)? {
        b"CMYK" => Some(4),
        b"RGB " => Some(3),
        b"GRAY" => Some(1),
        _ => None,
    }
}

/// The ICC profile's description (e.g. "Coated FOGRA39 (ISO 12647-2:2004)"),
/// read from its `desc` tag (v2 `desc` or v4 `mluc`).
pub fn icc_description(icc: &[u8]) -> Option<String> {
    let be32 = |o: usize| icc.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let count = be32(128)?;
    for i in 0..count.min(100) {
        let base = 132 + i * 12;
        if icc.get(base..base + 4)? != b"desc" {
            continue;
        }
        let (off, _len) = (be32(base + 4)?, be32(base + 8)?);
        return match icc.get(off..off + 4)? {
            b"desc" => {
                let n = be32(off + 8)?;
                let raw = icc.get(off + 12..off + 12 + n)?;
                Some(String::from_utf8_lossy(raw).trim_end_matches('\0').to_string())
            }
            b"mluc" => {
                let (len, start) = (be32(off + 20)?, be32(off + 24)?);
                let units: Vec<u16> = icc.get(off + start..off + start + len)?.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
                Some(String::from_utf16_lossy(&units))
            }
            _ => None,
        };
    }
    None
}

fn now_dates() -> (String, String) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    (format!("D:{y:04}{m:02}{d:02}{h:02}{mi:02}{s:02}Z"), format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z"))
}

fn random_uuid() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("uuid:{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Which print/engineering standard to convert to.
pub enum Target<'a> {
    /// PDF/X-4 for print, with the printing condition's ICC profile (e.g. Coated FOGRA39).
    PdfX4 { icc: &'a [u8], condition: &'a str },
    /// PDF/E-1 for engineering documents.
    PdfE1,
}

/// Converts in place to PDF/X-4 or PDF/E-1 as far as possible, reporting what remains.
pub fn convert_to(doc: &mut Document, target: Target) -> Result<PdfaReport> {
    let mut r = PdfaReport::default();
    if doc.is_encrypted() {
        return Err(GlyphbindError::InvalidArgument("Remove the password protection first (the standard forbids encryption)".into()));
    }
    let s = crate::security::sanitize_document(doc, false);
    if s.removed_javascript_entries + s.removed_action_triggers > 0 {
        r.fixed.push(format!("Removed {} script(s) and {} automatic action(s)", s.removed_javascript_entries, s.removed_action_triggers));
    }
    let meta = crate::inspect::extract_metadata(doc);
    let (pdf_date, iso_date) = now_dates();
    let id_ns: String;
    match &target {
        Target::PdfX4 { icc, condition } => {
            let n = icc_components(icc).ok_or_else(|| GlyphbindError::InvalidArgument("That file is not an ICC colour profile".into()))?;
            if n == 3 {
                r.problems.push("An RGB output profile is unusual for print: PDF/X-4 normally targets a CMYK printing condition".into());
            }
            let mut st = Stream::new(Dictionary::from_iter(vec![("N", Object::Integer(n))]), icc.to_vec());
            let _ = st.compress();
            let icc_id = doc.add_object(st);
            let info = icc_description(icc).unwrap_or_else(|| condition.to_string());
            let intent = Dictionary::from_iter(vec![
                ("Type", Object::Name(b"OutputIntent".to_vec())),
                ("S", Object::Name(b"GTS_PDFX".to_vec())),
                ("OutputConditionIdentifier", Object::string_literal(*condition)),
                ("RegistryName", Object::string_literal("http://www.color.org")),
                ("Info", Object::string_literal(info.clone())),
                ("DestOutputProfile", Object::Reference(icc_id)),
            ]);
            doc.catalog_mut()?.set("OutputIntents", Object::Array(vec![Object::Dictionary(intent)]));
            r.fixed.push(format!("Set the output intent to {info}"));
            // Every page needs a TrimBox (or ArtBox).
            let mut boxed = 0;
            for (_, pid) in doc.get_pages() {
                let has = doc.get_dictionary(pid).map(|d| d.has(b"TrimBox") || d.has(b"ArtBox")).unwrap_or(true);
                if !has {
                    let b = crate::inspect::page_box(doc, pid, b"CropBox").or_else(|| crate::inspect::page_box(doc, pid, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
                    doc.get_dictionary_mut(pid)?.set("TrimBox", Object::Array(b.iter().map(|v| Object::Real(*v as f32)).collect()));
                    boxed += 1;
                }
            }
            if boxed > 0 {
                r.fixed.push(format!("Added a trim box to {boxed} page(s)"));
            }
            id_ns = "<pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion>".into();
            if meta.title.trim().is_empty() {
                r.problems.push("PDF/X needs a document title (set it in Inspect → Metadata, then convert again)".into());
            }
        }
        Target::PdfE1 => {
            id_ns = "<pdfe:ISO_PDFEVersion>PDF/E-1</pdfe:ISO_PDFEVersion>".into();
        }
    }
    // Info dictionary: dates and trapping state, mirrored in the XMP below.
    let info_id = match doc.trailer.get(b"Info").and_then(Object::as_reference) {
        Ok(id) => id,
        Err(_) => {
            let id = doc.add_object(Dictionary::new());
            doc.trailer.set("Info", id);
            id
        }
    };
    {
        let info = doc.get_dictionary_mut(info_id)?;
        info.set("CreationDate", Object::string_literal(pdf_date.clone()));
        info.set("ModDate", Object::string_literal(pdf_date));
        if matches!(target, Target::PdfX4 { .. }) {
            info.set("Trapped", Object::Name(b"False".to_vec()));
        }
    }
    let packet = format!(
        r#"<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:pdfxid="http://www.npes.org/pdfx/ns/id/" xmlns:pdfe="http://www.aiim.org/pdfe/ns/id/" xmlns:pdfx="http://ns.adobe.com/pdfx/1.3/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:pdf="http://ns.adobe.com/pdf/1.3/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/">
{id_ns}
<dc:format>application/pdf</dc:format>{}{}
<pdf:Producer>{}</pdf:Producer><pdf:Trapped>False</pdf:Trapped>
<xmp:CreateDate>{iso_date}</xmp:CreateDate><xmp:ModifyDate>{iso_date}</xmp:ModifyDate><xmp:MetadataDate>{iso_date}</xmp:MetadataDate>
<xmpMM:DocumentID>{}</xmpMM:DocumentID><xmpMM:InstanceID>{}</xmpMM:InstanceID><xmpMM:VersionID>1</xmpMM:VersionID><xmpMM:RenditionClass>default</xmpMM:RenditionClass>
</rdf:Description></rdf:RDF></x:xmpmeta>
<?xpacket end="w"?>"#,
        if meta.title.is_empty() { String::new() } else { format!("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>", xml(&meta.title)) },
        if meta.author.is_empty() { String::new() } else { format!("<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>", xml(&meta.author)) },
        xml(&meta.producer),
        random_uuid(),
        random_uuid(),
    );
    let xmp = doc.add_object(Stream::new(
        Dictionary::from_iter(vec![("Type", Object::Name(b"Metadata".to_vec())), ("Subtype", Object::Name(b"XML".to_vec()))]),
        packet.into_bytes(),
    ));
    doc.catalog_mut()?.set("Metadata", Object::Reference(xmp));
    r.fixed.push(format!("Wrote {} identification metadata (XMP)", if matches!(target, Target::PdfX4 { .. }) { "PDF/X-4" } else { "PDF/E-1" }));
    if !doc.trailer.has(b"ID") {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?;
        let s = Object::String(id.to_vec(), lopdf::StringFormat::Hexadecimal);
        doc.trailer.set("ID", Object::Array(vec![s.clone(), s]));
    }
    doc.version = "1.6".into(); // both standards are based on PDF 1.6
    let embed = crate::fonts::embed_missing_fonts(doc);
    if !embed.embedded.is_empty() {
        r.fixed.push(format!("Embedded installed fonts: {}", embed.embedded.join(", ")));
    }
    let fonts = unembedded_fonts(doc);
    if !fonts.is_empty() {
        r.problems.push(format!("Fonts not embedded: {} (not installed on this computer, or their licence forbids embedding)", fonts.join(", ")));
    }
    Ok(r)
}

/// ICC output profiles installed with Windows / Adobe (name, path).
pub fn system_profiles() -> Vec<(String, std::path::PathBuf)> {
    let dir = std::path::Path::new("C:\\Windows\\System32\\spool\\drivers\\color");
    let mut out: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("icc") || e.eq_ignore_ascii_case("icm")))
        .filter_map(|p| {
            let bytes = std::fs::read(&p).ok()?;
            (icc_components(&bytes)? == 4).then(|| (icc_description(&bytes).unwrap_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().into_owned()), p))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdfa_check_finds_problems_and_passes_after_conversion() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.5, "Katol", &Default::default()).unwrap();
        let before = check_pdfa(&doc);
        assert!(before.iter().any(|p| p.contains("XMP")) && before.iter().any(|p| p.contains("output intent")), "{before:?}");
        convert_to_pdfa2b(&mut doc).unwrap();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let doc = Document::load_mem(&bytes).unwrap();
        let after = check_pdfa(&doc);
        assert!(after.iter().all(|p| !p.contains("XMP") && !p.contains("output intent")), "{after:?}");
    }

    /// Elsevier's papers: a form without a field that names Helvetica and ZapfDingbats, an empty
    /// list of attachments, and a stream in LZW.
    #[test]
    fn pdfa_of_a_journal_paper_passes() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        let font = doc.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "ZapfDingbats" });
        let form = lopdf::dictionary! { "Fields" => Vec::<Object>::new(), "DR" => lopdf::dictionary! { "Font" => lopdf::dictionary! { "ZaDb" => font } } };
        // "-----A---B", the example of the PDF standard.
        let lzw = doc.add_object(Stream::new(lopdf::dictionary! { "Filter" => "LZWDecode" }, vec![0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01]));
        let cat = doc.catalog_mut().unwrap();
        cat.set("AcroForm", form);
        cat.set("Names", lopdf::dictionary! { "EmbeddedFiles" => lopdf::dictionary! {} });
        cat.set("PieceInfo", lzw);
        // A print file's own output intent.
        cat.set("OutputIntents", vec![lopdf::dictionary! { "Type" => "OutputIntent", "S" => "GTS_PDFX", "DestOutputProfile" => lzw }.into()]);
        // An invisible signature field.
        doc.add_object(lopdf::dictionary! { "Type" => "Annot", "Subtype" => "Widget", "Rect" => vec![Object::Integer(-10); 4] });
        let r = convert_to_pdfa2b(&mut doc).unwrap();
        assert_eq!((r.problems, check_pdfa(&doc)), (vec![], vec![]));
        let s = doc.get_object(lzw).unwrap().as_stream().unwrap();
        assert_eq!(s.decompressed_content().unwrap(), b"-----A---B");
        // A JPEG under LZW stays a JPEG.
        let mut jpeg = Stream::new(lopdf::dictionary! { "Filter" => vec!["LZWDecode".into(), "DCTDecode".into()] }, vec![0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01]);
        assert!(drop_lzw(&mut jpeg) && !is_lzw(&jpeg) && jpeg.content == b"-----A---B" && jpeg.dict.get(b"Filter").unwrap().as_array().unwrap().len() == 1);
    }

    #[test]
    fn pdfx4_and_pdfe1() {
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        assert_eq!(icc_components(&srgb), Some(3));
        let fogra = std::fs::read(std::path::Path::new("C:/Windows/System32/spool/drivers/color/CoatedFOGRA39.icc"));
        let (icc, cond) = match &fogra {
            Ok(b) => (b.as_slice(), "FOGRA39"),
            Err(_) => (srgb.as_slice(), "sRGB"),
        };
        if fogra.is_ok() {
            assert_eq!(icc_components(icc), Some(4));
            assert!(icc_description(icc).unwrap().contains("FOGRA39"), "{:?}", icc_description(icc));
        }
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        crate::inspect::update_metadata(&mut doc, &crate::inspect::DocumentMetadata { title: "Sample".into(), ..Default::default() });
        let r = convert_to(&mut doc, Target::PdfX4 { icc, condition: cond }).unwrap();
        assert!(r.problems.iter().all(|p| !p.contains("title")), "{r:?}");
        let page = doc.get_pages()[&1];
        assert!(doc.get_dictionary(page).unwrap().has(b"TrimBox"));
        let cat = doc.catalog().unwrap();
        let intents = cat.get(b"OutputIntents").unwrap().as_array().unwrap();
        assert_eq!(intents[0].as_dict().unwrap().get(b"S").unwrap().as_name().unwrap(), b"GTS_PDFX");
        let xmp_id = cat.get(b"Metadata").unwrap().as_reference().unwrap();
        let xmp = String::from_utf8(doc.get_object(xmp_id).unwrap().as_stream().unwrap().content.clone()).unwrap();
        assert!(xmp.contains("<pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion>") && xmp.contains("xmpMM:DocumentID"));
        crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();

        let mut e = crate::pages::blank_document(200.0, 200.0);
        convert_to(&mut e, Target::PdfE1).unwrap();
        let cat = e.catalog().unwrap();
        let xmp_id = cat.get(b"Metadata").unwrap().as_reference().unwrap();
        assert!(String::from_utf8_lossy(&e.get_object(xmp_id).unwrap().as_stream().unwrap().content).contains("PDF/E-1"));
    }

    #[test]
    fn pdfa_fixes_and_reports() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        // A standard-14 font: embedded from Windows (Arial) when installed, else reported.
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.1, "x", &Default::default()).unwrap();
        crate::annotations::add_note(&mut doc, 1, 0.5, 0.5, "n", "").unwrap();
        let r = convert_to_pdfa2b(&mut doc).unwrap();
        if crate::fonts::find_installed("Helvetica").is_some() {
            assert!(r.fixed.iter().any(|f| f.contains("Helvetica")) && r.problems.is_empty(), "{r:?}");
        } else {
            assert!(r.problems.iter().any(|p| p.contains("Helvetica")), "{r:?}");
        }
        let cat = doc.catalog().unwrap();
        assert!(cat.has(b"OutputIntents") && cat.has(b"Metadata"));
        let xmp_id = cat.get(b"Metadata").unwrap().as_reference().unwrap();
        let xmp = String::from_utf8(doc.get_object(xmp_id).unwrap().as_stream().unwrap().content.clone()).unwrap();
        assert!(xmp.contains("<pdfaid:part>2</pdfaid:part>") && xmp.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
        // Still renders, and running it again adds no second output intent.
        crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        let again = convert_to_pdfa2b(&mut doc).unwrap();
        assert!(!again.fixed.iter().any(|f| f.contains("output intent")));
    }
}
