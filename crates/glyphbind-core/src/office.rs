//! Export to Word (.docx) and Excel (.xlsx), written directly as Office Open XML.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::io::Write;

use lopdf::Document;

use crate::error::{GlyphbindError, Result};
use crate::text::{group_lines, page_glyphs, reading_lines, Glyph, TextLine};

/// A minimal ZIP writer (Deflate), enough for Office files.
pub(crate) struct Zip {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl Zip {
    pub(crate) fn new() -> Self {
        Self { out: Vec::new(), central: Vec::new(), count: 0 }
    }

    pub(crate) fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.add_with(name, data, false)
    }

    /// Stored, not compressed (an EPUB's `mimetype` must be).
    pub(crate) fn add_stored(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.add_with(name, data, true)
    }

    fn add_with(&mut self, name: &str, data: &[u8], stored: bool) -> Result<()> {
        let method: u16 = if stored { 0 } else { 8 };
        let packed = if stored {
            data.to_vec()
        } else {
            let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(data)?;
            enc.finish()?
        };
        let crc = crc32fast::hash(data);
        let offset = self.out.len() as u32;
        let le16 = |v: u16| v.to_le_bytes();
        let le32 = |v: u32| v.to_le_bytes();
        // Local file header.
        self.out.extend_from_slice(&le32(0x0403_4b50));
        for v in [20u16, 0, method, 0, 0x21] {
            self.out.extend_from_slice(&le16(v)); // version, flags, deflate, time, date (1980-01-01)
        }
        for v in [crc, packed.len() as u32, data.len() as u32] {
            self.out.extend_from_slice(&le32(v));
        }
        self.out.extend_from_slice(&le16(name.len() as u16));
        self.out.extend_from_slice(&le16(0));
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(&packed);
        // Central directory entry.
        self.central.extend_from_slice(&le32(0x0201_4b50));
        for v in [20u16, 20, 0, method, 0, 0x21] {
            self.central.extend_from_slice(&le16(v));
        }
        for v in [crc, packed.len() as u32, data.len() as u32] {
            self.central.extend_from_slice(&le32(v));
        }
        for v in [name.len() as u16, 0, 0, 0, 0] {
            self.central.extend_from_slice(&le16(v));
        }
        self.central.extend_from_slice(&le32(0));
        self.central.extend_from_slice(&le32(offset));
        self.central.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        let cd_offset = self.out.len() as u32;
        let cd_len = self.central.len() as u32;
        self.out.extend_from_slice(&self.central);
        self.out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        for v in [0u16, 0, self.count, self.count] {
            self.out.extend_from_slice(&v.to_le_bytes());
        }
        self.out.extend_from_slice(&cd_len.to_le_bytes());
        self.out.extend_from_slice(&cd_offset.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out
    }
}

fn xml(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0..=8 | 11 | 12 | 14..=31))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// What a page of a Word document is made of.
enum Block {
    Text(String, Para),
    Table(Vec<Vec<String>>),
    /// The number of the figure, from [`crate::figures::find_figures`].
    Picture(usize),
}

/// The heads of a paper's sections, which many journals print no larger than the text.
fn is_section(line: &str) -> bool {
    const NAMES: [&str; 18] = [
        "abstract", "introduction", "methods", "method", "materials and methods", "methods and materials", "experimental methods", "experimental procedure", "analytical methods",
        "samples and methods", "results", "discussion", "results and discussion", "conclusion", "conclusions", "acknowledgements", "acknowledgments", "references",
    ];
    let name = line.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c.is_whitespace()).trim_end_matches(['.', ':', ' ']).to_lowercase();
    // ("discussion." ends a sentence.)
    NAMES.contains(&name.as_str()) && !(line.starts_with(char::is_lowercase) && line.trim_end().ends_with('.'))
}

/// The number before a head: "2.1" of "2.1. Samples". The rest must read as a head.
fn head_number(line: &str) -> Option<Vec<u32>> {
    let (number, name) = line.trim().split_once(char::is_whitespace)?;
    let number: Vec<u32> = number.trim_end_matches('.').split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let name = name.trim();
    let words = name.split_whitespace().count();
    let reads = name.starts_with(char::is_uppercase) && words <= 14 && !name.ends_with(['.', ',', ';', ':']) && !name.contains(['=', ';']) && name.chars().filter(|c| c.is_alphabetic()).count() * 2 > name.len();
    reads.then_some(number)
}

/// The numbered heads of a paper that begins with "1 Introduction", as (page, line): the longest
/// run of numbers that follow from each other, which tells them from lists and quantities.
fn numbered_heads(pages: &[(u32, Vec<TextLine>)]) -> std::collections::HashSet<(u32, String)> {
    // 2.1 → 2.1.1, 2.2 or 3.
    let follows = |last: &[u32], n: &[u32]| {
        let (end, start) = n.split_last().unwrap();
        start == last && *end == 1 || n.len() <= last.len() && *start == last[..start.len()] && *end == last[start.len()] + 1
    };
    let dotted = |l: &str| l.split_whitespace().next().is_some_and(|n| n.ends_with('.'));
    let lines: Vec<(u32, &TextLine)> = pages.iter().flat_map(|(p, lines)| lines.iter().map(move |l| (*p, l))).collect();
    let text = |i: usize| lines[i].1.text.as_str();
    let Some(first) = (0..lines.len()).find(|i| head_number(text(*i)) == Some(vec![1]) && text(*i).to_lowercase().ends_with("introduction")) else { return Default::default() };
    // The first line of a paragraph: as wide as the next one, which goes on in
    // mid-sentence, as does the text below that.
    let opens_text = |i: usize| {
        let (Some((_, next)), l) = (lines.get(i + 1), lines[i].1) else { return false };
        let (gap, wide) = (l.bbox[1] - next.bbox[3], ((l.bbox[2] - l.bbox[0]) / (next.bbox[2] - next.bbox[0]).max(1.0) - 1.0).abs() < 0.18);
        let goes_on = next.text.ends_with('.') || lines.get(i + 2).is_some_and(|(_, after)| (next.bbox[1] - after.bbox[3]).abs() <= gap.abs() + 1.5);
        wide && gap.abs() < l.size * 0.6 && goes_on && next.text.starts_with(char::is_lowercase)
    };
    // Each head with the length of the best run up to it, and the one before it in that run.
    let mut heads = vec![(first, vec![1], 1, 0)];
    for l in first + 1..lines.len() {
        let Some(n) = head_number(text(l)).filter(|n| n.len() > 1 || dotted(text(l)) == dotted(text(first))) else { continue };
        if let Some((before, len)) = heads.iter().enumerate().filter(|(_, h)| follows(&h.1, &n)).map(|(i, h)| (i, h.2)).max_by_key(|b| b.1) {
            heads.push((l, n, len + 1, before));
        }
    }
    let mut at = (0..heads.len()).max_by_key(|i| heads[*i].2).unwrap_or(0);
    let mut out = std::collections::HashSet::new();
    loop {
        let (l, _, len, before) = &heads[at];
        // ("2.2.1. Matrix. The matrix of" opens a paragraph.)
        let name = text(*l).split_once(char::is_whitespace).map_or("", |n| n.1);
        if !name.split_once(". ").is_some_and(|(head, _)| head.split_whitespace().last().is_some_and(|w| w.chars().count() > 3)) && !opens_text(*l) {
            out.insert((lines[*l].0, text(*l).to_string()));
        }
        if *len == 1 {
            return out;
        }
        at = *before;
    }
}

/// More than five words: a line of running text, not a label.
fn is_sentence(line: &str) -> bool {
    line.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count() > 5
}

/// Whether a paragraph cut off at the foot of a column or a page goes on in `next`.
fn goes_on(text: &str, next: &str) -> bool {
    text.chars().count() >= 60 && !text.ends_with(['.', '?', '!', ':', ';']) && next.starts_with(char::is_lowercase) && !is_note(text)
}

/// Captions, and the notes at the foot of a page (its last word is often an address).
fn is_note(text: &str) -> bool {
    let last = text.split_whitespace().last().unwrap_or_default();
    let address = ["http", "www.", ".com", "doi", "@"].iter().any(|w| last.contains(w)) || last.contains('/') && last.chars().filter(char::is_ascii_digit).count() >= 8;
    address
        || text.contains('©') && text.chars().count() < 300
        || crate::figures::caption_label(text).is_some() || text.starts_with(['*', '†', '‡', '⁎', '∗']) || ["table ", "e-mail", "corresponding"].iter().any(|w| text.to_lowercase().starts_with(w))
}

/// Adds a line to a paragraph; a word broken at the line's end is joined again.
fn add_line(text: &mut String, line: &str) {
    if text.ends_with('-') && line.starts_with(char::is_lowercase) {
        text.pop();
    } else if !text.is_empty() {
        text.push(' ');
    }
    text.push_str(line);
}

/// The page numbers, as (page, line): the numbers at the top or the foot of the pages that count
/// along with them.
fn page_numbers(pages: &[(u32, Vec<TextLine>)]) -> std::collections::HashSet<(u32, String)> {
    let mut found: std::collections::HashMap<i64, std::collections::HashSet<(u32, String)>> = Default::default();
    for (page, lines) in pages {
        let top = lines.iter().map(|l| l.bbox[3]).fold(f64::MIN, f64::max);
        let bottom = lines.iter().map(|l| l.bbox[1]).fold(f64::MAX, f64::min);
        for l in lines.iter().filter(|l| l.bbox[1] > top - 30.0 || l.bbox[3] < bottom + 30.0) {
            if let Ok(n) = l.text.trim_matches(|c: char| !c.is_alphanumeric()).parse::<i64>() {
                found.entry(n - *page as i64).or_default().insert((*page, l.text.clone()));
            }
        }
    }
    found.into_values().filter(|places| places.iter().any(|a| places.iter().any(|b| a.0 != b.0))).flatten().collect()
}

/// Large print that stands at the same place on three pages or more, as (page, line): a stamp
/// such as "Accepted manuscript", not a head.
fn stamps(pages: &[(u32, Vec<TextLine>)], body: f64) -> std::collections::HashSet<(u32, String)> {
    let mut found: std::collections::HashMap<(&str, i64, i64), std::collections::HashSet<(u32, String)>> = Default::default();
    for (page, l) in pages.iter().flat_map(|(p, lines)| lines.iter().map(move |l| (*p, l))).filter(|(_, l)| l.size > body * 1.25) {
        found.entry((&l.text, (l.bbox[0] / 3.0).round() as i64, (l.bbox[1] / 3.0).round() as i64)).or_default().insert((page, l.text.clone()));
    }
    found.into_values().filter(|places| places.len() >= 3).flatten().collect()
}

/// A page in reading order. Lines are joined until a vertical gap, a jump to the next column,
/// or a change to/from heading size; hyphenated line breaks are re-joined. `body` is the size of
/// the document's text, `head` where the page's running head ends, `keep` tells the lines that are
/// not left out, `numbered` the heads known by their number, `figures` those on this page that have a picture. What a table or a picture shows is not repeated as text.
fn blocks(glyphs: &[Glyph], body: f64, head: Option<f64>, keep: impl Fn(&TextLine) -> bool, numbered: impl Fn(&TextLine) -> bool, figures: &[(usize, &crate::figures::Figure)]) -> Vec<Block> {
    let mut tables = crate::accessibility::tables_of(glyphs);
    let used: std::collections::HashSet<*const Glyph> = tables.iter().flat_map(|t| t.1.iter().map(|g| *g as *const Glyph)).collect();
    let rest: Vec<Glyph> = glyphs.iter().filter(|g| !used.contains(&(*g as *const Glyph))).cloned().collect();
    let lines: Vec<TextLine> = reading_lines(&rest)
        .into_iter()
        .filter(|l| {
            let (x, y) = ((l.bbox[0] + l.bbox[2]) / 2.0, (l.bbox[1] + l.bbox[3]) / 2.0);
            keep(l) && (is_sentence(&l.text) || !figures.iter().filter_map(|f| f.1.area).any(|a| x > a[0] && x < a[2] && y > a[1] && y < a[3]))
        })
        .collect();
    // Each table follows the last line above it, else it opens the page.
    let mut after: Vec<(Option<usize>, Vec<Vec<String>>)> = tables
        .drain(..)
        .map(|(rows, members)| {
            let b = members.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, g| [b[0].min(g.bbox[0]), b[1].min(g.bbox[1]), b[2].max(g.bbox[2]), b[3].max(g.bbox[3])]);
            (lines.iter().rposition(|l| l.bbox[1] >= b[3] - 3.0 && l.bbox[0] < b[2] && b[0] < l.bbox[2]), rows)
        })
        .collect();
    let style = |l: &TextLine| {
        let (letters, signs) = l.text.chars().filter(|c| !c.is_whitespace()).fold((0, 0), |n, c| if c.is_alphabetic() { (n.0 + 1, n.1) } else { (n.0, n.1 + 1) });
        if is_section(&l.text) || numbered(l) {
            Para::Heading2
        } else if l.size > body * 1.25 && letters >= 4 && letters > signs * 3 && head.is_none_or(|h| l.bbox[1] < h - 1.0) {
            // Clearly larger than the text, and made of words (not a page mark like "123").
            Para::Heading1
        } else {
            Para::Normal
        }
    };
    let mut out = Vec::new();
    let mut waiting: Vec<Block> = Vec::new();
    let mut place = |at: Option<usize>, to: &mut Vec<Block>| {
        let (now, later) = std::mem::take(&mut after).into_iter().partition(|t| t.0 == at);
        after = later;
        let now: Vec<(Option<usize>, Vec<Vec<String>>)> = now;
        to.extend(now.into_iter().map(|t| Block::Table(t.1)));
    };
    place(None, &mut out);
    let mut shown = std::collections::HashSet::new();
    let mut cur = (String::new(), Para::Normal);
    for (i, l) in lines.iter().enumerate() {
        // The second line of a numbered head: in capitals like the first, or set apart from the text below.
        let gap = |a: &TextLine, b: &TextLine| a.bbox[1] - b.bbox[3];
        let capitals = |l: &TextLine| l.text.chars().any(char::is_alphabetic) && !l.text.chars().any(char::is_lowercase);
        let wrapped = i > 0 && numbered(&lines[i - 1]) && !numbered(l) && {
            let (p, above) = (&lines[i - 1], gap(&lines[i - 1], l));
            let near = above < p.size * 0.6 && above > -p.size && l.text.chars().count() < 70 && (p.size - l.size).abs() < 0.5;
            near && (capitals(p) && capitals(l) || lines.get(i + 1).is_some_and(|n| gap(l, n) > above + 1.5) && !l.text.ends_with('.'))
        };
        let kind = if wrapped { Para::Heading2 } else { style(l) };
        let caption = figures.iter().find(|f| crate::figures::caption_label(&l.text).is_some_and(|c| c == f.1.label) && f.1.caption.starts_with(&l.text) && !shown.contains(&f.0));
        let new_para = i == 0 || caption.is_some() || kind != cur.1 || numbered(l) || l.text.starts_with(['*', '†', '‡', '⁎', '∗']) || !wrapped && {
            let p = &lines[i - 1];
            let h = (p.bbox[3] - p.bbox[1]).max(1.0);
            // (A title and its authors differ in size.)
            p.bbox[1] - l.bbox[3] > h * 0.8 || l.bbox[1] > p.bbox[3] && !goes_on(&cur.0, &l.text) || kind == Para::Heading1 && (p.size - l.size).abs() > body * 0.15
        };
        if new_para {
            let (text, kind) = std::mem::replace(&mut cur, (String::new(), kind));
            if !text.trim().is_empty() {
                push_text(&mut out, text.trim(), kind);
            }
            out.append(&mut waiting);
        }
        if let Some((n, _)) = caption {
            shown.insert(*n);
            out.push(Block::Picture(*n));
        }
        add_line(&mut cur.0, &l.text);
        place(Some(i), &mut waiting);
    }
    if !cur.0.trim().is_empty() {
        push_text(&mut out, cur.0.trim(), cur.1);
    }
    out.append(&mut waiting);
    // (A caption that was not found again.)
    out.extend(figures.iter().filter(|f| !shown.contains(&f.0)).map(|f| Block::Picture(f.0)));
    out
}

/// Adds a paragraph. Large print that is no heading (a quotation or a summary, a line out of a
/// sentence) is text; the second line of a title goes with the first.
fn push_text(out: &mut Vec<Block>, text: &str, mut kind: Para) {
    if kind == Para::Heading1 {
        let long = text.chars().count();
        let mid_sentence = text.starts_with('(') || text.chars().find(|c| c.is_alphanumeric()).is_some_and(char::is_lowercase);
        let sentences = long > 60 && text.ends_with('.') || long > 80 && text.matches(". ").count() >= 2;
        if let (true, Some(Block::Text(title, Para::Heading1))) = (mid_sentence && long < 120, out.last_mut()) {
            return add_line(title, text);
        }
        if mid_sentence || sentences || text.ends_with('-') || long > 250 || crate::figures::caption_label(text).is_some() {
            kind = Para::Normal;
        }
    }
    out.push(Block::Text(text.to_string(), kind));
}

/// Adds a page: a paragraph cut off by the page's end is joined again.
fn add_page(all: &mut Vec<Block>, mut page: Vec<Block>) {
    let open = all.iter().rposition(|b| matches!(b, Block::Text(t, k) if *k != Para::Normal || !is_note(t)));
    let next = page.iter().position(|b| matches!(b, Block::Text(t, _) if !is_note(t)));
    if let (Some(i), Some(j)) = (open, next) {
        if let (Block::Text(text, Para::Normal), Block::Text(rest, Para::Normal)) = (&mut all[i], &page[j]) {
            if goes_on(text, rest) {
                add_line(text, rest);
                page.remove(j);
            }
        }
    }
    // (Slides and chapters start on a page of their own.)
    if !all.is_empty() && matches!(page.first(), Some(Block::Text(_, Para::Heading1))) {
        all.push(Block::Text(String::new(), Para::PageBreak));
    }
    all.append(&mut page);
}

/// Paragraph styles for [`docx_from_paragraphs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Para {
    Normal,
    Heading1,
    Heading2,
    /// Indented italic quotation (e.g. highlighted text).
    Quote,
    PageBreak,
}

fn para_xml(text: &str, style: Para) -> String {
    let p = |id: &str| format!("<w:pPr><w:pStyle w:val=\"{id}\"/></w:pPr>");
    match style {
        Para::PageBreak => "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>".into(),
        Para::Normal => format!("<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", xml(text)),
        Para::Heading1 => format!("<w:p>{}<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", p("Heading1"), xml(text)),
        Para::Heading2 => format!("<w:p>{}<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", p("Heading2"), xml(text)),
        Para::Quote => format!("<w:p>{}<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", p("Quote"), xml(text)),
    }
}

/// A Word document from styled paragraphs.
pub fn docx_from_paragraphs(paras: &[(String, Para)]) -> Result<Vec<u8>> {
    docx_package(&paras.iter().map(|(t, s)| para_xml(t, *s)).collect::<String>(), &[])
}

/// The document as a Word document: paragraphs, headings, tables, and the figures as pictures
/// over their captions. The text runs on from page to page, without the page numbers and, after
/// the first page, the running heads and feet.
pub fn to_docx(doc: &Document) -> Result<Vec<u8>> {
    let n = doc.get_pages().len() as u32;
    let pages: Vec<(u32, Vec<Glyph>)> = (1..=n).map(|p| (p, page_glyphs(doc, p).unwrap_or_default())).collect();
    let lines: Vec<(u32, Vec<TextLine>)> = pages.iter().map(|(p, g)| (*p, reading_lines(g))).collect();
    // The size of the text: of lines of words, not of long tables in small print.
    let mut sizes: Vec<f64> = lines.iter().flat_map(|(_, l)| l).filter(|l| is_sentence(&l.text)).map(|l| l.size).collect();
    if sizes.is_empty() {
        sizes = lines.iter().flat_map(|(_, l)| l).map(|l| l.size).collect();
    }
    sizes.sort_by(f64::total_cmp);
    let body = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    let heads = crate::figures::running_heads(&lines);
    let feet = crate::figures::running_feet(&lines);
    let mut left_out = page_numbers(&lines);
    left_out.extend(stamps(&lines, body));
    let sections = numbered_heads(&lines);

    let figures = crate::figures::find_figures(doc);
    let mut drawn: Vec<Option<(&'static str, Vec<u8>)>> = figures.iter().map(|_| None).collect();
    if figures.iter().any(|f| f.area.is_some()) {
        if let Ok(snapshot) = crate::render::RenderSnapshot::from_document(doc) {
            drawn = crate::figures::render_figures(doc, &snapshot, &figures, 200.0, |_, img| small_picture(&img)).into_iter().map(Option::flatten).collect();
        }
    }
    let mut all: Vec<Block> = Vec::new();
    for (p, glyphs) in &pages {
        let here: Vec<_> = figures.iter().enumerate().filter(|(i, f)| f.page == *p && drawn[*i].is_some()).collect();
        let keep = |l: &TextLine| {
            let running = heads.get(p).is_some_and(|h| l.bbox[1] >= h - 1.0) || feet.get(p).is_some_and(|f| l.bbox[3] <= f + 1.0);
            !(running && *p > 1 || left_out.contains(&(*p, l.text.clone())))
        };
        add_page(&mut all, blocks(glyphs, body, heads.get(p).copied(), keep, |l| sections.contains(&(*p, l.text.clone())), &here));
    }
    let mut xml_body = String::new();
    let mut pictures: Vec<(&'static str, Vec<u8>)> = Vec::new();
    for block in all {
        match block {
            Block::Text(text, style) => xml_body.push_str(&para_xml(&text, style)),
            Block::Table(rows) => xml_body.push_str(&table_xml(&rows)),
            Block::Picture(i) => {
                let (Some(picture), Some(a)) = (drawn[i].take(), figures[i].area) else { continue };
                pictures.push(picture);
                xml_body.push_str(&picture_xml(pictures.len(), &figures[i].label, a[2] - a[0], a[3] - a[1]));
            }
        }
    }
    docx_package(&xml_body, &pictures)
}

/// A picture as PNG, or as JPEG where that is much smaller (photographs).
fn small_picture(img: &crate::render::RenderedPage) -> Option<(&'static str, Vec<u8>)> {
    let png = img.to_png().ok()?;
    if png.len() > 300_000 {
        let rgb: Vec<u8> = img.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut jpg = Vec::new();
        let done = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90).encode(&rgb, img.width, img.height, image::ExtendedColorType::Rgb8);
        if done.is_ok() && jpg.len() * 2 < png.len() {
            return Some(("jpeg", jpg));
        }
    }
    Some(("png", png))
}

/// A picture in a line of its own, `w` × `h` points or what fits the page.
fn picture_xml(n: usize, name: &str, w: f64, h: f64) -> String {
    let s = (480.0 / w).min(640.0 / h).min(1.0) * 12700.0;
    let (w, h, name) = ((w * s) as u64, (h * s) as u64, xml(name));
    format!(
        r#"<w:p><w:pPr><w:keepNext/><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline><wp:extent cx="{w}" cy="{h}"/><wp:docPr id="{n}" name="{name}" descr="{name}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{n}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId{}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        n + 1
    )
}

/// A table as wide as the page, in smaller type.
fn table_xml(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let line = |side: &str| format!(r#"<w:{side} w:val="single" w:sz="4" w:space="0" w:color="808080"/>"#);
    let borders: String = ["top", "left", "bottom", "right", "insideH", "insideV"].map(line).concat();
    let size = if columns > 9 { 14 } else { 18 };
    let mut out = format!(r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblBorders>{borders}</w:tblBorders><w:tblCellMar><w:left w:w="50" w:type="dxa"/><w:right w:w="50" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>{}</w:tblGrid>"#, format!(r#"<w:gridCol w:w="{}"/>"#, 9638 / columns.max(1)).repeat(columns));
    for row in rows {
        out.push_str("<w:tr>");
        for i in 0..columns {
            let text = xml(row.get(i).map_or("", String::as_str));
            out.push_str(&format!(r#"<w:tc><w:p><w:pPr><w:spacing w:after="0"/><w:jc w:val="left"/></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p></w:tc>"#));
        }
        out.push_str("</w:tr>");
    }
    // (Word joins two tables with nothing between them.)
    out + r#"</w:tbl><w:p><w:pPr><w:spacing w:after="0"/></w:pPr></w:p>"#
}

fn docx_package(body: &str, pictures: &[(&str, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut z = Zip::new();
    let mut links = String::new();
    for (i, (ext, data)) in pictures.iter().enumerate() {
        let k = i + 1;
        z.add(&format!("word/media/image{k}.{ext}"), data)?;
        links.push_str(&format!(r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image{k}.{ext}"/>"#, k + 1));
    }
    z.add(
        "[Content_Types].xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpeg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#,
    )?;
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
    )?;
    z.add(
        "word/_rels/document.xml.rels",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>{links}</Relationships>"#).as_bytes(),
    )?;
    z.add(
        "word/styles.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120"/><w:jc w:val="both"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="240"/><w:jc w:val="left"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="200"/><w:jc w:val="left"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="24"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="567"/><w:jc w:val="left"/></w:pPr><w:rPr><w:i/><w:color w:val="404040"/></w:rPr></w:style></w:styles>"#,
    )?;
    // File properties: author "kishan tiwari", title left empty.
    z.add(
        "docProps/core.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title></dc:title><dc:creator>kishan tiwari</dc:creator><cp:lastModifiedBy>kishan tiwari</cp:lastModifiedBy></cp:coreProperties>"#,
    )?;
    z.add(
        "word/document.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/></w:sectPr></w:body></w:document>"#
        )
        .as_bytes(),
    )?;
    Ok(z.finish())
}

fn col_name(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s
}

/// Rows of cells on a page: each line, split where there is a wide gap.
fn table_rows(doc: &Document, page: u32) -> Vec<Vec<String>> {
    let glyphs = page_glyphs(doc, page).unwrap_or_default();
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    // Group into lines first, then cut each line at gaps wider than ~1.5 em.
    let mut rows = Vec::new();
    for line in group_lines(&refs) {
        let mut cells: Vec<String> = Vec::new();
        let mut members: Vec<&Glyph> = refs
            .iter()
            .copied()
            .filter(|g| {
                let c = ((g.bbox[0] + g.bbox[2]) / 2.0, (g.bbox[1] + g.bbox[3]) / 2.0);
                c.0 >= line.bbox[0] - 0.01 && c.0 <= line.bbox[2] + 0.01 && c.1 >= line.bbox[1] - 0.01 && c.1 <= line.bbox[3] + 0.01
            })
            .collect();
        members.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
        let visible = crate::text::word_gap(&members);
        let mut cur = String::new();
        let mut prev: Option<&Glyph> = None;
        let raised = crate::text::raised_digits(&members);
        for (g, raised) in members.into_iter().zip(raised) {
            if let Some(p) = prev {
                let gap = g.bbox[0] - p.bbox[2];
                if gap > g.size * 1.5 {
                    cells.push(std::mem::take(&mut cur));
                } else if g.starts_word(p, gap, visible) {
                    cur.push(' ');
                }
            }
            if raised { cur.push_str(&crate::text::as_raised(&g.text)) } else { cur.push_str(&g.text) }
            prev = Some(g);
        }
        cells.push(cur);
        rows.push(cells.into_iter().map(|c| c.trim().to_string()).collect());
    }
    rows
}

/// Text laid out as spreadsheet rows and columns, one worksheet per page.
pub fn to_xlsx(doc: &Document) -> Result<Vec<u8>> {
    let n = doc.get_pages().len() as u32;
    if n == 0 {
        return Err(GlyphbindError::InvalidArgument("Empty document".into()));
    }
    let sheets: Vec<(String, Vec<Vec<String>>)> = (1..=n).map(|p| (format!("Page {p}"), table_rows(doc, p))).collect();
    xlsx_from_sheets(&sheets)
}

/// An Excel workbook with one worksheet per (name, rows). Numbers become numeric cells.
pub fn xlsx_from_sheets(input: &[(String, Vec<Vec<String>>)]) -> Result<Vec<u8>> {
    if input.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Nothing to export".into()));
    }
    let mut z = Zip::new();
    let mut overrides = String::new();
    let mut sheets = String::new();
    let mut rels = String::new();
    for (i, (name, rows)) in input.iter().enumerate() {
        let p = i + 1;
        // Sheet names: at most 31 characters, without []:*?/\
        let name: String = name.chars().filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\')).take(31).collect();
        overrides.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{p}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
        sheets.push_str(&format!(r#"<sheet name="{}" sheetId="{p}" r:id="rId{p}"/>"#, xml(&name)));
        rels.push_str(&format!(r#"<Relationship Id="rId{p}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{p}.xml"/>"#));
        let mut data = String::new();
        for (r, row) in rows.iter().enumerate() {
            data.push_str(&format!(r#"<row r="{}">"#, r + 1));
            for (c, cell) in row.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                let at = format!("{}{}", col_name(c), r + 1);
                let numeric = cell.replace(',', "");
                if !numeric.is_empty() && numeric.parse::<f64>().is_ok_and(|v| v.is_finite()) && !numeric.starts_with('+') {
                    data.push_str(&format!(r#"<c r="{at}"><v>{numeric}</v></c>"#));
                } else {
                    data.push_str(&format!(r#"<c r="{at}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, xml(cell)));
                }
            }
            data.push_str("</row>");
        }
        z.add(
            &format!("xl/worksheets/sheet{p}.xml"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#)
            .as_bytes(),
        )?;
    }
    rels.push_str(r#"<Relationship Id="rIdS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#);
    z.add(
        "[Content_Types].xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{overrides}</Types>"#)
        .as_bytes(),
    )?;
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
    )?;
    z.add(
        "docProps/core.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title></dc:title><dc:creator>kishan tiwari</dc:creator><cp:lastModifiedBy>kishan tiwari</cp:lastModifiedBy></cp:coreProperties>"#,
    )?;
    z.add("xl/_rels/workbook.xml.rels", format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#).as_bytes())?;
    z.add(
        "xl/workbook.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{sheets}</sheets></workbook>"#)
        .as_bytes(),
    )?;
    z.add(
        "xl/styles.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#,
    )?;
    Ok(z.finish())
}


const P_NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;

const THEME: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Glyphbind"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2><a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2><a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4><a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6><a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="25400"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="38100"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#;

/// A PowerPoint file with one slide per page, each slide showing the page as a
/// picture (`pngs` = rendered pages, with their pixel sizes). Slide size follows
/// the first page.
pub fn to_pptx(pngs: &[(Vec<u8>, u32, u32)]) -> Result<Vec<u8>> {
    let (_, w0, h0) = pngs.first().ok_or_else(|| GlyphbindError::InvalidArgument("No pages".into()))?;
    // 10 inches wide; EMU = 914400 per inch.
    let cx: u64 = 9_144_000;
    let cy: u64 = cx * *h0 as u64 / (*w0).max(1) as u64;
    let mut z = Zip::new();
    let mut overrides = String::new();
    let mut slide_ids = String::new();
    let mut pres_rels = String::from(r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rIdT" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#);
    for (i, (png, w, h)) in pngs.iter().enumerate() {
        let k = i + 1;
        overrides.push_str(&format!(r#"<Override PartName="/ppt/slides/slide{k}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#));
        slide_ids.push_str(&format!(r#"<p:sldId id="{}" r:id="rId{}"/>"#, 255 + k, k + 1));
        pres_rels.push_str(&format!(r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{k}.xml"/>"#, k + 1));
        // Fit the page into the slide, centred.
        let s = (cx as f64 / *w as f64).min(cy as f64 / *h as f64);
        let (pw, ph) = ((*w as f64 * s) as u64, (*h as f64 * s) as u64);
        let (x, y) = ((cx - pw) / 2, (cy - ph) / 2);
        z.add(&format!("ppt/media/page{k}.png"), png)?;
        z.add(
            &format!("ppt/slides/_rels/slide{k}.xml.rels"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/page{k}.png"/></Relationships>"#)
            .as_bytes(),
        )?;
        z.add(
            &format!("ppt/slides/slide{k}.xml"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld {P_NS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr><p:pic><p:nvPicPr><p:cNvPr id="2" name="Page {k}" descr="Page {k}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{pw}" cy="{ph}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#)
            .as_bytes(),
        )?;
    }
    z.add(
        "[Content_Types].xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{overrides}</Types>"#)
        .as_bytes(),
    )?;
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
    )?;
    z.add(
        "docProps/core.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title></dc:title><dc:creator>kishan tiwari</dc:creator><cp:lastModifiedBy>kishan tiwari</cp:lastModifiedBy></cp:coreProperties>"#,
    )?;
    z.add(
        "ppt/presentation.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation {P_NS}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{slide_ids}</p:sldIdLst><p:sldSz cx="{cx}" cy="{cy}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#)
        .as_bytes(),
    )?;
    z.add("ppt/_rels/presentation.xml.rels", format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{pres_rels}</Relationships>"#).as_bytes())?;
    let empty_tree = r#"<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld>"#;
    z.add(
        "ppt/slideMasters/slideMaster1.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster {P_NS}>{empty_tree}<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#)
        .as_bytes(),
    )?;
    z.add(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
    )?;
    z.add(
        "ppt/slideLayouts/slideLayout1.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout {P_NS} type="blank">{empty_tree}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#)
        .as_bytes(),
    )?;
    z.add(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
    )?;
    z.add("ppt/theme/theme1.xml", THEME.as_bytes())?;
    Ok(z.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Object, Stream};

    fn table_doc() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let c = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 18 Tf 72 740 Td (Shocked chondrites) Tj ET BT /F1 10 Tf 72 700 Td (Sample) Tj 120 0 Td (Pressure) Tj ET BT /F1 10 Tf 72 686 Td (NWA 7031) Tj 120 0 Td (23.5) Tj ET".to_vec(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => c,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", cat);
        doc
    }

    /// Reads one entry back out of our ZIP (all entries are Deflate).
    fn unzip(zip: &[u8], name: &str) -> String {
        let pos = zip.windows(name.len()).position(|w| w == name.as_bytes()).expect("entry missing");
        let hdr = pos - 30;
        let csize = u32::from_le_bytes(zip[hdr + 18..hdr + 22].try_into().unwrap()) as usize;
        let data = &zip[pos + name.len()..pos + name.len() + csize];
        let mut out = String::new();
        std::io::Read::read_to_string(&mut flate2::read::DeflateDecoder::new(data), &mut out).unwrap();
        out
    }

    #[test]
    fn docx_has_heading_and_text() {
        let z = to_docx(&table_doc()).unwrap();
        assert_eq!(&z[..2], b"PK");
        let body = unzip(&z, "word/document.xml");
        assert!(body.contains(r#"<w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t xml:space="preserve">Shocked chondrites</w:t>"#), "{body}");
        assert!(body.contains("NWA 7031"));
        assert!(unzip(&z, "docProps/core.xml").contains("<dc:creator>kishan tiwari</dc:creator>"));
    }

    #[test]
    fn pages_join_into_one_text() {
        let text = |t: &str, k| Block::Text(t.into(), k);
        let long = "The melt veins hold ringwoodite and majorite, which shows that the pres-";
        let mut all = Vec::new();
        push_text(&mut all, "The role of water", Para::Heading1);
        push_text(&mut all, "in subduction zones", Para::Heading1);
        push_text(&mut all, long, Para::Normal);
        push_text(&mut all, "* Corresponding author", Para::Normal);
        add_page(&mut all, vec![Block::Table(vec![]), text("Table 2 Olivine", Para::Normal), text("sure was high.", Para::Normal)]);
        add_page(&mut all, vec![text("where P is the pressure", Para::Normal)]);
        let got: Vec<String> = all.iter().map(|b| if let Block::Text(t, _) = b { t.clone() } else { "-".into() }).collect();
        let whole = long.replace("pres-", "pressure was high.");
        assert_eq!(got, ["The role of water in subduction zones", &whole, "* Corresponding author", "-", "Table 2 Olivine", "where P is the pressure"]);

        assert!(!goes_on("Copyright 2002 by the American Geophysical Union, all rights reserved. 0094-8276/02/2002GL015627", "loading is a tool"));

        let mut print = Vec::new();
        for t in ["• and are expressed as", "Fig. 5. The system at 16.5 GPa", "Several studies followed the first one, and all of them agree with it."] {
            push_text(&mut print, t, Para::Heading1);
        }
        assert!(print.iter().all(|b| matches!(b, Block::Text(_, Para::Normal))));

        let line = |text: &str, y: f64| TextLine { text: text.into(), bbox: [50.0, y, 90.0, y + 10.0], size: 10.0 };
        let paper = ["1 Department of Geology", "1. Introduction", "2. Methods", "2.1. Samples and starting materials", "3 GPa was reached", "2.2. Raman spectroscopy", "4 Wang J", "3. Results", "1 Olivine"];
        let mut found: Vec<String> = numbered_heads(&[(1, paper.iter().map(|t| line(t, 0.0)).collect())]).into_iter().map(|h| h.1).collect();
        found.sort();
        assert_eq!(found, ["1. Introduction", "2. Methods", "2.1. Samples and starting materials", "2.2. Raman spectroscopy", "3. Results"]);
        let runs_in = ["1. Introduction", "2. Results", "2.1. Matrix. The matrix is fine", "2.2. Melt vs. Solid"].map(|t| line(t, 0.0)).to_vec();
        assert!(numbered_heads(&[(1, runs_in)]).iter().all(|h| !h.1.contains("Matrix")));
        let wide = |text: &str, y: f64| TextLine { bbox: [50.0, y, 300.0, y + 10.0], ..line(text, y) };
        let list = vec![line("1. Introduction", 100.0), line("2. Results", 80.0), wide("3. The diagrams work well for", 60.0), wide("many of the younger and also Proterozoic", 48.0), wide("ophiolites, as shown above", 36.0)];
        assert!(!numbered_heads(&[(1, list)]).contains(&(1, "3. The diagrams work well for".to_string())));
        assert!(is_section("Discussion") && !is_section("discussion."));

        let numbers = page_numbers(&[(1, vec![line("320", 800.0), line("7", 40.0)]), (2, vec![line("321", 800.0), line("40", 40.0)])]);
        assert_eq!(numbers.len(), 2);
        assert!(numbers.contains(&(1, "320".into())) && numbers.contains(&(2, "321".into())));
    }

    #[test]
    fn docx_keeps_tables_and_figures() {
        let mut doc = table_doc();
        let mut text = String::from("BT /F1 10 Tf 72 740 Td (The table lists the composition of the olivine grains measured here.) Tj ET ");
        for (r, row) in [["Oxide", "Core", "Rim"], ["SiO2", "38.2", "39.1"], ["FeO", "21.7", "18.3"], ["MgO", "39.9", "42.5"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                text.push_str(&format!("BT /F1 10 Tf {} {} Td ({cell}) Tj ET ", 72 + c * 90, 700 - r * 14));
            }
        }
        text.push_str("BT /F1 10 Tf 72 620 Td (Discussion) Tj ET BT /F1 10 Tf 72 300 Td (Fig. 1. A grain of olivine beside the melt vein.) Tj ET");
        let id = doc.get_pages()[&1];
        doc.change_page_content(id, text.into_bytes()).unwrap();
        let mut png = Vec::new();
        image::RgbImage::from_pixel(4, 4, image::Rgb([9, 90, 9])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        crate::media::add_image(&mut doc, 1, (0.2, 0.3), (0.6, 0.6), &png).unwrap();
        let z = to_docx(&doc).unwrap();
        let body = unzip(&z, "word/document.xml");
        let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s} missing: {body}"));
        assert!(at("The table lists") < at("<w:tbl>") && at("</w:tbl>") < at("Discussion") && at("Discussion") < at("<w:drawing>") && at("<w:drawing>") < at("Fig. 1. A grain"));
        assert!(body.contains(r#"<w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t xml:space="preserve">Discussion"#));
        assert_eq!((body.matches("<w:tr>").count(), body.matches("<w:tc>").count(), body.matches("38.2").count()), (4, 12, 1));
        assert!(unzip(&z, "word/_rels/document.xml.rels").contains("media/image1.png"));
    }

    #[test]
    fn pptx_has_one_picture_slide_per_page() {
        let snap = crate::render::RenderSnapshot::from_document(&table_doc()).unwrap();
        let img = snap.render_page(1, 1.0).unwrap();
        let page = (img.to_png().unwrap(), img.width, img.height);
        let z = to_pptx(&[page.clone(), page]).unwrap();
        assert!(unzip(&z, "ppt/slides/slide2.xml").contains(r#"r:embed="rId2""#));
        assert!(unzip(&z, "ppt/presentation.xml").contains(r#"<p:sldSz cx="9144000" cy="11833411"/>"#), "{}", unzip(&z, "ppt/presentation.xml"));
    }

    #[test]
    fn xlsx_splits_columns_and_numbers() {
        let z = to_xlsx(&table_doc()).unwrap();
        let sheet = unzip(&z, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(r#"<c r="A3" t="inlineStr"><is><t xml:space="preserve">NWA 7031</t>"#), "{sheet}");
        assert!(sheet.contains(r#"<c r="B3"><v>23.5</v></c>"#), "{sheet}");
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(27), "AB");
    }
}
