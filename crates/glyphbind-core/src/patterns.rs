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
            Pattern::Url => r"(?i)\b(?:https?://|www\.)[^\s<>{}|\\^`]+".to_string(),
            Pattern::Doi => r"(?i)\b10\.\d{4,9}/[^\s<>]+".to_string(),
        };
        Regex::new(&src).expect("built-in pattern")
    }

    /// Extra check on a regex hit (card numbers must pass Luhn).
    fn accept(self, s: &str) -> bool {
        match self {
            Pattern::CardNumber => luhn(s),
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
    let mut t = s.trim_end_matches(['.', ',', ';', ':', '!', '?', '"', '\'', ']', '>']);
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
        for (i, g) in glyphs.iter().enumerate() {
            if i > 0 {
                let prev = glyphs[i - 1];
                if g.bbox[0] - prev.bbox[2] > 0.2 * g.size.max(prev.size) {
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

    /// Boxes of the glyphs covering bytes `from..to`.
    pub(crate) fn boxes(&self, from: usize, to: usize) -> Vec<[f64; 4]> {
        let used: Vec<usize> = self.owner.iter().filter(|(b, _)| *b >= from && *b < to).filter_map(|(_, g)| *g).collect();
        match (used.first(), used.last()) {
            (Some(&a), Some(&b)) => group_lines(&self.glyphs[a..=b]).into_iter().map(|l| l.bbox).collect(),
            _ => vec![],
        }
    }
}

/// Whether an address ending a line goes on at the start of the next one (`next` is
/// that line's first word): it ended on a separator, or the next word looks like the
/// rest of an address rather than a word of prose.
fn continues(addr: &str, next: &str) -> bool {
    // A capital after a final full stop starts the next sentence instead.
    let sentence = addr.ends_with('.') && next.starts_with(|c: char| c.is_uppercase());
    !next.is_empty() && ((addr.ends_with(['/', '.', '-', '_', '=', '?', '&', '#', '%', '~']) && !sentence) || next.starts_with(['.', '/', '-', '_']) || next.contains('/'))
}

/// Every match of `re` on one page, line by line in reading order. With `wrap`, a match
/// that reaches the end of a line is joined with the address's continuation on the next
/// line (web addresses and DOIs are often broken that way). With `isolated`, a hit
/// touching more digits (across one space, dash or dot) is skipped.
pub fn find_regex(glyphs: &[Glyph], page: u32, re: &Regex, isolated: bool, wrap: bool, keep: impl Fn(&str) -> bool) -> Vec<Hit> {
    let lines: Vec<LineText> = reading_glyph_lines(glyphs).into_iter().map(LineText::new).collect();
    let mut out = Vec::new();
    // Bytes at the start of a line already used as the continuation of the line before.
    let mut skip_to = 0;
    for (n, line) in lines.iter().enumerate() {
        let text = &line.text;
        let mut next_skip = 0;
        for m in re.find_iter(text) {
            if m.start() < skip_to {
                continue;
            }
            let raw = m.as_str();
            let mut s = trim_tail(raw).to_string();
            let end = m.start() + s.len();
            let mut rects = line.boxes(m.start(), end);
            if wrap && m.end() == text.len() {
                if let Some(next) = lines.get(n + 1) {
                    let word_len = next.text.find(' ').unwrap_or(next.text.len());
                    let word = trim_tail(&next.text[..word_len]);
                    if continues(raw, word) {
                        s = format!("{raw}{word}");
                        rects = line.boxes(m.start(), m.end());
                        rects.extend(next.boxes(0, word.len()));
                        next_skip = word.len();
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
        skip_to = next_skip;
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
        Pattern::Doi => format!("https://doi.org/{s}"),
        _ if s.to_ascii_lowercase().starts_with("www.") => format!("https://{s}"),
        _ => s.to_string(),
    }
}

/// Adds links over web addresses, DOIs and e-mail addresses printed in the text
/// (Acrobat's "Create links from URLs"). Text that already has a link is left alone.
/// Returns the number of links added.
pub fn link_addresses(doc: &mut Document) -> Result<usize> {
    let pages: Vec<(u32, lopdf::ObjectId)> = doc.get_pages().into_iter().collect();
    let mut added = 0;
    for (page, id) in pages {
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
        let mut new_annots = Vec::new();
        // URLs first, so a DOI inside "https://doi.org/10…" is not linked twice.
        for p in [Pattern::Url, Pattern::Doi, Pattern::Email] {
            for hit in find_regex(&glyphs, page, &p.regex(), false, p != Pattern::Email, |_| true) {
                let r = hit.rects.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                if existing.iter().any(|e| cx >= e[0] && cx <= e[2] && cy >= e[1] && cy <= e[3]) {
                    continue;
                }
                existing.push(r);
                let uri = link_target(p, &hit.text);
                for rect in &hit.rects {
                    let annot = Dictionary::from_iter(vec![
                        ("Type", Object::Name(b"Annot".to_vec())),
                        ("Subtype", Object::Name(b"Link".to_vec())),
                        ("Rect", Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect())),
                        ("Border", Object::Array(vec![0.into(), 0.into(), 0.into()])),
                        ("P", Object::Reference(id)),
                        ("A", Object::Dictionary(Dictionary::from_iter(vec![("S", Object::Name(b"URI".to_vec())), ("URI", Object::string_literal(uri.as_str()))]))),
                    ]);
                    new_annots.push(Object::Reference(doc.add_object(annot)));
                }
                added += 1;
            }
        }
        if !new_annots.is_empty() {
            let mut list = crate::annotations::page_annots(doc, id);
            list.extend(new_annots);
            doc.get_dictionary_mut(id)?.set("Annots", Object::Array(list));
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
