//! Comparing documents and converting their text to HTML and Word-readable RTF.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use crate::office::{Block, Flow, Para, Prose};
use crate::tables::Table;
use lopdf::Document;

/// A change in the text: the words taken out and those put in, and a few that stand before and
/// after them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Change {
    /// Where it stood in the older document.
    pub old_page: u32,
    pub before: String,
    pub removed: String,
    pub added: String,
    pub after: String,
}

#[derive(Debug, Clone)]
pub struct PageDiff {
    /// Of the newer document.
    pub page: u32,
    pub changes: Vec<Change>,
}

struct Word {
    text: String,
    page: u32,
    /// Parted at the end of a line, so nobody knows whether its hyphen is its own.
    broken: bool,
}

/// The words of a document in reading order, without what changes by itself when a line or a page
/// comes in: page numbers, line numbers and running heads. Those heads come second, each once.
fn words_of(doc: &Document) -> (Vec<Word>, Vec<String>) {
    let pages: Vec<(u32, Vec<crate::text::TextLine>)> = crate::text::by_page(1..=doc.get_pages().len() as u32, |p| {
        let mut lines = crate::text::reading_lines(&crate::text::page_glyphs(doc, p).unwrap_or_default());
        crate::peerreview::drop_line_numbers(doc, p, &mut lines);
        (p, lines)
    });
    let (tops, feet, numbers) = (crate::figures::running_heads(&pages), crate::figures::running_feet(&pages), crate::office::page_numbers(&pages));
    let (mut words, mut heads): (Vec<Word>, Vec<String>) = Default::default();
    for (p, lines) in &pages {
        let plain = if lines.is_empty() { crate::text::page_text(doc, *p) } else { String::new() };
        let text = lines.iter().filter(|l| !numbers.contains(&(*p, l.text.clone()))).filter_map(|l| {
            let head = tops.get(p).is_some_and(|y| l.bbox[1] >= y - 1.0) || feet.get(p).is_some_and(|y| l.bbox[3] <= y + 1.0);
            if head {
                let t = l.text.replace(|c: char| c.is_ascii_digit(), "").split_whitespace().collect::<Vec<_>>().join(" ");
                if !heads.contains(&t) {
                    heads.push(t);
                }
            }
            (!head).then_some(l.text.as_str())
        });
        for line in text.chain(plain.lines()) {
            let last = words.pop();
            let mut joined = last.as_ref().map_or(String::new(), |w| w.text.clone());
            crate::text::join_line(&mut joined, line.trim());
            for (i, t) in joined.split_whitespace().enumerate() {
                let old = last.as_ref().filter(|_| i == 0);
                words.push(Word { text: t.to_string(), page: old.map_or(*p, |w| w.page), broken: old.is_some_and(|w| w.broken || w.text != t) });
            }
        }
    }
    (words, heads)
}

/// The places, in both, of the words that stay (longest common subsequence). A long text is first
/// parted at the words that stand in both only once.
fn same_words(a: &[u32], b: &[u32], at: (usize, usize), out: &mut Vec<(usize, usize)>) {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    out.extend((0..head).map(|k| (at.0 + k, at.1 + k)));
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (x, y, at) = (&a[head..a.len() - tail], &b[head..b.len() - tail], (at.0 + head, at.1 + head));
    let (n, m) = (x.len(), y.len());
    let mut once: std::collections::HashMap<u32, [usize; 4]> = Default::default();
    if n * m > 1_000_000 {
        for (side, words) in [x, y].into_iter().enumerate() {
            for (i, w) in words.iter().enumerate() {
                let e = once.entry(*w).or_default();
                (e[2 * side], e[2 * side + 1]) = (e[2 * side] + 1, i);
            }
        }
    }
    let mut anchors: Vec<(usize, usize)> = once.values().filter(|e| e[0] == 1 && e[2] == 1).map(|e| (e[1], e[3])).collect();
    anchors.sort_unstable();
    // Of these the most that stand in the same order: the last of each length, and the one before.
    let (mut ends, mut before): (Vec<usize>, Vec<Option<usize>>) = Default::default();
    for (i, c) in anchors.iter().enumerate() {
        let k = ends.partition_point(|e| anchors[*e].1 < c.1);
        before.push(k.checked_sub(1).map(|k| ends[k]));
        if k == ends.len() { ends.push(i) } else { ends[k] = i }
    }
    let mut order: Vec<(usize, usize)> = std::iter::successors(ends.last().copied(), |i| before[*i]).map(|i| anchors[i]).collect();
    order.reverse();
    if !order.is_empty() {
        let (mut i, mut j) = (0, 0);
        for (k, l) in order.into_iter().chain([(n, m)]) {
            same_words(&x[i..k], &y[j..l], (at.0 + i, at.1 + j), out);
            if k < n {
                out.push((at.0 + k, at.1 + l));
            }
            (i, j) = ((k + 1).min(n), (l + 1).min(m));
        }
    } else if n * m <= 25_000_000 {
        // ponytail: O(n·m) table; two passages of more than 5000 words without a common one-off
        // word count as written anew.
        let mut lcs = vec![0u16; (n + 1) * (m + 1)];
        let cell = |i: usize, j: usize| i * (m + 1) + j;
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[cell(i, j)] = if x[i] == y[j] { lcs[cell(i + 1, j + 1)] + 1 } else { lcs[cell(i + 1, j)].max(lcs[cell(i, j + 1)]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if x[i] == y[j] {
                out.push((at.0 + i, at.1 + j));
                (i, j) = (i + 1, j + 1);
            } else if lcs[cell(i, j + 1)] >= lcs[cell(i + 1, j)] {
                j += 1;
            } else {
                i += 1;
            }
        }
    }
    out.extend((0..tail).map(|k| (at.0 + n + k, at.1 + m + k)));
}

/// The places of the words that stand in both texts.
fn matched(a: &[Word], b: &[Word]) -> Vec<(usize, usize)> {
    let mut ids: std::collections::HashMap<String, u32> = Default::default();
    let mut read = |words: &[Word]| -> Vec<u32> {
        words
            .iter()
            .map(|w| {
                let bare = w.text.replace(['-', '\u{ad}', '‐', '‑'], "");
                let n = ids.len() as u32;
                *ids.entry(if bare.is_empty() { w.text.clone() } else { bare }).or_insert(n)
            })
            .collect()
    };
    let (x, y) = (read(a), read(b));
    let mut out = Vec::new();
    same_words(&x, &y, (0, 0), &mut out);
    // (A hyphen counts where it cannot come from the end of a line.)
    out.retain(|(i, j)| a[*i].text == b[*j].text || a[*i].broken || b[*j].broken);
    out
}

/// What was changed from `a` to `b`, with the page of `b`.
fn changes(a: &[Word], b: &[Word]) -> Vec<(u32, Change)> {
    // The gaps between the words that stay: from and to in `a`, from and to in `b`.
    let (mut gaps, mut i, mut j): (Vec<[usize; 4]>, usize, usize) = Default::default();
    for (k, l) in matched(a, b).into_iter().chain([(a.len(), b.len())]) {
        let mut gap = [i, k, j, l];
        (i, j) = (k + 1, l + 1);
        if gap[0] == gap[1] && gap[2] == gap[3] {
            continue;
        }
        // Few words that are the same by chance in a passage written anew belong to it.
        let size = |g: &[usize; 4]| (g[1] - g[0]).max(g[3] - g[2]);
        while let Some(last) = gaps.last().filter(|last| gap[0] - last[1] <= 4.min(size(last)).min(size(&gap))) {
            gap = [last[0], gap[1], last[2], gap[3]];
            gaps.pop();
        }
        gaps.push(gap);
    }
    let text = |w: &[Word]| w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    let page = |w: &[Word], from: usize, to: usize| w.get(if from < to { from } else { from.saturating_sub(1) }).map_or(1, |w| w.page);
    gaps.into_iter()
        .map(|[i, k, j, l]| {
            let change = Change { old_page: page(a, i, k), before: text(&b[j.saturating_sub(5)..j]), removed: text(&a[i..k]), added: text(&b[j..l]), after: text(&b[l..(l + 5).min(b.len())]) };
            (page(b, j, l), change)
        })
        // (Not the letters of a formula with more or less space between: "T M X Y", "TMXY".)
        .filter(|(_, c)| {
            let bare = |t: &str| t.replace(' ', "");
            let apart = |t: &str| t.split(' ').any(|w| w.chars().count() == 1 && !["a", "A", "I"].contains(&w));
            bare(&c.removed) != bare(&c.added) || !(apart(&c.removed) || apart(&c.added))
        })
        .collect()
}

/// Compares the words of two documents from the first to the last page, so that text which only
/// moved to another line or page is no change. Pages (of `new`) without changes are left out.
pub fn compare_documents(old: &Document, new: &Document) -> Vec<PageDiff> {
    let ((a, tops), (b, heads)) = (words_of(old), words_of(new));
    let head = |t: &String| Change { old_page: 1, before: "Running head:".into(), removed: t.clone(), ..Default::default() };
    let gone = tops.iter().filter(|t| !heads.contains(t)).map(|t| (1, head(t)));
    let come = heads.iter().filter(|t| !tops.contains(t)).map(|t| (1, Change { removed: String::new(), added: t.clone(), ..head(t) }));
    let mut out: Vec<PageDiff> = Vec::new();
    for (page, c) in gone.chain(come).chain(changes(&a, &b)) {
        match out.last_mut() {
            Some(d) if d.page == page => d.changes.push(c),
            _ => out.push(PageDiff { page, changes: vec![c] }),
        }
    }
    out
}

/// For each page of `doc`, the one of `other` with the same text: None when it has none there.
/// (A page with hardly any text, such as a figure, follows the one before it.)
pub fn same_pages(doc: &Document, other: &Document) -> Vec<Option<u32>> {
    let (a, b) = (words_of(doc).0, words_of(other).0);
    let (n, m) = (doc.get_pages().len() as u32, other.get_pages().len() as u32);
    let mut shared: std::collections::HashMap<(u32, u32), usize> = Default::default();
    for (i, j) in matched(&a, &b) {
        *shared.entry((a[i].page, b[j].page)).or_default() += 1;
    }
    let mut out: Vec<Option<u32>> = Vec::new();
    for p in 1..=n {
        let words = a.iter().filter(|w| w.page == p).count();
        let best = (1..=m).map(|q| (shared.get(&(p, q)).copied().unwrap_or(0), q)).max_by_key(|(k, q)| (*k, std::cmp::Reverse(*q)));
        let next = || out.iter().flatten().last().map_or(1, |q| q + 1);
        out.push(if words < 10 { Some(next()).filter(|q| *q <= m) } else { best.filter(|(k, _)| k * 5 >= words).map(|(_, q)| q) });
    }
    out
}

/// A long passage for a list: its beginning, its end and how long it is.
pub fn shortened(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    if words.len() <= 40 { text.to_string() } else { format!("{} … {} ({} words)", words[..25].join(" "), words[words.len() - 8..].join(" "), words.len()) }
}

/// The document as XML (Acrobat's "XML 1.0" export): a tagged PDF follows its structure tree,
/// one element per tag with the text it holds; an untagged one gives a <Part> per page with
/// <P> and <H> paragraphs.
pub fn to_xml(doc: &Document) -> String {
    use lopdf::Object;
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<TaggedPDF-doc>\n");
    let root = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(|o| crate::inspect::deref(doc, o).as_dict().ok());
    let Some(root) = root else {
        let pages = crate::text::by_page(1..=doc.get_pages().len() as u32, |p| crate::text::reflow_paragraphs(doc, p));
        for (p, paragraphs) in (1..).zip(pages) {
            out.push_str(&format!("<Part page=\"{p}\">\n"));
            for (text, heading) in paragraphs {
                let t = if heading { "H" } else { "P" };
                out.push_str(&format!("<{t}>{}</{t}>\n", esc(&text)));
            }
            out.push_str("</Part>\n");
        }
        out.push_str("</TaggedPDF-doc>\n");
        return out;
    };
    // Text of each marked-content sequence: (page object, MCID) → text.
    let mut text: std::collections::HashMap<(lopdf::ObjectId, i64), String> = std::collections::HashMap::new();
    for (p, id) in doc.get_pages() {
        let ops = crate::content::decode(&doc.get_page_content(id)).map(|c| c.operations).unwrap_or_default();
        let mc = crate::acccheck::op_mcids(&ops);
        let mut last: Option<(i64, [f64; 4])> = None;
        for g in crate::text::page_glyphs(doc, p).unwrap_or_default() {
            let Some(m) = mc.get(g.op).copied().flatten() else { continue };
            let t = text.entry((id, m)).or_default();
            if let Some((lm, lb)) = last {
                if lm == m && !t.ends_with(' ') && (g.bbox[0] - lb[2] > g.size * 0.15 || (g.bbox[1] - lb[1]).abs() > g.size * 0.5) {
                    t.push(' ');
                }
            }
            t.push_str(&g.text);
            last = Some((m, g.bbox));
        }
    }
    fn name(s: &str) -> String {
        let n: String = s.chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
        if n.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') { n } else { format!("_{n}") }
    }
    #[allow(clippy::too_many_arguments)]
    fn walk(doc: &Document, o: &Object, pg: Option<lopdf::ObjectId>, depth: usize, text: &std::collections::HashMap<(lopdf::ObjectId, i64), String>, out: &mut String, seen: &mut std::collections::HashSet<lopdf::ObjectId>, esc: &dyn Fn(&str) -> String) {
        if depth > 60 {
            return;
        }
        match o {
            Object::Integer(m) => {
                if let Some(t) = pg.and_then(|p| text.get(&(p, *m))) {
                    out.push_str(&esc(&t.split_whitespace().collect::<Vec<_>>().join(" ")));
                }
            }
            Object::Reference(r) => {
                if !seen.insert(*r) {
                    return;
                }
                if let Ok(d) = doc.get_dictionary(*r) {
                    walk(doc, &Object::Dictionary(d.clone()), pg, depth, text, out, seen, esc);
                } else if let Ok(Object::Array(a)) = doc.get_object(*r) {
                    for k in a.clone() {
                        walk(doc, &k, pg, depth, text, out, seen, esc);
                    }
                }
            }
            Object::Array(a) => {
                for k in a {
                    walk(doc, k, pg, depth, text, out, seen, esc);
                }
            }
            Object::Dictionary(d) => {
                let pg = d.get(b"Pg").and_then(Object::as_reference).ok().or(pg);
                if let Ok(m) = d.get(b"MCID").and_then(Object::as_i64) {
                    walk(doc, &Object::Integer(m), pg, depth, text, out, seen, esc);
                    return;
                }
                let Some(s) = d.get(b"S").ok().and_then(|s| s.as_name().ok()).map(|s| name(&String::from_utf8_lossy(s))) else { return };
                let alt = d.get(b"Alt").ok().and_then(|a| a.as_str().ok()).map(|a| format!(" Alt=\"{}\"", esc(&crate::inspect::decode_text_string(a)))).unwrap_or_default();
                out.push_str(&format!("{}<{s}{alt}>", "  ".repeat(depth)));
                let mut inner = String::new();
                if let Ok(k) = d.get(b"K") {
                    walk(doc, k, pg, depth + 1, text, &mut inner, seen, esc);
                }
                if inner.contains('<') {
                    out.push('\n');
                    out.push_str(&inner);
                    if !inner.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push_str(&"  ".repeat(depth));
                } else {
                    out.push_str(&inner);
                }
                out.push_str(&format!("</{s}>\n"));
            }
            _ => {}
        }
    }
    let mut seen = std::collections::HashSet::new();
    if let Ok(k) = root.get(b"K") {
        walk(doc, k, None, 1, &text, &mut out, &mut seen, &esc);
    }
    out.push_str("</TaggedPDF-doc>\n");
    out
}

pub(crate) fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The pages as HTML: headings, whole paragraphs, tables and figures, as in the Word export.
/// `picture` keeps the file of a figure ("png" or "jpeg") and tells its address.
fn html_pages(doc: &Document, picture: &mut dyn FnMut(&str, &[u8]) -> String) -> Vec<(u32, String)> {
    let Flow { blocks, figures, drawn } = crate::office::flow(doc);
    let mut out: Vec<(u32, String)> = Vec::new();
    for block in blocks {
        if let Block::Page(p) = block {
            out.push((p, format!("<p class=\"page\" id=\"page{p}\">Page {p}</p>\n")));
            continue;
        }
        let Some((_, html)) = out.last_mut() else { continue };
        match block {
            Block::Text(t, Para::Heading1) => html.push_str(&format!("<h2>{}</h2>\n", prose_html(&t))),
            Block::Text(t, Para::Heading2) => html.push_str(&format!("<h3>{}</h3>\n", prose_html(&t))),
            Block::Text(t, Para::Normal | Para::Quote) => html.push_str(&format!("<p>{}</p>\n", prose_html(&t))),
            Block::Table(t) => html.push_str(&table_html(&t)),
            Block::Picture(n) => {
                if let Some((kind, data)) = &drawn[n] {
                    html.push_str(&format!("<p><img src=\"{}\" alt=\"{}\"/></p>\n", picture(kind, data), html_escape(figures[n].name()).replace('"', "&quot;")));
                }
            }
            _ => {}
        }
    }
    out
}

fn script_html(text: &str, script: i8) -> String {
    let s = html_escape(text);
    match script {
        1 => format!("<sup>{s}</sup>"),
        -1 => format!("<sub>{s}</sub>"),
        _ => s,
    }
}

fn prose_html(t: &Prose) -> String {
    t.runs().iter().map(|r| script_html(&r.0, r.1)).collect()
}

fn prose_rtf(t: &Prose) -> String {
    let run = |(t, script): &(String, i8)| match script {
        1 => format!("{{\\super {}}}", rtf_escape(t)),
        -1 => format!("{{\\sub {}}}", rtf_escape(t)),
        _ => rtf_escape(t),
    };
    t.runs().iter().map(run).collect()
}

fn table_html(t: &Table) -> String {
    let mut out = String::from("<table>\n");
    for (k, row) in t.rows.iter().enumerate() {
        let tag = if k < t.header { "th" } else { "td" };
        out.push_str("<tr>");
        let mut c = 0;
        while c < t.columns {
            let cell = row.iter().find(|x| x.col == c);
            let span = cell.map_or(1, |x| x.span.max(1));
            let wide = if span > 1 { format!(" colspan=\"{span}\"") } else { String::new() };
            let text: String = cell.map_or(String::new(), |x| {
                let tagged = |r: &crate::tables::Run| {
                    let s = script_html(&r.text, r.script);
                    if r.italic { format!("<i>{s}</i>") } else { s }
                };
                x.runs.iter().map(tagged).collect()
            });
            out.push_str(&format!("<{tag}{wide}>{text}</{tag}>"));
            c += span;
        }
        out.push_str("</tr>\n");
    }
    out + "</table>\n"
}

/// A picture written into the page itself.
fn data_address(kind: &str, data: &[u8]) -> String {
    format!("data:image/{kind};base64,{}", crate::ai::base64(data))
}

const STYLE: &str = "p,h1,h2,h3,td,th,figcaption{unicode-bidi:plaintext}body{font-family:Georgia,serif;max-width:46em;margin:2em auto;padding:0 1em;line-height:1.5}img{max-width:100%}table{border-collapse:collapse;font-size:.85em;margin:1em 0;display:block;overflow-x:auto}th,td{padding:.2em .6em;border-bottom:1px solid #ddd;text-align:start;vertical-align:top}.page{font:600 0.8em sans-serif;color:#666;border-top:1px solid #ddd;padding-top:.4em}nav{font:0.9em sans-serif;border-bottom:1px solid #ddd;padding-bottom:.5em}nav a{margin-right:1em}";

/// The document as one HTML page, its figures inside it.
pub fn to_html(doc: &Document, title: &str) -> String {
    let mut out = format!("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{}</title>\n<style>{STYLE}</style></head><body>\n", html_escape(title));
    out.extend(html_pages(doc, &mut data_address).into_iter().map(|p| p.1));
    out.push_str("</body></html>\n");
    out
}

/// The text layer as several linked HTML files, one per bookmark (Acrobat's
/// "Split by bookmarks" with a navigation frame): `index.html` lists the sections, and
/// each section has links to the contents and the previous / next section. Pages
/// before the first bookmark become "Front matter". Returns (file name, HTML) pairs.
pub fn to_html_sections(doc: &Document, title: &str) -> Vec<(String, String)> {
    html_sections(doc, title, &mut data_address)
}

/// [`to_html_sections`], with the figures where `picture` puts them.
pub(crate) fn html_sections(doc: &Document, title: &str, picture: &mut dyn FnMut(&str, &[u8]) -> String) -> Vec<(String, String)> {
    let pages = html_pages(doc, picture);
    let total = doc.get_pages().len() as u32;
    // The top level, or the first level below it with several bookmarks (a chapter
    // whose only top-level bookmark is its own title).
    let marks: Vec<crate::outline::BookmarkEntry> = crate::outline::list_bookmarks(doc).into_iter().filter(|b| b.page.is_some()).collect();
    let level = (0..4).find(|l| marks.iter().filter(|b| b.level == *l).count() >= 2).unwrap_or(0);
    let mut starts: Vec<(u32, String)> = marks.into_iter().filter(|b| b.level == level).filter_map(|b| b.page.map(|p| (p, b.title))).collect();
    starts.sort_by_key(|s| s.0);
    starts.dedup_by_key(|s| s.0);
    if starts.first().is_none_or(|s| s.0 > 1) {
        starts.insert(0, (1, if starts.is_empty() { title.to_string() } else { "Front matter".into() }));
    }
    let style = format!("<meta name=\"viewport\" content=\"width=device-width\"><style>{STYLE}</style>");
    let file = |i: usize| format!("section{:02}.html", i + 1);
    let mut out = Vec::new();
    let mut index = format!("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{t}</title>{style}</head><body>\n<h1>{t}</h1>\n<ol>\n", t = html_escape(title));
    for (i, (start, name)) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(total, |n| n.0 - 1).max(*start);
        index.push_str(&format!("<li><a href=\"{}\">{}</a> <small>(pages {start}–{end})</small></li>\n", file(i), html_escape(name)));
        let mut nav = String::from("<nav><a href=\"index.html\">Contents</a>");
        if i > 0 {
            nav.push_str(&format!("<a href=\"{}\">← {}</a>", file(i - 1), html_escape(&starts[i - 1].1)));
        }
        if let Some(next) = starts.get(i + 1) {
            nav.push_str(&format!("<a href=\"{}\">{} →</a>", file(i + 1), html_escape(&next.1)));
        }
        nav.push_str("</nav>\n");
        let mut html = format!("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{}</title>{style}</head><body>\n{nav}<h1>{}</h1>\n", html_escape(name), html_escape(name));
        html.extend(pages.iter().filter(|(p, _)| (*start..=end).contains(p)).map(|p| p.1.as_str()));
        html.push_str(&nav);
        html.push_str("</body></html>\n");
        out.push((file(i), html));
    }
    index.push_str("</ol>\n</body></html>\n");
    out.insert(0, ("index.html".to_string(), index));
    out
}

/// A report of compared documents (Acrobat's "Summarize changes"): totals, then each
/// changed page with removed lines struck through in red and added lines in green.
pub fn compare_report_html(old_name: &str, new_name: &str, diffs: &[PageDiff]) -> String {
    let added = diffs.iter().flat_map(|d| &d.changes).filter(|c| !c.added.is_empty()).count();
    let removed = diffs.iter().flat_map(|d| &d.changes).filter(|c| !c.removed.is_empty()).count();
    let mut h = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>Comparison</title><style>body{{font-family:Segoe UI,sans-serif;max-width:56em;margin:2em auto}}.del,del{{color:#b00;text-decoration:line-through}}.add,ins{{text-decoration:none;color:#070}}li{{margin:.2em 0}}</style></head><body>\n<h1>Comparison</h1>\n<p>Old: {}<br>New: {}</p>\n<p>{} page(s) changed: {added} line(s) added, {removed} line(s) removed.</p>\n",
        html_escape(old_name),
        html_escape(new_name),
        diffs.len()
    );
    if diffs.is_empty() {
        h.push_str("<p>No text differences.</p>\n");
    }
    for d in diffs {
        h.push_str(&format!("<h2>Page {}</h2>\n<ul>\n", d.page));
        for c in &d.changes {
            let mark = |tag: &str, t: &str| if t.is_empty() { String::new() } else { format!("<{tag}>{}</{tag}> ", html_escape(t)) };
            h.push_str(&format!("<li>{} {}{}{}</li>\n", html_escape(&c.before), mark("del", &c.removed), mark("ins", &c.added), html_escape(&c.after)));
        }
        h.push_str("</ul>\n");
    }
    h.push_str("</body></html>\n");
    h
}

fn rtf_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 128 => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{}?", *unit as i16));
                }
            }
        }
    }
    out
}

/// The document as RTF, which Word, LibreOffice and WordPad open: headings, whole paragraphs,
/// tables and figures, as in the Word export.
pub fn to_rtf(doc: &Document) -> String {
    const WIDTH: f64 = 9000.0; // of the text, in twentieths of a point
    let Flow { blocks, figures, drawn } = crate::office::flow(doc);
    let mut out = String::from("{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Times New Roman;}}\\f0\\fs22\n");
    for block in blocks {
        match block {
            Block::Text(_, Para::PageBreak) => out.push_str("\\page\n"),
            Block::Text(t, Para::Heading1) => out.push_str(&format!("\\pard\\sb240\\sa120{{\\b\\fs28 {}}}\\par\n", prose_rtf(&t))),
            Block::Text(t, Para::Heading2) => out.push_str(&format!("\\pard\\sb200\\sa80{{\\b {}}}\\par\n", prose_rtf(&t))),
            Block::Text(t, _) => out.push_str(&format!("\\pard\\sa120 {}\\par\n", prose_rtf(&t))),
            Block::Table(t) => {
                let all = t.widths.iter().sum::<f64>().max(1.0);
                for row in &t.rows {
                    let (mut ends, mut cells, mut c) = (String::new(), String::new(), 0);
                    while c < t.columns {
                        let cell = row.iter().find(|x| x.col == c);
                        c += cell.map_or(1, |x| x.span.max(1));
                        ends.push_str(&format!("\\cellx{}", (t.widths.iter().take(c).sum::<f64>() / all * WIDTH).round()));
                        for r in cell.iter().flat_map(|x| &x.runs) {
                            let set = [(r.bold, "\\b"), (r.italic, "\\i"), (r.script > 0, "\\super"), (r.script < 0, "\\sub")].iter().filter(|s| s.0).map(|s| s.1).collect::<String>();
                            cells.push_str(&format!("{{{set}\\fs18 {}}}", rtf_escape(&r.text)));
                        }
                        cells.push_str("\\cell ");
                    }
                    out.push_str(&format!("\\trowd\\trgaph50{ends}\n\\pard\\intbl {cells}\\row\n"));
                }
                out.push_str("\\pard\\par\n");
            }
            Block::Picture(n) => {
                if let (Some((kind, data)), Some(a)) = (&drawn[n], figures[n].area) {
                    let (w, h) = ((a[2] - a[0]) * 20.0, (a[3] - a[1]) * 20.0);
                    let k = (WIDTH / w).min(1.0);
                    let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
                    out.push_str(&format!("\\pard\\sa120{{\\pict\\{kind}blip\\picwgoal{}\\pichgoal{} {hex}}}\\par\n", (w * k).round(), (h * k).round()));
                }
            }
            Block::Page(_) => {}
        }
    }
    out.push('}');
    out
}

#[cfg(test)]
mod xml_tests {
    #[test]
    fn xml_follows_the_tags_or_the_paragraphs() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        let st = crate::stamp::TextStyle { size: 12.0, ..Default::default() };
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &["Shock veins & melt".to_string()], &st, 16.0).unwrap();
        let plain = super::to_xml(&doc);
        assert!(plain.contains("<Part page=\"1\">") && plain.contains("Shock veins &amp; melt"), "{plain}");
        crate::accessibility::auto_tag(&mut doc, "en").unwrap();
        let tagged = super::to_xml(&doc);
        assert!(tagged.starts_with("<?xml") && tagged.contains("<Document>"), "{tagged}");
        assert!(tagged.contains(">Shock veins &amp; melt</"), "{tagged}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_page_and_rtf_have_whole_paragraphs() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let lines = ["The shear veins of the meteorite hold ringwoodite, majorite and other high-", "pressure minerals, and the grains beside them are < 5 µm wide and were trans-", "formed in the solid state while the melt was hot."];
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &lines.map(String::from), &crate::stamp::TextStyle { size: 10.0, ..Default::default() }, 12.0).unwrap();
        let whole = "other high-pressure minerals, and the grains beside them are ";
        let html = to_html(&doc, "Veins");
        assert!(html.contains(&format!("{whole}&lt; 5 µm wide and were transformed in the solid")) && html.contains("id=\"page1\""), "{html}");
        assert_eq!(html.matches("<p>").count(), 1, "{html}");
        let rtf = to_rtf(&doc);
        assert!(rtf.contains(whole) && rtf.matches("\\par\n").count() == 1, "{rtf}");
        let table = Table { rows: vec![vec![crate::tables::Cell { col: 0, span: 2, runs: vec![crate::tables::Run { text: "SiO".into(), ..Default::default() }, crate::tables::Run { text: "2".into(), script: -1, ..Default::default() }], ..Default::default() }]], header: 1, columns: 3, widths: vec![10.0; 3], ..Default::default() };
        assert_eq!(table_html(&table), "<table>\n<tr><th colspan=\"2\">SiO<sub>2</sub></th><th></th></tr>\n</table>\n");
    }

    #[test]
    fn html_splits_at_top_level_bookmarks() {
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        for i in 1..4 {
            crate::pages::insert_blank_page(&mut doc, i, 200.0, 200.0).unwrap();
        }
        crate::outline::add_bookmark(&mut doc, "Introduction", 2).unwrap();
        crate::outline::add_bookmark(&mut doc, "Methods & results", 3).unwrap();
        let files = to_html_sections(&doc, "Katol paper");
        let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["index.html", "section01.html", "section02.html", "section03.html"]);
        assert!(files[0].1.contains("Front matter") && files[0].1.contains("pages 3–4") && files[0].1.contains("Methods &amp; results"));
        assert!(files[2].1.contains("href=\"section01.html\"") && files[2].1.contains("href=\"section03.html\""));
        assert!(files[3].1.contains("id=\"page4\"") && !files[3].1.contains("section04"));
    }

    #[test]
    fn comparison_goes_by_words_not_by_lines_or_pages() {
        // (One page each part, "|" ends it; "~" marks a word parted at the end of a line.)
        let words = |t: &str| -> Vec<Word> {
            t.split('|').enumerate().flat_map(|(p, t)| t.split_whitespace().map(move |w| Word { text: w.replace('~', ""), page: p as u32 + 1, broken: w.contains('~') })).collect()
        };
        let all = |a: &str, b: &str| changes(&words(a), &words(b)).into_iter().map(|(p, c)| (p, c.removed, c.added)).collect::<Vec<_>>();
        let change = |p: u32, a: &str, b: &str| (p, a.to_string(), b.to_string());
        let text = "The grains are 12 µm wide and were | found in a shock vein of the meteorite.";
        assert!(all(text, &text.replace(" |", "").replace("shock", "| shock")).is_empty());
        assert_eq!(all(text, &text.replace("12", "14")), [change(1, "12", "14")]);
        // A page that comes in or goes is one change, and the pages after it have none.
        let more = text.replace(" |", " | A page put in between. |");
        assert_eq!(all(text, &more), [change(2, "", "A page put in between.")]);
        assert_eq!(all(&more, text), [change(1, "A page put in between.", "")]);
        // A hyphen from the end of a line is none; a new one is.
        assert!(all("high~pressure phase", "high-pressure phase").is_empty());
        assert_eq!(all("a highpressure phase", "a high-pressure phase"), [change(1, "highpressure", "high-pressure")]);
        // A sentence written anew is one change, though it shares "the".
        assert_eq!(all("We saw the olive grain there. End", "Nobody found the new mineral yet. End"), [change(1, "We saw the olive grain there.", "Nobody found the new mineral yet.")]);
        assert!(all("where T M X Y is", "where TMXY is").is_empty());
        assert_eq!(all("the grainsize is", "the grain size is").len(), 1);
        // Long texts are parted at the words that stand in them once.
        let long = |skip: usize| (0..3000).filter(|i| i / 100 != skip).map(|i| format!("w{i} the")).collect::<Vec<_>>().join(" ");
        let found = changes(&words(&long(99)), &words(&format!("Start {} finish", long(7))));
        let found: Vec<_> = found.iter().map(|(_, c)| (c.removed.split_whitespace().count(), c.added.as_str())).collect();
        assert_eq!(found, [(0, "Start"), (200, ""), (0, "finish")]);
    }

    #[test]
    fn rtf_and_html_escape() {
        assert_eq!(rtf_escape("a{b}\\ α"), "a\\{b\\}\\\\ \\u945?");
        assert_eq!(html_escape("<i>&"), "&lt;i&gt;&amp;");
    }
}
