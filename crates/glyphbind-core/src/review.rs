//! Review helpers: comment summaries as Markdown, comments as XFDF (Acrobat, PDF-XChange),
//! tables as Markdown and LaTeX (booktabs), a redaction audit report, signatures from a
//! photo, and histogram counts.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Document, Object};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref};

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#13;", "\n").replace("&#xD;", "\n").replace("&#10;", "\n").replace("&amp;", "&")
}

/// One comment with what it marks: (page, subtype, author, date, colour #RRGGBB, text it
/// covers, comment text, rect, quads, ink strokes, line ends).
#[derive(Debug, Clone, Default)]
pub struct Comment {
    pub page: u32,
    pub subtype: String,
    pub author: String,
    pub date: String,
    pub colour: String,
    pub marked_text: String,
    pub contents: String,
    pub rect: [f64; 4],
    pub quads: Vec<f64>,
    pub ink: Vec<Vec<(f64, f64)>>,
    pub line: Option<[f64; 4]>,
    pub vertices: Vec<f64>,
    pub reply: bool,
}

fn nums(doc: &Document, o: Option<&Object>) -> Vec<f64> {
    match o.map(|o| deref(doc, o)) {
        Some(Object::Array(a)) => a.iter().filter_map(|v| v.as_float().ok().map(f64::from).or_else(|| v.as_i64().ok().map(|i| i as f64))).collect(),
        _ => vec![],
    }
}

/// The comments as lines of page, author, words marked and comment, parted by tabs: read by the
/// Word add-in (packaging/office), which puts each on the same words.
pub fn comments_tsv(doc: &Document) -> String {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    comments(doc).iter().filter(|c| !(c.contents.trim().is_empty() && c.marked_text.trim().is_empty())).map(|c| format!("{}\t{}\t{}\t{}\n", c.page, flat(&c.author), flat(&c.marked_text), flat(&c.contents))).collect()
}

/// The words under a highlight, underline or strike-out (its /QuadPoints).
pub fn marked_text(glyphs: &[crate::text::Glyph], quads: &[f64]) -> String {
    quads
        .as_chunks::<8>().0.iter()
        .map(|q| {
            let xs = [q[0], q[2], q[4], q[6]];
            let ys = [q[1], q[3], q[5], q[7]];
            let b = [xs.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max), ys.iter().cloned().fold(f64::MIN, f64::max)];
            crate::text::text_in_rect(glyphs, b).into_iter().map(|l| l.text).collect::<Vec<_>>().join(" ")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn comments(doc: &Document) -> Vec<Comment> {
    let mut out = Vec::new();
    for (page, pid) in doc.get_pages() {
        let Ok(Object::Array(list)) = doc.get_dictionary(pid).and_then(|d| d.get(b"Annots")).map(|o| deref(doc, o).clone()) else { continue };
        let glyphs = crate::text::page_glyphs(doc, page).unwrap_or_default();
        for a in list {
            let Ok(d) = deref(doc, &a).as_dict() else { continue };
            let sub = d.get(b"Subtype").and_then(Object::as_name).map(|s| String::from_utf8_lossy(s).into_owned()).unwrap_or_default();
            if matches!(sub.as_str(), "Link" | "Widget" | "Popup" | "") {
                continue;
            }
            let s = |k: &[u8]| d.get(k).ok().and_then(|v| v.as_str().ok()).map(decode_text_string).unwrap_or_default();
            let c = nums(doc, d.get(b"C").ok());
            let colour = if c.len() == 3 { format!("#{:02X}{:02X}{:02X}", (c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8) } else { String::new() };
            let r = nums(doc, d.get(b"Rect").ok());
            let rect = if r.len() == 4 { [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])] } else { [0.0; 4] };
            let quads = nums(doc, d.get(b"QuadPoints").ok());
            let marked_text = marked_text(&glyphs, &quads);
            let ink = match d.get(b"InkList").map(|o| deref(doc, o)) {
                Ok(Object::Array(s)) => s.iter().map(|st| nums(doc, Some(st)).as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect()).collect(),
                _ => vec![],
            };
            let l = nums(doc, d.get(b"L").ok());
            out.push(Comment {
                page,
                subtype: sub,
                author: s(b"T"),
                date: s(b"M"),
                colour,
                marked_text,
                contents: s(b"Contents"),
                rect,
                quads,
                ink,
                line: (l.len() == 4).then(|| [l[0], l[1], l[2], l[3]]),
                vertices: nums(doc, d.get(b"Vertices").ok()),
                reply: d.has(b"IRT"),
            });
        }
    }
    out
}

/// How a Markdown summary is grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    Page,
    Author,
    Colour,
}

/// The comments as Markdown: quoted highlighted text, then the note, grouped as asked.
pub fn comments_markdown(doc: &Document, title: &str, by: GroupBy) -> String {
    comments_markdown_linked(doc, title, by, None)
}

/// A `glyphbind://open?file=…&page=…` link: clicked in Obsidian, a Markdown viewer or a
/// browser, it opens the file in Glyphbind at that page.
pub fn deep_link(file: &std::path::Path, page: u32) -> String {
    let path = file.to_string_lossy();
    let enc: String = path
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    format!("glyphbind://open?file={enc}&page={page}")
}

/// The file and page of a [`deep_link`] (also `glyphbind:open?…`, as some programs pass it).
pub fn parse_deep_link(url: &str) -> Option<(std::path::PathBuf, Option<u32>)> {
    let rest = url.strip_prefix("glyphbind:")?.trim_start_matches('/');
    let query = rest.strip_prefix("open")?.trim_start_matches('/').strip_prefix('?')?;
    let decode = |s: &str| -> Option<String> {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'%' if i + 2 < b.len() => {
                    out.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).ok()?, 16).ok()?);
                    i += 3;
                }
                b'%' => return None,
                b'+' => {
                    out.push(b' ');
                    i += 1;
                }
                c => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        String::from_utf8(out).ok()
    };
    let (mut file, mut page) = (None, None);
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("file", v)) => file = decode(v),
            Some(("page", v)) => page = v.parse().ok().filter(|p| *p >= 1),
            _ => {}
        }
    }
    let file = file.filter(|f| !f.is_empty())?;
    Some((std::path::PathBuf::from(file), page))
}

/// [`comments_markdown`] with, when `file` is given, a link on every comment that opens the
/// PDF at its page (for Obsidian and other note programs).
pub fn comments_markdown_linked(doc: &Document, title: &str, by: GroupBy, file: Option<&std::path::Path>) -> String {
    let mut list = comments(doc);
    let key = |c: &Comment| match by {
        GroupBy::Page => format!("Page {}", c.page),
        GroupBy::Author => if c.author.is_empty() { "Unknown author".to_string() } else { c.author.clone() },
        GroupBy::Colour => if c.colour.is_empty() { "No colour".to_string() } else { c.colour.clone() },
    };
    list.sort_by(|a, b| key(a).cmp(&key(b)).then(a.page.cmp(&b.page)));
    if by == GroupBy::Page {
        list.sort_by_key(|c| c.page);
    }
    let mut md = format!("# Comments: {title}\n\n{} comment(s)\n", list.len());
    if let Some(f) = file {
        md.push_str(&format!("\nSource: [{}]({})\n", title.replace(['[', ']'], ""), deep_link(f, 1)));
    }
    let mut last = String::new();
    for c in &list {
        let k = key(c);
        if k != last {
            md.push_str(&format!("\n## {k}\n\n"));
            last = k;
        }
        let what = match c.subtype.as_str() {
            "Highlight" => "Highlight",
            "Underline" => "Underline",
            "StrikeOut" => "Strike-out",
            "Text" => "Note",
            "FreeText" => "Text box",
            other => other,
        };
        let mut meta = vec![what.to_string()];
        if by != GroupBy::Page {
            meta.push(format!("p. {}", c.page));
        }
        if by != GroupBy::Author && !c.author.is_empty() {
            meta.push(c.author.clone());
        }
        md.push_str(&format!("- **{}**{}", meta.join(" · "), if c.reply { " (reply)" } else { "" }));
        if let Some(f) = file {
            md.push_str(&format!(" [↗ p. {}]({})", c.page, deep_link(f, c.page)));
        }
        if !c.marked_text.trim().is_empty() {
            md.push_str(&format!("\n  > {}", c.marked_text.trim()));
        }
        if !c.contents.trim().is_empty() {
            md.push_str(&format!("\n  {}", c.contents.trim().replace('\n', "\n  ")));
        }
        md.push('\n');
    }
    md
}

fn colour_attr(c: &Comment) -> String {
    if c.colour.is_empty() { String::new() } else { format!(" color=\"{}\"", c.colour) }
}

fn join(v: &[f64]) -> String {
    v.iter().map(|x| format!("{x:.2}")).collect::<Vec<_>>().join(",")
}

/// The comments as XFDF (what Acrobat's and PDF-XChange's Export Comments write).
pub fn export_comments_xfdf(doc: &Document, pdf_name: &str) -> String {
    let mut x = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\">\n<f href=\"{}\"/>\n<annots>\n", xml_escape(pdf_name));
    for c in comments(doc) {
        let tag = match c.subtype.as_str() {
            "Highlight" => "highlight",
            "Underline" => "underline",
            "StrikeOut" => "strikeout",
            "Squiggly" => "squiggly",
            "Text" => "text",
            "Square" => "square",
            "Circle" => "circle",
            "FreeText" => "freetext",
            "Ink" => "ink",
            "Line" => "line",
            "Polygon" => "polygon",
            "PolyLine" => "polyline",
            _ => continue,
        };
        let mut attrs = format!(" page=\"{}\" rect=\"{}\"{} title=\"{}\" date=\"{}\"", c.page - 1, join(&c.rect), colour_attr(&c), xml_escape(&c.author), xml_escape(&c.date));
        if !c.quads.is_empty() {
            attrs.push_str(&format!(" coords=\"{}\"", join(&c.quads)));
        }
        if let Some(l) = c.line {
            attrs.push_str(&format!(" start=\"{:.2},{:.2}\" end=\"{:.2},{:.2}\"", l[0], l[1], l[2], l[3]));
        }
        let mut body = String::new();
        if !c.contents.is_empty() {
            body.push_str(&format!("<contents>{}</contents>", xml_escape(&c.contents)));
        }
        if !c.ink.is_empty() {
            body.push_str("<inklist>");
            for s in &c.ink {
                body.push_str(&format!("<gesture>{}</gesture>", s.iter().map(|p| format!("{:.2},{:.2}", p.0, p.1)).collect::<Vec<_>>().join(";")));
            }
            body.push_str("</inklist>");
        }
        if !c.vertices.is_empty() {
            body.push_str(&format!("<vertices>{}</vertices>", join(&c.vertices).replace(',', ";").replacen(';', ",", 0)));
        }
        x.push_str(&format!("<{tag}{attrs}>{body}</{tag}>\n"));
    }
    x.push_str("</annots>\n</xfdf>\n");
    x
}

fn colour_of(hex: &str) -> [f32; 3] {
    let h = hex.trim().trim_start_matches('#');
    match u32::from_str_radix(h, 16) {
        Ok(v) if h.len() == 6 => [((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0],
        _ => [1.0, 0.9, 0.0],
    }
}

/// Imports comments from XFDF (highlights, underlines, strike-outs, notes, text boxes,
/// rectangles, ellipses, lines and ink), drawn with Glyphbind's own appearances. Comments
/// already present (same kind, page and text) are skipped. Returns (added, not understood).
pub fn import_comments_xfdf(doc: &mut Document, xfdf: &str) -> Result<(usize, usize)> {
    use crate::annotations as ann;
    if !xfdf.contains("<xfdf") {
        return Err(bad("Not an XFDF file"));
    }
    let el = regex::Regex::new(r"(?s)<(highlight|underline|strikeout|squiggly|text|square|circle|freetext|ink|line|polygon|polyline|caret|stamp|fileattachment|sound)\b([^>]*?)(?:/>|>(.*?)</(?:highlight|underline|strikeout|squiggly|text|square|circle|freetext|ink|line|polygon|polyline|caret|stamp|fileattachment|sound)>)").unwrap();
    let attr_re = regex::Regex::new(r#"([\w:-]+)\s*=\s*"([^"]*)""#).unwrap();
    let contents_re = regex::Regex::new(r"(?s)<contents>(.*?)</contents>").unwrap();
    let rich_re = regex::Regex::new(r"(?s)<contents-richtext>(.*?)</contents-richtext>").unwrap();
    let tag_re = regex::Regex::new(r"(?s)<[^>]+>").unwrap();
    let gesture_re = regex::Regex::new(r"(?s)<gesture>(.*?)</gesture>").unwrap();
    let existing: Vec<(u32, String, String)> = comments(doc).into_iter().map(|c| (c.page, c.subtype.to_lowercase(), c.contents)).collect();
    let (mut added, mut skipped) = (0, 0);
    let total = doc.get_pages().len() as u32;
    for m in el.captures_iter(xfdf) {
        let kind = m[1].to_string();
        let attrs: std::collections::HashMap<String, String> = attr_re.captures_iter(&m[2]).map(|a| (a[1].to_string(), xml_unescape(&a[2]))).collect();
        let body = m.get(3).map(|b| b.as_str()).unwrap_or("");
        let text = contents_re.captures(body).map(|c| xml_unescape(&c[1])).or_else(|| rich_re.captures(body).map(|c| xml_unescape(&tag_re.replace_all(&c[1], "")))).unwrap_or_default();
        let page = attrs.get("page").and_then(|p| p.parse::<u32>().ok()).map(|p| p + 1).unwrap_or(1);
        if page > total || attrs.contains_key("inreplyto") {
            skipped += 1;
            continue;
        }
        let kind_pdf = kind.as_str();
        if existing.iter().any(|(p, k, c)| *p == page && k == kind_pdf && *c == text) {
            continue;
        }
        let colour = colour_of(attrs.get("color").map(String::as_str).unwrap_or(""));
        let author = attrs.get("title").cloned().unwrap_or_default();
        let list = |k: &str| -> Vec<f64> { attrs.get(k).map(|v| v.split([',', ';', ' ']).filter_map(|n| n.trim().parse().ok()).collect()).unwrap_or_default() };
        let rect = list("rect");
        let frac = |doc: &Document, x: f64, y: f64| crate::stamp::page_user_to_frac(doc, page, x, y).unwrap_or((0.0, 0.0));
        let r = match kind.as_str() {
            "highlight" | "underline" | "strikeout" | "squiggly" => {
                let q = list("coords");
                let boxes: Vec<[f64; 4]> = if q.len() >= 8 {
                    q.as_chunks::<8>().0.iter().map(|q| [q[0].min(q[4]).min(q[2]), q[1].min(q[5]).min(q[3]), q[2].max(q[0]).max(q[6]), q[1].max(q[3]).max(q[5])]).collect()
                } else if rect.len() == 4 {
                    vec![[rect[0], rect[1], rect[2], rect[3]]]
                } else {
                    vec![]
                };
                let k = match kind.as_str() {
                    "underline" | "squiggly" => ann::TextMarkup::Underline,
                    "strikeout" => ann::TextMarkup::StrikeOut,
                    _ => ann::TextMarkup::Highlight,
                };
                ann::add_text_markup(doc, page, &boxes, k, colour, &text, &author)
            }
            "text" if rect.len() == 4 => {
                let (fx, fy) = frac(doc, rect[0], rect[3]);
                ann::add_note(doc, page, fx, fy, &text, &author)
            }
            "freetext" if rect.len() == 4 => {
                let (fx, fy) = frac(doc, rect[0], rect[3]);
                ann::add_free_text(doc, page, fx, fy, &text, 11.0, [0.0, 0.0, 0.0], &author)
            }
            "square" | "circle" if rect.len() == 4 => {
                let (a, b) = (frac(doc, rect[0], rect[3]), frac(doc, rect[2], rect[1]));
                if kind == "square" {
                    ann::add_markup(doc, page, a, b, ann::Markup::Rectangle, colour, &text, &author)
                } else {
                    ann::add_shape(doc, page, a, b, ann::Shape::Ellipse, colour, 1.5, &text, &author)
                }
            }
            "line" => {
                let (s, e) = (list("start"), list("end"));
                if s.len() == 2 && e.len() == 2 {
                    ann::add_shape(doc, page, frac(doc, s[0], s[1]), frac(doc, e[0], e[1]), ann::Shape::Line, colour, 1.5, &text, &author)
                } else {
                    Err(bad("line without ends"))
                }
            }
            "ink" => {
                let strokes: Vec<Vec<(f64, f64)>> = gesture_re
                    .captures_iter(body)
                    .map(|g| g[1].split(';').filter_map(|p| p.split_once(',')).filter_map(|(x, y)| Some(frac(doc, x.trim().parse().ok()?, y.trim().parse().ok()?))).collect())
                    .collect();
                ann::add_ink(doc, page, &strokes, colour, 1.5, &text, &author)
            }
            _ => Err(bad("not understood")),
        };
        match r {
            Ok(()) => added += 1,
            Err(_) => skipped += 1,
        }
    }
    Ok((added, skipped))
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// A table as a Markdown pipe table (first row as the header).
pub fn table_markdown(t: &[Vec<String>]) -> String {
    let cols = t.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return String::new();
    }
    let row = |r: &Vec<String>| format!("| {} |", (0..cols).map(|i| md_cell(r.get(i).map(String::as_str).unwrap_or(""))).collect::<Vec<_>>().join(" | "));
    let mut out = vec![row(&t[0]), format!("|{}|", vec!["---"; cols].join("|"))];
    out.extend(t[1..].iter().map(row));
    out.join("\n") + "\n"
}

fn tex_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\textbackslash{}"),
            '&' | '%' | '$' | '#' | '_' | '{' | '}' => {
                o.push('\\');
                o.push(c);
            }
            '~' => o.push_str("\\textasciitilde{}"),
            '^' => o.push_str("\\textasciicircum{}"),
            '±' => o.push_str("$\\pm$"),
            '°' => o.push_str("$^\\circ$"),
            'µ' | 'μ' => o.push_str("$\\mu$"),
            c => o.push(c),
        }
    }
    o
}

/// A table as LaTeX with booktabs rules (\toprule, \midrule, \bottomrule). Columns that
/// are all numbers are right-aligned.
pub fn table_latex(t: &[Vec<String>]) -> String {
    let cols = t.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return String::new();
    }
    let numeric = |i: usize| t[1..].iter().all(|r| r.get(i).is_none_or(|c| c.trim().is_empty() || c.trim().trim_start_matches(['-', '+', '−']).replace([',', '.', '±', ' '], "").chars().all(|ch| ch.is_ascii_digit())));
    let spec: String = (0..cols).map(|i| if t.len() > 1 && numeric(i) { 'r' } else { 'l' }).collect();
    let row = |r: &Vec<String>| format!("{} \\\\", (0..cols).map(|i| tex_escape(r.get(i).map(String::as_str).unwrap_or("").trim())).collect::<Vec<_>>().join(" & "));
    let mut out = format!("% \\usepackage{{booktabs}}\n\\begin{{tabular}}{{{spec}}}\n\\toprule\n{}\n\\midrule\n", row(&t[0]));
    for r in &t[1..] {
        out.push_str(&row(r));
        out.push('\n');
    }
    out.push_str("\\bottomrule\n\\end{tabular}\n");
    out
}

/// One applied redaction for the audit report: page, areas removed, label, reason.
#[derive(Debug, Clone, Default)]
pub struct RedactionEntry {
    pub page: u32,
    pub areas: usize,
    pub label: String,
}

/// A one-page Redaction Audit Report: document, time, who, and every redacted page with its
/// count and exemption label.
pub fn redaction_report(document: &str, by: &str, when: &str, entries: &[RedactionEntry]) -> Result<Document> {
    let total: usize = entries.iter().map(|e| e.areas).sum();
    let mut lines = vec![
        "REDACTION AUDIT REPORT".to_string(),
        String::new(),
        format!("Document:  {document}"),
        format!("Redacted:  {when}"),
        format!("By:        {by}"),
        format!("Total:     {total} area(s) on {} page(s)", entries.len()),
        String::new(),
        "Page   Areas   Exemption / label".to_string(),
    ];
    let mut sorted = entries.to_vec();
    sorted.sort_by_key(|e| e.page);
    for e in &sorted {
        lines.push(format!("{:<6} {:<7} {}", e.page, e.areas, if e.label.is_empty() { "-" } else { &e.label }));
    }
    lines.push(String::new());
    lines.push("The redacted content was removed from the file (text, images and vector graphics under each area), not just covered.".into());
    crate::stamp::text_to_pdf(&lines.join("\n"))
}

/// A signature or initials photographed on paper: the paper made transparent and the ink
/// kept, cropped to the ink, as a PNG with transparency.
pub fn signature_from_photo(bytes: &[u8]) -> Result<Vec<u8>> {
    let img = image::load_from_memory(bytes).map_err(|e| bad(format!("Not a picture: {e}")))?.to_rgb8();
    let (w, h) = img.dimensions();
    let gray: Vec<u8> = img.pixels().map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect();
    // Paper brightness varies across a photo: compare each pixel with its neighbourhood.
    let cell = (w.max(h) / 16).max(8);
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut bg = vec![0u8; (gw * gh) as usize];
    for gy in 0..gh {
        for gx in 0..gw {
            let mut v: Vec<u8> = Vec::new();
            for y in (gy * cell..((gy + 1) * cell).min(h)).step_by(2) {
                for x in (gx * cell..((gx + 1) * cell).min(w)).step_by(2) {
                    v.push(gray[(y * w + x) as usize]);
                }
            }
            v.sort_unstable();
            bg[(gy * gw + gx) as usize] = v[v.len() * 3 / 4];
        }
    }
    let mut out = image::RgbaImage::new(w, h);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            let paper = bg[((y / cell) * gw + x / cell) as usize] as f32;
            let g = gray[(y * w + x) as usize] as f32;
            // Darker than the paper by more than 18 % = ink; fade in between.
            let a = (((paper - g) / paper.max(1.0) - 0.18) / 0.17).clamp(0.0, 1.0);
            if a > 0.0 {
                let p = img.get_pixel(x, y);
                out.put_pixel(x, y, image::Rgba([p[0] / 2, p[1] / 2, p[2] / 2, (a * 255.0) as u8]));
                if a > 0.5 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return Err(bad("No ink found in the photo"));
    }
    let pad = 4;
    let (cx, cy) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
    let cropped = image::imageops::crop_imm(&out, cx, cy, (x1 + pad).min(w - 1) - cx, (y1 + pad).min(h - 1) - cy).to_image();
    let mut png = Vec::new();
    cropped.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| bad(e.to_string()))?;
    Ok(png)
}

/// Counts of `values` in `bins` equal-width bins between their min and max: (lower edges,
/// counts, bin width).
pub fn histogram(values: &[f64], bins: usize) -> (Vec<f64>, Vec<usize>, f64) {
    if values.is_empty() || bins == 0 {
        return (vec![], vec![], 0.0);
    }
    let (lo, hi) = values.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let width = ((hi - lo) / bins as f64).max(f64::EPSILON);
    let mut counts = vec![0usize; bins];
    for v in values {
        counts[(((v - lo) / width) as usize).min(bins - 1)] += 1;
    }
    ((0..bins).map(|i| lo + i as f64 * width).collect(), counts, width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_as_markdown_and_latex() {
        let t = vec![vec!["Phase".to_string(), "P (GPa)".into()], vec!["Ringwoodite".into(), "18.5".into()], vec!["Wadsleyite_β".into(), "14".into()]];
        assert_eq!(table_markdown(&t), "| Phase | P (GPa) |\n|---|---|\n| Ringwoodite | 18.5 |\n| Wadsleyite_β | 14 |\n");
        let l = table_latex(&t);
        assert!(l.contains("\\begin{tabular}{lr}") && l.contains("\\toprule") && l.contains("Wadsleyite\\_β & 14 \\\\"), "{l}");
    }

    #[test]
    fn comments_round_trip_through_xfdf_and_markdown() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.2, "Ringwoodite lamellae", &crate::stamp::TextStyle { size: 14.0, ..Default::default() }).unwrap();
        let glyphs = crate::text::page_glyphs(&doc, 1).unwrap();
        let lines: Vec<[f64; 4]> = crate::text::text_in_rect(&glyphs, [0.0, 0.0, 300.0, 300.0]).into_iter().map(|l| l.bbox).collect();
        crate::annotations::add_text_markup(&mut doc, 1, &lines, crate::annotations::TextMarkup::Highlight, [1.0, 1.0, 0.0], "check pressure", "Reviewer").unwrap();
        crate::annotations::add_note(&mut doc, 1, 0.5, 0.6, "Cite Ohtani 2004", "Reviewer").unwrap();
        crate::annotations::add_ink(&mut doc, 1, &[vec![(0.1, 0.8), (0.3, 0.85)]], [0.0, 0.0, 1.0], 1.0, "", "Reviewer").unwrap();
        let md = comments_markdown(&doc, "paper", GroupBy::Page);
        assert!(md.contains("## Page 1") && md.contains("> Ringwoodite lamellae") && md.contains("check pressure") && md.contains("Cite Ohtani 2004"), "{md}");
        assert!(comments_markdown(&doc, "paper", GroupBy::Colour).contains("## #FFFF00"));
        let x = export_comments_xfdf(&doc, "paper.pdf");
        assert!(x.contains("<highlight page=\"0\"") && x.contains("<gesture>"));
        let mut clean = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_at(&mut clean, 1, 0.1, 0.2, "Ringwoodite lamellae", &crate::stamp::TextStyle { size: 14.0, ..Default::default() }).unwrap();
        assert_eq!(import_comments_xfdf(&mut clean, &x).unwrap(), (3, 0));
        let back = comments(&clean);
        assert!(back.iter().any(|c| c.subtype == "Highlight" && c.marked_text.contains("Ringwoodite") && c.contents == "check pressure"));
        assert_eq!(import_comments_xfdf(&mut clean, &x).unwrap().0, 0, "no duplicates");
        assert!(import_comments_xfdf(&mut clean, "<html/>").is_err());
    }

    #[test]
    fn report_signature_photo_and_histogram() {
        let r = redaction_report("case.pdf", "Kishan Tiwari", "2026-11-30 14:00", &[RedactionEntry { page: 3, areas: 2, label: "FOIA (b)(6)".into() }]).unwrap();
        let t = crate::text::page_text(&r, 1);
        assert!(t.contains("REDACTION AUDIT REPORT") && t.contains("FOIA (b)(6)"), "{t}");
        // A gray "paper" photo with a dark stroke.
        let mut img = image::RgbImage::from_pixel(200, 100, image::Rgb([200, 195, 190]));
        for x in 40..160 {
            for y in 48..54 {
                img.put_pixel(x, y, image::Rgb([30, 30, 60]));
            }
        }
        let mut jpg = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Png).unwrap();
        let png = image::load_from_memory(&signature_from_photo(&jpg).unwrap()).unwrap().to_rgba8();
        assert!(png.width() < 140 && png.height() < 20, "cropped to the ink: {}x{}", png.width(), png.height());
        assert!(png.get_pixel(1, 1)[3] < 30, "paper is transparent");
        assert!(png.get_pixel(png.width() / 2, png.height() / 2)[3] > 200, "ink is kept");
        assert!(signature_from_photo(&{
            let mut b = Vec::new();
            image::RgbImage::from_pixel(50, 50, image::Rgb([220, 220, 220])).write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
            b
        }).is_err());
        let (edges, counts, w) = histogram(&[1.0, 2.0, 2.5, 9.0], 4);
        assert_eq!((edges[0], counts.iter().sum::<usize>(), w), (1.0, 4, 2.0));
    }
}

#[cfg(test)]
mod deep_link_tests {
    use super::*;

    #[test]
    fn links_round_trip_and_go_on_every_comment() {
        for p in [r"D:\Papers\Ringwoodite paper (v2) & notes.pdf", "/home/k/Papers/ñandú#1.pdf"] {
            let link = deep_link(std::path::Path::new(p), 14);
            assert!(link.starts_with("glyphbind://open?file=") && !link.contains(' ') && !link.contains('#'), "{link}");
            assert_eq!(parse_deep_link(&link), Some((std::path::PathBuf::from(p), Some(14))));
        }
        assert_eq!(parse_deep_link("glyphbind:open?file=a.pdf"), Some((std::path::PathBuf::from("a.pdf"), None)));
        assert_eq!(parse_deep_link("glyphbind://open?file=%ZZ&page=2"), None);
        assert_eq!(parse_deep_link("glyphbind://open?file=a.pdf&page=0"), Some((std::path::PathBuf::from("a.pdf"), None)));
        assert_eq!(parse_deep_link("https://example.com"), None);
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::pages::insert_blank_page(&mut doc, 1, 300.0, 300.0).unwrap();
        crate::annotations::add_note(&mut doc, 2, 0.5, 0.5, "Check the Raman shift", "K").unwrap();
        let md = comments_markdown_linked(&doc, "Paper", GroupBy::Page, Some(std::path::Path::new("/p/paper.pdf")));
        assert!(md.contains("Source: [Paper](glyphbind://open?file=%2Fp%2Fpaper.pdf&page=1)"), "{md}");
        assert!(md.contains("[↗ p. 2](glyphbind://open?file=%2Fp%2Fpaper.pdf&page=2)"), "{md}");
        assert!(!comments_markdown(&doc, "Paper", GroupBy::Page).contains("glyphbind://"));
    }
}
