use lopdf::{Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocumentMetadata {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    pub creator: String,
    pub producer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageSummary {
    pub page_number: u32,
    pub object_id: (u32, u16),
    /// The size shown (the crop box, if there is one), before /Rotate.
    pub width_pt: f64,
    pub height_pt: f64,
    pub rotation: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentOverview {
    pub pdf_version: String,
    pub page_count: usize,
    pub object_count: usize,
    pub is_encrypted: bool,
    pub has_javascript: bool,
    pub metadata: DocumentMetadata,
    pub pages: Vec<PageSummary>,
}

fn read_info_string(doc: &Document, info_dict: &lopdf::Dictionary, key: &[u8]) -> String {
    match info_dict.get(key).map(|o| deref(doc, o)) {
        Ok(Object::String(bytes, _)) => decode_text_string(bytes),
        _ => String::new(),
    }
}

/// Follows an indirect reference (one level is all PDF allows for these values).
pub fn deref<'a>(doc: &'a Document, obj: &'a Object) -> &'a Object {
    match obj {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(obj),
        _ => obj,
    }
}

/// Looks up a page attribute, walking up the /Parent chain for inheritable keys
/// (/Resources, /MediaBox, /CropBox, /Rotate). Returns the dereferenced value.
pub fn inherited_attr<'a>(doc: &'a Document, page_id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut current = Some(page_id);
    for _ in 0..64 {
        let dict = doc.get_dictionary(current?).ok()?;
        if let Ok(obj) = dict.get(key) {
            return Some(deref(doc, obj));
        }
        current = match dict.get(b"Parent") {
            Ok(Object::Reference(parent)) => Some(*parent),
            _ => None,
        };
    }
    None // cyclic or absurdly deep page tree
}

/// Returns a page box `[x0, y0, x1, y1]` (normalized so x0<x1, y0<y1), honoring inheritance.
/// A crop box counts only where there is paper (some publishers' reach past the media box), as
/// the renderer has it: positions on the page would be off otherwise.
pub fn page_box(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<[f64; 4]> {
    let b = written_box(doc, page_id, key)?;
    let Some(m) = (key == b"CropBox").then(|| written_box(doc, page_id, b"MediaBox")).flatten() else { return Some(b) };
    let cut = [b[0].max(m[0]), b[1].max(m[1]), b[2].min(m[2]), b[3].min(m[3])];
    (cut[0] < cut[2] && cut[1] < cut[3]).then_some(cut)
}

fn written_box(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<[f64; 4]> {
    let Some(Object::Array(arr)) = inherited_attr(doc, page_id, key) else {
        return None;
    };
    if arr.len() != 4 {
        return None;
    }
    let mut v = [0.0; 4];
    for (slot, o) in v.iter_mut().zip(arr) {
        *slot = object_as_f64(deref(doc, o))?;
    }
    Some([v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

/// Effective page rotation in degrees (0/90/180/270), honoring inheritance.
pub fn page_rotation(doc: &Document, page_id: ObjectId) -> i64 {
    inherited_attr(doc, page_id, b"Rotate")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0)
        .rem_euclid(360)
}

/// Decodes a PDF text string: UTF-16BE (BOM FE FF), UTF-8 (BOM EF BB BF, PDF 2.0),
/// otherwise PDFDocEncoding.
pub fn decode_text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>().0.iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // Little-endian UTF-16 is not in the standard, but some Adobe products write it.
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    // Many producers write raw UTF-8 without a BOM; accept it when it is valid.
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_owned();
    }
    bytes.iter().map(|&b| pdfdoc_char(b)).collect()
}

/// PDFDocEncoding (ISO 32000-1, Annex D): Latin-1, except 0x18–0x1F (accents) and
/// 0x80–0xA0 (bullet, daggers, dashes, curly quotes, ligatures, euro).
fn pdfdoc_char(b: u8) -> char {
    const ACCENTS: [char; 8] = ['\u{02D8}', '\u{02C7}', '\u{02C6}', '\u{02D9}', '\u{02DD}', '\u{02DB}', '\u{02DA}', '\u{02DC}'];
    const HIGH: [char; 33] = [
        '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}', '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}', '\u{2030}', '\u{201E}', '\u{201C}', '\u{201D}', '\u{2018}',
        '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}', '\u{0141}', '\u{0152}', '\u{0160}', '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}', '\u{0153}', '\u{0161}', '\u{017E}', '\u{FFFD}', '\u{20AC}',
    ];
    match b {
        0x18..=0x1F => ACCENTS[(b - 0x18) as usize],
        0x80..=0xA0 => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// Encodes a text string for the PDF: plain ASCII stays a literal, anything else is UTF-16BE with BOM.
pub fn encode_text_string(text: &str) -> Object {
    if text.is_ascii() {
        return Object::string_literal(text);
    }
    let mut bytes = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, lopdf::StringFormat::Hexadecimal)
}

pub fn extract_metadata(doc: &Document) -> DocumentMetadata {
    let info_id = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => *id,
        _ => return DocumentMetadata::default(),
    };

    let Ok(info_dict) = doc.get_dictionary(info_id) else {
        return DocumentMetadata::default();
    };

    DocumentMetadata {
        title: read_info_string(doc, info_dict, b"Title"),
        author: read_info_string(doc, info_dict, b"Author"),
        subject: read_info_string(doc, info_dict, b"Subject"),
        keywords: read_info_string(doc, info_dict, b"Keywords"),
        creator: read_info_string(doc, info_dict, b"Creator"),
        producer: read_info_string(doc, info_dict, b"Producer"),
    }
}

pub fn update_metadata(doc: &mut Document, meta: &DocumentMetadata) {
    let info_id: ObjectId = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => *id,
        _ => {
            let id = doc.add_object(lopdf::Dictionary::new());
            doc.trailer.set("Info", Object::Reference(id));
            id
        }
    };

    if let Ok(Object::Dictionary(dict)) = doc.get_object_mut(info_id) {
        dict.set("Title", encode_text_string(&meta.title));
        dict.set("Author", encode_text_string(&meta.author));
        dict.set("Subject", encode_text_string(&meta.subject));
        dict.set("Keywords", encode_text_string(&meta.keywords));
        dict.set("Creator", encode_text_string(&meta.creator));
        dict.set("Producer", encode_text_string(&meta.producer));
    }
}

fn object_as_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Real(v) => Some(*v as f64),
        Object::Integer(v) => Some(*v as f64),
        _ => None,
    }
}

pub fn detect_javascript(doc: &Document) -> bool {
    for obj in doc.objects.values() {
        if let Object::Dictionary(dict) = obj {
            if dict.has(b"JS") || dict.has(b"JavaScript") {
                return true;
            }
            if let Ok(Object::Name(s)) = dict.get(b"S") {
                if s.as_slice() == b"JavaScript" {
                    return true;
                }
            }
        }
    }
    false
}

pub fn inspect_document(doc: &Document) -> DocumentOverview {
    let page_map = doc.get_pages();
    let mut pages = Vec::with_capacity(page_map.len());

    for (page_num, page_id) in &page_map {
        let [x0, y0, x1, y1] =
            page_box(doc, *page_id, b"CropBox").or_else(|| page_box(doc, *page_id, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let (width_pt, height_pt) = (x1 - x0, y1 - y0);
        let rotation = page_rotation(doc, *page_id);

        pages.push(PageSummary {
            page_number: *page_num,
            object_id: *page_id,
            width_pt,
            height_pt,
            rotation,
        });
    }

    DocumentOverview {
        pdf_version: doc.version.clone(),
        page_count: pages.len(),
        object_count: doc.objects.len(),
        is_encrypted: doc.is_encrypted(),
        has_javascript: detect_javascript(doc),
        metadata: extract_metadata(doc),
        pages,
    }
}

pub fn extract_page_text(doc: &Document, page_number: u32) -> String {
    crate::text::page_text(doc, page_number)
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub page: u32,
    /// The match with some surrounding text.
    pub snippet: String,
    /// Where the match is in the snippet (characters); None outside the page's own text.
    pub at: Option<(usize, usize)>,
}

/// Case-insensitive search of every page's text layer. Stops after `limit` hits.
pub fn search_text(doc: &Document, query: &str, limit: usize) -> Vec<SearchHit> {
    search_with(doc, query, SearchOptions::default(), limit)
}

/// Acrobat's search options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub whole_words: bool,
    pub match_case: bool,
    /// Also look in bookmark titles and comment text (hits say where).
    pub bookmarks: bool,
    pub comments: bool,
    /// Also look inside attached PDFs and text files (hits start with "Attachment").
    pub attachments: bool,
}

/// [`search_text`] with options. Bookmark and comment hits come first, their snippets
/// starting with "Bookmark:" or "Comment:".
pub fn search_with(doc: &Document, query: &str, opts: SearchOptions, limit: usize) -> Vec<SearchHit> {
    let q = query.trim();
    if q.is_empty() {
        return vec![];
    }
    // As the page marks them: look-alike characters are one, and a word may be broken at a line
    // end ("ringwood- ite").
    let folded = |s: &str| s.chars().map(crate::text::alike).collect::<String>();
    let mut body = String::new();
    let mut before = ' ';
    for c in folded(&q.split_whitespace().collect::<Vec<_>>().join(" ")).chars() {
        if before.is_alphabetic() && c.is_alphabetic() {
            body.push_str("(?:- )?");
        } else if before == '-' && c.is_alphabetic() {
            body.push_str(" ?");
        }
        body.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
        before = c;
    }
    let pattern = format!("{}{}{}{}", if opts.match_case { "" } else { "(?i)" }, if opts.whole_words { r"\b" } else { "" }, body, if opts.whole_words { r"\b" } else { "" });
    let Ok(re) = regex::Regex::new(&pattern) else { return vec![] };
    let mut hits = Vec::new();
    // The matches with 40 characters around them, from the text as it is (folding keeps the
    // number of characters, not of bytes).
    let found = |text: &str, most: usize| -> Vec<(String, (usize, usize))> {
        let low = folded(text);
        let chars: Vec<char> = text.chars().collect();
        let (mut at, mut byte) = (0, 0);
        re.find_iter(&low)
            .take(most)
            .map(|m| {
                at += low[byte..m.start()].chars().count();
                byte = m.start();
                let end = at + m.as_str().chars().count();
                let from = at.saturating_sub(40);
                (format!("…{}…", chars[from..(end + 40).min(chars.len())].iter().collect::<String>()), (at - from + 1, end - from + 1))
            })
            .collect()
    };
    if opts.bookmarks {
        for b in crate::outline::list_bookmarks(doc) {
            if re.is_match(&folded(&b.title)) {
                hits.push(SearchHit { page: b.page.unwrap_or(1), snippet: format!("Bookmark: {}", b.title), at: None });
            }
        }
    }
    if opts.comments {
        for a in crate::annotations::list_annotations(doc) {
            if let Some((s, _)) = found(&a.contents, 1).pop() {
                hits.push(SearchHit { page: a.page, snippet: format!("Comment: {s}"), at: None });
            }
        }
    }
    for page in doc.get_pages().into_keys() {
        let text: String = crate::text::page_text(doc, page).split_whitespace().collect::<Vec<_>>().join(" ");
        hits.extend(found(&text, limit.saturating_sub(hits.len())).into_iter().map(|(snippet, at)| SearchHit { page, snippet, at: Some(at) }));
        if hits.len() >= limit {
            return hits;
        }
    }
    if opts.attachments {
        // Hits point at page 1 of this document; the snippet names the file and its page.
        for a in crate::outline::list_attachments(doc) {
            let Ok(data) = crate::outline::attachment_data(doc, &a.name) else { continue };
            if data.starts_with(b"%PDF") {
                let Ok(inner) = Document::load_mem(&data) else { continue };
                let inner_opts = SearchOptions { attachments: false, ..opts };
                for h in search_with(&inner, query, inner_opts, limit.saturating_sub(hits.len())) {
                    hits.push(SearchHit { page: 1, snippet: format!("Attachment {} p.{}: {}", a.name, h.page, h.snippet), at: None });
                }
            } else if let Ok(text) = String::from_utf8(data) {
                let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
                hits.extend(found(&text, limit.saturating_sub(hits.len())).into_iter().map(|(s, _)| SearchHit { page: 1, snippet: format!("Attachment {}: {s}", a.name), at: None }));
            }
        }
    }
    hits.truncate(limit);
    hits
}

/// A match in a file of a searched folder.
#[derive(Debug, Clone)]
pub struct FolderHit {
    pub file: std::path::PathBuf,
    pub page: u32,
    pub snippet: String,
}

/// Searches every PDF in `dir` (and up to two levels of sub-folders) for
/// `query`. Files that cannot be opened (e.g. password-protected) are skipped.
/// Returns the hits and how many files were searched.
pub fn search_folder(dir: &std::path::Path, query: &str, limit: usize) -> (Vec<FolderHit>, usize) {
    fn collect(dir: &std::path::Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut items: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        items.sort();
        for p in items {
            if p.is_dir() && depth < 2 {
                collect(&p, depth + 1, out);
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    collect(dir, 0, &mut files);
    let mut hits = Vec::new();
    let mut searched = 0;
    for f in files {
        let Ok(doc) = Document::load(&f) else { continue };
        if doc.is_encrypted() {
            continue;
        }
        searched += 1;
        for h in search_text(&doc, query, limit - hits.len().min(limit)) {
            hits.push(FolderHit { file: f.clone(), page: h.page, snippet: h.snippet });
        }
        if hits.len() >= limit {
            break;
        }
    }
    (hits, searched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crop_box_past_the_paper_is_cut_to_it() {
        // Elsevier papers of 2000 to 2004: marks sat up to a line too low, pages were stretched.
        let mut doc = crate::pages::blank_document(544.0, 779.0);
        let id = doc.get_pages()[&1];
        let set = |doc: &mut Document, b: [i64; 4]| doc.get_dictionary_mut(id).unwrap().set("CropBox", b.map(Object::Integer).to_vec());
        set(&mut doc, [0, 36, 544, 800]);
        assert_eq!(page_box(&doc, id, b"CropBox"), Some([0.0, 36.0, 544.0, 779.0]));
        let p = &inspect_document(&doc).pages[0];
        assert_eq!((p.width_pt, p.height_pt), (544.0, 743.0));
        let (x, y) = crate::stamp::page_user_to_frac(&doc, 1, 0.0, 779.0).unwrap();
        assert!(x.abs() < 1e-9 && y.abs() < 1e-9, "the paper's top is the top of the page: {y}");
        // As the renderer has it.
        let shot = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        assert_eq!((shot.width, shot.height), (544, 743));
        // One beside the paper is no crop box.
        set(&mut doc, [600, 0, 700, 100]);
        assert_eq!((page_box(&doc, id, b"CropBox"), inspect_document(&doc).pages[0].height_pt), (None, 779.0));
    }

    #[test]
    fn metadata_round_trips_non_ascii() {
        let mut doc = Document::with_version("1.7");
        let meta = DocumentMetadata {
            title: "Fe–Ni metal in Jilin (α-kamacite, γ-taenite)".into(),
            author: "Kishan Tiwari".into(),
            subject: "ringwoodite ↔ wadsleyite".into(),
            ..Default::default()
        };
        update_metadata(&mut doc, &meta);
        let back = extract_metadata(&doc);
        assert_eq!(back.title, meta.title);
        assert_eq!(back.author, meta.author);
        assert_eq!(back.subject, meta.subject);
        // ASCII stays a plain literal for maximum reader compatibility.
        let info = doc.trailer.get(b"Info").unwrap().as_reference().unwrap();
        assert_eq!(
            doc.get_dictionary(info).unwrap().get(b"Author").unwrap(),
            &Object::string_literal("Kishan Tiwari")
        );
    }

    #[test]
    fn decodes_common_text_string_forms() {
        assert_eq!(decode_text_string(&[0xFE, 0xFF, 0x00, 0x4F, 0x03, 0xB1]), "Oα");
        assert_eq!(decode_text_string(b"\xEF\xBB\xBFOlivine"), "Olivine");
        assert_eq!(decode_text_string("Bjurböle".as_bytes()), "Bjurböle"); // BOM-less UTF-8
        assert_eq!(decode_text_string(b"Bjurb\xF6le"), "Bjurböle"); // PDFDocEncoding
    }
}

#[cfg(test)]
mod pdfdoc_tests {
    use super::*;

    #[test]
    fn pdfdoc_encoding_quotes_and_dashes() {
        // 0x8D/0x8E curly double quotes, 0x84 em dash, 0x93 "fi" ligature, 0xA0 euro sign.
        assert_eq!(decode_text_string(b"\x8DShock\x8E \x84 de\x93ned \xA05"), "\u{201C}Shock\u{201D} \u{2014} de\u{FB01}ned \u{20AC}5");
        assert_eq!(decode_text_string(b"Bl\xE4\xDF"), "Bl\u{E4}\u{DF}");
        assert_eq!(decode_text_string(b"\xFF\xFEL\x00a\x00"), "La");
    }
}

#[cfg(test)]
mod search_option_tests {
    use super::*;

    #[test]
    fn whole_words_case_bookmarks_and_comments() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &["Olivine and olivines; OLIVINE in Katol".to_string()], &crate::stamp::TextStyle::default(), 14.0).unwrap();
        crate::outline::add_bookmark(&mut doc, "Olivine chemistry", 1).unwrap();
        crate::annotations::add_note(&mut doc, 1, 0.5, 0.5, "check the olivine Fo number", "R2").unwrap();
        let n = |o: SearchOptions| search_with(&doc, "olivine", o, 100).len();
        assert_eq!(n(SearchOptions::default()), 3);
        assert_eq!(n(SearchOptions { whole_words: true, ..Default::default() }), 2);
        assert_eq!(n(SearchOptions { match_case: true, ..Default::default() }), 1);
        let all = search_with(&doc, "olivine", SearchOptions { whole_words: true, bookmarks: true, comments: true, ..Default::default() }, 100);
        assert!(all[0].snippet.starts_with("Bookmark:") && all[1].snippet.starts_with("Comment:"), "{all:?}");
        assert_eq!(all.len(), 4);
    }

    #[test]
    fn attachments_are_searched_when_asked() {
        let mut inner = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_block(&mut inner, 1, 0.1, 0.1, &["Raman spectra of wadsleyite".to_string()], &crate::stamp::TextStyle::default(), 14.0).unwrap();
        let mut bytes = Vec::new();
        inner.save_to(&mut bytes).unwrap();
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::outline::add_attachment(&mut doc, "supplement.pdf", bytes).unwrap();
        crate::outline::add_attachment(&mut doc, "notes.txt", b"Fo90 olivine next to wadsleyite lamellae".to_vec()).unwrap();
        assert!(search_with(&doc, "wadsleyite", SearchOptions::default(), 10).is_empty());
        let hits = search_with(&doc, "wadsleyite", SearchOptions { attachments: true, ..Default::default() }, 10);
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert!(hits.iter().any(|h| h.snippet.starts_with("Attachment supplement.pdf p.1:")));
        assert!(hits.iter().any(|h| h.snippet.starts_with("Attachment notes.txt:")));
    }
}
