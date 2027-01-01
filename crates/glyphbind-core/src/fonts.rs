//! Embeds fonts that a PDF uses but does not contain, taken from the fonts installed on
//! this device.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use ttf_parser::{name_id, Face, GlyphId, Permissions};

/// Lower-case letters and digits only, without a subset tag such as "ABCDEF+".
fn norm(name: &str) -> String {
    let name = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.chars().all(|c| c.is_ascii_uppercase()) => rest,
        _ => name,
    };
    name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// The standard 14 fonts and the metric-compatible Windows fonts that replace them.
fn alias(key: &str) -> Option<&'static str> {
    Some(match key {
        "helvetica" => "arialmt",
        "helveticabold" => "arialboldmt",
        "helveticaoblique" => "arialitalicmt",
        "helveticaboldoblique" => "arialbolditalicmt",
        "timesroman" => "timesnewromanpsmt",
        "timesbold" => "timesnewromanpsboldmt",
        "timesitalic" => "timesnewromanpsitalicmt",
        "timesbolditalic" => "timesnewromanpsbolditalicmt",
        "courier" => "couriernewpsmt",
        "courierbold" => "couriernewpsboldmt",
        "courieroblique" => "couriernewpsitalicmt",
        "courierboldoblique" => "couriernewpsbolditalicmt",
        "symbol" => "symbolmt",
        _ => return None,
    })
}

/// The font files installed on this device (.ttf, .otf, .ttc), whatever the system.
pub fn font_files() -> Vec<PathBuf> {
    let var = |v: &str| std::env::var_os(v).filter(|p| !p.is_empty()).map(PathBuf::from);
    let mut dirs = Vec::new();
    if cfg!(windows) {
        dirs.push(var("WINDIR").unwrap_or_else(|| "C:\\Windows".into()).join("Fonts"));
        dirs.extend(var("LOCALAPPDATA").map(|d| d.join("Microsoft\\Windows\\Fonts")));
    } else if cfg!(target_vendor = "apple") {
        dirs.extend(["/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from));
        dirs.extend(var("HOME").map(|h| h.join("Library/Fonts")));
    } else if cfg!(target_os = "android") {
        dirs.extend(["/system/fonts", "/product/fonts"].map(PathBuf::from));
    } else {
        dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        dirs.extend(var("HOME").map(|h| h.join(".fonts")));
        dirs.extend(var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share"))).map(|d| d.join("fonts")));
    }
    // Linux and macOS sort fonts into folders within folders.
    let mut out = Vec::new();
    let mut todo: Vec<(PathBuf, u8)> = dirs.into_iter().map(|d| (d, 0)).collect();
    while let Some((dir, depth)) = todo.pop() {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.extension().is_some_and(|e| ["ttf", "otf", "ttc"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
                out.push(path);
            } else if depth < 5 && path.is_dir() {
                todo.push((path, depth + 1));
            }
        }
    }
    out
}

/// Names of fonts with the same letter widths as Arial / Helvetica, Times or Courier, in the same
/// style: Liberation and its relatives, which Linux systems have in place of Microsoft's fonts.
fn stand_ins(key: &str) -> Vec<String> {
    let families: [(&[&str], [&str; 5]); 3] = [
        (&["arial", "helvetica"], ["arial", "helvetica", "liberationsans", "arimo", "nimbussans"]),
        (&["timesnewroman", "timesroman", "times"], ["timesnewroman", "times", "liberationserif", "tinos", "nimbusroman"]),
        (&["couriernew", "courier"], ["couriernew", "courier", "liberationmono", "cousine", "nimbusmonops"]),
    ];
    for (names, same) in families {
        let Some(style) = names.iter().find_map(|n| key.strip_prefix(n)) else { continue };
        let style = style.trim_start_matches("ps").trim_end_matches("mt").replace("oblique", "italic");
        // ("Arial Narrow" or "Helvetica Neue" are other fonts, with other widths.)
        if !["", "regular", "roman", "bold", "italic", "bolditalic"].contains(&style.as_str()) {
            return vec![];
        }
        let plain = !style.contains("bold") && !style.contains("italic");
        return same.iter().flat_map(|f| if plain { vec![f.to_string(), format!("{f}regular"), format!("{f}roman")] } else { vec![format!("{f}{style}")] }).collect();
    }
    vec![]
}

/// Installed fonts (.ttf, .otf and every face of .ttc collections) by normalised
/// PostScript and full name, with the face's index in its file.
fn installed() -> &'static HashMap<String, (PathBuf, u32)> {
    static INDEX: OnceLock<HashMap<String, (PathBuf, u32)>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut map = HashMap::new();
        for path in font_files() {
            let Ok(data) = std::fs::read(&path) else { continue };
            for i in 0..ttf_parser::fonts_in_collection(&data).unwrap_or(1) {
                let Ok(face) = Face::parse(&data, i) else { continue };
                for n in face.names() {
                    if n.name_id == name_id::POST_SCRIPT_NAME || n.name_id == name_id::FULL_NAME {
                        if let Some(s) = n.to_string() {
                            map.entry(norm(&s)).or_insert_with(|| (path.clone(), i));
                        }
                    }
                }
            }
        }
        map
    })
}

/// The installed font file for a PDF BaseFont name, e.g. "Helvetica-Bold" or "ABCDEF+Calibri,Bold".
pub fn find_installed(base_font: &str) -> Option<PathBuf> {
    find_installed_face(base_font).map(|(p, _)| p)
}

/// [`find_installed`] with the face index inside a .ttc collection (0 otherwise).
pub fn find_installed_face(base_font: &str) -> Option<(PathBuf, u32)> {
    let key = norm(base_font);
    let index = installed();
    index.get(&key).or_else(|| alias(&key).and_then(|a| index.get(a))).or_else(|| index.get(key.trim_end_matches("mt"))).or_else(|| stand_ins(&key).iter().find_map(|n| index.get(n))).cloned()
}

/// One face of a .ttc collection as a standalone font file (other files are returned as they are).
/// Tables shared between faces are copied into the new file.
fn extract_face(data: &[u8], index: u32) -> Option<Vec<u8>> {
    if data.get(0..4)? != b"ttcf" {
        return Some(data.to_vec());
    }
    let u32_at = |o: usize| data.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let off = u32_at(12 + 4 * index as usize)?;
    let tables = u16::from_be_bytes([*data.get(off + 4)?, *data.get(off + 5)?]) as usize;
    let mut out = data.get(off..off + 12)?.to_vec();
    let mut body = Vec::new();
    let start = 12 + 16 * tables;
    for i in 0..tables {
        let rec = off + 12 + 16 * i;
        let (t_off, len) = (u32_at(rec + 8)?, u32_at(rec + 12)?);
        out.extend_from_slice(data.get(rec..rec + 8)?); // tag and checksum
        out.extend_from_slice(&((start + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        body.extend_from_slice(data.get(t_off..t_off + len)?);
        body.resize(body.len().div_ceil(4) * 4, 0);
    }
    out.extend(body);
    Some(out)
}

fn missing_program(doc: &Document, d: &Dictionary) -> bool {
    let sub = d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
    if !matches!(sub, b"Type1" | b"TrueType" | b"MMType1") {
        return false; // Type 0 / Type 3 are not handled here
    }
    !d.get(b"FontDescriptor")
        .ok()
        .and_then(|o| crate::inspect::deref(doc, o).as_dict().ok())
        .is_some_and(|fd| fd.has(b"FontFile") || fd.has(b"FontFile2") || fd.has(b"FontFile3"))
}

#[derive(Debug, Clone, Default)]
pub struct EmbedReport {
    /// "PDF name → installed font" for each embedded font.
    pub embedded: Vec<String>,
    /// Fonts that are still not embedded, with the reason.
    pub skipped: Vec<String>,
}

/// Adobe's StandardEncoding where it differs from WinAnsiEncoding. A Type 1 font such as Times-Roman
/// that says nothing else is written in it: 174 is "fi" there, not "®".
const STANDARD: &str = "39 quoteright 96 quoteleft 161 exclamdown cent sterling fraction yen florin section currency quotesingle quotedblleft \
    guillemotleft guilsinglleft guilsinglright fi fl 177 endash dagger daggerdbl periodcentered 182 paragraph bullet quotesinglbase quotedblbase \
    quotedblright guillemotright ellipsis perthousand 191 questiondown 193 grave acute circumflex tilde macron breve dotaccent dieresis 202 ring \
    cedilla 205 hungarumlaut ogonek caron emdash 225 AE 227 ordfeminine 232 Lslash Oslash OE ordmasculine 241 ae 245 dotlessi 248 lslash oslash oe germandbls";

/// The /Encoding a Type 1 font without one, or without the encoding it starts from, has in truth, in
/// words that also hold for a TrueType font. None where the font says it itself.
fn spelled_out(doc: &Document, font: &lopdf::Dictionary) -> Option<Object> {
    let type1 = font.get(b"Subtype").and_then(Object::as_name).is_ok_and(|s| s == b"Type1" || s == b"MMType1");
    let own = font.get(b"Encoding").ok().map(|e| crate::inspect::deref(doc, e));
    let differences = match own {
        None => vec![],
        Some(Object::Dictionary(e)) if !e.has(b"BaseEncoding") => e.get(b"Differences").ok().and_then(|a| crate::inspect::deref(doc, a).as_array().ok()).cloned().unwrap_or_default(),
        Some(_) => return None,
    };
    if !type1 {
        return None;
    }
    let mut names: std::collections::BTreeMap<i64, Vec<u8>> = std::collections::BTreeMap::new();
    let standard = STANDARD.split_whitespace().map(|w| w.parse::<i64>().map_or_else(|_| w.into(), Object::Integer));
    let mut code = 0;
    for o in standard.chain(differences) {
        match crate::inspect::deref(doc, &o) {
            Object::Name(n) => {
                names.insert(code, n.clone());
                code += 1;
            }
            o => code = o.as_i64().unwrap_or(code),
        }
    }
    let list: Vec<Object> = names.into_iter().flat_map(|(code, name)| [Object::Integer(code), Object::Name(name)]).collect();
    Some(dictionary! { "Type" => "Encoding", "BaseEncoding" => "WinAnsiEncoding", "Differences" => list }.into())
}

/// Embeds every simple font (Type 1 / TrueType) that has no font program, using the
/// matching installed Windows font (Helvetica → Arial, Times → Times New Roman,
/// Courier → Courier New). Widths are rewritten from the embedded font so they agree.
pub fn embed_missing_fonts(doc: &mut Document) -> EmbedReport {
    let mut report = EmbedReport::default();
    // A form without a field, as in many journals' papers: its fonts are never used.
    let empty_form = doc.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()).and_then(|f| crate::inspect::deref(doc, f).as_dict().ok()).is_some_and(|f| !f.has(b"XFA") && f.get(b"Fields").ok().and_then(|a| crate::inspect::deref(doc, a).as_array().ok()).is_some_and(|a| a.is_empty()));
    if empty_form {
        if let Ok(c) = doc.catalog_mut() {
            c.remove(b"AcroForm");
        }
        doc.prune_objects();
    }
    let ids: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| o.as_dict().is_ok_and(|d| d.get(b"Type").and_then(Object::as_name).ok() == Some(b"Font".as_slice()) && missing_program(doc, d)))
        .map(|(id, _)| *id)
        .collect();
    // One embedded file per installed font, shared by every font dictionary that uses it.
    let mut files: HashMap<(PathBuf, u32), ObjectId> = HashMap::new();
    for id in ids {
        let Ok(d) = doc.get_dictionary(id) else { continue };
        let base = d.get(b"BaseFont").and_then(|o| crate::inspect::deref(doc, o).as_name()).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
        let Some((path, index)) = find_installed_face(&base) else {
            report.skipped.push(format!("{base} (not installed)"));
            continue;
        };
        let Some(data) = std::fs::read(&path).ok().and_then(|d| extract_face(&d, index)) else { continue };
        let Ok(face) = Face::parse(&data, 0) else { continue };
        // OpenType fonts with PostScript (CFF) outlines go in as FontFile3 /OpenType on a Type1 font.
        let cff = face.tables().cff.is_some();
        if face.permissions() == Some(Permissions::Restricted) {
            report.skipped.push(format!("{base} (licence forbids embedding)"));
            continue;
        }
        let ps_name = face.names().into_iter().find(|n| n.name_id == name_id::POST_SCRIPT_NAME).and_then(|n| n.to_string()).unwrap_or_else(|| norm(&base));
        let symbolic = norm(&base).starts_with("symbol");
        let first = d.get(b"FirstChar").ok().and_then(|o| o.as_i64().ok()).unwrap_or(0).clamp(0, 255) as u32;
        let last = d.get(b"LastChar").ok().and_then(|o| o.as_i64().ok()).unwrap_or(255).clamp(first as i64, 255) as u32;
        let mut d = d.clone();
        if !symbolic {
            if let Some(e) = spelled_out(doc, &d) {
                d.set("Encoding", e);
            } else if !d.has(b"Encoding") {
                d.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
            }
        }
        let encoding = d.get_font_encoding(doc).ok();
        // (lopdf drops the whole /Differences, without a word, for one name it does not know: "uni00AD".)
        let names = if matches!(encoding, Some(lopdf::Encoding::OneByteEncoding(_))) { crate::text::different_names(doc, &d) } else { HashMap::new() };
        let before: Vec<Object> = d.get(b"Widths").ok().and_then(|w| crate::inspect::deref(doc, w).as_array().ok()).cloned().unwrap_or_default();
        let upem = face.units_per_em().max(1) as f64;
        let scale = |v: f64| (v * 1000.0 / upem).round() as i64;
        // (From code 0: journals keep "fi" and "fl" below 32, and without a width the next letters fell on them.)
        let widths: Vec<Object> = (first..=last)
            .map(|code| {
                let gid = if symbolic {
                    char::from_u32(0xF000 + code).and_then(|c| face.glyph_index(c)).or_else(|| char::from_u32(code).and_then(|c| face.glyph_index(c)))
                } else {
                    let text = match names.get(&(code as u8)) {
                        Some(n) if n == b"minus" => "−".to_string(),
                        Some(n) => crate::text::glyph_name_to_text(n).unwrap_or_default(),
                        None if !names.is_empty() => crate::text::win_ansi_char(code as u8).map(String::from).unwrap_or_default(),
                        None => encoding.as_ref().and_then(|e| e.bytes_to_string(&[code as u8]).ok()).unwrap_or_else(|| (code as u8 as char).to_string()),
                    };
                    let ligature = [("ff", 'ﬀ'), ("fi", 'ﬁ'), ("fl", 'ﬂ'), ("ffi", 'ﬃ'), ("ffl", 'ﬄ')].iter().find(|(s, _)| *s == text).map(|(_, c)| *c);
                    ligature.or_else(|| text.chars().next()).and_then(|c| face.glyph_index(c))
                };
                // (A letter that this font does not have keeps its room.)
                match before.get((code - first) as usize) {
                    Some(w) if gid.is_none() => w.clone(),
                    _ => Object::Integer(scale(face.glyph_hor_advance(gid.unwrap_or(GlyphId(0))).unwrap_or(0) as f64)),
                }
            })
            .collect();
        let bb = face.global_bounding_box();
        let mut flags = if symbolic { 4 } else { 32 };
        if face.is_italic() {
            flags |= 64;
        }
        let file_id = *files.entry((path.clone(), index)).or_insert_with(|| {
            let dict = if cff { dictionary! { "Subtype" => "OpenType" } } else { dictionary! { "Length1" => data.len() as i64 } };
            let mut st = Stream::new(dict, data.clone());
            let _ = st.compress();
            doc.add_object(st)
        });
        let descriptor = doc.add_object(dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => Object::Name(ps_name.clone().into_bytes()),
            "Flags" => flags,
            "FontBBox" => vec![scale(bb.x_min as f64).into(), scale(bb.y_min as f64).into(), scale(bb.x_max as f64).into(), scale(bb.y_max as f64).into()],
            "ItalicAngle" => Object::Real(face.italic_angle()),
            "Ascent" => scale(face.ascender() as f64),
            "Descent" => scale(face.descender() as f64),
            "CapHeight" => scale(face.capital_height().unwrap_or(face.ascender()) as f64),
            "StemV" => 80,
        });
        if let Ok(fd) = doc.get_dictionary_mut(descriptor) {
            fd.set(if cff { "FontFile3" } else { "FontFile2" }, file_id);
        }
        d.set("Subtype", Object::Name(if cff { b"Type1".to_vec() } else { b"TrueType".to_vec() }));
        d.set("BaseFont", Object::Name(ps_name.clone().into_bytes()));
        d.set("FirstChar", first as i64);
        d.set("LastChar", last as i64);
        d.set("Widths", widths);
        d.set("FontDescriptor", descriptor);
        if symbolic {
            d.remove(b"Encoding");
        }
        doc.objects.insert(id, Object::Dictionary(d));
        let shown = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        report.embedded.push(format!("{base} → {shown}"));
    }
    report.embedded.sort();
    report.embedded.dedup();
    report.skipped.sort();
    report.skipped.dedup();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_with_the_same_widths_stand_in() {
        assert!(stand_ins(&norm("Arial,Bold")).contains(&"liberationsansbold".to_string()));
        assert!(stand_ins(&norm("TimesNewRomanPS-BoldItalicMT")).contains(&"liberationserifbolditalic".to_string()));
        assert!(stand_ins(&norm("Courier-Oblique")).contains(&"liberationmonoitalic".to_string()));
        assert!(stand_ins(&norm("Helvetica")).contains(&"arimoregular".to_string()));
        assert!(stand_ins(&norm("ArialNarrow")).is_empty() && stand_ins(&norm("HelveticaNeue-Light")).is_empty());
    }

    /// A page whose text uses `base` as an unembedded TrueType font.
    fn page_with_font(base: &str) -> Document {
        let mut doc = crate::pages::blank_document(300.0, 200.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.2, "Shocked olivine", &crate::stamp::TextStyle::default()).unwrap();
        for d in doc.objects.values_mut().filter_map(|o| o.as_dict_mut().ok()) {
            if d.get(b"Type").and_then(Object::as_name).ok() == Some(b"Font".as_slice()) {
                d.set("BaseFont", Object::Name(base.as_bytes().to_vec()));
            }
        }
        doc
    }

    #[test]
    fn ligatures_below_32_keep_their_width() {
        let mut doc = page_with_font("Times-Roman");
        for d in doc.objects.values_mut().filter_map(|o| o.as_dict_mut().ok()) {
            if d.has(b"BaseFont") {
                for k in [b"FirstChar".as_slice(), b"LastChar", b"Widths"] {
                    d.remove(k);
                }
                d.set("Encoding", dictionary! { "Type" => "Encoding", "BaseEncoding" => "WinAnsiEncoding", "Differences" => vec![2.into(), Object::Name(b"fi".to_vec())] });
            }
        }
        if embed_missing_fonts(&mut doc).embedded.is_empty() {
            return; // no such font on this system
        }
        let font = doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.has(b"BaseFont")).unwrap();
        assert_eq!(font.get(b"FirstChar").unwrap().as_i64().unwrap(), 0);
        assert!((500..620).contains(&font.get(b"Widths").unwrap().as_array().unwrap()[2].as_i64().unwrap()));
    }

    /// Codes of the file's own, one of them under a name that lopdf does not know.
    #[test]
    fn own_codes_keep_their_width() {
        let mut doc = page_with_font("Times-Roman");
        for d in doc.objects.values_mut().filter_map(|o| o.as_dict_mut().ok()).filter(|d| d.has(b"BaseFont")) {
            d.set("FirstChar", 0);
            d.set("LastChar", 4);
            d.set("Widths", vec![722.into(), 278.into(), 333.into(), 564.into(), 123.into()]);
            d.set("Encoding", dictionary! { "Type" => "Encoding", "BaseEncoding" => "WinAnsiEncoding", "Differences" => vec![0.into(), "A".into(), "lslash".into(), "uni00AD".into(), "minus".into(), "nosuchletter".into()] });
        }
        if embed_missing_fonts(&mut doc).embedded.is_empty() {
            return; // no such font on this system
        }
        let font = doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.has(b"BaseFont")).unwrap();
        let widths: Vec<i64> = font.get(b"Widths").unwrap().as_array().unwrap().iter().map(|w| w.as_i64().unwrap()).collect();
        assert!(widths.iter().zip([722, 278, 333, 564, 123]).all(|(a, b)| (a - b).abs() < 3), "{widths:?}");
    }

    /// Times-Roman that names no encoding: code 174 is "fi", 177 an en dash; 127 is a letter of its own.
    #[test]
    fn standard_letters_stay_what_they_are() {
        for own in [None, Some(vec![127.into(), Object::Name(b"mu".to_vec()), 176.into(), Object::Name(b"agrave".to_vec())])] {
            let mut doc = page_with_font("Times-Roman");
            for d in doc.objects.values_mut().filter_map(|o| o.as_dict_mut().ok()).filter(|d| d.has(b"BaseFont")) {
                d.set("Subtype", Object::Name(b"Type1".to_vec()));
                d.remove(b"Encoding");
                if let Some(own) = &own {
                    d.set("Encoding", dictionary! { "Type" => "Encoding", "Differences" => own.clone() });
                }
            }
            if embed_missing_fonts(&mut doc).embedded.is_empty() {
                return; // no such font on this system
            }
            let font = doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.has(b"BaseFont")).unwrap();
            let e = font.get(b"Encoding").unwrap().as_dict().unwrap();
            let list = e.get(b"Differences").unwrap().as_array().unwrap();
            let name = |code: i64| list.as_chunks::<2>().0.iter().find(|p| p[0].as_i64().unwrap() == code).map(|p| String::from_utf8_lossy(p[1].as_name().unwrap()).into_owned());
            assert_eq!([174, 175, 177, 96].map(|c| name(c).unwrap()), ["fi", "fl", "endash", "quoteleft"]);
            assert_eq!((name(127), name(176)), if own.is_some() { (Some("mu".into()), Some("agrave".into())) } else { (None, None) });
            // The width of "fi", not that of "®".
            assert!((500..620).contains(&font.get(b"Widths").unwrap().as_array().unwrap()[174].as_i64().unwrap()));
        }
    }

    #[test]
    fn collection_and_opentype_fonts_get_embedded() {
        // A face of a .ttc collection (Cambria lives in cambria.ttc with Cambria Math).
        if let Some((path, index)) = find_installed_face("Cambria").filter(|(p, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttc"))) {
            let one = extract_face(&std::fs::read(&path).unwrap(), index).unwrap();
            let face = Face::parse(&one, 0).unwrap();
            assert!(face.names().into_iter().any(|n| n.to_string().is_some_and(|s| s.contains("Cambria"))));
            let mut doc = page_with_font("Cambria");
            let r = embed_missing_fonts(&mut doc);
            assert!(r.embedded.iter().any(|e| e.contains("cambria.ttc")), "{r:?}");
            assert!(crate::standards::unembedded_fonts(&doc).is_empty());
            assert!(crate::text::page_text(&doc, 1).contains("Shocked olivine"));
            crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        }
        // An installed OpenType font with PostScript outlines, if there is one.
        let cff = installed().iter().find(|(_, (p, i))| {
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("otf")) && std::fs::read(p).ok().is_some_and(|d| Face::parse(&d, *i).is_ok_and(|f| f.tables().cff.is_some() && f.permissions() != Some(Permissions::Restricted)))
        });
        if let Some((name, _)) = cff {
            let mut doc = page_with_font(name);
            let r = embed_missing_fonts(&mut doc);
            assert_eq!(r.embedded.len(), 1, "{r:?}");
            let mut out = Vec::new();
            doc.save_to(&mut out).unwrap();
            assert!(String::from_utf8_lossy(&out).contains("/FontFile3"));
            assert!(crate::standards::unembedded_fonts(&doc).is_empty());
            crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        }
    }

    #[test]
    fn standard_fonts_get_embedded() {
        if find_installed("Helvetica").is_none() {
            return; // no Arial on this machine
        }
        assert_eq!(norm("ABCDEF+Arial,Bold"), "arialbold");
        // (macOS has Helvetica and Times themselves, Linux usually Liberation.)
        assert!(!cfg!(windows) || find_installed("Times-Bold").is_some_and(|p| p.to_string_lossy().to_lowercase().contains("timesbd")));
        let mut doc = crate::pages::blank_document(300.0, 200.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.2, "Embedded Helvetica", &crate::stamp::TextStyle::default()).unwrap();
        assert!(!crate::standards::unembedded_fonts(&doc).is_empty());
        let r = embed_missing_fonts(&mut doc);
        assert!(r.embedded.iter().any(|e| e.contains("arial") || !cfg!(windows)), "{r:?}");
        assert!(crate::standards::unembedded_fonts(&doc).is_empty());
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        let back = Document::load_mem(&out).unwrap();
        assert!(crate::text::page_text(&back, 1).contains("Embedded Helvetica"));
        // Arial is metric-compatible with Helvetica: "E" is 667 units wide in both.
        let font = back.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.has(b"Widths")).unwrap();
        let first = font.get(b"FirstChar").unwrap().as_i64().unwrap();
        let w = font.get(b"Widths").unwrap().as_array().unwrap();
        assert_eq!(w[(b'E' as i64 - first) as usize].as_i64().unwrap(), 667);
        assert!(crate::render::RenderSnapshot::from_document(&back).unwrap().render_page(1, 1.0).is_ok());
    }
}
