//! Peer review of a manuscript: the line numbers printed in its margin, comments tied to
//! those lines, a reviewer report (major and minor points with "L42–45"), and a check of the
//! reference list (references never cited, DOIs that do not resolve, retracted papers).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;
use serde_json::Value;

use crate::citations::{page_citations, reference_list, Reference};
use crate::review::{comments, Comment};

/// Margin line numbers on `page`: (number, vertical centre in user space), top to bottom.
/// A number counts when it stands alone in the outer 18 % of the page and the numbers run
/// upwards down the page (so page numbers and table figures are not taken for them).
pub fn line_numbers(doc: &Document, page: u32) -> Vec<(u32, f64)> {
    let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { return vec![] };
    let width = doc
        .get_pages()
        .get(&page)
        .and_then(|id| crate::inspect::page_box(doc, *id, b"MediaBox"))
        .map(|b| b[2] - b[0])
        .unwrap_or(612.0);
    // On each line, the glyphs in the left (or right) margin, read as a number.
    let margin_number = |gs: &[&crate::text::Glyph]| -> Option<(u32, f64)> {
        let text: String = gs.iter().map(|g| g.text.trim()).collect();
        let n = text.parse::<u32>().ok().filter(|n| *n > 0 && *n < 100_000)?;
        let g = gs.first()?;
        Some((n, (g.bbox[1] + g.bbox[3]) / 2.0))
    };
    // The digits at the start (or end) of a line, set apart from the text by a gap.
    let is_digit = |g: &&&crate::text::Glyph| g.text.trim().chars().all(|c| c.is_ascii_digit()) && !g.text.trim().is_empty();
    let mut found: Vec<(u32, f64)> = crate::text::glyph_lines(&glyphs)
        .into_iter()
        .filter_map(|l| {
            let gap = |a: &crate::text::Glyph, b: &crate::text::Glyph| b.bbox[0] - a.bbox[2] > a.size * 0.8;
            // Digits up to the first gap ("45" of "45   2020); …").
            let k = (0..l.len()).take_while(|&i| is_digit(&&l[i]) && (i == 0 || !gap(l[i - 1], l[i]))).count();
            let left = (k > 0 && l[0].bbox[2] < width * 0.18 && l.get(k).is_none_or(|n| gap(l[k - 1], n))).then(|| &l[..k]);
            let j = l.iter().rev().take_while(is_digit).count();
            let right = (j > 0 && j < l.len() && l[l.len() - j].bbox[0] > width * 0.82 && gap(l[l.len() - j - 1], l[l.len() - j])).then(|| &l[l.len() - j..]);
            left.and_then(margin_number).or_else(|| right.and_then(margin_number))
        })
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.dedup_by(|a, b| a.0 == b.0);
    // The longest run that increases down the page.
    let (mut best, mut run): (Vec<(u32, f64)>, Vec<(u32, f64)>) = (vec![], vec![]);
    for n in found {
        if run.last().is_some_and(|l| n.0 <= l.0 || n.0 - l.0 > 3) {
            if run.len() > best.len() {
                best = std::mem::take(&mut run);
            }
            run.clear();
        }
        run.push(n);
    }
    if run.len() > best.len() {
        best = run;
    }
    if best.len() >= 5 { best } else { vec![] }
}

/// The manuscript lines (first, last) a box `[x0, y0, x1, y1]` on the page covers.
pub fn lines_of(numbers: &[(u32, f64)], rect: [f64; 4]) -> Option<(u32, u32)> {
    let nearest = |y: f64| numbers.iter().min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs())).map(|n| n.0);
    let (a, b) = (nearest(rect[3] - 2.0)?, nearest(rect[1] + 2.0)?);
    Some((a.min(b), a.max(b)))
}

/// A comment's place in the report: "L42" or "L42–45", else "p. 3".
pub fn place(c: &Comment, numbers: &[(u32, f64)]) -> String {
    match lines_of(numbers, c.rect) {
        Some((a, b)) if a == b => format!("L{a}"),
        Some((a, b)) => format!("L{a}–{b}"),
        None => format!("p. {}", c.page),
    }
}

/// A major point: the comment starts with "Major" (or "M:"), or it is red.
fn is_major(c: &Comment) -> bool {
    let t = c.contents.trim_start().to_lowercase();
    t.starts_with("major") || t.starts_with("m:") || c.colour.eq_ignore_ascii_case("#FF0000")
}

fn strip_tag(s: &str) -> &str {
    let t = s.trim_start();
    for p in ["Major:", "major:", "MAJOR:", "Major", "M:", "Minor:", "minor:", "m:"] {
        if let Some(r) = t.strip_prefix(p) {
            return r.trim_start();
        }
    }
    t
}

/// A comment as one line of text: the words marked and what the comment says.
pub(crate) fn comment_body(c: &Comment) -> String {
    let text = strip_tag(&c.contents).replace('\n', " ");
    let quote = c.marked_text.split_whitespace().collect::<Vec<_>>().join(" ");
    match (text.is_empty(), quote.is_empty(), c.subtype.as_str()) {
        (true, false, "StrikeOut") => format!("Delete “{quote}”."),
        (false, false, "StrikeOut") => format!("Delete “{quote}”. {text}"),
        (true, false, _) => format!("“{quote}”"),
        (false, false, _) => format!("“{quote}”: {text}"),
        _ => text,
    }
}

/// A reviewer report in plain text, ready to paste into a journal's review form: a summary
/// placeholder, then major and minor comments in manuscript order, each with its line
/// numbers and the text it refers to.
pub fn reviewer_report(doc: &Document, title: &str) -> String {
    let mut numbers = std::collections::HashMap::new();
    let mut items: Vec<(bool, u32, f64, String)> = comments(doc)
        .into_iter()
        .filter(|c| !c.reply && (!c.contents.trim().is_empty() || !c.marked_text.trim().is_empty()))
        .map(|c| {
            let nums = numbers.entry(c.page).or_insert_with(|| line_numbers(doc, c.page));
            let at = place(&c, nums);
            (is_major(&c), c.page, -c.rect[3], format!("{at}: {}", comment_body(&c)))
        })
        .collect();
    items.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)));
    let mut out = format!("Review of: {title}\n\nSummary\n\n[What the manuscript does and your overall assessment.]\n");
    for (major, head) in [(true, "Major comments"), (false, "Minor comments")] {
        let list: Vec<&String> = items.iter().filter(|i| i.0 == major).map(|i| &i.3).collect();
        if list.is_empty() {
            continue;
        }
        out.push_str(&format!("\n{head}\n\n"));
        for (i, s) in list.iter().enumerate() {
            out.push_str(&format!("{}. {s}\n", i + 1));
        }
    }
    out
}

/// One finding of the reference check.
#[derive(Debug, Clone, PartialEq)]
pub struct RefIssue {
    /// Which reference: "[12]" or "smith 2004".
    pub what: String,
    pub problem: String,
    pub page: u32,
}

fn label(r: &Reference) -> String {
    match r.number {
        Some(n) => format!("[{n}]"),
        None => format!("{} {}", r.author, r.year),
    }
}

/// Checks the reference list. Without the internet: references never cited in the text.
/// With `online`, every DOI in the list is also looked up on Crossref (only the DOI is
/// sent): DOIs it does not know, and retracted or withdrawn papers.
pub fn check_references(doc: &Document, online: bool) -> crate::error::Result<Vec<RefIssue>> {
    let refs = reference_list(doc);
    if refs.entries.is_empty() {
        return Err(crate::error::GlyphbindError::InvalidArgument("No reference list found (no \"References\" heading)".into()));
    }
    let mut cited = vec![false; refs.entries.len()];
    for p in 1..=doc.get_pages().len() as u32 {
        for s in page_citations(doc, p, &refs) {
            for i in s.refs {
                if let Some(c) = cited.get_mut(i) {
                    *c = true;
                }
            }
        }
    }
    // Author–year citations broken across lines ("Stacey and / Kramers (1975)") or with a
    // two-word surname ("Le Bas et al."): the surname followed, within a few words, by the
    // year anywhere in the text before the list counts as a citation.
    if !refs.numbered {
        let (hp, _) = refs.start.unwrap_or((u32::MAX, 0.0));
        let mut text: String = (1..hp.min(doc.get_pages().len() as u32 + 1)).map(|p| crate::text::page_text(doc, p)).collect::<Vec<_>>().join(" ");
        if let Some(t) = (hp <= doc.get_pages().len() as u32).then(|| crate::text::page_text(doc, hp)) {
            let cut = t.to_lowercase().rfind("references").unwrap_or(t.len());
            text.push(' ');
            text.push_str(&t[..cut]);
        }
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        for (r, c) in refs.entries.iter().zip(cited.iter_mut()) {
            if *c || r.author.is_empty() || r.year.is_empty() {
                *c |= r.year.is_empty(); // no year to look for: not reported
                continue;
            }
            let pat = format!(r"\b{}\b.{{0,60}}?\b{}\b", regex::escape(&r.author), regex::escape(&r.year));
            *c = regex::Regex::new(&pat).is_ok_and(|re| re.is_match(&text));
        }
    }
    let mut out: Vec<RefIssue> = refs
        .entries
        .iter()
        .zip(&cited)
        .filter(|(_, c)| !**c)
        .map(|(r, _)| RefIssue { what: label(r), problem: "never cited in the text".into(), page: r.page })
        .collect();
    if online {
        for r in &refs.entries {
            let Some(doi) = crate::reference::find_doi(&r.text) else { continue };
            match crate::reference::crossref_get(&format!("https://api.crossref.org/works/{doi}")) {
                Ok(body) => {
                    if let Some(kind) = retraction(&body) {
                        out.push(RefIssue { what: label(r), problem: format!("{kind} (DOI {doi})"), page: r.page });
                    }
                }
                Err(e) if e.to_string().contains("no record") => out.push(RefIssue { what: label(r), problem: format!("DOI {doi} is not known to Crossref"), page: r.page }),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(out)
}

/// Checks a manuscript before submission, from its text (no internet):
/// - figures and tables mentioned but without a caption, captioned but never mentioned, or
///   first mentioned out of order (Figure 3 before Figure 2);
/// - abbreviations used several times but never defined in brackets, e.g. "(EBSD)";
/// - a unit written in more than one way (GPa and Gpa, µm and um, wt% and wt.%, °C and oC).
///
/// The last item is the word count of the text before the reference list.
pub fn check_manuscript(doc: &Document) -> Vec<RefIssue> {
    let n = doc.get_pages().len() as u32;
    let pages: Vec<String> = (1..=n).map(|p| crate::text::page_text(doc, p)).collect();
    let refs_at = reference_list(doc).start.map_or(u32::MAX, |(p, _)| p);
    let mut out = Vec::new();
    let issue = |what: String, problem: &str, page: u32| RefIssue { what, problem: problem.into(), page };

    // Figures and tables.
    // "Figure 2.", "Fig.1." (no space, as Elsevier prints it), "Table 3:", or "Table 1" alone on
    // its line with the title below it.
    let caption = regex::Regex::new(r"(?im)^\s*(fig(?:ure)?|table)\.?\s*(\d+)\s*(?:[.:|]|$)").unwrap();
    let mention = regex::Regex::new(r"(?i)\b(fig(?:ure)?s?|tables?)\.?\s+(\d+)").unwrap();
    for kind in ["Figure", "Table"] {
        let is = |w: &str| w.to_lowercase().starts_with(if kind == "Figure" { "fig" } else { "tab" });
        let mut captions: Vec<(u32, u32)> = Vec::new(); // (number, page)
        let mut mentions: Vec<(u32, u32)> = Vec::new(); // in reading order
        for (i, t) in pages.iter().enumerate() {
            let page = i as u32 + 1;
            let cap_spans: Vec<std::ops::Range<usize>> = caption.captures_iter(t).filter(|c| is(&c[1])).map(|c| {
                if let Ok(num) = c[2].parse() {
                    captions.push((num, page));
                }
                c.get(0).unwrap().range()
            }).collect();
            if page >= refs_at {
                continue;
            }
            for c in mention.captures_iter(t).filter(|c| is(&c[1])) {
                if cap_spans.iter().any(|s| s.contains(&c.get(0).unwrap().start())) {
                    continue; // the caption's own label
                }
                if let Ok(num) = c[2].parse() {
                    mentions.push((num, page));
                }
            }
        }
        let mut seen: Vec<u32> = Vec::new();
        for (num, page) in &mentions {
            if !seen.contains(num) {
                if let Some(max) = seen.iter().max() {
                    if *num < *max {
                        out.push(issue(format!("{kind} {num}"), &format!("first mentioned after {kind} {max}"), *page));
                    }
                }
                seen.push(*num);
            }
        }
        for (num, page) in &mentions {
            if !captions.iter().any(|(c, _)| c == num) && !out.iter().any(|i: &RefIssue| i.what == format!("{kind} {num}") && i.problem.contains("caption")) {
                out.push(issue(format!("{kind} {num}"), "mentioned but has no caption", *page));
            }
        }
        for (num, page) in &captions {
            if !mentions.iter().any(|(m, _)| m == num) {
                out.push(issue(format!("{kind} {num}"), "never mentioned in the text", *page));
            }
        }
    }

    // Abbreviations: two or more capitals (digits allowed), used at least twice, never in brackets.
    let body: String = pages.iter().take((refs_at.min(n + 1) as usize).saturating_sub(1).max(1)).cloned().collect::<Vec<_>>().join("\n");
    let abbr = regex::Regex::new(r"\b([A-Z][A-Z0-9]{1,6}s?)\b").unwrap();
    let mut counts: std::collections::BTreeMap<String, (usize, u32)> = Default::default();
    for (i, t) in pages.iter().enumerate().take((refs_at.min(n + 1) as usize).saturating_sub(1).max(1)) {
        for c in abbr.captures_iter(t) {
            let a = c[1].trim_end_matches('s').to_string();
            if a.chars().filter(|c| c.is_ascii_uppercase()).count() >= 2 {
                let e = counts.entry(a).or_insert((0, i as u32 + 1));
                e.0 += 1;
            }
        }
    }
    const KNOWN: &[&str] = &["DOI", "USA", "UK", "EU", "PDF", "II", "III", "IV", "VI", "VII", "VIII", "IX", "XI", "XII", "DNA", "RNA", "NASA", "CO2", "H2O", "AM", "PM", "SI", "ISBN", "ISSN", "URL", "PhD", "UTC", "GMT", "MS"];
    for (a, (count, page)) in counts {
        let roman = a.chars().all(|c| "IVXLC".contains(c));
        // Oxides and other formulas of one-letter elements (K2O, P2O5) are not abbreviations.
        let formula = a.chars().any(|c| c.is_ascii_digit()) && a.chars().filter(|c| c.is_alphabetic()).all(|c| "BCFHIKNOPSUVWY".contains(c));
        if count < 2 || roman || formula || KNOWN.contains(&a.as_str()) || a.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let defined = body.contains(&format!("({a})")) || body.contains(&format!("({a}s)")) || body.contains(&format!("({a};")) || body.contains(&format!("({a},"));
        if !defined {
            out.push(issue(a, "abbreviation used but never defined in brackets", page));
        }
    }

    // Units written in more than one way.
    let units: &[(&str, &[&str])] = &[
        ("GPa", &[r"\d\s?GPa\b", r"\d\s?(?:Gpa|GPA|gpa)\b"]),
        ("µm", &[r"\d\s?[µμ]m\b", r"\d\s?um\b"]),
        ("°C", &[r"\d\s?°C\b", r"\d\s?(?:oC|deg\.? ?C)\b"]),
        ("wt%", &[r"\bwt%", r"\bwt\.\s?%", r"\bwt %"]),
        ("cm−1", &[r"\d\s?cm[−-]1\b", r"\d\s?cm\^?-?1\b|\d\s?/cm\b"]),
    ];
    for (name, forms) in units {
        let found: Vec<(usize, u32)> = forms
            .iter()
            .enumerate()
            .filter_map(|(fi, f)| {
                let re = regex::Regex::new(f).ok()?;
                pages.iter().position(|t| re.is_match(t)).map(|p| (fi, p as u32 + 1))
            })
            .collect();
        if found.len() > 1 {
            out.push(issue((*name).into(), &format!("written in {} different ways", found.len()), found[1].1));
        }
    }
    let words = body.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count();
    out.push(issue("Length".into(), &format!("about {words} words before the reference list"), 1));
    out
}

/// The paper's reference list as BibTeX (for Zotero, JabRef, LaTeX). With `online`, entries
/// with a DOI are filled from Crossref; the rest become `@misc` entries holding the text as
/// printed, so nothing is lost.
pub fn references_bibtex(doc: &Document, online: bool) -> crate::error::Result<String> {
    let refs = reference_list(doc);
    if refs.entries.is_empty() {
        return Err(crate::error::GlyphbindError::InvalidArgument("No reference list found (no \"References\" heading)".into()));
    }
    let mut out = String::new();
    for (i, r) in refs.entries.iter().enumerate() {
        let doi = crate::reference::find_doi(&r.text);
        if let (true, Some(d)) = (online, &doi) {
            if let Ok(w) = crate::reference::lookup(d) {
                out.push_str(&w.bibtex());
                out.push('\n');
                continue;
            }
        }
        let key = format!("{}{}_{}", r.author.replace([' ', '\''], ""), r.year, i + 1);
        let esc = |s: &str| s.replace('&', "\\&").replace('%', "\\%").replace(['{', '}'], "");
        let mut fields = vec![format!("  note = {{{}}}", esc(&r.text))];
        if !r.year.is_empty() {
            fields.push(format!("  year = {{{}}}", r.year.trim_end_matches(char::is_alphabetic)));
        }
        if let Some(d) = doi {
            fields.push(format!("  doi = {{{d}}}"));
        }
        out.push_str(&format!("@misc{{{key},\n{}\n}}\n\n", fields.join(",\n")));
    }
    Ok(out)
}

/// "Retracted", "Withdrawn" or "Expression of concern" when Crossref's record of a work
/// says it was updated so (Crossref carries the Retraction Watch data).
pub fn retraction(crossref_json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(crossref_json).ok()?;
    let m = v.get("message").unwrap_or(&v);
    m.get("updated-by")?.as_array()?.iter().find_map(|u| match u.get("type")?.as_str()? {
        "retraction" => Some("Retracted".to_string()),
        "expression_of_concern" => Some("Expression of concern".to_string()),
        "withdrawal" => Some("Withdrawn".to_string()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_tags_and_retractions() {
        let nums: Vec<(u32, f64)> = (0..10).map(|i| (40 + i, 700.0 - 20.0 * i as f64)).collect();
        assert_eq!(lines_of(&nums, [100.0, 655.0, 300.0, 702.0]), Some((40, 42)));
        assert_eq!(lines_of(&[], [0.0; 4]), None);
        assert_eq!(retraction(r#"{"message":{"updated-by":[{"type":"retraction"}]}}"#).as_deref(), Some("Retracted"));
        assert_eq!(retraction(r#"{"message":{}}"#), None);
        assert_eq!(strip_tag("Major: unclear"), "unclear");
    }

    #[test]
    fn report_cites_manuscript_lines() {
        use crate::annotations::{add_text_markup, TextMarkup};
        use crate::stamp::{add_text_block, TextStyle};
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        let st = TextStyle { size: 11.0, ..Default::default() };
        let nums: Vec<String> = (41..=50).map(|n| n.to_string()).collect();
        let text: Vec<String> = (41..=50).map(|n| format!("Sentence number {n} of the manuscript")).collect();
        add_text_block(&mut doc, 1, 0.05, 0.1, &nums, &st, 20.0).unwrap();
        add_text_block(&mut doc, 1, 0.25, 0.1, &text, &st, 20.0).unwrap();
        let found = line_numbers(&doc, 1);
        assert_eq!(found.iter().map(|n| n.0).collect::<Vec<_>>(), (41..=50).collect::<Vec<_>>());
        let glyphs = crate::text::page_glyphs(&doc, 1).unwrap();
        let hit = crate::text::find_on_page(&glyphs, "Sentence number 43");
        add_text_markup(&mut doc, 1, &hit, TextMarkup::Highlight, [1.0, 1.0, 0.0], "Major: needs a citation", "R2").unwrap();
        let r = reviewer_report(&doc, "Test");
        assert!(r.contains("Major comments\n\n1. L43: “Sentence number 43”: needs a citation"), "{r}");
        assert!(!r.contains("Minor comments"), "{r}");
    }

    #[test]
    fn manuscript_checks() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let lines = [
            "Shock veins were mapped by EBSD and Raman (see Fig. 2). EBSD shows ringwoodite at 20 GPa and 5 um grains.",
            "Fig. 1 shows the sample; Table 3 lists data. XRD and XRD again; pressure 18 Gpa; 3 µm.",
            "Figure 1. The sample.",
            "Figure 2. The vein.",
            "Figure 4. Never mentioned.",
            "As Elsevier prints them: Fig. 5 and Table 6 are cited, K2O and K2O are oxides.",
            "Fig.5. A caption without a space.",
            "Table 6",
            "The table's title on the next line.",
        ];
        crate::stamp::add_text_block(&mut doc, 1, 0.05, 0.05, &lines.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &crate::stamp::TextStyle { size: 9.0, ..Default::default() }, 12.0).unwrap();
        let found: Vec<String> = check_manuscript(&doc).into_iter().map(|i| format!("{}: {}", i.what, i.problem)).collect();
        let has = |s: &str| found.iter().any(|f| f.starts_with(s));
        assert!(has("Figure 1: first mentioned after Figure 2"), "{found:?}");
        assert!(has("Table 3: mentioned but has no caption"), "{found:?}");
        assert!(has("Figure 4: never mentioned"), "{found:?}");
        assert!(has("EBSD: abbreviation"), "{found:?}");
        assert!(has("XRD: abbreviation"), "{found:?}");
        assert!(has("GPa: written in 2"), "{found:?}");
        assert!(has("µm: written in 2"), "{found:?}");
        assert!(has("Length:"), "{found:?}");
        assert!(!has("Figure 2: never"), "{found:?}");
        assert!(!has("Figure 5:"), "Fig.5. is a caption: {found:?}");
        assert!(!has("Table 6:"), "Table 6 alone on its line is a caption: {found:?}");
        assert!(!has("K2O:"), "an oxide, not an abbreviation: {found:?}");
    }
}
