//! Comparing documents and converting their text to HTML and Word-readable RTF.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

fn page_lines(doc: &Document, page: u32) -> Vec<String> {
    crate::text::page_text(doc, page)
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Removed(String),
    Added(String),
}

#[derive(Debug, Clone)]
pub struct PageDiff {
    pub page: u32,
    pub changes: Vec<Change>,
}

/// Line-level differences between two texts (longest common subsequence).
pub fn diff_lines(old: &[String], new: &[String]) -> Vec<Change> {
    let (n, m) = (old.len(), new.len());
    // ponytail: O(n·m) table; fine for page-sized inputs (hundreds of lines).
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push(Change::Added(new[j].clone()));
            j += 1;
        } else {
            out.push(Change::Removed(old[i].clone()));
            i += 1;
        }
    }
    out
}

/// Compares the text of two documents page by page. Pages without changes are left out.
pub fn compare_documents(old: &Document, new: &Document) -> Vec<PageDiff> {
    let (a, b) = (old.get_pages().len() as u32, new.get_pages().len() as u32);
    (1..=a.max(b))
        .filter_map(|p| {
            let x = if p <= a { page_lines(old, p) } else { vec![] };
            let y = if p <= b { page_lines(new, p) } else { vec![] };
            let changes = diff_lines(&x, &y);
            (!changes.is_empty()).then_some(PageDiff { page: p, changes })
        })
        .collect()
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

/// The text layer as a simple HTML page, one section per page.
pub fn to_html(doc: &Document, title: &str) -> String {
    let mut out = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{}</title>\n<style>body{{font-family:Georgia,serif;max-width:46em;margin:2em auto;line-height:1.5}}h2{{font:600 0.9em sans-serif;color:#666;border-top:1px solid #ddd;padding-top:1em}}</style></head><body>\n",
        html_escape(title)
    );
    for (p, lines) in (1..).zip(crate::text::by_page(1..=doc.get_pages().len() as u32, |p| page_lines(doc, p))) {
        out.push_str(&format!("<h2>Page {p}</h2>\n"));
        for l in lines {
            out.push_str(&format!("<p>{}</p>\n", html_escape(&l)));
        }
    }
    out.push_str("</body></html>\n");
    out
}

/// The text layer as several linked HTML files, one per bookmark (Acrobat's
/// "Split by bookmarks" with a navigation frame): `index.html` lists the sections, and
/// each section has links to the contents and the previous / next section. Pages
/// before the first bookmark become "Front matter". Returns (file name, HTML) pairs.
pub fn to_html_sections(doc: &Document, title: &str) -> Vec<(String, String)> {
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
    let style = "<style>body{font-family:Georgia,serif;max-width:46em;margin:2em auto;line-height:1.5}nav{font:0.9em sans-serif;border-bottom:1px solid #ddd;padding-bottom:.5em}nav a{margin-right:1em}h2{font:600 0.9em sans-serif;color:#666;border-top:1px solid #ddd;padding-top:1em}</style>";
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
        for p in *start..=end {
            html.push_str(&format!("<h2>Page {p}</h2>\n"));
            for l in page_lines(doc, p) {
                html.push_str(&format!("<p>{}</p>\n", html_escape(&l)));
            }
        }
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
    let added: usize = diffs.iter().map(|d| d.changes.iter().filter(|c| matches!(c, Change::Added(_))).count()).sum();
    let removed: usize = diffs.iter().map(|d| d.changes.iter().filter(|c| matches!(c, Change::Removed(_))).count()).sum();
    let mut h = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>Comparison</title><style>body{{font-family:Segoe UI,sans-serif;max-width:56em;margin:2em auto}}.del{{color:#b00;text-decoration:line-through}}.add{{color:#070}}li{{margin:.2em 0}}</style></head><body>\n<h1>Comparison</h1>\n<p>Old: {}<br>New: {}</p>\n<p>{} page(s) changed: {added} line(s) added, {removed} line(s) removed.</p>\n",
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
            match c {
                Change::Removed(t) => h.push_str(&format!("<li class=\"del\">{}</li>\n", html_escape(t))),
                Change::Added(t) => h.push_str(&format!("<li class=\"add\">{}</li>\n", html_escape(t))),
            }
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

/// The text layer as RTF, which Word, LibreOffice and WordPad open. One page per page.
pub fn to_rtf(doc: &Document) -> String {
    let mut out = String::from("{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Times New Roman;}}\\f0\\fs22\n");
    let n = doc.get_pages().len() as u32;
    for (p, lines) in (1..).zip(crate::text::by_page(1..=n, |p| page_lines(doc, p))) {
        for l in lines {
            out.push_str(&rtf_escape(&l));
            out.push_str("\\par\n");
        }
        if p < n {
            out.push_str("\\page\n");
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
        assert!(files[3].1.contains("<h2>Page 4</h2>") && !files[3].1.contains("section04"));
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn line_diff_finds_insertions_and_removals() {
        let d = diff_lines(&s(&["a", "b", "c", "d"]), &s(&["a", "c", "x", "d"]));
        assert_eq!(d, [Change::Removed("b".into()), Change::Added("x".into())]);
        assert!(diff_lines(&s(&["same"]), &s(&["same"])).is_empty());
    }

    #[test]
    fn rtf_and_html_escape() {
        assert_eq!(rtf_escape("a{b}\\ α"), "a\\{b\\}\\\\ \\u945?");
        assert_eq!(html_escape("<i>&"), "&lt;i&gt;&amp;");
    }
}
