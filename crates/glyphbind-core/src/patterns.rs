//! Finding text by pattern (e-mail addresses, phone numbers, card numbers, dates, web
//! addresses, DOIs, or any regular expression) for Search & Redact, and turning web
//! addresses, DOIs and e-mail addresses in the text into clickable links.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Dictionary, Document, Object};
use regex::Regex;

use crate::error::{GlyphbindError, Result};
use crate::text::{group_lines, page_glyphs, reading_glyph_lines, Glyph};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    Email,
    Phone,
    /// 13–19 digit numbers that pass the Luhn check.
    CardNumber,
    /// US social security numbers (123-45-6789).
    Ssn,
    Date,
    Url,
    Doi,
}

impl Pattern {
    pub const ALL: [Pattern; 7] = [Pattern::Email, Pattern::Phone, Pattern::CardNumber, Pattern::Ssn, Pattern::Date, Pattern::Url, Pattern::Doi];

    /// email, phone, card, ssn, date, url, doi.
    pub fn from_name(name: &str) -> Option<Pattern> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "email" | "e-mail" => Pattern::Email,
            "phone" => Pattern::Phone,
            "card" | "credit-card" => Pattern::CardNumber,
            "ssn" => Pattern::Ssn,
            "date" | "dates" => Pattern::Date,
            "url" | "web" => Pattern::Url,
            "doi" => Pattern::Doi,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Pattern::Email => "E-mail addresses",
            Pattern::Phone => "Phone numbers",
            Pattern::CardNumber => "Credit card numbers",
            Pattern::Ssn => "Social security numbers",
            Pattern::Date => "Dates",
            Pattern::Url => "Web addresses",
            Pattern::Doi => "DOIs",
        }
    }

    pub fn regex(self) -> Regex {
        const MONTH: &str = "jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec";
        let src = match self {
            Pattern::Email => r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}".to_string(),
            // International (+91 3222 255221), area code in brackets ((212) 555-1212), or
            // 3-3-4 digits with one kind of separator (212-555-1212, 212.555.1212). Looser
            // forms match page ranges and ISSNs in reference lists.
            Pattern::Phone => r"\+\d{1,3}[\s.-]?(?:\(\d{1,5}\)|\d{1,5})[\s.-]?\d{3,4}[\s.-]?\d{3,6}\b|\(\d{2,5}\)\s?\d{3,4}[\s.-]\d{3,5}\b|\b\d{3}-\d{3}-\d{4}\b|\b\d{3}\.\d{3}\.\d{4}\b|\b\d{3} \d{3} \d{4}\b".to_string(),
            Pattern::CardNumber => r"\b\d(?:[ -]?\d){12,18}\b".to_string(),
            Pattern::Ssn => r"\b\d{3}-\d{2}-\d{4}\b".to_string(),
            Pattern::Date => format!(
                r"(?i)\b(?:\d{{1,2}}[/.-]\d{{1,2}}[/.-](?:\d{{4}}|\d{{2}})|\d{{4}}-\d{{2}}-\d{{2}}|\d{{1,2}}(?:st|nd|rd|th)?\s+(?:{MONTH})[a-z]*\.?,?\s+\d{{4}}|(?:{MONTH})[a-z]*\.?\s+\d{{1,2}}(?:st|nd|rd|th)?,?\s+\d{{4}})\b"
            ),
            // (Older DOIs have "<0231:FWS>2.0.CO;2" in them.)
            Pattern::Url => r"(?i)\b(?:https?://|www\.)(?:[^\s<>{}|\\^`]|<\d|>\d|>$)*".to_string(),
            Pattern::Doi => r"(?i)\b10\.\d{4,9}/(?:[^\s<>]|<\d|>\d|>$)*".to_string(),
        };
        Regex::new(&src).expect("built-in pattern")
    }

    /// Extra check on a regex hit (card numbers must pass Luhn; an address is more than its start).
    fn accept(self, s: &str) -> bool {
        match self {
            Pattern::CardNumber => luhn(s),
            Pattern::Url => s.trim_start_matches(|c| c != '/').len() > 2 || s.contains('.'),
            Pattern::Doi => !s.ends_with('/'),
            _ => true,
        }
    }

    /// Number patterns must not be part of a longer run of digit groups
    /// (a phone number inside a card number, a date inside a table row of numbers).
    fn isolated(self) -> bool {
        matches!(self, Pattern::Phone | Pattern::CardNumber | Pattern::Ssn | Pattern::Date)
    }
}

fn luhn(s: &str) -> bool {
    let digits: Vec<u32> = s.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let sum: u32 = digits.iter().rev().enumerate().map(|(i, &d)| if i % 2 == 1 { if d * 2 > 9 { d * 2 - 9 } else { d * 2 } } else { d }).sum();
    sum.is_multiple_of(10)
}

/// Trailing punctuation that ends a sentence rather than a web address or DOI.
fn trim_tail(s: &str) -> &str {
    let mut t = s.trim_end_matches(['.', ',', ';', ':', '!', '?', '"', '\'', ']', '>', '*', '–', '—', '’', '”']);
    // A closing bracket belongs to the address only if it opened one.
    while t.ends_with(')') && t.matches('(').count() < t.matches(')').count() {
        t = t[..t.len() - 1].trim_end_matches(['.', ',', ';', ':']);
    }
    t
}

/// One hit: its text and one box per line it covers (user space).
#[derive(Debug, Clone)]
pub struct Hit {
    pub page: u32,
    pub text: String,
    pub rects: Vec<[f64; 4]>,
}

/// A line as text, each character's byte offset pointing back to its glyph (None for
/// the spaces put in at visible gaps).
pub(crate) struct LineText<'g> {
    pub(crate) glyphs: Vec<&'g Glyph>,
    pub(crate) text: String,
    owner: Vec<(usize, Option<usize>)>,
}

/// The page's lines in reading order, as text that maps back to glyph boxes.
pub(crate) fn page_lines(glyphs: &[Glyph]) -> Vec<LineText<'_>> {
    reading_glyph_lines(glyphs).into_iter().map(LineText::new).collect()
}

impl<'g> LineText<'g> {
    pub(crate) fn new(glyphs: Vec<&'g Glyph>) -> Self {
        let mut text = String::new();
        let mut owner = Vec::new();
        let visible = crate::text::word_gap(&glyphs);
        for (i, g) in glyphs.iter().enumerate() {
            if i > 0 {
                // (Not at a space of almost no width, 0.08 em at most: Springer breaks its DOIs up with
                // them. Words stand 0.14 em apart or more.)
                let gap = crate::text::gap_before(&glyphs, i);
                if gap > visible * g.size || g.space_before && gap > 0.12 * g.size {
                    owner.push((text.len(), None));
                    text.push(' ');
                }
            }
            for c in g.text.chars() {
                owner.push((text.len(), Some(i)));
                text.push(c);
            }
        }
        LineText { glyphs, text, owner }
    }

    /// `from..to` without the smaller letters at its ends: marks of footnotes ("rock" and a raised a).
    pub(crate) fn without_marks(&self, from: usize, to: usize) -> (usize, usize) {
        let sizes: Vec<(usize, f64)> = self.owner.iter().filter(|(b, _)| *b >= from && *b < to).filter_map(|(b, g)| g.map(|g| (*b, self.glyphs[g].size))).collect();
        let full = 0.8 * sizes.iter().map(|s| s.1).fold(0.0, f64::max);
        let Some(a) = sizes.iter().position(|s| s.1 >= full) else { return (from, to) };
        let b = sizes.iter().rposition(|s| s.1 >= full).unwrap_or(a);
        (sizes[a].0, sizes.get(b + 1).map_or(to, |s| s.0))
    }

    /// Boxes of the glyphs covering bytes `from..to`.
    pub(crate) fn boxes(&self, from: usize, to: usize) -> Vec<[f64; 4]> {
        let used: Vec<usize> = self.owner.iter().filter(|(b, _)| *b >= from && *b < to).filter_map(|(_, g)| *g).collect();
        match (used.first(), used.last()) {
            (Some(&a), Some(&b)) => group_lines(&self.glyphs[a..=b]).into_iter().map(|l| l.bbox).collect(),
            _ => vec![],
        }
    }
}

/// DOIs of publishers whose form is known, in full.
const WHOLE_DOI: &str = r"(?i)\b10\.(?:1029/\d{4}[a-z]{2}\d{6}|1016/(?:j\.[a-z]+\.\d{4}\.(?:\d\d\.\d{3}|\d{6})|s?\d{4}-\d{3}[\dx]\(\d\d\)\d{5}-[\dx])|1007/s\d{5}-\d{3}-\d{4}-[\dx]|1111/[a-z]+\.\d{5}|\d{4}/pnas\.\d{10})";

/// The same, broken off.
const PART_DOI: &str = r"(?i)\b10\.(?:1029/(?:\d{0,4}|\d{4}[a-z]{1,2}\d{0,5})|1016/(?:j\.[a-z]+\.[\d.]*|s?[\d-]*|s?\d{4}-\d{3}[\dx]\(?\d{0,2}\)?[\d-]*)|1130/\d{4}-\d{4}(?:\(\d*\)?\d*)?|1038/(?:nature\d{0,4}|n[a-z]+\d{0,2}))$";

/// How many bytes at the start of `next` (the line after) belong to `addr`, an address that
/// reaches the end of its line. `near`: that line stands right below (not on top of the next column).
fn continues(addr: &str, next: &str, near: bool) -> usize {
    static RE: std::sync::OnceLock<[Regex; 4]> = std::sync::OnceLock::new();
    let [other, whole, part, ending] = RE.get_or_init(|| {
        [
            // Something of its own: another address, the ISSN under a DOI, a dash for the same author.
            r"(?i)^(?:https?:|www\.|doi(?::|$)|page|\d{4}-\d{3}[\dx]/|and/or\b|[^\w./(-]|[./_-]\W)|©",
            // DOIs of a known form: complete, or broken off.
            WHOLE_DOI,
            PART_DOI,
            r"^(?:org|com|edu|gov|net|int|info|html?|pdf|php|aspx?|jsp|uk|jp|fr|cn|au|ca|ch|eu|nl|ru)$",
        ]
        .map(|r| Regex::new(r).expect("built-in pattern"))
    });
    let addr = crate::reference::plain_hyphens(addr);
    let addr = addr.as_str();
    let raw = &next[..next.find(' ').unwrap_or(next.len())];
    // "10.1130/0091-7613(2002)030<0231:FWS>2.0.CO;2" broken before, in or after its "<…>".
    let digit_after = |s: &str, c: char| s.strip_prefix(c).is_some_and(|r| r.starts_with(|d: char| d.is_ascii_digit()));
    if addr.contains("10.") && (digit_after(raw, '<') || addr.contains('<') && (!addr.contains('>') || addr.ends_with('>') && raw.contains(".CO")) || addr.ends_with(".0.") && raw.starts_with("CO;")) {
        return trim_tail(raw).len();
    }
    let word = trim_tail(raw);
    let alone = next.len() == raw.len();
    let digit = word.contains(|c: char| c.is_ascii_digit());
    let doi = addr.contains("10.") && addr.contains('/');
    // "12. Smith": the number of the next reference. Or that of the page, under an address or on top
    // of the next column. (But "…-821X(98)00157-" over "5, 2003.")
    let part = part.is_match(addr);
    let number = word.bytes().all(|b| b.is_ascii_digit()) && if part { !alone && word.len() <= 3 && !addr.ends_with('-') || alone && !near } else { !alone && word.len() <= 3 || !near || !doi || word.len() < 4 };
    if word.is_empty() || addr.ends_with([',', ';']) || number || other.is_match(raw) || whole.find(addr).is_some_and(|m| trim_tail(&addr[m.end()..]).is_empty()) {
        return 0;
    }
    let joined = if addr.ends_with('.') {
        // A capital after a final full stop starts the next sentence instead.
        !word.starts_with(|c: char| c.is_uppercase()) && (digit || word.contains(['/', '.']) || ending.is_match(word))
    } else if addr.ends_with(['/', '-', '_', '=', '?', '&', '#', '%', '~']) {
        !doi || digit || word.contains('/')
    } else {
        word.starts_with(['.', '/', '-', '_']) || word.contains('/') || digit && (near && alone || part)
    };
    if joined { word.len() } else { 0 }
}

/// Is the hyphen that `addr` ends a line on only the typesetter's ("creativecom-" over "mons.org")?
/// Host names seldom have one; those with an abbreviation before it do ("georem.mpch-mainz").
// ponytail: a rule of thumb, right in the five cases of 290 papers; no list of hosts.
fn soft_hyphen(addr: &str, next: &str) -> bool {
    let Some(a) = addr.strip_suffix('-').filter(|_| next.starts_with(|c: char| c.is_ascii_lowercase())) else { return false };
    let host = a.rsplit("//").next().unwrap_or(a);
    if host.contains('/') { a.ends_with("/down") && next.starts_with("load/") } else { host.rsplit('.').next().is_some_and(|l| l.contains(['a', 'e', 'i', 'o', 'u'])) }
}

/// The rest of a DOI broken off at the end of a page: on one of the first lines of the next page
/// (a running head may stand above), if it makes a whole one of it.
fn rest_on_next(doc: &Document, page: u32, addr: &str, whole: &Regex) -> Option<(String, Vec<[f64; 4]>)> {
    let glyphs = page_glyphs(doc, page + 1).ok()?;
    let lines = page_lines(&glyphs);
    lines.iter().take(8).find_map(|l| {
        let n = continues(addr, &l.text, true);
        let full = format!("{addr}{}", &l.text[..n]);
        (n > 0 && (whole.is_match(&full) || addr.ends_with("doi.org/") && l.text.starts_with("10."))).then(|| (full, l.boxes(0, n)))
    })
}

/// Every match of `re` on one page, line by line in reading order. With `wrap`, a match
/// that reaches the end of a line is joined with the address's continuation on the next
/// line (web addresses and DOIs are often broken that way). With `isolated`, a hit
/// touching more digits (across one space, dash or dot) is skipped.
pub fn find_regex(glyphs: &[Glyph], page: u32, re: &Regex, isolated: bool, wrap: bool, keep: impl Fn(&str) -> bool) -> Vec<Hit> {
    let lines: Vec<LineText> = reading_glyph_lines(glyphs).into_iter().map(LineText::new).collect();
    let mut out = Vec::new();
    let whole = Regex::new(WHOLE_DOI).expect("built-in pattern");
    // "978-3-319-98273-1_4Badhotiya", a chapter at Springer and the next author; "/5293-17(дата звернення".
    let glued = Regex::new(r"_\d{1,3}\p{Lu}\p{Ll}{3}|\([\p{Cyrillic}\p{Greek}]").expect("built-in pattern");
    // Bytes at the start of each line already used as the continuation of the line before.
    let mut used = vec![0; lines.len()];
    for (n, line) in lines.iter().enumerate() {
        let text = &line.text;
        for m in re.find_iter(text) {
            if m.start() < used[n] {
                continue;
            }
            // (Two addresses with no space between them.)
            let raw = m.as_str().get(8..).and_then(|r| r.find("http")).map_or(m.as_str(), |i| &m.as_str()[..i + 8]);
            // (Nor before the author of the next reference, or the year: "…-0103-7(2007)".)
            let raw = whole.find(raw).filter(|d| raw[d.end()..].starts_with(|c: char| c.is_alphabetic() || "(,".contains(c))).map_or(raw, |d| &raw[..d.end()]);
            let raw = glued.find(raw).map_or(raw, |g| &raw[..g.start() + g.as_str().find(char::is_uppercase).or(g.as_str().find('(')).unwrap_or(0)]);
            let mut s = trim_tail(raw).to_string();
            let end = m.start() + s.len();
            let mut rects = line.boxes(m.start(), end);
            if wrap && m.start() + raw.len() == text.len() {
                // (In a narrow column over three lines or more.)
                let mut whole = raw.to_string();
                for k in n + 1..lines.len().min(n + 5) {
                    let (above, next) = (&lines[k - 1], &lines[k]);
                    let near = above.glyphs.first().zip(next.glyphs.first()).is_some_and(|(a, b)| (0.0..2.2 * a.size).contains(&(a.bbox[1] - b.bbox[1])));
                    let len = continues(&whole, &next.text, near);
                    if len == 0 {
                        break;
                    }
                    if k == n + 1 {
                        rects = line.boxes(m.start(), m.end());
                    }
                    rects.extend(next.boxes(0, len));
                    used[k] = len;
                    if soft_hyphen(&whole, &next.text) {
                        whole.pop();
                    }
                    // (With the full stop the line ends on: the address may go on after it.)
                    whole.push_str(if next.text.contains(' ') { &next.text[..len] } else { &next.text });
                    s = trim_tail(&whole).to_string();
                    if next.text.contains(' ') {
                        break;
                    }
                }
            }
            if s.is_empty() || !keep(&s) {
                continue;
            }
            if isolated {
                let sep = [' ', '-', '.', '/'];
                let before = text[..m.start()].trim_end_matches(sep).chars().last();
                let after = text[end..].trim_start_matches(sep).chars().next();
                let digit_before = before.is_some_and(|c| c.is_ascii_digit()) && !text[..m.start()].ends_with(", ");
                if digit_before || after.is_some_and(|c| c.is_ascii_digit()) {
                    continue;
                }
            }
            if !rects.is_empty() {
                out.push(Hit { page, text: s, rects });
            }
        }
    }
    out
}

/// Hits on a page, those in the cropped-away part of a figure included: they are for redaction.
fn hits_on(doc: &Document, page: u32, find: impl Fn(&[Glyph]) -> Vec<Hit>) -> Vec<Hit> {
    let (seen, cropped) = crate::text::glyphs_and_cropped(doc, page).unwrap_or_default();
    let mut hits = find(&seen);
    hits.extend(find(&cropped));
    hits
}

/// Hits of a built-in pattern on every page.
pub fn find_pattern(doc: &Document, pattern: Pattern) -> Vec<Hit> {
    let re = pattern.regex();
    (1..=doc.get_pages().len() as u32).flat_map(|p| hits_on(doc, p, |g| find_regex(g, p, &re, pattern.isolated(), matches!(pattern, Pattern::Url | Pattern::Doi), |s| pattern.accept(s)))).collect()
}

/// Hits of a user's regular expression on every page.
pub fn find_custom(doc: &Document, expr: &str) -> Result<Vec<Hit>> {
    let re = Regex::new(expr).map_err(|e| GlyphbindError::InvalidArgument(format!("Not a valid pattern: {e}")))?;
    Ok((1..=doc.get_pages().len() as u32).flat_map(|p| hits_on(doc, p, |g| find_regex(g, p, &re, false, false, |_| true))).collect())
}

/// Where a recognised address points.
fn link_target(p: Pattern, s: &str) -> String {
    match p {
        Pattern::Email => format!("mailto:{s}"),
        Pattern::Doi => format!("https://doi.org/{}", crate::reference::doi_in_url(s)),
        _ if s.to_ascii_lowercase().starts_with("www.") => format!("https://{s}"),
        _ => crate::reference::doi_in_url(s).replace("doi.org10.", "doi.org/10."),
    }
}

/// Adds links over web addresses, DOIs and e-mail addresses printed in the text
/// (Acrobat's "Create links from URLs"). Text that already has a link is left alone.
/// Returns the number of links added.
pub fn link_addresses(doc: &mut Document) -> Result<usize> {
    let pages: Vec<(u32, lopdf::ObjectId)> = doc.get_pages().into_iter().collect();
    let mut added = 0;
    let [whole, part] = [WHOLE_DOI, PART_DOI].map(|r| Regex::new(r).expect("built-in pattern"));
    let cut_off = Regex::new(r"(?i)doi\.org/?(?:10\.\d{4,9}/?)?$|^https?://[^./]*/?$|[-_]$").expect("built-in pattern");
    for (page, id) in pages.iter().copied() {
        let glyphs = page_glyphs(doc, page)?;
        let mut existing: Vec<[f64; 4]> = crate::annotations::page_annots(doc, id)
            .iter()
            .filter_map(|o| o.as_reference().ok().and_then(|r| doc.get_dictionary(r).ok()))
            .filter(|d| d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Link".as_slice()))
            .filter_map(|d| d.get(b"Rect").and_then(Object::as_array).ok().map(|a| {
                let v: Vec<f64> = a.iter().filter_map(|n| n.as_float().ok().map(f64::from).or_else(|| n.as_i64().ok().map(|i| i as f64))).collect();
                if v.len() == 4 { [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])] } else { [0.0; 4] }
            }))
            .collect();
        // URLs first, so a DOI inside "https://doi.org/10…" is not linked twice.
        for p in [Pattern::Url, Pattern::Doi, Pattern::Email] {
            for hit in find_regex(&glyphs, page, &p.regex(), false, p != Pattern::Email, |s| p.accept(s)) {
                // (Box by box: the one around an address over two lines holds its neighbours too.)
                let linked = |r: &[f64; 4]| {
                    let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                    existing.iter().any(|e| cx >= e[0] && cx <= e[2] && cy >= e[1] && cy <= e[3])
                };
                if hit.rects.iter().any(linked) {
                    continue;
                }
                existing.extend(&hit.rects);
                let mut uri = link_target(p, &hit.text);
                // (Its rest was not found: such a link leads nowhere.)
                let no_doi = uri.to_lowercase().split_once("doi.org/").is_some_and(|(_, d)| !d.starts_with("10."));
                let mut parts = vec![(id, hit.rects)];
                if cut_off.is_match(&uri) || no_doi || part.is_match(&uri) && !whole.is_match(&uri) {
                    let Some((full, rects)) = pages.get(page as usize).and_then(|n| rest_on_next(doc, page, &hit.text, &whole).map(|(t, r)| (t, (n.1, r)))) else { continue };
                    uri = link_target(p, &full);
                    parts.push(rects);
                }
                for (id, rect) in parts.iter().flat_map(|(id, r)| r.iter().map(move |r| (*id, r))) {
                    let annot = Dictionary::from_iter(vec![
                        ("Type", Object::Name(b"Annot".to_vec())),
                        ("Subtype", Object::Name(b"Link".to_vec())),
                        ("Rect", Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect())),
                        ("Border", Object::Array(vec![0.into(), 0.into(), 0.into()])),
                        ("P", Object::Reference(id)),
                        ("A", Object::Dictionary(Dictionary::from_iter(vec![("S", Object::Name(b"URI".to_vec())), ("URI", Object::string_literal(uri.as_str()))]))),
                    ]);
                    // (On the page at once: what the next page starts with is linked then.)
                    let mut list = crate::annotations::page_annots(doc, id);
                    list.push(Object::Reference(doc.add_object(annot)));
                    doc.get_dictionary_mut(id)?.set("Annots", Object::Array(list));
                }
                added += 1;
            }
        }
    }
    Ok(added)
}

/// Every web-address link (page, address), as Acrobat's "View Web Links".
pub fn web_links(doc: &Document) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for (page, id) in doc.get_pages() {
        for o in crate::annotations::page_annots(doc, id) {
            let Some(d) = o.as_reference().ok().and_then(|r| doc.get_dictionary(r).ok()) else { continue };
            if d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link".as_slice()) {
                continue;
            }
            let uri = d.get(b"A").ok().and_then(|a| crate::inspect::deref(doc, a).as_dict().ok()).and_then(|a| a.get(b"URI").ok()).and_then(|u| u.as_str().ok());
            if let Some(u) = uri {
                out.push((page, String::from_utf8_lossy(u).into_owned()));
            }
        }
    }
    out
}

/// Removes every link annotation ("Remove All Links"). Returns how many.
pub fn remove_all_links(doc: &mut Document) -> Result<usize> {
    let mut n = 0;
    for (_, id) in doc.get_pages() {
        let list = crate::annotations::page_annots(doc, id);
        let kept: Vec<Object> = list.iter().filter(|o| o.as_reference().ok().and_then(|r| doc.get_dictionary(r).ok()).is_none_or(|d| d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link".as_slice()))).cloned().collect();
        if kept.len() != list.len() {
            n += list.len() - kept.len();
            doc.get_dictionary_mut(id)?.set("Annots", Object::Array(kept));
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_with(lines: &[&str]) -> Document {
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        for (i, l) in lines.iter().enumerate() {
            let style = crate::stamp::TextStyle { size: 10.0, margin: 40.0 + i as f64 * 20.0, ..Default::default() };
            let text = l.to_string();
            crate::stamp::stamp_pages(&mut doc, &[], crate::stamp::Anchor::TopLeft, &style, |_, _| text.clone()).unwrap();
        }
        doc
    }

    #[test]
    fn patterns_find_what_they_should() {
        let doc = page_with(&[
            "Contact someone@example.ac.in or +91 3222 255221 today.",
            "Card 4111 1111 1111 1111 but not 4111 1111 1111 1112; SSN 123-45-6789.",
            "Received 12 March 2021, accepted 2021-06-30; see https://doi.org/10.1016/j.epsl.2012.03.029.",
            "Also doi:10.1029/2022JE007323 and (www.example.org). Pages 275.5299.510, ISSN 1945-5100.",
            "Wrapped https://doi.org/10.1016/j.gca.",
            "2019.05.001 and https://doi.",
            "org/10.1186/s40645-025-00721-7 end.",
        ]);
        let texts = |p| find_pattern(&doc, p).into_iter().map(|h| h.text).collect::<Vec<_>>();
        assert_eq!(texts(Pattern::Email), ["someone@example.ac.in"]);
        assert_eq!(texts(Pattern::Phone), ["+91 3222 255221"]);
        assert_eq!(texts(Pattern::CardNumber), ["4111 1111 1111 1111"]);
        assert_eq!(texts(Pattern::Ssn), ["123-45-6789"]);
        assert_eq!(texts(Pattern::Date), ["12 March 2021", "2021-06-30"]);
        assert_eq!(texts(Pattern::Url), ["https://doi.org/10.1016/j.epsl.2012.03.029", "www.example.org", "https://doi.org/10.1016/j.gca.2019.05.001", "https://doi.org/10.1186/s40645-025-00721-7"]);
        assert!(texts(Pattern::Doi).contains(&"10.1029/2022JE007323".to_string()));
        let hits = find_custom(&doc, r"\bSSN \d+").unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].rects[0][2] > hits[0].rects[0][0]);
        assert!(find_custom(&doc, "(").is_err());
    }

    fn hits_of(line: &str, p: Pattern) -> Vec<String> {
        find_pattern(&page_with(&[line]), p).into_iter().map(|h| h.text).collect()
    }

    #[test]
    fn a_doi_broken_over_two_pages_is_linked_on_both() {
        let style = crate::stamp::TextStyle::default();
        let mut doc = page_with(&["Sci. Lett. 33, 45. https://doi.org/10.1016/0012-"]);
        crate::pages::insert_blank_page(&mut doc, 1, 612.0, 792.0).unwrap();
        crate::stamp::add_text_block(&mut doc, 2, 0.1, 0.1, &["Smith and others".into(), "821X(76)90156-4".into(), "Qin, L., 2008. Next".into()], &style, 14.0).unwrap();
        assert_eq!(link_addresses(&mut doc).unwrap(), 1);
        for id in doc.get_pages().into_values().collect::<Vec<_>>() {
            assert_eq!(crate::annotations::page_annots(&doc, id).len(), 1);
        }
    }

    #[test]
    fn addresses_over_the_line_end_are_whole() {
        let on = |addr: &str, next: &str| continues(addr, next, true);
        // Broken in the middle.
        assert_eq!(on("https://doi.org/10.1029/2003GC", "000553."), 6);
        assert_eq!(on("doi:10.1029/19", "99GL008425. Smith"), 10);
        assert_eq!(on("https://doi.org/10.1016/S0012-821X(98)", "00157-5"), 7);
        assert_eq!(on("https://doi.org/10.1093/", "petrology/egm053"), 16);
        assert_eq!(on("https://www.lpi.usra.edu/", "meteor for more"), 6);
        // What follows is something else.
        assert_eq!(on("http://dx.doi.org/10.1016/j.epsl.2015.03.057", "0012-821X/© 2015 Elsevier"), 0);
        assert_eq!(on("https://doi.org/10.1007/s00410-011-0675-7.", "van Kan Parker, M."), 0);
        assert_eq!(on("https://doi.org/10.1126/science.aaa1234.", "11. Smith, J."), 0);
        assert_eq!(on("http://www.ofm-research.org/publications.html.", "Acknowledgments"), 0);
        assert_eq!(on("http://www.ofm-research.org/publications.html.", "acknowledgments"), 0);
        assert_eq!(on("https://doi.org/10.1007/s00410-006-0098-z.", "––––––, 2007"), 0);
        assert_eq!(continues("doi:10.1007/s004100050230", "263", false), 0);
        assert_eq!(continues("https://doi.org/10.1016/0012-", "26", false), 0, "the number of the page");
        assert_eq!(on("doi:10.1130/0016-7606(1956)67[919:GOPRPI]2.0.", "CO;2."), 4);
        assert_eq!(on("www.nature.com/naturegeoscience", "41"), 0);
        assert_eq!(on("doi:10.1038/ngeo704", "41"), 0);
        // A hyphen of the typesetter's in a host name, and one that belongs to it.
        assert!(soft_hyphen("http://creativecom-", "mons.org/licenses/by/4.0/"));
        assert!(soft_hyphen("http://www.fchart.com/down-", "load/feht.pdf"));
        assert!(!soft_hyphen("http://georem.mpch-", "mainz.gwdg.de"));
        assert!(!soft_hyphen("https://doi.org/10.1111/j.1365-", "246X.1976.tb01253.x"));
        assert_eq!(on("doi:10.1038/ngeo2", "968"), 3);
        assert_eq!(on("https://doi.org/10.1002/jcc.21259,", "2009."), 0);
        assert_eq!(on("https://doi.org/10.1016/S0031-9201(03)00022-", "0, 2003."), 1);
        assert_eq!(hits_of("doi:10.1007/s10040-006-0103-7(2007).", Pattern::Doi), ["10.1007/s10040-006-0103-7"]);
        assert_eq!(continues("https://doi.org/10.1016/j.chemgeo.2021.120485", "Page23of25", true), 0);
        for lines in [["doi:10.1130/0091-7613(2002)030", "<0231:FWS>2.0.CO;2."], ["doi:10.1130/0091-7613(2002)030<0231:", "FWS>2.0.CO;2."], ["doi:10.1130/0091-7613(2002)030<0231:FWS>", "2.0.CO;2."], ["doi:10.1130/0091-7613(2002)030<0231:FWS>2.0.CO;2.", "Next"]] {
            let mut doc = page_with(&lines);
            assert_eq!(link_addresses(&mut doc).unwrap(), 1);
            assert_eq!(web_links(&doc)[0].1, "https://doi.org/10.1130/0091-7613(2002)030%3C0231:FWS%3E2.0.CO;2", "{lines:?}");
        }
        assert_eq!(hits_of("<https://example.org/a>", Pattern::Url), ["https://example.org/a"]);
        let glued = find_pattern(&page_with(&["https://doi.org/10.1073/pnas.1009338108Pang, R.L., 2018"]), Pattern::Doi);
        assert_eq!(glued[0].text, "10.1073/pnas.1009338108");
        assert_eq!(hits_of("Cham. https://doi.org/10.1007/978-3-319-98273-1_4Badhotiya, G. K.", Pattern::Url), ["https://doi.org/10.1007/978-3-319-98273-1_4"]);
        assert_eq!(link_target(Pattern::Url, "https://doi.org10.1016/j.fct.2010.10.002"), "https://doi.org/10.1016/j.fct.2010.10.002");
        assert_eq!(continues("doi:10.1007/s0041000", "50230", true), 5);
        // Over three lines, and one whose end is not there.
        let mut doc = page_with(&["https://doi.org/", "10.1016/j.gca.", "2012.03.001", "and https://doi.org/10.1098/"]);
        assert_eq!(link_addresses(&mut doc).unwrap(), 1);
        for part in ["https://doi.org/10.1016/0012-", "https://doi.org/2011-2016", "doi:10.1130/0091-7613", "https://doi.org/10.1016/j.epsl.2012.03"] {
            assert_eq!(link_addresses(&mut page_with(&[part, "Next"])).unwrap(), 0, "{part}");
        }
        for whole in ["https://doi.org/10.1016/0012-821X(76)90156-4", "doi:10.1016/j.chemgeo.2021.120485", "doi:10.1130/G30173A.1", "doi:10.1029/95JB01972"] {
            assert_eq!(link_addresses(&mut page_with(&[whole, "Next"])).unwrap(), 1, "{whole}");
        }
        // Only the start of it before the line end.
        let hits = |lines: &[&str], p| find_pattern(&page_with(lines), p).into_iter().map(|h| h.text).collect::<Vec<_>>();
        assert_eq!(hits(&["J Petrol 47:673. doi:10.1093/", "petrology/egi089", "Minerals 15, 1053. https://", "doi.org/10.3390/min15101053"], Pattern::Doi), ["10.1093/petrology/egi089", "10.3390/min15101053"]);
        assert_eq!(hits(&["Minerals 15, 1053. https://", "doi.org/10.3390/min15101053", "and https://"], Pattern::Url), ["https://doi.org/10.3390/min15101053"]);
        assert!(web_links(&doc).iter().all(|l| l.1 == "https://doi.org/10.1016/j.gca.2012.03.001"), "{:?}", web_links(&doc));
    }

    #[test]
    fn addresses_become_links_once() {
        let mut doc = page_with(&["See https://example.org/a_(b) and 10.1029/2022JE007323, mail a.b@c.org."]);
        assert_eq!(link_addresses(&mut doc).unwrap(), 3);
        assert_eq!(link_addresses(&mut doc).unwrap(), 0, "second run must not duplicate links");
        assert_eq!(web_links(&doc).len(), 3);
        let page = doc.get_pages()[&1];
        let uris: Vec<String> = crate::annotations::page_annots(&doc, page)
            .iter()
            .filter_map(|o| doc.get_dictionary(o.as_reference().ok()?).ok()?.get(b"A").ok()?.as_dict().ok()?.get(b"URI").ok()?.as_str().ok().map(|b| String::from_utf8_lossy(b).into_owned()))
            .collect();
        assert_eq!(uris, ["https://example.org/a_(b)", "https://doi.org/10.1029/2022JE007323", "mailto:a.b@c.org"]);
    }

    #[test]
    fn all_links_can_be_removed() {
        let mut doc = page_with(&["See https://example.org and 10.1029/2022JE007323"]);
        link_addresses(&mut doc).unwrap();
        assert_eq!(remove_all_links(&mut doc).unwrap(), 2);
        assert!(web_links(&doc).is_empty());
    }
}
