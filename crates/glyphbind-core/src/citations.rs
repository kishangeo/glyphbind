//! Clickable citations: the paper's reference list, and where each reference is
//! cited in the text ("[12]", "(27, 28)", "(9–12)", or "Sharp et al. 1999").
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

use crate::text::{Glyph, TextLine};

/// One entry of the reference list.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    /// Its number in a numbered list.
    pub number: Option<u32>,
    /// First author's surname, lower case (author–year lists).
    pub author: String,
    /// "1999", "2004a"…
    pub year: String,
    pub text: String,
    pub page: u32,
    /// Where the entry starts on its page (user space).
    pub bbox: [f64; 4],
}

#[derive(Debug, Clone, Default)]
pub struct References {
    pub entries: Vec<Reference>,
    pub numbered: bool,
    /// Page and top of the "References" heading: citations are not looked for below it.
    pub start: Option<(u32, f64)>,
}

/// A citation in the text and the references it points to (indices into `entries`).
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub bbox: [f64; 4],
    pub refs: Vec<usize>,
}

fn is_heading(text: &str) -> bool {
    let t: String = text.trim().trim_end_matches([':', '.']).to_lowercase();
    matches!(t.as_str(), "references" | "references and notes" | "bibliography" | "literature cited" | "references cited" | "cited literature" | "reference list" | "references and notes:")
}

/// "12. Text", "[12] Text", "12 Text" → (12, rest)
fn numbered_prefix(line: &str) -> Option<(u32, &str)> {
    let t = line.trim_start();
    let t2 = t.strip_prefix('[').unwrap_or(t);
    let digits = t2.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let n: u32 = t2[..digits].parse().ok()?;
    let rest = &t2[digits..];
    let rest = rest.strip_prefix([']', '.', ')']).unwrap_or(rest);
    (rest.starts_with(' ') || rest.is_empty()).then_some((n, rest.trim_start()))
}

/// The first year-like token, e.g. "1999" or "2004a".
fn year_in(text: &str) -> String {
    let b = text.as_bytes();
    for i in 0..b.len().saturating_sub(3) {
        let four = &b[i..i + 4];
        // Bytes only: years are ASCII, and slicing a str mid-character would panic.
        if (four.starts_with(b"19") || four.starts_with(b"20")) && four.iter().all(u8::is_ascii_digit) && (i == 0 || !b[i - 1].is_ascii_digit()) && b.get(i + 4).is_none_or(|c| !c.is_ascii_digit()) {
            let mut y: String = four.iter().map(|c| *c as char).collect();
            if let Some(c) = b.get(i + 4).filter(|c| c.is_ascii_lowercase() && b.get(i + 5).is_none_or(|d| !d.is_ascii_alphabetic())) {
                y.push(*c as char);
            }
            return y;
        }
    }
    String::new()
}

fn first_surname(text: &str) -> String {
    let t = text.trim_start();
    let word: String = t.chars().take_while(|c| c.is_alphabetic() || *c == '-' || *c == '\'').collect();
    // "El Goresy A." / "van der Berg": take the word before the initials as well when short.
    word.to_lowercase()
}

/// A page's text read column by column: every printed line is cut at wide gaps, the
/// pieces are grouped into columns by their left edge, and each column is read top
/// to bottom. Reference lists in narrow columns (e.g. Science) need this.
fn column_lines(doc: &Document, page: u32) -> Vec<TextLine> {
    let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { return vec![] };
    let mut segs: Vec<TextLine> = Vec::new();
    // The middle of the text block, where a gutter between two columns lies.
    let (lo, hi) = glyphs.iter().fold((f64::MAX, f64::MIN), |a, g| (a.0.min(g.bbox[0]), a.1.max(g.bbox[2])));
    let middle = |x: f64| x > lo + (hi - lo) * 0.35 && x < lo + (hi - lo) * 0.65;
    for line in crate::text::glyph_lines(&glyphs) {
        let mut start = 0;
        for i in 1..=line.len() {
            // A wide gap cuts the line; in the middle of the page a narrower one does too, since
            // gutters can be only about 1 em wide (the right column's "References" heading
            // otherwise joins the left column's line).
            let cut = i == line.len() || {
                let gap = line[i].bbox[0] - line[i - 1].bbox[2];
                gap > (line[i].size * 1.5).max(6.0) || (gap > line[i].size.min(line[i - 1].size).max(4.0) && middle(line[i].bbox[0] - gap / 2.0))
            };
            if cut {
                let seg = &line[start..i];
                let (text, _) = line_string(seg);
                segs.push(TextLine { text: text.trim().to_string(), bbox: union(seg), size: seg.iter().map(|g| g.size).fold(0.0, f64::max) });
                start = i;
            }
        }
    }
    // A manuscript's margin line numbers are neither text nor a column of their own.
    let margin = crate::peerreview::line_numbers(doc, page);
    segs.retain(|s| !(s.text.chars().all(|c| c.is_ascii_digit()) && margin.iter().any(|(_, y)| (y - (s.bbox[1] + s.bbox[3]) / 2.0).abs() < 1.0)));
    // Stray sub/superscripts (e.g. the "2" of SiO2 sitting apart from its line) are dropped.
    let mut sizes: Vec<f64> = segs.iter().map(|s| s.size).collect();
    sizes.sort_by(f64::total_cmp);
    let median = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    segs.retain(|s| s.text.chars().filter(|c| c.is_alphanumeric()).count() >= 3 || s.size >= median * 0.85);
    // Column starts: left edges more than 40 pt apart (a hanging indent stays in its column).
    let mut xs: Vec<f64> = segs.iter().map(|s| s.bbox[0]).collect();
    xs.sort_by(f64::total_cmp);
    let mut starts: Vec<f64> = Vec::new();
    for x in xs {
        if starts.last().is_none_or(|s| x - s > 40.0) {
            starts.push(x);
        }
    }
    let col = |x: f64| starts.iter().rposition(|s| *s <= x + 0.5).unwrap_or(0);
    segs.sort_by(|a, b| col(a.bbox[0]).cmp(&col(b.bbox[0])).then(b.bbox[3].total_cmp(&a.bbox[3])));
    segs.retain(|s| !s.text.is_empty());
    segs
}

/// Finds the reference list (the last "References" heading and what follows it).
pub fn reference_list(doc: &Document) -> References {
    let n = doc.get_pages().len() as u32;
    let pages: Vec<(u32, Vec<TextLine>)> = (1..=n).map(|p| (p, column_lines(doc, p))).collect();
    // The last heading in the document.
    let Some((hp, hi)) = pages.iter().rev().find_map(|(p, lines)| lines.iter().rposition(|l| is_heading(&l.text)).map(|i| (*p, i))) else {
        return References::default();
    };
    let start_top = pages[(hp - 1) as usize].1[hi].bbox[3];
    // Lines after the heading, without running headers and footers (top / bottom 6 % of a page).
    let band = |p: u32| crate::inspect::page_box(doc, doc.get_pages()[&p], b"MediaBox").map_or((0.0, 792.0), |b| (b[1] + (b[3] - b[1]) * 0.06, b[3] - (b[3] - b[1]) * 0.06));
    // A manuscript's margin line numbers are not reference numbers.
    let margin: std::collections::HashMap<u32, Vec<f64>> =
        pages.iter().filter(|(p, _)| *p >= hp).map(|(p, _)| (*p, crate::peerreview::line_numbers(doc, *p).into_iter().map(|n| n.1).collect())).collect();
    let is_line_number = |p: u32, l: &TextLine| {
        l.text.chars().all(|c| c.is_ascii_digit()) && margin.get(&p).is_some_and(|ys| ys.iter().any(|y| (y - (l.bbox[1] + l.bbox[3]) / 2.0).abs() < 1.0))
    };
    let body: Vec<(u32, &TextLine)> = pages
        .iter()
        .filter(|(p, _)| *p >= hp)
        .flat_map(|(p, lines)| lines.iter().enumerate().filter(move |(i, _)| *p > hp || *i > hi).map(move |(_, l)| (*p, l)))
        .filter(|(p, l)| {
            let (lo, hi) = band(*p);
            l.bbox[1] > lo && l.bbox[3] < hi && !is_line_number(*p, l)
        })
        .collect();
    if body.is_empty() {
        return References::default();
    }
    // Numbered when the first lines count 1, 2, 3…
    let firsts: Vec<u32> = body.iter().take(40).filter_map(|(_, l)| numbered_prefix(&l.text).map(|(n, _)| n)).collect();
    let numbered = firsts.len() >= 3 && firsts.windows(2).filter(|w| w[1] == w[0] + 1).count() >= 2;

    let mut entries: Vec<Reference> = Vec::new();
    let push_line = |entries: &mut Vec<Reference>, l: &TextLine| {
        if let Some(e) = entries.last_mut() {
            if e.text.ends_with('-') {
                e.text.pop();
            } else {
                e.text.push(' ');
            }
            e.text.push_str(l.text.trim());
        }
    };
    if numbered {
        let mut next = firsts[0];
        for (p, l) in &body {
            match numbered_prefix(&l.text) {
                // Tolerate a few numbers that could not be read.
                Some((k, rest)) if k >= next && k <= next + 3 => {
                    entries.push(Reference { number: Some(k), author: first_surname(rest), year: String::new(), text: l.text.trim().to_string(), page: *p, bbox: l.bbox });
                    next = k + 1;
                }
                _ => push_line(&mut entries, l),
            }
        }
    } else {
        // Author–year: entries start at the column's left edge, continuation lines are indented.
        let mid = |p: u32| crate::inspect::page_box(doc, doc.get_pages()[&p], b"MediaBox").map_or(300.0, |b| (b[0] + b[2]) / 2.0);
        let col_left = |p: u32, x: f64| body.iter().filter(|(q, l)| *q == p && (l.bbox[0] < mid(p)) == (x < mid(p))).map(|(_, l)| l.bbox[0]).fold(f64::MAX, f64::min);
        // An entry starts "Surname, A." / "Le Bas, M.J." / "SMITH J."; lists without hanging
        // indents (manuscripts) are told apart by that alone.
        let author_start = regex::Regex::new(r"^[A-Z][\p{L}'’-]+(?:\s+[\p{L}'’-]+){0,2},?\s+(?:[A-Z]\.|[A-Z][a-z]?\.?-?[A-Z]?\.)").unwrap();
        let strict = body.iter().filter(|(_, l)| author_start.is_match(l.text.trim())).count() >= 3;
        for (p, l) in &body {
            // The list ends at the figure captions or an appendix that may follow it.
            let t = l.text.trim().to_lowercase();
            if ["figure captions", "list of figures", "list of tables", "table captions", "appendix", "supplementary"].iter().any(|h| t.starts_with(h)) {
                break;
            }
            let left = col_left(*p, l.bbox[0]);
            let at_left = (l.bbox[0] - left).abs() < 2.5 && l.text.chars().next().is_some_and(|c| c.is_uppercase());
            let starts = at_left && (!strict || author_start.is_match(l.text.trim()));
            if starts || entries.is_empty() {
                entries.push(Reference { number: None, author: first_surname(&l.text), year: String::new(), text: l.text.trim().to_string(), page: *p, bbox: l.bbox });
            } else {
                push_line(&mut entries, l);
            }
        }
        // A list without hanging indents: one "entry" per line is meaningless, so give up.
        if entries.len() > body.len() * 9 / 10 && body.len() > 10 {
            entries.clear();
        }
    }
    for e in &mut entries {
        e.year = year_in(&e.text);
    }
    References { entries, numbered, start: Some((hp, start_top)) }
}

/// One line as a string, with the glyph behind every character.
fn line_string<'a>(line: &[&'a Glyph]) -> (String, Vec<&'a Glyph>) {
    let mut s = String::new();
    let mut map = Vec::new();
    for (i, g) in line.iter().enumerate() {
        if i > 0 && g.bbox[0] - line[i - 1].bbox[2] > g.size * 0.2 {
            s.push(' ');
            map.push(line[i - 1]);
        }
        for c in g.text.chars() {
            s.push(c);
            map.push(*g);
        }
    }
    (s, map)
}

fn union(gs: &[&Glyph]) -> [f64; 4] {
    gs.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, g| [a[0].min(g.bbox[0]), a[1].min(g.bbox[1]), a[2].max(g.bbox[2]), a[3].max(g.bbox[3])])
}

/// Numbers in "12", "3, 5", "9–12", "27,28".
fn number_list(inner: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for part in inner.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        if let Some((a, b)) = part.split_once(['–', '-', '—']) {
            let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            if b < a || b - a > 50 {
                return None;
            }
            out.extend(a..=b);
        } else {
            out.push(part.parse().ok()?);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Superscript numbers on a page ("Mars¹⁻³", "fall⁵,⁶" in Nature-style papers): runs of small
/// digits raised above the glyph just before them. Found glyph by glyph rather than per line,
/// since a raised number can be grouped with the line above. Not unit exponents (µm², m²/s),
/// ion charges (Fe²⁺) or the affiliation numbers of an author list.
fn superscripts(glyphs: &[Glyph]) -> Vec<Vec<&Glyph>> {
    let mid = |g: &Glyph| (g.bbox[1] + g.bbox[3]) / 2.0;
    let digit = |g: &Glyph| !g.text.is_empty() && g.text.chars().all(|c| c.is_ascii_digit());
    let num_part = |g: &Glyph| !g.text.is_empty() && g.text.chars().all(|c| c.is_ascii_digit() || ",–-—".contains(c));
    // The glyph just left of `g`: of the same size on its baseline, or (a host) larger and lower.
    let left_of = |g: &Glyph, same_size: bool| -> Option<&Glyph> {
        glyphs
            .iter()
            .filter(|h| !std::ptr::eq(*h, g) && !h.text.trim().is_empty())
            .filter(|h| {
                let d = g.bbox[0] - h.bbox[2];
                let near = d > -0.5 && d < h.size.max(g.size) * 0.3;
                near && if same_size {
                    (h.size - g.size).abs() < g.size * 0.15 && (mid(h) - mid(g)).abs() < g.size * 0.3
                } else {
                    g.size < h.size * 0.85 && mid(g) > mid(h) + h.size * 0.12 && g.bbox[1] < h.bbox[3]
                }
            })
            .min_by(|a, b| (g.bbox[0] - a.bbox[2]).abs().total_cmp(&(g.bbox[0] - b.bbox[2]).abs()))
    };
    let next_of = |g: &Glyph| -> Option<&Glyph> {
        glyphs
            .iter()
            .filter(|h| !std::ptr::eq(*h, g) && (h.size - g.size).abs() < g.size * 0.15 && (mid(h) - mid(g)).abs() < g.size * 0.3)
            .filter(|h| h.bbox[0] - g.bbox[2] > -0.5 && h.bbox[0] - g.bbox[2] < g.size * 0.3)
            .min_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]))
    };
    let word_before = |host: &Glyph| -> String {
        let mut w = vec![host.text.as_str()];
        let mut cur = host;
        while let Some(p) = left_of(cur, true).filter(|p| p.text.chars().all(char::is_alphabetic)) {
            w.push(p.text.as_str());
            cur = p;
            if w.len() > 30 {
                break;
            }
        }
        w.reverse();
        w.concat()
    };
    let mut runs: Vec<(Vec<&Glyph>, String, f64)> = Vec::new();
    // The larger, lower glyph right after a run: a run that wrapped to the start of a line has no host before it.
    let after = |g: &Glyph| -> Option<&Glyph> {
        glyphs
            .iter()
            .filter(|h| !std::ptr::eq(*h, g) && !h.text.trim().is_empty() && g.size < h.size * 0.85 && mid(g) > mid(h) + h.size * 0.12 && g.bbox[1] < h.bbox[3])
            .filter(|h| h.bbox[0] - g.bbox[2] > -0.5 && h.bbox[0] - g.bbox[2] < h.size * 0.5)
            .min_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]))
    };
    for g in glyphs.iter().filter(|g| digit(g)) {
        if left_of(g, true).is_some_and(num_part) {
            continue; // inside a run that started earlier
        }
        let mut run = vec![g];
        while let Some(n) = next_of(run[run.len() - 1]).filter(|n| num_part(n)) {
            run.push(n);
            if run.len() > 20 {
                break;
            }
        }
        // A run starts at a raised digit right after a larger glyph, or at a line start before one.
        let host = left_of(g, false);
        let line_start = host.is_none() && left_of(g, true).is_none() && !glyphs.iter().any(|h| h.bbox[2] <= g.bbox[0] + 0.5 && g.bbox[0] - h.bbox[2] < h.size * 1.5 && (mid(h) - mid(g)).abs() < h.size * 0.8 && !std::ptr::eq(h, g));
        let Some(host) = host.or_else(|| if line_start { after(run[run.len() - 1]) } else { None }) else { continue };
        let charge = next_of(run[run.len() - 1]).is_some_and(|n| !n.text.is_empty() && n.text.chars().all(|c| "+−-".contains(c)));
        let word = if host.bbox[2] <= g.bbox[0] + 0.5 && host.text.chars().all(char::is_alphabetic) { word_before(host) } else { String::new() };
        let unit = ["m", "cm", "mm", "km", "µm", "μm", "um", "nm", "s", "g", "kg", "l"].contains(&word.as_str());
        if !charge && !unit {
            runs.push((run, word, mid(host)));
        }
    }
    // An author list: several names on one line, each followed by its affiliation number.
    let named = |y: f64| runs.iter().filter(|(_, w, m)| (m - y).abs() < 2.0 && w.starts_with(char::is_uppercase)).count();
    let keep: Vec<bool> = runs.iter().map(|(_, _, m)| named(*m) < 2).collect();
    runs.into_iter().zip(keep).filter(|(_, k)| *k).map(|((r, _, _), _)| r).collect()
}

/// A line split at gaps wider than one em: table cells, or the parts of a line that
/// crosses both columns of a page.
fn cells<'a>(line: &[&'a Glyph]) -> Vec<Vec<&'a Glyph>> {
    let mut out: Vec<Vec<&Glyph>> = Vec::new();
    for (i, g) in line.iter().enumerate() {
        if i == 0 || g.bbox[0] - line[i - 1].bbox[2] > g.size.max(line[i - 1].size) {
            out.push(Vec::new());
        }
        out.last_mut().unwrap().push(*g);
    }
    out
}

/// "(ref." at the end of a line, its number at the start of the next line of the column
/// (or, at the foot of a column, of the first line of the next one).
fn split_ref_word(lines: &[Vec<&Glyph>], refs: &References) -> Vec<Spot> {
    static END: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let end = END.get_or_init(|| regex::Regex::new(r"(?:^|\W)[Rr]efs?\.?$").unwrap());
    let mut out = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        for part in cells(line) {
            if !end.is_match(line_string(&part).0.trim_end()) {
                continue;
            }
            let (x0, em) = (part[0].bbox[0], part[0].size.max(1.0));
            // Same size of text: a footer under the column's last line is not its next line.
            let body = |c: &Vec<&Glyph>| (c[0].size - part[0].size).abs() < 0.5;
            let below = lines.get(li + 1).and_then(|n| cells(n).into_iter().find(|c| (c[0].bbox[0] - x0).abs() < 3.0 * em && body(c)));
            let right = part.last().map_or(x0, |g| g.bbox[2]);
            let next_column = || lines.iter().flat_map(|l| cells(l)).find(|c| c[0].bbox[0] > right && body(c));
            let Some(next) = below.or_else(next_column) else { continue };
            let (t, map) = line_string(&next);
            let n = t.find(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '–' | '-' | ' '))).unwrap_or(t.len());
            let Some(nums) = number_list(t[..n].trim_end_matches([',', ' ', '–', '-'])) else { continue };
            let idx: Vec<usize> = nums.iter().filter_map(|k| refs.entries.iter().position(|e| e.number == Some(*k))).collect();
            let digits = t[..n].trim_end().chars().count();
            if idx.len() == nums.len() && digits > 0 && digits <= map.len() {
                out.push(Spot { bbox: union(&map[..digits]), refs: idx });
            }
        }
    }
    out
}

/// Bare numbers in a table's "Reference" column ("42,43", "45–47"): citations too.
/// The header must stand apart from the other column headers, and at least two cells
/// under it must be number lists that all point into the list.
fn table_citations(glyphs: &[Glyph], refs: &References) -> Vec<Spot> {
    let lines = crate::text::glyph_lines(glyphs);
    let mut out = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        for head in cells(line) {
            let (h, _) = line_string(&head);
            if !matches!(h.trim().to_lowercase().trim_end_matches('.'), "reference" | "references" | "ref" | "refs" | "source" | "sources") {
                continue;
            }
            let hb = union(&head);
            let em = head[0].size.max(1.0);
            let mut found = Vec::new();
            // The table ends at running text across the column (a footnote) or a wide gap.
            let mut last_top = hb[1];
            'rows: for below in lines.iter().skip(li + 1).take(60) {
                let top = below.iter().map(|g| g.bbox[3]).fold(f64::MIN, f64::max);
                if last_top - top > 4.0 * em {
                    break;
                }
                last_top = below.iter().map(|g| g.bbox[1]).fold(f64::MAX, f64::min);
                for cell in cells(below) {
                    let b = union(&cell);
                    if b[2] < hb[0] - 2.0 * em || b[0] > hb[2] + 2.0 * em {
                        continue;
                    }
                    if b[2] - b[0] > 3.0 * (hb[2] - hb[0]) {
                        break 'rows;
                    }
                    let (t, _) = line_string(&cell);
                    let Some(nums) = number_list(t.trim()) else { continue };
                    let idx: Vec<usize> = nums.iter().filter_map(|n| refs.entries.iter().position(|e| e.number == Some(*n))).collect();
                    if idx.len() == nums.len() {
                        found.push(Spot { bbox: b, refs: idx });
                    }
                }
            }
            if found.len() >= 2 {
                out.extend(found);
            }
        }
    }
    out
}

fn ref_word() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\b[Rr]efs?\.?\s*\d{1,3}(?:\s*[,–-]\s*\d{1,3})*").unwrap())
}

/// Citations on `page` that point into `refs`.
pub fn page_citations(doc: &Document, page: u32, refs: &References) -> Vec<Spot> {
    if refs.entries.is_empty() {
        return vec![];
    }
    let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { return vec![] };
    let mut out = Vec::new();
    // Superscripts count after the list too: Nature-style papers cite in a Methods section
    // printed after it (raised numbers are not part of reference entries).
    if refs.numbered {
        out.extend(table_citations(&glyphs, refs));
        out.extend(split_ref_word(&crate::text::glyph_lines(&glyphs), refs));
        for run in superscripts(&glyphs) {
            let text: String = run.iter().map(|g| g.text.as_str()).collect();
            let Some(nums) = number_list(text.trim_end_matches([',', '–', '-', '—'])) else { continue };
            let idx: Vec<usize> = nums.iter().filter_map(|n| refs.entries.iter().position(|e| e.number == Some(*n))).collect();
            if idx.len() == nums.len() {
                out.push(Spot { bbox: union(&run), refs: idx });
            }
        }
    }
    for line in crate::text::glyph_lines(&glyphs) {
        // Not inside the reference list itself.
        if let Some((hp, top)) = refs.start {
            if page > hp || page == hp && line[0].bbox[3] < top {
                continue;
            }
        }
        let (s, map) = line_string(&line);
        let chars: Vec<(usize, char)> = s.char_indices().collect();
        if refs.numbered {
            let by_number = |n: u32| refs.entries.iter().position(|e| e.number == Some(n));
            // "ref. 37", "refs 43–45" written in the text.
            for m in ref_word().find_iter(&s) {
                let (ci, cj) = (s[..m.start()].chars().count(), s[..m.end()].chars().count() - 1);
                let nums_at = m.as_str().find(|c: char| c.is_ascii_digit()).unwrap_or(0);
                let Some(nums) = number_list(&m.as_str()[nums_at..]) else { continue };
                let idx: Vec<usize> = nums.iter().filter_map(|n| by_number(*n)).collect();
                if idx.len() == nums.len() && cj < map.len() {
                    out.push(Spot { bbox: union(&map[ci..=cj]), refs: idx });
                }
            }
            for (ci, (_, open)) in chars.iter().enumerate() {
                let close = match open {
                    '[' => ']',
                    '(' => ')',
                    _ => continue,
                };
                let Some(cj) = chars[ci + 1..].iter().position(|(_, c)| *c == close).map(|k| ci + 1 + k) else { continue };
                let inner: String = chars[ci + 1..cj].iter().map(|(_, c)| c).collect();
                // "(ref. 4)", "(refs 4,5)" as well as "(4)".
                let t = inner.trim();
                let t = ["refs.", "refs", "ref.", "ref"].iter().find_map(|p| t.strip_prefix(p)).unwrap_or(t);
                let Some(nums) = number_list(t) else { continue };
                let idx: Vec<usize> = nums.iter().filter_map(|n| by_number(*n)).collect();
                // "(2004)" or "(1)" style numbers that are not references are ignored.
                if idx.len() == nums.len() && !(nums.len() == 1 && nums[0] > 1800) {
                    out.push(Spot { bbox: union(&map[ci..=cj]), refs: idx });
                }
            }
        } else {
            let lower = s.to_lowercase();
            for (k, e) in refs.entries.iter().enumerate() {
                if e.author.chars().count() < 3 || e.year.is_empty() {
                    continue;
                }
                let mut from = 0;
                while let Some(pos) = lower[from..].find(&e.author) {
                    let a = from + pos;
                    from = a + e.author.len();
                    if a > 0 && lower[..a].chars().last().is_some_and(|c| c.is_alphabetic()) {
                        continue;
                    }
                    // The year within 40 characters (e.g. "Sharp et al. (1999)", "Sharp and Chen 1999").
                    let window_end = (from + 40).min(lower.len());
                    let mut we = window_end;
                    while !lower.is_char_boundary(we) {
                        we -= 1;
                    }
                    let Some(yp) = lower[from..we].find(&e.year) else { continue };
                    let end = from + yp + e.year.len();
                    // "1999a" must not match a citation of "1999b".
                    if e.year.len() == 4 && lower[end..].chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
                        continue;
                    }
                    let (ci, cj) = (s[..a].chars().count(), s[..end].chars().count() - 1);
                    if cj < map.len() {
                        out.push(Spot { bbox: union(&map[ci..=cj]), refs: vec![k] });
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_helpers() {
        assert_eq!(numbered_prefix("12. S. K. Saxena, Science"), Some((12, "S. K. Saxena, Science")));
        assert_eq!(numbered_prefix("[3] Chao E.C.T."), Some((3, "Chao E.C.T.")));
        assert_eq!(numbered_prefix("1999 was"), None);
        assert_eq!(number_list("27, 28"), Some(vec![27, 28]));
        assert_eq!(number_list("9–12"), Some(vec![9, 10, 11, 12]));
        assert_eq!(number_list("Fig. 1"), None);
        assert_eq!(year_in("Sharp TG, Chen M (2004a) Title"), "2004a");
        assert_eq!(year_in("Science 288, 1632 (2000)."), "2000");
        assert_eq!(year_in("pressure of 12000 bar"), "");
        assert_eq!(year_in("Chao – Fahey ‐ 1961 ‐"), "1961");
        assert!(is_heading("References") && is_heading("REFERENCES AND NOTES") && !is_heading("References were checked"));
    }

    fn doc_with(lines_p1: &[(&str, f64, f64)], lines_p2: &[(&str, f64, f64)]) -> Document {
        let mut doc = crate::pages::blank_document(500.0, 700.0);
        crate::pages::insert_blank_page(&mut doc, 1, 500.0, 700.0).unwrap();
        let st = crate::stamp::TextStyle { size: 9.0, margin: 0.0, ..Default::default() };
        for (p, lines) in [(1, lines_p1), (2, lines_p2)] {
            for (t, x, y) in lines {
                crate::stamp::add_text_at(&mut doc, p, *x, *y, t, &st).unwrap();
            }
        }
        doc
    }

    #[test]
    fn numbered_references_and_citations() {
        let doc = doc_with(
            &[("Stishovite inverts at 48 GPa (9-12) and (27, 28).", 0.1, 0.1), ("It was found in 2004 (2004) as reported [3].", 0.1, 0.13)],
            &[("References and Notes", 0.1, 0.05), ("1. S. K. Saxena et al., Science 274, 1357 (1996).", 0.1, 0.08), ("2. L. Liu, Nature 258, 510 (1975).", 0.1, 0.1),
              ("3. E. C. T. Chao, Science 156, 192 (1967).", 0.1, 0.12), ("9. skipped", 0.1, 0.14)],
        );
        let refs = reference_list(&doc);
        assert!(refs.numbered);
        assert_eq!(refs.entries.len(), 3, "{:?}", refs.entries);
        assert_eq!((refs.entries[2].number, refs.entries[2].year.as_str(), refs.entries[2].page), (Some(3), "1967", 2));
        let spots = page_citations(&doc, 1, &refs);
        // "(9-12)" and "(27, 28)" point at entries that are not in this short list; "(2004)" is a year; "[3]" is a citation.
        assert_eq!(spots.len(), 1, "{spots:?}");
        assert_eq!(spots[0].refs, vec![2]);
    }

    #[test]
    fn superscript_citations() {
        let mut doc = doc_with(
            &[("found on Mars", 0.1, 0.1), ("area 5 um", 0.1, 0.2), ("as in ref. 2 and 3,000 m", 0.1, 0.3), ("same crater (ref.", 0.1, 0.4), ("3). In such case", 0.1, 0.42), ("for example, refs", 0.1, 0.6), ("1,2. According to these", 0.55, 0.1)],
            &[("References", 0.1, 0.05), ("1. P. Beck, Nature 435, 1071 (2005).", 0.1, 0.08), ("2. L. Liu, Nature 258, 510 (1975).", 0.1, 0.1),
              ("3. E. C. T. Chao, Science 156, 192 (1967).", 0.1, 0.12)],
        );
        // Small raised numbers right after "Mars" (Helvetica 9 pt: "found on Mars" is about 57 pt wide) and after "um".
        let st = crate::stamp::TextStyle { size: 6.0, margin: 0.0, ..Default::default() };
        crate::stamp::add_text_at(&mut doc, 1, 0.1 + 57.5 / 500.0, 0.096, "1,3", &st).unwrap();
        crate::stamp::add_text_at(&mut doc, 1, 0.1 + 39.5 / 500.0, 0.196, "2", &st).unwrap();
        let refs = reference_list(&doc);
        let spots = page_citations(&doc, 1, &refs);
        let mut got: Vec<Vec<usize>> = spots.iter().map(|s| s.refs.clone()).collect();
        got.sort();
        assert_eq!(got, vec![vec![0, 1], vec![0, 2], vec![1], vec![2]], "{spots:?}");
    }

    #[test]
    fn numbers_in_a_reference_column_of_a_table() {
        let refs_page: &[(&str, f64, f64)] = &[("References", 0.1, 0.05), ("1. P. Beck, Nature 435, 1071 (2005).", 0.1, 0.08), ("2. L. Liu, Nature 258, 510 (1975).", 0.1, 0.1),
            ("3. E. C. T. Chao, Science 156, 192 (1967).", 0.1, 0.12)];
        let table: &[(&str, f64, f64)] = &[("Meteorite", 0.1, 0.1), ("Reference", 0.6, 0.1), ("Zagami", 0.1, 0.13), ("1,2", 0.6, 0.13),
            ("Shergotty", 0.1, 0.16), ("3", 0.6, 0.16), ("Chassigny", 0.1, 0.19), ("This study", 0.6, 0.19),
            ("Footnote text running across the whole width of the table here.", 0.1, 0.22), ("2", 0.6, 0.25)];
        let doc = doc_with(table, refs_page);
        let refs = reference_list(&doc);
        let got: Vec<Vec<usize>> = page_citations(&doc, 1, &refs).iter().map(|s| s.refs.clone()).collect();
        assert_eq!(got, vec![vec![0, 1], vec![2]], "the 2 under the footnote is not a cell");
        // One number under a "Reference" heading is not enough to call it a table column.
        let doc = doc_with(&table[..4], refs_page);
        assert!(page_citations(&doc, 1, &reference_list(&doc)).is_empty());
    }

    #[test]
    fn author_year_references_and_citations() {
        let doc = doc_with(
            &[("as shown by Sharp et al. (1999) and later by Chen et al. 2004a.", 0.1, 0.1)],
            &[("References", 0.1, 0.05), ("Chen M, Sharp TG, El Goresy A (2004a) Shock vein", 0.1, 0.08), ("   minerals in Sixiangkou. Nature 375:1-3", 0.1, 0.1),
              ("Chen M, Sharp TG (2004b) Another paper. GCA 68:1-9", 0.1, 0.12), ("Sharp TG, El Goresy A, Wopenka B (1999) A post-stishovite", 0.1, 0.14),
              ("   SiO2 polymorph. Science 284:1511-1513", 0.1, 0.16)],
        );
        let refs = reference_list(&doc);
        assert!(!refs.numbered);
        assert_eq!(refs.entries.len(), 3, "{:?}", refs.entries.iter().map(|e| &e.text).collect::<Vec<_>>());
        assert!(refs.entries[0].text.ends_with("Nature 375:1-3"));
        assert_eq!((refs.entries[2].author.as_str(), refs.entries[2].year.as_str()), ("sharp", "1999"));
        let spots = page_citations(&doc, 1, &refs);
        let targets: Vec<usize> = spots.iter().flat_map(|s| s.refs.clone()).collect();
        assert_eq!(targets, vec![0, 2], "Chen 2004a → entry 0 (not 2004b); Sharp 1999 → entry 2: {spots:?}");
    }
}
