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
    let [x0, _, x1, _] = doc.get_pages().get(&page).map_or([0.0, 0.0, 612.0, 792.0], |id| crate::stamp::page_frame(doc, *id).0);
    let (inner, outer) = (x0 + (x1 - x0) * 0.18, x0 + (x1 - x0) * 0.82);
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
            let left = (k > 0 && l[0].bbox[2] < inner && l.get(k).is_none_or(|n| gap(l[k - 1], n))).then(|| &l[..k]);
            let j = l.iter().rev().take_while(is_digit).count();
            let right = (j > 0 && j < l.len() && l[l.len() - j].bbox[0] > outer && gap(l[l.len() - j - 1], l[l.len() - j])).then(|| &l[l.len() - j..]);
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

/// Science and Nature number their thanks with the references: "30. We thank Y. Tatsumi …".
fn is_thanks(text: &str) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^\s*[\[(]?\d{1,3}[\]).]*\s+(?:We (?:are|thank|acknowledge|gratefully|deeply mourn|dedicate)|I thank|Thanks|Supported by|Acknowledg|(?:This|The|Our) (?:work|research|study|paper) (?:was|is|has))").unwrap()).is_match(text)
}

fn label(r: &Reference) -> String {
    match r.number {
        Some(n) => format!("[{n}]"),
        None if !r.label.is_empty() => format!("[{}]", r.label),
        None => {
            // The author is kept in small letters, for comparing: "van der berg" → "van der Berg".
            let at = r.author.rfind(' ').map_or(0, |i| i + 1);
            let mut start = true;
            let name: String = r.author[at..].chars().map(|c| if std::mem::replace(&mut start, c == '-') { c.to_ascii_uppercase() } else { c }).collect();
            format!("{}{name} {}", &r.author[..at], r.year)
        }
    }
}

/// Whether the text (small letters, on one line) cites the paper of `author` and `year`: the name
/// and, within a few words, the year. One the list prints without a letter may have it in the text.
fn cites(texts: &[String], author: &str, year: &str) -> bool {
    static PENDING: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // Cited before it was out: "Porter & White (in press)", "Reid et al. submitted".
    let pending = PENDING.get_or_init(|| regex::Regex::new(r"^(?: et al\.?|(?: and| &) [^\s;()]+)?,? \(?(?:in press|submitted|in review|in revision)\b").unwrap());
    let name = regex::Regex::new(&format!(r"(?:^|\PL){}\b", regex::escape(author).replace(' ', " ?")));
    name.is_ok_and(|name| {
        texts.iter().any(|t| {
            name.find_iter(t).any(|m| {
                let after = &t[m.end()..];
                let end = after.char_indices().nth(68).map_or(after.len(), |(i, _)| i);
                pending.is_match(after) || crate::citations::cited_year(&after[..end], year).is_some()
            })
        })
    })
}

/// Whether the text cites "Chen et al. 1996" where the list has 1996a and 1996b.
/// A citation with the foot of a page, a running head or a table between its name and its year:
/// a line ends with "(Rabinowicz et al.," and one of those after it begins with "2002)".
fn cites_apart(lines: &[String], author: &str, year: &str) -> bool {
    let open = regex::Regex::new(&format!(r"(?:^|\PL){}(?: et al\.?,?| and| &|,)?$", regex::escape(author).replace(' ', " ?")));
    open.is_ok_and(|open| lines.iter().enumerate().filter(|(_, l)| open.is_match(l)).any(|(i, l)| lines[i + 1..].iter().take(150).any(|n| cites(&[format!("{l} {n}")], author, year))))
}

fn cites_without_letter(texts: &[String], author: &str, year: &str) -> bool {
    let bare = year.trim_end_matches(char::is_alphabetic);
    bare != year && regex::Regex::new(&format!(r"(?:^|\PL){}\b[^;)]{{0,40}}\b{bare}(?:[^a-z0-9]|$)", regex::escape(author).replace(' ', " ?"))).is_ok_and(|r| texts.iter().any(|t| r.is_match(t)))
}

/// Checks the reference list. Without the internet: references never cited in the text.
/// With `online`, every DOI in the list is also looked up on Crossref (only the DOI is
/// sent): DOIs it does not know, and retracted or withdrawn papers.
pub fn check_references(doc: &Document, online: bool) -> crate::error::Result<Vec<RefIssue>> {
    let mut refs = reference_list(doc);
    if refs.entries.is_empty() {
        return Err(no_list(doc));
    }
    // (Some mix brackets and raised numbers: here both count.)
    refs.in_brackets = false;
    let mut cited = vec![false; refs.entries.len()];
    let mut no_letter = vec![false; refs.entries.len()];
    for spots in crate::text::by_page(1..=doc.get_pages().len() as u32, |p| page_citations(doc, p, &refs)) {
        for s in spots {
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
        let mut text: String = crate::text::by_page(1..hp.min(doc.get_pages().len() as u32 + 1), |p| crate::text::page_text(doc, p)).join(" ");
        if let Some(t) = (hp <= doc.get_pages().len() as u32).then(|| crate::text::page_text(doc, hp)) {
            let cut = t.to_lowercase().rfind("references").unwrap_or(t.len());
            text.push(' ');
            text.push_str(&t[..cut]);
        }
        let lines: Vec<String> = text.lines().map(|l| crate::reference::to_ascii(&crate::citations::plain(l)).trim().to_string()).filter(|l| !l.is_empty()).collect();
        let text = crate::citations::plain(&text.split_whitespace().collect::<Vec<_>>().join(" "));
        // A name divided at a line's end: "Holda- way", "Zicovich- Wilson".
        // Without accents: "Trønnes" in the text is "Trönnes" in the list.
        let text = crate::reference::to_ascii(&text);
        let texts = [text.replace("- ", ""), text.replace("- ", "-"), text];
        for ((r, c), l) in refs.entries.iter().zip(cited.iter_mut()).zip(no_letter.iter_mut()) {
            if !r.label.is_empty() {
                continue;
            }
            if *c || r.author.chars().count() < 2 || r.year.is_empty() {
                *c = true; // no name or no year to look for: not reported
                continue;
            }
            let author = crate::reference::to_ascii(&r.author);
            *c = cites(&texts, &author, &r.year) || cites_apart(&lines, &author, &r.year);
            *l = !*c && cites_without_letter(&texts, &author, &r.year);
        }
    }
    // Among entries that begin with a name, one that does not ("Kronika krajowa, Opieka 1930") has
    // none to look for. And when no number at all is cited, the citations are not in a known form.
    let named: Vec<bool> = refs.entries.iter().map(|r| !r.label.is_empty() || r.number.is_some() || crate::citations::begins_with_author(&r.text)).collect();
    if named.iter().filter(|n| **n).count() >= 3 {
        cited.iter_mut().zip(&named).for_each(|(c, n)| *c |= !n);
    }
    if refs.numbered && refs.entries.len() >= 5 && !cited.contains(&true) {
        cited.fill(true);
    }
    let mut out: Vec<RefIssue> = refs
        .entries
        .iter()
        .zip(cited.iter().zip(&no_letter))
        .filter(|(r, (c, _))| !**c && !is_thanks(&r.text))
        .map(|(r, (_, l))| RefIssue { what: label(r), problem: if *l { format!("cited in the text as {}, without its letter", r.year.trim_end_matches(char::is_alphabetic)) } else { "never cited in the text".into() }, page: r.page })
        .collect();
    if online {
        for r in &refs.entries {
            let Some(doi) = crate::reference::find_doi(&r.text) else { continue };
            match crate::reference::crossref_get(&format!("https://api.crossref.org/works/{}", crate::reference::doi_in_url(&doi))) {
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

/// A manuscript's line numbers are no part of its text: "148 Table 1".
pub(crate) fn drop_line_numbers(doc: &Document, page: u32, lines: &mut Vec<crate::text::TextLine>) {
    let numbers = line_numbers(doc, page);
    for l in lines.iter_mut().filter(|_| !numbers.is_empty()) {
        let t = l.text.trim_start();
        let k = t.bytes().take_while(u8::is_ascii_digit).count();
        if t[..k].parse().is_ok_and(|n: u32| numbers.iter().any(|x| x.0 == n)) {
            l.text = t[k..].trim_start().to_string();
        }
    }
    lines.retain(|l| !l.text.is_empty());
}

/// Checks a manuscript before submission, from its text (no internet):
/// - figures and tables mentioned but without a caption, captioned but never mentioned, or
///   mentioned out of order (Figure 3 before Figure 2);
/// - abbreviations used several times but never explained, e.g. "(EBSD)";
/// - a unit written in more than one way (GPa and Gpa, µm and um, wt% and wt.%).
///
/// Figures of other papers ("Fig. 3 of Smith et al.") and of a supplement are left alone, and so
/// are capitals that are no abbreviations: headings, addresses, sample names, formulas.
///
/// The last item is the word count of the text before the reference list.
pub fn check_manuscript(doc: &Document) -> Vec<RefIssue> {
    let n = doc.get_pages().len() as u32;
    let pages: Vec<(u32, Vec<crate::text::TextLine>)> = crate::text::by_page(1..=n, |p| {
        let mut lines = crate::figures::caption_lines(&crate::text::page_glyphs(doc, p).unwrap_or_default());
        drop_line_numbers(doc, p, &mut lines);
        // (A list of figures, "Figure 2.1: The prism . . . . 12", is no text either.)
        lines.retain(|l| !l.text.is_empty() && !l.text.contains(". . . .") && !l.text.contains("......"));
        // (From here on every language's "Рис. 1" and "Tabla 2" are "Fig. 1" and "Table 2".)
        for l in &mut lines {
            l.text = match crate::figures::in_english(&l.text) {
                Some((english, _, _)) => english,
                None => crate::figures::mentions_in_english(&l.text),
            };
        }
        (p, lines)
    });
    let (heads, feet) = (crate::figures::running_heads(&pages), crate::figures::running_feet(&pages));
    // Whether line `i` goes on with a sentence, also where the lines stand far apart. (Never with
    // the running head: "24 Smith et al. / Chemie der Erde xxx" above "Table 8".)
    let runs_on = |page: u32, lines: &[crate::text::TextLine], i: usize| {
        !i.checked_sub(1).zip(heads.get(&page)).is_some_and(|(a, h)| lines[a].bbox[1] >= h - 1.0) && (crate::figures::runs_on(lines, i) || i.checked_sub(1).map(|a| (&lines[a], &lines[i])).is_some_and(|(a, l)| {
            (a.size - l.size).abs() < 0.3 && a.bbox[1] > l.bbox[1] && a.bbox[1] - l.bbox[1] < l.size * 3.0 && (a.bbox[0] - l.bbox[0]).abs() < l.size && a.text.split_whitespace().count() > 5 && a.text.trim_end().ends_with(|c: char| c.is_lowercase() || c == ',' || c == '(')
        }))
    };
    // (Not "… as shown in / Fig. 6. Additional spectra", which only looks like a caption.)
    let carried = |f: &crate::figures::Figure| pages.iter().filter(|p| p.0 == f.page).any(|(_, lines)| (0..lines.len()).any(|i| runs_on(f.page, lines, i) && lines[i].text.trim().starts_with(&f.label) && f.caption.starts_with(lines[i].text.trim())));
    let figures = crate::figures::find_figures(doc).into_iter().map(|mut f| {
        if let Some((english, _, _)) = crate::figures::in_english(&f.caption) {
            f.label = crate::figures::caption_label(&english).unwrap_or(f.label);
            f.caption = english;
        }
        f.caption = crate::figures::mentions_in_english(&f.caption);
        f
    });
    let figures: Vec<crate::figures::Figure> = figures.filter(|f| !carried(f)).collect();
    let refs = reference_list(doc);
    // The text, line by line, without running heads; whether it stands before the reference list
    // and whether it is part of a caption.
    let mut text: Vec<(u32, &str, bool, bool)> = Vec::new();
    let mut table_captions: Vec<(String, u32)> = Vec::new();
    let mut weak: Vec<(String, u32)> = Vec::new(); // "Fig. 3." at the start of a line
    let start = regex::Regex::new(r"^(?i:fig(?:ure)?|table)\.?\s*\d+\s*(?:[.:|]|$|\p{Lu})").unwrap();
    let small = regex::Regex::new(r"^(?:Fig(?:ure)?|FIG(?:URE)?|Table|TABLE)\.?\s*\d+\s+(\p{Ll}\w*)").unwrap();
    let both = regex::Regex::new(r"^(?i:figs?|figures?)\.? ?(\d+) ?(?:and|&|e|y|und|et|и|–|-) ?(\d+)\s*[.:–—-]\s*\p{Lu}").unwrap();
    let mut before = true;
    for (page, lines) in &pages {
        let mut in_caption = false;
        for (i, l) in lines.iter().enumerate() {
            if refs.start.is_some_and(|(p, y)| *page > p || *page == p && (l.bbox[3] - y).abs() < 2.0 && l.text.len() < 60) {
                before = false;
            }
            let t = l.text.trim().trim_start_matches(|c: char| "◂▸◀◄▶►▲▼".contains(c));
            // ("Table 1." and "Table 1. Continued" at the top of two pages are no running head.)
            if !start.is_match(t) && (heads.get(page).is_some_and(|h| l.bbox[1] >= h - 1.0) || feet.get(page).is_some_and(|f| l.bbox[3] <= f + 1.0)) {
                continue;
            }
            if let Some(label) = crate::tables::caption_label(t).filter(|_| !runs_on(*page, lines, i)) {
                // (A second "Table 2." is the end of a sentence.)
                if !table_captions.iter().any(|c| c.0 == label) {
                    table_captions.push((label, *page));
                    // (Its title is read on: "… of Shaw (1956, table 9) and Brown (1982, / table 4)".)
                    let title = t.trim_start_matches(|c: char| !c.is_ascii_digit()).trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
                    text.push((*page, title, before, true));
                    continue;
                }
            }
            // ("Fig. 2 log fO2 of the runs" is a caption, "Fig. 2 shows" and "Fig. 2 and" are not.)
            let title = small.captures(t).is_some_and(|c| !c[1].ends_with('s') && !["and", "or", "to", "in", "on", "at", "for", "we", "it", "can", "may", "also", "that", "show", "where", "which", "with", "of", "from"].contains(&&c[1]));
            // ("Figures 7 and 8. Yearly rain" is the caption of both.)
            if let Some(c) = both.captures(t).filter(|_| !runs_on(*page, lines, i)) {
                weak.extend([1, 2].map(|k| (format!("Fig. {}.", &c[k]), *page)));
            }
            if (start.is_match(t) || title) && !runs_on(*page, lines, i) {
                weak.push((t.chars().take(16).collect(), *page));
            }
            let starts = crate::figures::caption_label(t).is_some() && !runs_on(*page, lines, i);
            in_caption = (starts || in_caption) && figures.iter().any(|f| f.page == *page && f.caption.contains(t.trim_end_matches('-')));
            text.push((*page, t, before, in_caption));
        }
    }
    let mut out = Vec::new();
    let issue = |what: String, problem: &str, page: u32| RefIssue { what, problem: problem.into(), page };

    // Figures and tables. A number may have a chapter's: (15, 6) is "Figure 15.6", (3, 0) "Figure 3".
    type Number = (u32, u32);
    let re = |r: &str| regex::Regex::new(r).unwrap();
    let mention = re(r"(?i)\b(fig(?:ure)?|table)(s?)\.?\s*(?:(?:nr|no|n[°º]|№)\.?\s*)?(\d{1,3})(?:\.(\d{1,2})(?:\b|[a-z]\b))?");
    let first = re(r"^\D*(\d{1,3})(?:[.–-](\d{1,2})\b)?");
    let lettered = re(r"(?i)^(?:supp|ext|app)|^\D*\b(?:[A-Z]{1,2}-?|[A-Z]\.)\d");
    let number = |label: &str| -> Option<Number> { first.captures(label).filter(|_| !lettered.is_match(label)).and_then(|c| Some((c[1].parse().ok()?, c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0)))) };
    let panels = re(r"^\s*\(?[a-zA-Z](?:\s?[,–—-]\s?[a-zA-Z]\b)*\)?(?:[^\w]|$)");
    let next = re(r"^\s*(,\s*and|,|and|&|to|und|et|y|e|ve|dan|og|och|и|і|та|и|与|和|및|[–—-])\s*(?:(?i:figs?|figures?|tables?)\.?\s*)?(\d{1,3})(?:\.(\d{1,2}))?\b");
    let theirs = re(r"(?i)(?:\b(?:their|his|her|supplementary|mentary|suppl?\.|supporting|extended data|appendix)|\b(?:1[89]|20)\d\d[a-z]?\)?[,:]?(?: see| their| in)?|\bet al\.[,:]?)\s*$");
    let of_others = re(r"^(?:\s*(?:,|and|–|-)\s*\d{1,3}\b)*[a-zA-Z]?[a-z,()\s–-]{0,8}\b(?:of|in|from|by)\s+(?:the\s+)?(?:\p{Lu}\. ?){0,3}(?:(?i:refs?\b|reference|suppl|support|append|electronic|online)|\[|(?:(?:van|von|de|der|den|di|du|la|le) )*\p{Lu}[\p{L}’'-]+(?:,? et al|,? and \p{Lu}|,? & \p{Lu}|,? \(?(?:1[89]|20)\d\d))");
    let therein = re(r"^[a-z,()\s–-]{0,8}\b(?:therein|(?:in|of) (?:that|their|his|her) )");
    let goes_on = re(r"(?i)^[.:]?\s*[(\[]?cont(?:inued|['’]?d|\.)");
    let shown = |k: &str, (a, b): Number| if b == 0 { format!("{k} {a}") } else { format!("{k} {a}.{b}") };
    // Lines run on: "(Fig." and "3)" on the next one.
    let mut flow = String::new();
    let mut places: Vec<(usize, u32, bool, bool)> = Vec::new();
    for (page, t, before, caption) in &text {
        places.push((flow.len(), *page, *before, *caption));
        flow.push_str(t);
        flow.push(' ');
    }
    let place = |at: usize| places[places.partition_point(|p| p.0 <= at) - 1];
    let near = |from: usize, len: isize| -> &str {
        let mut to = if len < 0 { from.saturating_sub(len.unsigned_abs()) } else { (from + len as usize).min(flow.len()) };
        while !flow.is_char_boundary(to) {
            to += 1;
        }
        if len < 0 { &flow[to..from] } else { &flow[from..to] }
    };
    for kind in ["Figure", "Table"] {
        let is = |w: &str| w.to_lowercase().starts_with(if kind == "Figure" { "fig" } else { "tab" });
        let mut captions: Vec<(Number, u32)> = Vec::new();
        let labels: Vec<(String, u32)> = if kind == "Figure" { figures.iter().map(|f| (f.label.clone(), f.page)).collect() } else { table_captions.clone() };
        for (label, page) in labels {
            if let Some(num) = number(&label).filter(|num| !captions.iter().any(|c| c.0 == *num)) {
                captions.push((num, page));
            }
        }
        for (t, page) in weak.iter().filter(|(t, _)| kind == "Figure" && is(t)) {
            if let Some(num) = number(t).filter(|num| !captions.iter().any(|c| c.0 == *num)) {
                captions.push((num, *page));
            }
        }
        let captioned = |num: &Number| captions.iter().any(|(c, _)| c == num);
        // Every mention, with its page and whether it stands in the text itself; and the numbers
        // that may be another paper's or a supplement's.
        let mut mentions: Vec<(Number, u32, bool)> = Vec::new();
        let mut others: Vec<Number> = Vec::new();
        for c in mention.captures_iter(&flow).filter(|c| is(&c[1])) {
            let (all, (_, page, before, caption)) = (c.get(0).unwrap(), place(c.get(0).unwrap().start()));
            let before = before && !caption;
            let Ok(a) = c[3].parse::<u32>() else { continue };
            let num: Number = (a, c.get(4).and_then(|m| m.as_str().parse().ok()).unwrap_or(0));
            // ("Fig. 3.5 GPa" is no chapter.)
            let num = if num.1 > 0 && !captioned(&num) && captioned(&(a, 0)) { (a, 0) } else { num };
            let mut rest = near(all.end(), 90);
            // ("Table 3. (continued)" at the top of its next page, "Table 2018" where two columns met.)
            if goes_on.is_match(rest) || rest.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            let other = theirs.is_match(near(all.start(), -30)) || of_others.is_match(rest) || therein.is_match(rest);
            // (A caption's own label: "Fig. 3. Raman spectra".)
            if caption && start.is_match(near(all.start(), 40)) && captions.iter().any(|c| *c == (num, page)) && flow[..all.start()].ends_with(' ') && places.iter().any(|p| p.0 == all.start()) {
                continue;
            }
            if other {
                others.push(num);
                continue;
            }
            mentions.push((num, page, before));
            let mut last = num;
            loop {
                if let Some(p) = panels.find(rest) {
                    let end = p.as_str().trim_end_matches(|c: char| !c.is_alphabetic() && c != ')').len();
                    rest = &rest[end..];
                }
                let Some(m) = next.captures(rest) else { break };
                let Ok(b) = m[2].parse::<u32>() else { break };
                let num: Number = (b, m.get(3).and_then(|x| x.as_str().parse().ok()).unwrap_or(0));
                // ("Fig. 3, 20 grains")
                if !captioned(&num) || &m[1] == "," && c[2].is_empty() && !m[0].to_lowercase().contains(['f', 't']) {
                    break;
                }
                if matches!(&m[1], "–" | "—" | "-" | "to") && num.1 == 0 && last.1 == 0 && last.0 < num.0 && num.0 - last.0 < 40 {
                    mentions.extend((last.0 + 1..num.0).map(|k| ((k, 0), page, before)));
                }
                mentions.push((num, page, before));
                last = num;
                rest = &rest[m[0].len()..];
            }
        }
        // Out of order: the one that comes too early is named, not all those it passed over. (Where
        // the caption of another figure names one first, that counts as its first mention.)
        let mut seen: Vec<Number> = Vec::new();
        let mut passed: Vec<Number> = Vec::new();
        for (num, page, before) in &mentions {
            if !captioned(num) || seen.contains(num) {
                continue;
            }
            seen.push(*num);
            let mut later: Vec<Number> = mentions.iter().filter(|(m, _, b)| *b && m < num && captioned(m) && !seen.contains(m) && !passed.contains(m)).map(|m| m.0).collect();
            later.sort();
            later.dedup();
            if let (true, Some(first)) = (*before, later.first()) {
                let more = later.len() - 1;
                out.push(issue(shown(kind, *num), &format!("mentioned before {}{}", shown(kind, *first), if more > 0 { format!(" and {more} more") } else { String::new() }), *page));
                passed.extend(later);
            }
        }
        let at_a_start = |num: &Number| others.contains(num) || weak.iter().any(|(t, _)| is(t) && number(t) == Some(*num));
        let mut without: Vec<(Number, u32)> = Vec::new();
        for (num, page, before) in &mentions {
            if *before && num.0 > 0 && !captioned(num) && !at_a_start(num) && !without.iter().any(|w| w.0 == *num) {
                without.push((*num, *page));
            }
        }
        // Not one caption: the figures are in another file, or their captions are pictures.
        if captions.is_empty() && without.len() > 1 {
            out.push(issue(format!("{kind}s"), &format!("{} are mentioned, but this file has no captions for them", without.len()), without[0].1));
        } else {
            out.extend(without.iter().map(|(num, page)| issue(shown(kind, *num), "mentioned but has no caption", *page)));
        }
        for (num, page) in &captions {
            if !mentions.iter().any(|(m, _, _)| m == num) && !others.contains(num) {
                out.push(issue(shown(kind, *num), "never mentioned in the text", *page));
            }
        }
    }

    let words_of = |t: &str| t.split_whitespace().filter(|w| w.len() > 1 && w.chars().all(|c| c.is_lowercase() || ",.;:)-".contains(c))).count();
    let end_matter = re(r"(?i)^[\d. ]*(?:acknowledge?ments?|funding|author contributions?|credit author|data availab|declaration|conflicts? of interest|competing interests?|appendix|supplementary)\b");
    let address = re(r"(?i)universit|institut|departe?ment|laborator|@|https?:|www\.|\bdoi\b|orcid|©|copyright|licen[sc]e|received|corresponding author|editor");
    // Abbreviations: three or more capitals, used in sentences, whose meaning is nowhere given.
    let abbr = re(r"\b[A-Z]{2,7}(?:-[A-Z]{2,7})*s?\b");
    let whole: String = pages.iter().flat_map(|(_, l)| l).fold(String::new(), |mut s, l| {
        if s.ends_with('-') {
            s.pop();
        } else {
            s.push(' ');
        }
        s.push_str(l.text.trim());
        s
    });
    let mut counts: std::collections::BTreeMap<String, (usize, u32)> = Default::default();
    // "the MELTS model", "the HEAT program": names.
    let program = re(r"\b([A-Z]{2,7}) (?:(?:thermodynamic|computer|numerical) )?(?:models?|programs?|codes?|software|packages?|database|project|mission|spacecraft|expedition|cruise)\b");
    let mut named: Vec<String> = Vec::new();
    let half = n / 2;
    for (page, t, _, _) in text.iter().filter(|t| !t.3).take_while(|(p, t, before, _)| *before && !(*p > half && end_matter.is_match(t))) {
        for m in program.captures_iter(t) {
            named.push(m[1].to_string());
        }
        if words_of(t) < 3 || address.is_match(t) {
            continue;
        }
        for m in abbr.find_iter(t) {
            // "KLB-1", "NWA 7034", "13-ID-D", "DR25": names of samples and places.
            let (l, r) = (&t[..m.start()], &t[m.end()..]);
            let digit = |s: Option<char>| s.is_some_and(|c| c.is_ascii_digit());
            let r1 = r.strip_prefix([' ', '-', '–', '/', '_']).unwrap_or(r);
            if digit(r1.chars().next()) || r.starts_with(['-', '&', '.', '_']) && r1.starts_with(|c: char| c.is_alphanumeric()) || l.ends_with(['-', '.', '&', '/', '_', '+']) || l.ends_with("R/V ") || l.ends_with("RV ") {
                continue;
            }
            let a = m.as_str().trim_end_matches('s');
            if a.len() >= 3 {
                counts.entry(a.to_string()).or_insert((0, *page)).0 += 1;
            }
        }
    }
    // What every reader knows, companies and institutions, and words that are only shouted.
    const KNOWN: &[&str] = &[
        "DOI", "USA", "PDF", "DNA", "RNA", "NASA", "ESA", "JAXA", "ISRO", "CNSA", "ISBN", "ISSN", "URL", "UTC", "GMT", "NIST", "JEOL", "FEI", "TESCAN", "ZEISS", "ISO", "ASTM", "IEEE", "IUPAC", "IUGS", "IMA", "USGS", "NSF", "CNRS", "CSIRO", "USNM", "AMNH", "ANSMET", "NIPR", "ESRF", "APS", "CIF", "PDB", "ICDD", "ICSD", "JCPDS", "PDF",
        "SEM", "TEM", "STEM", "XRD", "XRF", "EDS", "EDX", "EDXS", "BSE", "ICP", "ICP-MS", "ICP-OES", "NMR", "GPS", "GIS", "RGB", "CCD", "CMOS", "CPU", "GPU", "RAM", "LED", "HIV", "PCR", "ANOVA", "PTFE", "PVC", "AND", "THE", "NOT", "FOR", "WITH", "FROM",
        "EDAX", "INCA", "MELTS", "GEOROC", "PETDB", "CAMECA", "JXA", "RRUFF", "JANAF", "QUILF", "GSECARS", "NWA", "ALH", "EET", "MIL", "LAP", "QUE", "DAG", "SAU", "TAP", "PET", "LIF", "KREEP", "XYZ", "DREE", "MATLAB", "CASINO", "VESTA", "GSAS", "AZTEC", "PYTHON", "SHELX", "CHNOPS",
    ];
    let brackets = re(r"[(\[]([^()\[\]]{2,160})[)\]]");
    let inside: Vec<&str> = brackets.captures_iter(&whole).map(|c| c.get(1).unwrap().as_str().trim()).collect();
    let explained = |a: &str| {
        let e = regex::escape(a);
        // "(EBSD)", "(LA-ICP-MS)", "(EBSD; Oxford)", "(mid-ocean ridge basalt, MORB)", "(hereafter MORB)".
        let named = re(&format!(r"^(?:[^a-z]*\b)?{e}s?(?:[^a-z]*$|\s?[;,:=/])|(?:[,;=:]|\b(?:hereafter|abbreviated|termed|called|or|i\.e\.,?|as))\s*[“\x22']?{e}s?[”\x22']?$"));
        // "MORB = mid-…", "MORB: mid-…", "MORB (mid-ocean ridge basalt)", "MORB, mid-ocean ridge basalt".
        let first = a.chars().next().unwrap_or('X').to_lowercase();
        // The words themselves: "mid-ocean ridge basalt".
        let small = r"(?:(?:of|the|and|in|for|to|by|on|with|a|de|du|la)[\s-]+){0,2}";
        let words = a.chars().filter(|c| c.is_alphabetic()).map(|c| format!(r"{c}\w*")).collect::<Vec<_>>().join(&format!(r"[\s/-]+{small}"));
        inside.iter().any(|b| named.is_match(b)) || re(&format!(r"\b{e}s?\s?(?:=|:|\(|,|–|—)\s?(?:{first}|{})\p{{Ll}}*[\s-]\p{{L}}", first.to_string().to_uppercase())).is_match(&whole) || re(&format!(r"\b{e}s?\s?[=≡]")).is_match(&whole) || re(&format!(r"(?i)\b{words}")).is_match(&whole)
    };
    for (a, (count, page)) in counts {
        let roman = a.chars().all(|c| "IVXLC".contains(c));
        // Groups of iron meteorites: IIAB, IVA.
        let iron = re(r"^(?:I{1,3}|IV)[A-G]{1,2}$").is_match(&a);
        // Formulas of one-letter elements (KCN, HCN) and systems of oxides (CMAS, NCFASH); ENE.
        let formula = a.chars().all(|c| "NSEW-".contains(c)) || a.len() >= 4 && a.chars().all(|c| "KNCFMASHOT".contains(c)) || a.len() <= 4 && a.chars().all(|c| "BCFHIKNOPSUVWY".contains(c));
        if count < 2 || roman || iron || formula || a.split('-').all(|p| p.len() < 3 || KNOWN.contains(&p) || a.contains('-') && explained(p)) || KNOWN.contains(&a.as_str()) || named.contains(&a) || explained(&a) {
            continue;
        }
        out.push(issue(a, "abbreviation used but never explained", page));
    }

    // Units written in more than one way (what looks different on the page: not "wt%" and "wt %").
    let units: &[(&str, &[&str])] = &[
        ("GPa", &[r"\d\s?GPa\b", r"\d\s?(?:Gpa|GPA|gpa)\b"]),
        ("µm", &[r"\d\s?[µμ]m\b", r"\d\s?um\b"]),
        ("°C", &[r"\d\s?°\s?C\b", r"\d\s?deg\.? ?C\b"]),
        ("wt%", &[r"\bwt\s?%", r"\bwt\.\s?%"]),
        ("cm−1", &[r"\d\s?cm\s?[−–-]1\b", r"\d\s?1/cm\b"]),
    ];
    for (name, forms) in units {
        // In sentences: the axes of figures and the heads of tables have their own style.
        let found: Vec<(String, u32)> = forms.iter().filter_map(|f| {
            let f = re(f);
            text.iter().filter(|(_, t, before, _)| *before && words_of(t) > 2).find_map(|(p, t, _, _)| f.find(t).map(|m| (m.as_str().trim_start_matches(|c: char| c.is_ascii_digit() || c.is_whitespace()).to_string(), *p)))
        }).collect();
        if let [(a, _), (b, page)] = &found[..] {
            out.push(issue((*name).into(), &format!("written as \u{201c}{a}\u{201d} and as \u{201c}{b}\u{201d}"), *page));
        }
    }
    let words = pages.iter().take_while(|(p, _)| refs.start.is_none_or(|(r, _)| *p <= r)).count();
    let words: usize = text.iter().filter(|(p, _, before, _)| *before && *p as usize <= words).map(|(_, t, _, _)| t.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count()).sum();
    out.push(issue("Length".into(), &format!("about {words} words before the reference list"), 1));
    out
}

/// Why there is no reference list: pages that are pictures have no text yet.
fn no_list(doc: &Document) -> crate::error::GlyphbindError {
    let pictures = (1..=doc.get_pages().len() as u32).any(|p| crate::ocr::needs_ocr(doc, p));
    crate::error::GlyphbindError::InvalidArgument(if pictures { "No reference list found: some pages are pictures. Recognize their text (OCR) first." } else { "No reference list found (no \"References\" heading)" }.into())
}

/// A reference without the small faults some PDFs have in their text, so that it can be read:
/// "Fegley, B. , Cameron", "and 12 colleagues", "78–-95", "( 1989)", "41998)" and ".1995)" for "(1995)", "Nature387, 694 (1997)".
fn tidied(text: &str) -> String {
    static RES: std::sync::OnceLock<[(regex::Regex, &str); 23]> = std::sync::OnceLock::new();
    let res = RES.get_or_init(|| {
        // (First the Brazilian standard: "Journal, v. 219, n. 3, p. 652-58, 2012", "[S. l.]: Publisher".)
        let volume = r", ?[Vv]\.? ?(\d{1,4}(?:[–-]\d{1,4})?)";
        let pages = r"(?:, Part \w+)?, ?pp?\. ?([A-Za-z]{0,2}\d+(?: ?[–-] ?[A-Za-z]{0,2}\d+)?),? ((?:1[89]|20)\d\d)\b";
        [(format!(r"{volume}, ?[Nn]\.? ?(\d[\d–-]{{0,8}}){pages}").as_str(), ", $1($2), $3, $4"), (format!("{volume}{pages}").as_str(), ", $1, $2, $3"), (r"\[[Ss]\. ?[LlNn]\.\]:", "Sine loco:"), ("„([^„“”]{6,400})[“”]", "“$1”"), (r" ([,;]) ", "$1 "), (r"^(\s*(?:\d{1,3}|\[\d{1,3}\])) \. ", "$1. "), (r"^\s*\d{1,3} (\d{1,3}\. \p{Lu})", "$1"), (r"[\u{2010}\u{2011}]", "-"), (r"\. \.(\p{Lu})", ". $1"), (r"(\p{Lu}\.),? ?(?:…|\. ?\. ?\.),? ?(?:& |and )?(\p{Lu})", "$1, $2"), (r"^(\D{3,80}\p{L})\.((?:1[89]|20)\d\d[.:,] )", "$1. $2"), (r"(\p{Lu}\.) (?:y|e|i|et|und) (\p{Lu}\p{Ll})", "$1, $2"), (r"^(.{40,}[.)\d]) (?:Recebido (?:para|em)|Recibido (?:el|para)|Received:? (?:on )?(?:\p{Lu}\p{Ll}+ )?\d|Manuscript received)\b.*$", "$1"), (r" \((?:[Oo]nline|[Pp]rint|[Ii]mpress[oa])\)([.,])", "$1"), (r"\b((?:1[89]|20)\d\d) \[(?:1[89]|20)\d\d\]", "$1"), (r",? (?:(?:and )?\d+ (?:colleagues|others|co-?authors)|co-?authors, \d+)\b", " et al."), (r"[–—―][-\u{ad}]|―|--", "–"), (r"\b(\d{1,3}),(\d{3}) ?[–-] ?(\d{1,3}),(\d{3})\b", "$1$2–$3$4"), (r"(\p{Lu}\.)(\p{Lu}\p{Ll})", "$1 $2"), (r"^(\p{L}+),(\p{Lu}\.)", "$1, $2"), (r"\( ((?:1[89]|20)\d\d)", "($1"), (r" [./4)]((?:1[89]|20)\d\d[a-z]?\))", " ($1"), (r"(\p{Ll}|\p{Ll}\.)(\d{1,3}, [A-Z]?\d+(?:[–-]\d+)? \((?:1[89]|20)\d\d\))", "$1 $2")].map(|(r, to)| (regex::Regex::new(r).unwrap(), to))
    });
    // When a web page was looked at belongs to no field: "Revisado el 6 de octubre de 2021 en la url https://…",
    // "Acesso em: 02 julho 2018", "Accessed 3 May 2020", "Дата обращения: 12.03.2019". (A date must follow.)
    static SEEN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let seen = SEEN.get_or_init(|| {
        let small = r"(?:(?:on|em|el|le|il|am|op|de|del|di|dia|pada|tanggal|tarihi|dnia|the|of|a)\b|[:\s,./º°-]|\d{1,2}(?:st|nd|rd|th)?)*";
        regex::Regex::new(&format!(r"(?i)[(\[]?\b(?:last accessed|accessed|retrieved|revisado|consultado|recuperado|ace?sso|acessado|diakses|erişim|дата обращения|дата звернення|abgerufen|zugriff|consulté|consultato|dostęp|geraadpleegd)\b{small}(?:\p{{L}}{{3,10}}\b\.?)?{small}(?:19|20)\d\d\b(?:[./-]\d\d?)*(?: г\.)?[)\]]?\.?(?: (?:en la url|from|dari):?)? ?")).unwrap()
    });
    let mut text = std::borrow::Cow::Borrowed(text);
    // "Авдонина Т .В ., Королева Е .А ."
    static APART: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    text = APART.get_or_init(|| regex::Regex::new(r"(\p{L}) \.((?: ?\p{L} \.)*)($|[^.\d])").unwrap()).replace_all(&text, |c: &regex::Captures| format!("{}.{}{}", &c[1], c[2].replace(" .", "."), &c[3])).into_owned().into();
    // "Wörterbuch der Wirtschaft. - Stuttgart 1975."
    if !text.contains("//") {
        text = [". - ", ". – ", ". — "].iter().fold(text, |t, d| if t.contains(d) { t.replace(d, ". ").into() } else { t });
    }
    if seen.is_match(&text) {
        // The address of that page goes with it ("Disponível em: <https://…>").
        static PAGE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let page = PAGE.get_or_init(|| regex::Regex::new(r"(?i)[\s,.;:]*(?:\b(?:dispon[ií]\p{L}+(?: em| en| sur)?|available (?:online|at|from)(?: at)?|tersedia (?:di|pada)|verfügbar unter|режим доступа|url)\s*:?\s*)?(?:<\s*(?:https?:|www\.)[^<>]*>|(?:https?://|www\.)\S+)[\s.]*$").unwrap());
        let t = seen.replace_all(&text, "").trim_end().to_string();
        text = match page.find(&t) {
            Some(m) if m.start() > 0 => format!("{}{}", &t[..m.start()], if t[..m.start()].ends_with(['?', '!']) { "" } else { "." }),
            _ => t,
        }
        .into();
    }
    res.iter().fold(text.into_owned(), |t, (r, to)| r.replace_all(&t, *to).into_owned())
}

/// A field without half a pair of quotation marks: "… gas turbine engines”, Tech", "Wydawnictwo “Impuls".
fn paired(v: &str) -> String {
    match (v.find('“'), v.find('”')) {
        (Some(_), None) => format!("{v}”"),
        (None, Some(i)) if i > 10 => v[..i].trim_end_matches([',', '.']).to_string(),
        _ => v.to_string(),
    }
}

/// The authors as BibTeX wants them: "Ai Y. and Lange R. A.", "Fei, Y., & Mao, H.-K." and
/// "Lin, J.-F., D. L. Heinz" become "Ai, Y. and Lange, R. A."…
fn bibtex_authors(text: &str) -> Option<String> {
    static INITIALS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static AFTER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static BEFORE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let initials = INITIALS.get_or_init(|| regex::Regex::new(r"^(?:(?:\p{Lu}(?:[a-z]|['’]\p{Lu}|\.?-\p{L})?\.?[ -]*(?:\p{Ll}\. ?)?){1,4}|HSt\.?C\.?)$").unwrap());
    let after = AFTER.get_or_init(|| regex::Regex::new(r"^(\D+?) ((?:\p{Lu}(?:[a-z]|['’]\p{Lu}|-\p{L})?\.[ -]*){1,4}|\p{Lu}{1,3}\.?|\p{Lu}(?: \p{Lu}){1,2}|\p{Lu}-\p{L}|(?:Ph|Ch|Th|Yu|Ya|Ye|Zh|Sh|Kh|Ts|Fr|Gy)|HSt\.?C\.?)$").unwrap());
    let before = BEFORE.get_or_init(|| regex::Regex::new(r"^((?:\p{Lu}(?:[a-z]|['’]\p{Lu}|-\p{L})?\.[ -]*){1,4})(\D+)$").unwrap());
    let text = text.strip_suffix(" Jr").unwrap_or(text).replace(" Jr,", ",").replace(" and ", ", ").replace('&', ", ").replace("et al.", ", others").replace("et al", ", others");
    // (Not "C.A.F. A Frente Polar Atlântica e as Chuvas …": there the title has begun.)
    let is_name = |t: &str| t.split_whitespace().count() <= 5 && !t.contains([':', '(']);
    let mut out: Vec<String> = Vec::new();
    let mut bare = false; // the last one is a surname without initials
    for piece in text.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        // ("H.Y. McSween Jr." and "Fegley Jr., B.": his initials are not "Jr.")
        let piece = piece.strip_suffix(" Jr.").filter(|p| !p.ends_with('.') && (before.is_match(p) || !p.contains(' '))).unwrap_or(piece);
        if matches!(piece, "others" | "others." | "Jr" | "Jr.") || !bare && matches!(piece, "II" | "III" | "IV") {
            if piece.starts_with("others") {
                out.push("others".into());
            }
            bare = false;
        } else if bare && initials.is_match(piece) {
            let last = out.last_mut()?;
            *last = format!("{last}, {piece}");
            bare = false;
        } else if let Some(c) = after.captures(piece).filter(|c| is_name(&c[1])) {
            out.push(format!("{}, {}", &c[1], c[2].trim()));
            bare = false;
        } else if let Some(c) = before.captures(piece).filter(|c| is_name(&c[2]) && !bare) {
            out.push(format!("{}, {}", c[2].strip_suffix('.').filter(|n| !n.ends_with(" Jr") && !n.ends_with(" Sr")).unwrap_or(&c[2]), c[1].trim()));
            bare = false;
        } else if !bare && ["Team", "Consortium", "Collaboration", "Group", "Party"].iter().any(|w| piece.ends_with(w)) {
            out.push(piece.strip_prefix("the ").unwrap_or(piece).to_string());
        } else {
            if bare || piece.split_whitespace().count() > 4 || !piece.chars().any(char::is_uppercase) {
                return None; // not a list of names
            }
            out.push(piece.to_string());
            bare = true;
        }
    }
    (!out.is_empty() && !(bare && out.len() > 1)).then(|| out.join(" and "))
}

/// Author, title, journal, volume and pages of a reference printed as "Authors (year) Title.
/// Journal volume, pages" or "Authors (year), Title, Journal, volume, pages"; None for others.
fn printed_article(text: &str) -> Option<[String; 5]> {
    static YEAR: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static PLACE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static NUMBER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static VOLUME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let year = YEAR.get_or_init(|| regex::Regex::new(r"[,.]? ?\(?\b(?:1[89]|20)\d\d[a-z]?\)?[.,:]* ").unwrap());
    let place = PLACE.get_or_init(|| regex::Regex::new(r"[,.]? (?:v\. ?|[Vv]ol\. ?)?(\d{1,4}(?: ?[–-] ?\d{1,4}|[A-Z])?|[A-Z]\d{1,3}) ?(?:(?:\([^)]{1,12}\))?[,:] ?|\(\d{1,3}(?:[–-]\d{1,3})?\) )(?:pp?\. ?|[Nn]os?\. ?[A-Z]?[\d–-]+, (?:pp?\. ?)?)?(e(?:[a-z]{2,3})?\d{2,}(?:[A-Z]{2}\d+|–e\d+)?|[A-Z]{0,2}\d[\d.]{0,9}(?: ?[–—^e-] ?[A-Z]{0,2}\d+)?)").unwrap());
    // (Its number in the list is no part of the first name.)
    let text = NUMBER.get_or_init(|| regex::Regex::new(r"^\s*(?:[\[(]\d{1,3}[\])]\.?|\d{1,3}\.)\s+").unwrap()).find(text).map_or(text, |m| &text[m.end()..]);
    let y = year.find(text)?;
    let author = bibtex_authors(text[..y.start() + usize::from(y.as_str().starts_with('.'))].trim())?;
    let rest = &text[y.end()..];
    // Indian Academy of Sciences: "2016 Title; Geosci. Front. 7 265–271."
    static SEMICOLON: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if let Some(c) = SEMICOLON.get_or_init(|| regex::Regex::new(r"^([^;]+(?:;[^;]+)?); (?:In: )?(\p{Lu}[^;,]+?) ([A-Z]?\d{1,4})(?:\([^)]{1,12}\))? ([A-Z]{0,2}\d+(?: ?[–-] ?[A-Z]{0,2}\d+)?)\b").unwrap()).captures(rest).filter(|c| journal_alone(&c[2])) {
        return Some([author, c[1].to_string(), c[2].to_string(), c[3].to_string(), bibtex_pages(&c[4])]);
    }
    // Institute of Physics: "2003 J. Nucl. Mater. 313 223", without a title.
    static BARE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if let Some(c) = BARE.get_or_init(|| regex::Regex::new(r"^(\p{Lu}[^;,\d]+?) ([A-Z]?\d{1,4}) ([A-Z]{0,2}\d{1,7}(?:[–-]\d+)?)(?:$|\.? ?(?:https?:|doi)|\.$| \()").unwrap()).captures(rest).filter(|c| journal_alone(&c[1])) {
        return Some([author, String::new(), c[1].to_string(), c[2].to_string(), bibtex_pages(&c[3])]);
    }
    // (Astronomers print no title: "2017, Icar, 297, 134". "During the last 530,000 years" names no place.)
    let at = |c: &regex::Captures| rest[..c.get(0).map_or(0, |m| m.start())].trim();
    let p = place.captures_iter(rest).filter(|c| at(c).len() > 15 || journal_alone(at(c))).find(|c| {
        // (A journal's name is no "A21", and "Accessed December 15, 2015" is a date.)
        title_and_journal(at(c), &c[0]).is_some_and(|(_, j)| (j.contains(' ') || !j.contains(|x: char| x.is_ascii_digit())) && !["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"].contains(&j.rsplit(' ').next().unwrap_or("").to_lowercase().as_str()))
    });
    // "J Geophys Res 109, doi:10.1029/2003JE002213": no pages.
    let p = p.or_else(|| VOLUME.get_or_init(|| regex::Regex::new(r"[,.]? (\d{1,4}) ?(?:\([^)]{1,12}\))?[,.:]? ()(?:doi|DOI|https?://)").unwrap()).captures(rest))?;
    let head = at(&p);
    let (title, journal) = title_and_journal(head, &p[0])?;
    let journal = journal.trim_end_matches(',').trim();
    // A chapter in a book is no article; a name of a journal is short.
    if journal.len() > 90 || journal.len() < 3 || journal.starts_with("In ") || journal.starts_with("In:") || journal.contains("(Ed") || journal.contains(')') && !journal.contains('(') || title.split_whitespace().count() == 1 {
        return None;
    }
    // ("Thermal expansion. In: Geological Society of America Memoirs, vol. 97")
    let title = title.strip_suffix(". In").unwrap_or(title);
    Some([author, title.trim_matches(['"', '“', '”', ' ']).to_string(), journal.to_string(), p[1].replace(' ', ""), bibtex_pages(&p[2])])
}

/// "217^218", "653e677" and "192–194." as BibTeX writes them: "217--218".
fn bibtex_pages(p: &str) -> String {
    if p.starts_with('e') {
        return p.replace('–', "--"); // the number of an article: "e1501725"
    }
    p.replace(['–', '—', '^', 'e'], "-").replace(' ', "").trim_end_matches('.').replace('-', "--")
}

/// Shortened words of journal names: a full stop after them does not end a title.
const JOURNAL_WORDS: [&str; 34] = [
    "Res", "Eng", "Spec", "Meteor",
    "Phys", "Planet", "Geophys", "Geochim", "Cosmochim", "Geochem", "Mineral", "Miner", "Meteorit", "Contrib", "Geol", "Petrol", "Chem", "Rev", "Proc", "Trans", "Natl", "Acad", "Astron", "Astrophys", "Lett", "Sci", "Nucl",
    "Instrum", "Annu", "Annual", "Philos", "Phil", "Soc", "Mater",
];

/// Whether text can be the name of a journal alone: no words in small letters, as in
/// "Philos. Trans. R. Soc. Lond. A" (titles in these lists are sentences).
fn journal_alone(s: &str) -> bool {
    let small = |w: &str| w.starts_with(char::is_lowercase) && !matches!(w, "of" | "the" | "and" | "in" | "for" | "et" | "der" | "für" | "de");
    s.len() > 2 && s.starts_with(char::is_uppercase) && !s.contains([',', ':', '"', '“']) && s.split_whitespace().count() <= 8 && !s.split_whitespace().any(small)
}

/// Splits "Title. Journal" or "Title, Journal"; `place` is the volume and pages after it.
/// The title is empty where only the journal is printed.
fn title_and_journal<'a>(head: &'a str, place: &str) -> Option<(&'a str, &'a str)> {
    let (title, journal) = title_then_rest(head, place)?;
    // "Is the hot spot also wet? Evidence from basalts. Earth and Planetary Science Letters": the
    // title goes on up to where the name of a journal alone is left.
    let from = head.len() - journal.len();
    let more = || journal.match_indices(". ").find(|(i, _)| {
        let word = journal[..*i].rsplit([' ', '(', '-']).next().unwrap_or("");
        word.chars().count() > 2 && !JOURNAL_WORDS.contains(&word) && journal[..*i].contains(' ') && journal_alone(&journal[i + 2..])
    });
    if title.is_empty() || journal_alone(journal) || !head.ends_with(journal) {
        return Some((title, journal));
    }
    Some(more().map_or((title, journal), |(i, _)| (&head[..from + i], &journal[i + 2..])))
}

fn title_then_rest<'a>(head: &'a str, place: &str) -> Option<(&'a str, &'a str)> {
    if journal_alone(head) {
        return Some(("", head));
    }
    // The title ends at the first full stop after a word, or, where commas part all, at the last one.
    let stop = head.match_indices(['.', '?']).map(|(i, _)| i).find(|i| {
        let word = head[..*i].rsplit([' ', '(', '-']).next().unwrap_or("");
        let next = head[i + 1..].strip_prefix(' ');
        word.chars().count() > 2 && !JOURNAL_WORDS.contains(&word) && next.is_some_and(|n| n.starts_with(char::is_uppercase)) && head[..*i].contains(' ')
    });
    // (Not the comma of "majorite (Mg, Fe)SiO3".)
    let comma = head.rfind(", ").filter(|i| head[i + 2..].starts_with(char::is_uppercase) && !head[i + 2..].split_once(')').is_some_and(|(a, _)| !a.contains('(')));
    let colon = head.rfind(": ").filter(|_| place.contains("v."));
    Some(match (stop, comma) {
        _ if colon.is_some() => (&head[..colon?], &head[colon? + 2..]),
        (Some(s), c) if c.is_none_or(|c| {
            // A comma within the title ("… from Kankan, Guinea. Earth …") does not end it; the one
            // before an abbreviated journal ("…, J. Geophys. Res.") does.
            let between = head.get(c + 2..s).unwrap_or("");
            s < c || head[c..].contains(')') && !head[c..].contains('(') || !between.contains('.') && (between.contains(' ') || !place.starts_with(','))
        }) => (head[..=s].trim_end_matches('.'), &head[s + 2..]),
        (_, Some(c)) => (&head[..c], &head[c + 2..]),
        // "… at 300 K. Phys. Earth Planet. Inter."
        // or "…: American Mineralogist".
        _ => head.match_indices(". ").find(|(i, _)| journal_alone(&head[i + 2..])).or_else(|| head.rmatch_indices(": ").next().filter(|(i, _)| journal_alone(&head[i + 2..]))).map(|(i, _)| (&head[..i], &head[i + 2..]))?,
    })
}

/// As `printed_article`, for the numbered lists of medicine and materials science: "Le Bas MJ,
/// Le Maitre RW. A chemical classification of volcanic rocks. J Pet 1986;27(3):745–50."
fn year_first_place_article(text: &str) -> Option<[String; 5]> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^\s*(?:[\[(]?\d{1,3}[\]).]*\s+)?(?P<h>.+?),? (?:1[89]|20)\d\d(?: [A-Z][a-z]{2}(?: \d+)?)?[;,] ?(?P<v>[A-Z]?\d{1,4})(?:-\d+)? ?(?:\([^)]{1,14}\))?: ?(?P<p>[A-Za-z]{0,2}\d[\d.]*(?: ?[–—-] ?[A-Za-z]{0,2}\d+)?)").unwrap());
    let c = re.captures(text)?;
    let head = c.name("h")?.as_str();
    // The authors have no full stops: the first one ends them.
    // ("et al." has one.)
    let end = head.find(" et al. ").map(|i| i + 7).or_else(|| head.find(". "))?;
    let (author, rest) = (&head[..end], head[end + 1..].trim_start());
    let author = bibtex_authors(author.trim_end_matches('.'))?;
    let (title, journal) = rest.rsplit_once(". ").filter(|(t, j)| journal_alone(j) && !JOURNAL_WORDS.iter().any(|w| t.ends_with(&format!(" {w}")))).or_else(|| rest.rsplit_once("? ").filter(|r| journal_alone(r.1))).or_else(|| title_and_journal(rest, ";"))?;
    if journal.starts_with("In") || journal.len() > 90 || title.contains("editor") {
        return None;
    }
    Some([author, title.trim().to_string(), journal.trim().trim_end_matches(',').to_string(), c["v"].to_string(), bibtex_pages(&c["p"])])
}

/// The authors a reference begins with, behind its number, and the text after them.
fn first_authors(text: &str) -> (Vec<String>, &str) {
    static RES: std::sync::OnceLock<[regex::Regex; 2]> = std::sync::OnceLock::new();
    let [name, number] = RES.get_or_init(|| {
        let surname = r"(?:(?:[Vv][ao]n|[Dd]e[rn]?|[Dd]el|[Dd][ae]lla|[Dd]a|[Dd]os|[Dd]u|Ben|[Dd]i|[Ll][ae]|El|zu|ter) )*(?:[dO]['’])?\p{Lu}[\p{L}'’-]+(?: Jr\.?)?";
        let initials = r"(?:\p{Lu}[a-z]?\.[ -]*)";
        [
            regex::Regex::new(&format!(r"^(?:(?P<i>{initials}{{1,4}})(?P<s>{surname})|(?P<t>{surname}),? (?P<j>{initials}{{1,4}})|(?P<o>et al\.?))(?P<sep>,? ?(?:and|&) |[,;] ?(?:and |& )?|[.:]? ?)")).unwrap(),
            regex::Regex::new(r"^\s*[\[(]?\d{1,3}[\]).]*\s+").unwrap(),
        ]
    });
    let mut rest = &text[number.find(text).map_or(0, |m| m.end())..];
    let mut authors: Vec<String> = Vec::new();
    while let Some(n) = name.captures(rest) {
        let get = |k: &str| n.name(k).map_or("", |m| m.as_str().trim());
        // ("Am. Mineral." and "J. Geophys. Res." look like names.)
        if !authors.is_empty() && JOURNAL_WORDS.contains(&get("s")) {
            break;
        }
        authors.push(if n.name("o").is_some() { "others".into() } else { format!("{}{}, {}{}", get("s"), get("t"), get("i"), get("j")) });
        rest = &rest[n[0].len()..];
        if !n["sep"].contains([',', ';', '&']) && !n["sep"].contains("and") && !rest.starts_with("et al") {
            break;
        }
    }
    (authors, rest)
}

/// As `printed_article`, for lists with the year last: "Authors, Title, Journal 280 (1979) 217–218",
/// "Authors, Title. Journal 173, 307–330 (2017)", "Authors, Journal 1977, 286, 453" and
/// "Authors, Title, Journal, 85, 6304–6318, 1980". The title is empty where none is printed.
fn year_last_article(text: &str) -> Option<[String; 5]> {
    static RES: std::sync::OnceLock<Vec<regex::Regex>> = std::sync::OnceLock::new();
    let places = RES.get_or_init(|| {
        let (vol, pages, year) = (r"(?:[Vv]ol\. ?)?(?P<v>\d{1,4}(?:[–-]\d{1,4})?|[A-Z]\d{1,3})", r"(?:pp?\. ?)?(?P<p>e(?:[a-z]{2,3})?\d{2,}(?:[A-Z]{2}\d+|–e\d+)?|[A-Z]{0,2}\d[\d.]{0,9}(?: ?[–—^e-] ?[A-Z]{0,2}\d+)?)", r"(?:1[89]|20)\d\d[a-z]?");
        let part = r" ?(?:\([^)]{1,12}\))?";
        [format!(r"[, ]{vol}{part}[,:] ?{pages}(?:,? (?:https?://|doi:)\S+)? ?\({year}\)"), format!(r"[, ]{vol}{part} ?\({year}\),? {pages}"), format!(r"[, ]{year}, {vol},(?: (?:nos?\. ?)?[A-Z]?[\d–-]+,)? {pages}"), format!(r"[, ]{vol}{part}, ?{pages}(?:, (?:https?://|doi:) ?\S+)?, {year}\b"), format!(r"[, ]{year}, {vol}{part}: ?{pages}")].iter().map(|r| regex::Regex::new(r).unwrap()).collect()
    });
    let (authors, rest) = first_authors(text);
    let p = places.iter().filter_map(|r| r.captures(rest)).min_by_key(|c| c.get(0).unwrap().start())?;
    let rest = rest[..p.get(0)?.start()].trim().trim_end_matches(',').trim_start_matches([',', '.', ':', ' ']);
    if authors.is_empty() || rest.len() < 3 || rest.starts_with(|c: char| c.is_ascii_digit()) || [" eds", "(Ed", "(ed", " ed.", "Eds."].iter().any(|e| rest.contains(e)) {
        return None;
    }
    let (title, journal) = if let Some((t, j)) = rest.strip_prefix(['"', '“']).and_then(|r| r.split_once(['"', '”'])) {
        (t.trim_end_matches([',', '.']), j.trim_start_matches([',', ' ']))
    } else if rest.trim_end_matches('.').eq_ignore_ascii_case("ibid") {
        ("", "ibid.")
    } else {
        title_and_journal(rest, &p[0])?
    };
    let journal = journal.trim();
    if journal.len() > 90 || journal.len() < 3 || journal.starts_with("In ") || journal.starts_with("in ") || journal.starts_with("In:") {
        return None;
    }
    Some([authors.join(" and "), title.trim().to_string(), journal.to_string(), p["v"].to_string(), bibtex_pages(&p["p"])])
}

/// The kind and fields of a reference "Authors (year) …" or "Authors, … year" that is no article with volume and pages:
/// a chapter ("In: Editors (Eds.), Book"), a thesis, a conference abstract, a book with its
/// publisher, an article with a DOI alone or in press. Where none of these is certain: `misc`, with
/// the authors, and the title where a sentence ends.
fn printed_other(text: &str) -> Option<(&'static str, Vec<(&'static str, String)>)> {
    static RES: std::sync::OnceLock<Vec<regex::Regex>> = std::sync::OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            r"^\s*(?:[\[(]\d{1,3}[\])]\.?|\d{1,3}\.)\s+",
            r"[,.]? ?\(?\b(?:1[89]|20)\d\d[a-z]?\)?[.,:;]* ",
            r"[.,:;?”)] (?:In|in):? “?(?:[Tt]he )?[\p{Lu}\d]",
            r"^(?P<e>.{4,200}?)[ ,\[(]+(?:[Ee]ds?|[Ee]ditors?)\.?[\])]?[.,:;]* (?P<b>[\p{Lu}\d].*)$",
            r",? \(?(?:[Ee]d(?:ited|s?\.) (?:by )?|[Ee]ds?\.)|,? \([Ee]ds?:? \p{Lu}",
            r"[.,:;(\[ ]+(?:unpublished )?(?P<k>Ph\.? ?D\.?|D\. ?Phil\.?|[Dd]octoral|[Mm]aster[’']?s?|M\.? ?S[Cc]?\.?|M\.? ?A\.?|B\. ?S[Cc]?\.?|B\. ?A\.?)[ ,]*(?:[Tt]hesis|[Dd]issertation)[)\].,: ]*",
            r"(?:[Aa]bstracts? (?:of|for|from) (?:the )?|Proceedings of (?:the )?)?(?:(?:\d+(?:st|nd|rd|th|d)|[A-Z][a-z]+(?:st|nd|rd|th)) )?(?:Annual )?(?:Lunar (?:and |& )?Planet(?:ary)?\.? ?Sci|Lunar Sci|LPSC?\b|LPI Contrib|Annual Meeting|Meteoritical Society|AGU |American Geophysical Union,? (?:Fall|Spring)|Goldschmidt|EGU |European Planetary|Proceedings of|Workshop on|(?:[Pp]aper )?[Pp]resented at|Japan Geoscience Union|[\p{Lu}][\p{L} ]{3,60} Conference\b)",
            r"\b(?:Press|Publish(?:ers?|ing)|Springer|Elsevier|Wiley|Pergamon|Freeman|Plenum|Longman|Kluwer|Reidel|Blackwell|McGraw|Prentice|Chapman|Butterworth|Mineralogical Society of America|Academic|Verlag|Nauka|Dover|Allen (?:and|&) Unwin)\b",
            r"[ (\[]*(?:pp?\.? ?\d|[Vv]ol(?:ume|\.)|v\. ?\d|(?:Extended )?[Aa]bstract|#|No\. ?\d|(?:\d+(?:st|nd|rd|th)|[Ff]irst|[Ss]econd|[Tt]hird|[Ff]ourth|[Ff]ifth|[Rr]evised) [Ee]d)|, \d{1,4}[,.]",
            r"(?:pp?\.? ?|\) )([A-Z]?\d[\d.-]*(?: [–—-] |[–—-])\d[\d.–-]*)",
            // Nature: "Title 10–18 (Publisher, 2006)."
            r"^(?P<t>.{8,300}?)(?:,? (?P<n>\d{1,4}[–-]\d{1,4}))? \((?P<p>[^()]*\p{L}[^()]*), (?:1[89]|20)\d\d\)\.?$",
            // MDPI: "Title; Rosso, J.J., Ed.; Publisher: Town, Country, 2007".
            r"^(?P<t>[^;]{6,300}); (?:(?P<e>[^:]{4,300}?),? Eds?\.; )?(?P<p>[^:;]{3,80}): [^;]{3,80}, (?:1[89]|20)\d\d\b",
            r"\bp\. ?([A-Z]?\d{1,5})\b", // (an abstract has one page)
            r"[ ,.(\[]*(?:https?://|doi:|DOI|in press|In press|submitted|accepted).*$|,? \d{1,4}(?:, [\da-z]+)?\.?$",
        ]
        .map(|r| regex::Regex::new(r).unwrap())
        .into()
    });
    let [number, year, within, editors, edited, thesis, meeting, press, detail, pages, nature, mdpi, one_page, tail] = &res[..] else { return None };
    let text = &text[number.find(text).map_or(0, |m| m.end())..];
    // ("Asay J. R. and Shahinpoor M., eds. 1993.")
    let edits = |t: &str| [", eds", ", ed", " (eds", " (ed", ", Eds", ", Ed", " (Eds", " (Ed"].iter().find_map(|e| t.trim_end_matches(['.', ')', ',', ' ']).strip_suffix(e).map(str::to_string));
    let year_first = year.find(text).and_then(|y| {
        let names = text[..y.start() + usize::from(y.as_str().starts_with('.'))].trim();
        let (role, names) = edits(names).map_or(("author", names.to_string()), |n| ("editor", n));
        Some((role, bibtex_authors(&names)?, text[y.end()..].trim()))
    });
    let last = year_first.is_none();
    let (role, author, rest) = year_first.or_else(|| {
        let (names, rest) = first_authors(text);
        let rest = rest.trim_start_matches([',', '.', ':', ' ']);
        let whole = ["Eds., ", "Ed., ", "(Eds.), ", "(Ed.), ", "eds., "].iter().find_map(|e| rest.strip_prefix(e));
        // (A list with the year first, and names that could not be read.)
        let print = &rest[..rest.find("http").unwrap_or(rest.len())];
        let first = year.find_iter(print).any(|y| y.as_str().starts_with([',', '.', ' ']) && y.as_str().trim_end().ends_with(['.', ',', ')', ':']) && print.len() - y.end() > 45);
        (!names.is_empty() && rest.len() > 9 && !first && year.is_match(&format!("{rest} "))).then(|| (if whole.is_some() { "editor" } else { "author" }, names.join(" and "), whole.unwrap_or(rest)))
    })?;
    // "Am. Mineral. 2013, 98, 1585": the journal was taken for an author.
    if rest.split([',', ':', ' ']).next().is_some_and(|w| w.parse::<u32>().is_ok()) && !rest.contains(". ") {
        return None;
    }
    let tidy = |t: &str| t.trim_matches([' ', '.', ',', ':', ';', '"', '“', '”', '(', '[']).to_string();
    // "Title: New York, Wiley": the publisher's town is no part of the title.
    let no_town = |t: &str| {
        let t = tidy(t);
        t.rsplit_once([':', ',']).filter(|(_, p)| ["New York", "London", "Berlin", "Oxford", "Cambridge", "Amsterdam", "Washington", "Boston", "Chichester", "Heidelberg", "Dordrecht", "Princeton", "San Francisco", "Tucson", "Houston"].contains(&p.trim())).map(|(t, _)| tidy(t)).unwrap_or(t)
    };
    // Where a sentence ends: after a word, before a capital or a figure.
    let stop = |t: &str| {
        t.match_indices(['.', '?']).map(|(i, _)| i).find(|i| {
            let word = t[..*i].rsplit([' ', '(', '-']).next().unwrap_or("");
            word.chars().count() > 2 && !JOURNAL_WORDS.contains(&word) && !word.chars().all(|c| matches!(c, 'I' | 'V' | 'X')) && !matches!(word, "Univ" | "Ser" | "Monogr" | "Publ" | "vol" | "Vol") && t[i + 1..].strip_prefix(' ').is_some_and(|n| n.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()))
        })
    };
    // Where the publisher's name begins, whose word "Press" stands behind `t`.
    let begins = |t: &str| t.rfind([',', ':', ';', '(']).max(t.match_indices(". ").map(|(i, _)| i).filter(|i| !t[..*i].ends_with("Univ")).last()).map_or(0, |i| i + 1);
    // A name of a book or meeting: up to its volume, pages, publisher or the end of the sentence.
    let name = |t: &str| {
        let t = &t[..t.find("http").unwrap_or(t.len())];
        let mut end = stop(t).unwrap_or(t.len());
        end = end.min(detail.find(t).filter(|m| m.start() > 3).map_or(t.len(), |m| m.start()));
        if let Some(m) = press.find(&t[..end]) {
            end = Some(begins(&t[..m.start()])).filter(|i| *i > 3).unwrap_or(end);
        }
        no_town(&t[..end])
    };
    let publisher = |t: &str| press.find(t).map(|m| {
        tidy(&t[begins(&t[..m.start()])..m.end() + t[m.end()..].find([',', '.', ':', ';', ')', '(']).unwrap_or(t.len() - m.end())])
    });
    let mut fields = vec![(role, author)];
    let mut done = |kind, title: &str, more: Vec<(&'static str, Option<String>)>| {
        // ("(abstract #1216)" and "(p. 506)" are no part of the title.)
        let cut = title.rfind(['(', '[']).filter(|i| detail.is_match_at(title, *i) && detail.find_at(title, *i).is_some_and(|m| m.start() == *i)).unwrap_or(title.len());
        let title = if kind == "book" { no_town(&title[..cut]) } else { tidy(&title[..cut]) };
        // ("…, 55–56 p. B.A. thesis")
        let title = title.strip_suffix(" p").and_then(|t| t.rsplit_once(", ")).filter(|(_, n)| n.starts_with(|c: char| c.is_ascii_digit())).map_or(title.clone(), |(t, _)| t.to_string());
        if title.len() < 5 || title.len() > 400 || editors.is_match(&title) {
            return None;
        }
        fields.push(("title", title));
        fields.extend(more.into_iter().filter_map(|(k, v)| v.filter(|v| v.len() > 2).map(|v| (k, v))));
        Some((kind, std::mem::take(&mut fields)))
    };
    let page = |t: &str| pages.captures_iter(t).last().map(|c| bibtex_pages(&c[1]));
    // "Transformation of Rock 659–789 (Springer, 2013)": the pages are no part of the name.
    let paged = |t: String| match t.rsplit_once(' ') {
        Some((b, p)) if p.contains(['–', '-']) && p.chars().all(|c| c.is_ascii_digit() || "–-".contains(c)) => (b.to_string(), Some(bibtex_pages(p))),
        _ => (t, None),
    };
    // "Eggler, D. H. & Baker, D. R. in High Pressure Research": a chapter without its title.
    let untitled = last.then(|| rest.strip_prefix("in ").or_else(|| rest.strip_prefix("In "))).flatten();
    if let Some(book) = untitled {
        let (book_name, range) = paged(name(edited.find(book).map_or(book, |m| &book[..m.start()])));
        fields.extend([("booktitle", Some(book_name)), ("publisher", publisher(book)), ("pages", range.or_else(|| page(book)))].into_iter().filter_map(|(k, v)| v.filter(|v| v.len() > 2).map(|v| (k, v))));
        return Some(("incollection", fields));
    }
    if let Some(m) = within.find(rest) {
        let at = m.start() + m.as_str().chars().next().map_or(1, char::len_utf8); // (a "”")
        let (title, book) = (&rest[..at], rest[at..].trim_start()[2..].trim_start_matches([':', ' ']));
        // The editors first, or after the book's name.
        let after = edited.find(book).is_some_and(|m| m.as_str().contains('(') && !m.as_str().ends_with('.'));
        let first = editors.captures(book).filter(|_| !after).and_then(|c| Some((bibtex_authors(c["e"].trim())?, c.name("b")?.as_str())));
        let (editor, book_name) = match first {
            Some((e, b)) => (Some(e), name(b)),
            None => (None, name(edited.find(book).map_or(book, |m| &book[..m.start()]))),
        };
        let (book_name, range) = paged(book_name);
        if book_name.len() > 3 {
            let kind = if meeting.is_match(&book_name) { "inproceedings" } else { "incollection" };
            return done(kind, title, vec![("booktitle", Some(book_name)), ("editor", editor), ("publisher", publisher(book)), ("pages", range.or_else(|| page(book)))]);
        }
    }
    // "“Shock effects in meteorites,” Meteorites and the Early Solar System II, Ed. by …"
    let quoted = rest.strip_prefix(['“', '"']).and_then(|r| r.split_once(['”', '"'])).and_then(|(t, book)| Some((t, book, edited.find(book)?)));
    if let Some((title, book, m)) = quoted {
        return done("incollection", title, vec![("booktitle", Some(name(&book[..m.start()]))), ("publisher", publisher(book)), ("pages", page(book))]);
    }
    if let Some(c) = thesis.captures(rest) {
        let m = c.get(0)?;
        let school = rest[m.end()..].split([',', '.', ';']).map(str::trim).find(|s| ["Univ", "Instit", "College", "School", "ETH"].iter().any(|w| s.contains(w)));
        return done(if c["k"].starts_with(['M', 'm', 'B']) { "mastersthesis" } else { "phdthesis" }, &rest[..m.start()], vec![("school", school.map(tidy))]);
    }
    if let Some(m) = meeting.find_iter(rest).find(|m| m.start() > 10 && rest[..m.start()].ends_with([' ', '(']) && rest[..m.start()].trim_end().ends_with(['.', ',', '?', ')', ':'])) {
        let book = if m.as_str().ends_with("resented at") { rest[m.end()..].trim_start().trim_start_matches("the ") } else { &rest[m.start()..] };
        return done("inproceedings", &rest[..m.start()], vec![("booktitle", Some(name(book))), ("pages", page(&rest[m.end()..]).or_else(|| Some(one_page.captures(&rest[m.end()..])?[1].to_string())))]);
    }
    // "Title, Treatise on Geochemistry, Holland, H.D., Eds., Elsevier": where the title ends is open.
    if last && role == "author" && (rest.contains(" Eds.,") || rest.contains(" Ed.,")) {
        return Some(("misc", fields));
    }
    if let Some(c) = mdpi.captures(rest).filter(|_| last) {
        return done("book", &c["t"], vec![("editor", c.name("e").and_then(|e| bibtex_authors(e.as_str()))), ("publisher", Some(tidy(&c["p"])))]);
    }
    if let Some(c) = nature.captures(rest).filter(|c| last && !c["t"].contains(". ")) {
        return done("book", &c["t"], vec![("publisher", Some(tidy(&c["p"]))), ("pages", c.name("n").map(|n| bibtex_pages(n.as_str())))]);
    }
    if let Some(m) = press.find(rest) {
        // "Title, 2nd ed.", "Title. Place: Publisher" or "Title, Publisher".
        let end = [stop(rest), detail.find(rest).map(|m| m.start())].into_iter().flatten().filter(|i| *i < m.start()).min().or_else(|| [", ", "; ", " ("].iter().filter_map(|s| rest[..m.start()].rfind(s)).max());
        let Some(end) = end else { return Some(("misc", fields)) };
        return done("book", &rest[..end], vec![("publisher", publisher(&rest[end..]))]);
    }
    let head = tail.find(rest).map_or(rest, |m| &rest[..m.start()]).trim_end_matches(['.', ',', ' ']);
    if let Some((title, journal)) = title_and_journal(head, "").filter(|(t, j)| !t.is_empty() && journal_alone(j) && ["J.", "Journal", "Lett", "Sci", "Nat", "Geo", "Miner", "Meteor", "Planet", "Acta", "Lithos", "Icarus", "Phys", "Earth", "Chem", "Rev"].iter().any(|w| j.contains(w))) {
        return done("article", title, vec![("journal", Some(tidy(journal)))]);
    }
    // "Mars Meteorite Compendium. http://…"
    let whole = (head.len() < rest.len() && !head.contains([',', '.'])).then_some(head.len());
    if let Some(end) = stop(rest).or(whole).filter(|i| rest[..*i].contains(' ')) {
        return done("misc", &rest[..end], vec![]);
    }
    // "Stacey, F. D., Physics of the Earth, 303–305, 1992."
    if let Some(m) = detail.find(rest).filter(|m| last && !rest[..m.start()].contains([',', '.'])) {
        return done("misc", &rest[..m.start()], vec![]);
    }
    Some(("misc", fields))
}

/// The Russian standard, GOST, and its neighbours, where " // " stands before the journal: "Иванов И.И.,
/// Петров П.П. Title // Журнал. – 2011. – Т. 56, № 3. – С. 412–418.", "Title / A.A. Author, B.B. Author //
/// Journal. 2014. T. 458. P. 526–527."
fn printed_gost(text: &str) -> Option<(&'static str, Vec<(&'static str, String)>)> {
    static RES: std::sync::OnceLock<[regex::Regex; 6]> = std::sync::OnceLock::new();
    let [year, volume, number, pages, detail, collection] = RES.get_or_init(|| {
        let (v, n, p) = (r"(?:Том|Tom|Т|T|Vol|V|Bd)", r"(?:№|Ne\b|No|Nr|N|Вып|Вип|Iss|Issue)", r"(?:Стр|[СCРPSсcs]{1,2}|[pр]{1,2})");
        [
            r"\b((?:1[89]|20)\d\d)\b".to_string(),
            format!(r"\b{v}[. ] ?(\d{{1,4}})\b"),
            format!(r"{n}\.? ?(\d{{1,5}}(?:[–/-]\d+)?)\b"),
            format!(r"\b{p}[. ] ?(\d+(?: ?[–—−-] ?\d+)?)"),
            format!(r"[.,;:]? ?[–—-]? ?[(]?(?:(?:1[89]|20)\d\d\b|(?:\b{v}|{n}|\b{p})[. ]? ?\d)"),
            r"(?i)конферен|матер[иі]ал|сборник|зб[іи]рник|\bсб\.|межвуз|тезис|труды|proceedings|conference|congress|конгресс|съезд".to_string(),
        ]
        .map(|r| regex::Regex::new(&r).unwrap())
    });
    let at = text.match_indices("//").map(|m| m.0).find(|i| !text[..*i].ends_with(':'))?;
    let (left, right) = (text[..at].trim(), text[at + 2..].trim_start_matches(['.', ' ']));
    let (mut names, mut title) = first_authors(left);
    // "Title / A.A. Author, B.B. Author": all of them, where before it only the first stood.
    if let Some((t, all)) = title.rsplit_once('/').and_then(|(t, who)| Some((t, bibtex_authors(who.trim().trim_end_matches(','))?))).filter(|(_, all)| all.contains(", ")) {
        (names, title) = (vec![all], t);
    }
    let title = title.trim_matches([' ', '.', ',']);
    let right = &right[..["http", "DOI", "doi", "URL"].iter().filter_map(|w| right.find(w)).min().unwrap_or(right.len())];
    let from = detail.find_iter(right).map(|m| m.start()).find(|i| *i > 2)?;
    let (place, rest) = (right[..from].trim_matches([' ', '.', ',', '–']), &right[from..]);
    if title.chars().count() < 5 || title.contains("//") || !place.starts_with(|c: char| c.is_uppercase() || "«“\"".contains(c)) {
        return None;
    }
    let get = |r: &regex::Regex| r.captures(rest).map(|c| c[1].to_string());
    let mut fields = vec![("title", title.to_string())];
    if !names.is_empty() {
        fields.insert(0, ("author", names.join(" and ")));
    }
    let article = (get(volume).is_some() || get(number).is_some()) && !collection.is_match(place);
    // (Of a meeting's papers the name alone, without the town.)
    let place = if article { place } else { place.split(". ").next().filter(|p| p.chars().count() > 12).unwrap_or(place) };
    fields.push((if article { "journal" } else { "booktitle" }, place.to_string()));
    let more = [("volume", get(volume)), ("number", get(number)), ("pages", pages.captures_iter(rest).last().map(|c| bibtex_pages(&c[1].replace('−', "–")))), ("year", get(year))];
    fields.extend(more.into_iter().filter_map(|(k, v)| Some((k, v?))));
    Some((if article { "article" } else { "incollection" }, fields))
}

/// "Korta, Kepa and John Perry. ", "ÖNAL, Servet, GEDİK, İsmet & MAT, Murat (2017)": the authors
/// with their first names, as the humanities print them, and the text after them.
fn full_names(text: &str) -> (Vec<String>, &str) {
    static NAME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let name = NAME.get_or_init(|| {
        let more = r"(?:[ -](?:[Vv][ao]n|[Dd]e[rnls]?|y|al))*[ -](?:\p{Lu}['’]?\p{Ll}[\p{L}'’-]*|\p{Lu}{4,})";
        let part = r"(?:(?:[Vv][ao]n|[Dd]e[rnls]?|[Dd]el|[Dd]a|[Dd]os|[Dd]i|[Ll][ae]|y|al)(?: |-))*(?:[DdOL]['’])?\p{Lu}[\p{L}'’-]+";
        let first = r"(?:\p{Lu}['’]?\p{Ll}[\p{L}'’]*(?:-\p{Lu}[\p{L}'’]+)?|\p{Lu}{4,}|\p{Lu}\p{Ll}?\.(?:-?\p{Lu}\.)*)";
        regex::Regex::new(&format!(r"^(?:(?P<a>{part}(?:{more}){{0,2}}, {first}(?: {first}){{0,2}})|(?P<b>{first}(?: {first}){{0,2}} {part}))(?P<s>,? (?:and|AND|&|y|Y|e|und|et|i|ve|og|och|en) |; ?|/|, |[.:]? )")).unwrap()
    });
    let (mut names, mut rest) = (Vec::new(), text);
    // "Steven Levy, “Google…”", "Edmund Burke, A Philosophical Enquiry, London: Routledge, 1958": as in
    // a footnote, the first name first.
    let opens = |t: &str| t.starts_with(['“', '"', '„', '«']);
    let note = text.find([',', ':']).is_some_and(|i| i < 60 && opens(text[i + 1..].trim_start()) || text[i..].starts_with(", ") && i < 40 && town_and_publisher(&text[i + 2..], true));
    while let Some(c) = name.captures(rest).filter(|c| c.name("a").is_some() || note || !names.is_empty()) {
        let next = &rest[c[0].len()..];
        // "Franck, Georg, Mentaler Kapitalismus: Eine politische Ökonomie. Wien: Hanser", "Pynchon, Thomas,
        // Inherent Vice. New York: Penguin, 2009": there the title begins.
        if names.len() == 1 && c.name("b").is_some() && text[..text.len() - rest.len()].ends_with(", ") && (&c["s"] == ": " || c["b"].starts_with("The ") || &c["s"] == ". " && town_and_publisher(next, false)) {
            break;
        }
        // (Behind a comma the title may begin: "Fiore, Quentin, The Medium, New York".)
        let goes_on = |t: &str| name.captures(t).is_some_and(|c| c["s"].trim() != "," || t[c[0].len()..].starts_with(['(', '“', '"', '«', '„']) || full_year(&t[c[0].len()..]));
        names.push(c.name("a").or(c.name("b")).map_or("", |m| m.as_str()).to_string());
        rest = next;
        if c["s"].trim() == "et" && next.starts_with("al") {
            names.push("others".into());
            rest = next[2..].trim_start_matches(['.', ',', ':', ' ']);
            break;
        }
        if matches!(&c["s"], ". " | ": " | " ") || &c["s"] == ", " && !goes_on(next) {
            break;
        }
    }
    // (Initials alone are the matter of the other readers.)
    let whole = |n: &String| n.split_once(", ").map_or(n.as_str(), |n| n.1).split(' ').next().is_some_and(|w| w.len() > 2 && !w.contains('.')) && n != "others";
    let initials = |n: &String| n.rsplit_once(' ').is_some_and(|(s, i)| !s.contains(',') && i.len() < 4 && i.chars().all(char::is_uppercase)); // "Parrinello CM"
    if names.iter().any(whole) && !names.iter().any(initials) { (names, rest) } else { (vec![], text) }
}

/// Whether "London: Penguin, 2008" begins `t`, or ends it where `end`.
fn town_and_publisher(t: &str, end: bool) -> bool {
    static RES: std::sync::OnceLock<[regex::Regex; 2]> = std::sync::OnceLock::new();
    let res = RES.get_or_init(|| [r"^", r"[,.] "].map(|b| regex::Regex::new(&format!(r"{b}\p{{Lu}}[^:;.,\d]{{1,45}}: \p{{Lu}}[^;:\d]{{2,80}}?,? \(?(?:1[89]|20)\d\d\b")).unwrap()));
    res[usize::from(end)].is_match(t)
}

fn full_year(t: &str) -> bool {
    t.trim_start_matches(['(', '[']).get(..4).is_some_and(|y| (y.starts_with("19") || y.starts_with("20")) && y.bytes().all(|b| b.is_ascii_digit()))
}

/// A reference in one of the styles of medicine, the humanities, engineering and other languages,
/// which the readers before this one leave without a title: "Name AB, Name C: Title. Journal
/// 2005, 70:418", "Name, First (1996): Title. Town: Publisher", "Name A., “Title”, Journal", "Title[J]".
fn printed_with_title(text: &str) -> Option<(&'static str, Vec<(&'static str, String)>)> {
    static RES: std::sync::OnceLock<Vec<regex::Regex>> = std::sync::OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            r"^\s*(?:\[\d{1,3}\]\s*\.?|\(?\d{1,3}[.)-]+|\d{1,3}(?= \p{Lu}))\s*".replace(r"(?= \p{Lu})", " ").as_str(),
            r"^\p{Lu}{1,3} \p{Lu}[\p{L}'’-]+$",
            r"^(?:[(\[](?:1[89]|20)\d\d[a-z]?(?:[,/][^)\]]{0,20})?[)\]]|[(\[](?:[Nn]\.? ?[Dd]|[Ss][./]? ?[DdFfAa]|o\. ?J|[Ff]orthcoming|[Ii]n press|[Ee]n prensa|[Nn]o prelo|[Ii]m (?:Druck|Erscheinen))\.?[)\]]|(?:1[89]|20)\d\d[a-z]?\b)[.,:;]* ?",
            r#"^(?:[“"„«”](?P<t>.{6,400}?)[”"“»]|‘(?P<q>.{6,400}?)’(?:[ .,;]|$)|(?P<m>.{6,400}?) ?\[(?:[JMDCPNRS]|EB/OL|J/OL)\])[.,:;”]* ?(?P<r>.*)$"#,
            // The journal with its volume and pages, and the town with the publisher.
            r"^(?:[Ii]n:? )?(?P<j>\p{Lu}[^\d;:“”()]{1,90}?)[,.:;]? ?(?:\(?(?:1[89]|20)\d\d(?: \p{Lu}\p{L}{2,8}\.?(?: \d{1,2})?)?\)?[;,:.]? ?)?(?:[Vv]ol(?:ume|\.)? ?|Bd\.? |[Tt]\. ?|[Nn]r\.? ?|[Nn][°ºo]\.? ?)?(?P<v>\d{1,4})\b ?(?:\([^)]{1,20}\)|,? ?(?:[Nn]o?[.°º]?|[Nn]r\.?|Issue|H\.) ?\d[\d–-]*)?(?:, (?:1[89]|20)\d\d)?(?:[:;,] ?(?:pp?\.? ?|[Ss]s?\. ?|σελ\. ?)?(?P<p>[A-Za-z]{0,2}\d+(?: ?[–—-] ?[A-Za-z]{0,2}\d+)?))?",
            r"^(?:[^.:;]{0,30}\b(?:ed|edn|edition|Edition|Aufl|Auflage|edici[óo]n|edição|wyd)\.?[.,;]? )?(?P<c>\p{Lu}[^:;.\d]{1,45}): (?P<b>\p{Lu}[^;:\d]{2,80}?)[;,.]? ?(?:$|\(|[;,.] |(?:1[89]|20)\d\d)",
            // Commas part all: "Title, Journal, Vol. 34, pp 1432-1437", "Title, Bologna 2001".
            r"^(?P<t>.{8,300}?), (?P<r>\p{Lu}[^,]{2,90}, (?:[Vv]ol\.? ?\d|\d{1,4}\b|[Nn]o\.? ?\d|pp).*)$",
            r"^(?P<t>.{8,300}?), (?:(?P<b>[^,]{3,60}), )?(?P<c>\p{Lu}[\p{L}. -]{2,30}?),? (?:1[89]|20)\d\d\b",
            r"^(?P<t>.{8,300}?), (?P<c>\p{Lu}[\p{L} -]{2,30})[,:] (?P<b>\p{Lu}[^,.]{2,60})\.?$",
            // "First Last, Title of five or more words, Publisher, Town, 2012" (fewer could be a name).
            r"^(?P<a>\p{Lu}[\p{L}'’-]+(?: \p{Lu}[\p{L}'’-]+){1,2}), (?P<t>\p{Lu}[^ .,:;“”()\d]*(?: [^ .,:;“”()]+){4,}), \p{Lu}[^,:;“”()]{2,50}(?:, \p{Lu}[^,:;“”()\d]{2,40})?,? (?:1[89]|20)\d\d\.?$",
            // "Title, “Journal”, 86, 1, pp. 54-70"
            r#"^(?P<t>[^“"«»”]{8,300}?), [“"«](?P<j>[^”"»“]{3,90})[”"»],? ?(?:[Vv]ol\.? ?|[Nn]\. ?)?(?P<v>\d{1,4})?\b(?:.*?\bpp?\. ?(?P<p>\d+(?: ?[–—-] ?\d+)?))?"#,
            // "Title (A. Editor, Ed.; 1st ed.). publisher"
            r"^(?P<t>[^().]{8,200}) \([^()]*\b(?:[Ee]ds?|[Tt]rans|edn|Hrsg)\.[^()]*\)\. ?(?P<r>.*)$",
        ]
        .map(|r| regex::Regex::new(r).unwrap())
        .into()
    });
    let [number, bare, year, quoted, place, town, commas, book, spanish, first_name, in_marks, editor] = &res[..] else { return None };
    let text = text.replace(" .", ".").replace(" ,", ",").replace(" ;", ";").replace(" :", ":").replace(".(", ". (");
    let text = text[number.find(&text).map_or(0, |m| m.end())..].trim();
    if let Some(c) = first_name.captures(text) {
        return Some(("book", vec![("author", c["a"].to_string()), ("title", c["t"].to_string())]));
    }
    let quote = |t: &str| t.starts_with(['“', '"', '„', '«', '‘', '”']);
    // Where a sentence ends: after a word, before a capital or a figure.
    let stop = |t: &str| t.match_indices(['.', '?', '!']).map(|(i, _)| i).find(|i| {
        let word = t[..*i].rsplit([' ', '(', '-']).next().unwrap_or("");
        word.chars().count() > 2 && !JOURNAL_WORDS.contains(&word) && t[i + 1..].trim_start_matches(['.', '”']).strip_prefix(' ').is_none_or(|n| n.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit() || "([“".contains(c)))
    });
    // The authors: with first names, with initials, or an institution.
    let (mut names, mut rest) = full_names(text);
    // "Dudek Antoni, 2005, Title, Kraków: Publisher": whichever of the two names is the first.
    static TWO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let two = TWO.get_or_init(|| regex::Regex::new(r"^(\p{Lu}\p{Ll}[\p{L}'’-]+(?: \p{Lu}\p{Ll}[\p{L}'’-]+){1,2}),? \(?(?:1[89]|20)\d\d[a-z]?\)?[.,:] ").unwrap());
    if let (true, Some(c)) = (names.is_empty(), two.captures(text)) {
        (names, rest) = (vec![c[1].to_string()], &text[c[1].len()..]);
    }
    let mut author = ("author", names.join(" and "));
    if names.is_empty() {
        let ends = [". ", ": ", "; ", ", ", " ("].iter().flat_map(|e| text.match_indices(e).map(|(i, e)| (i, i + e.trim_end_matches('(').len()))).filter(|(i, _)| *i < 900);
        let read = |t: &str| {
            let t = t.trim_end_matches(['.', ',']);
            let pieces: Vec<&str> = t.split(", ").collect();
            // "SL Morgan, RA Oster"
            if pieces.iter().all(|p| bare.is_match(p)) {
                return Some(pieces.iter().map(|p| p.split_once(' ').map_or(p.to_string(), |(i, s)| format!("{s}, {i}"))).collect::<Vec<_>>().join(" and "));
            }
            bibtex_authors(&t.replace(" y ", " and ").replace(" i ", " and ").replace("...", "")).filter(|a| a.contains(", "))
        };
        // The longest text that is nothing but names.
        // (With the full stop of the last initial.)
        let best = ends.filter_map(|(i, end)| Some((end, read(&text[..i])? + if (text[i..].starts_with('.') || text[..i].ends_with('.')) && (text[..i].contains('.') || text[..i].rsplit_once(", ").is_some_and(|(_, n)| n.len() == 1)) && !text[..i].trim_end_matches('.').ends_with(" al") { "." } else { "" }))).max_by_key(|(end, _)| *end);
        if let Some((end, a)) = best {
            (author.1, rest) = (a, &text[end..]);
        } else if let Some((who, after)) = text.split_once('(').filter(|(who, after)| {
            let who = who.trim_end_matches([',', ' ', '.']);
            full_year(after) && after.get(4..5) == Some(")") && who.starts_with(char::is_uppercase) && who.chars().count() > 1 && !who.contains([',', ':', '“']) && who.split_whitespace().count() <= 9
        }) {
            // "MCT, (2009), Indicadores de Ciência e Tecnologia, Maputo"
            (author, rest) = (("corporate", who.trim_end_matches([',', ' ', '.']).to_string()), &text[text.len() - after.len() - 1..]);
        } else {
            let end = stop(text).filter(|i| text[..*i].split_whitespace().count() <= 9 && !text[..*i].contains([',', '“', ':']) && text.starts_with(char::is_uppercase))?;
            // (Then a book with town and publisher, or it is no institution but the title.)
            let after = text[end + 1..].trim_start();
            match stop(after).map(|i| after[i + 1..].trim_start()).filter(|t| town.is_match(t)) {
                Some(_) => (author, rest) = (("corporate", text[..end].to_string()), after),
                None => (author.0, rest) = ("", text),
            }
        }
    }
    rest = rest.trim_start_matches([',', '.', ':', ';', ' ']);
    for editors in ["(eds.)", "(ed.)", "(Eds.)", "(Ed.)", "(coord.)", "(Hrsg.)", "(red.)"] {
        if let Some(r) = rest.strip_prefix(editors) {
            (author.0, rest) = ("editor", r.trim_start_matches([',', '.', ':', ' ']));
        }
    }
    let commas_part = rest.len() != text.len() && text[..text.len() - rest.len()].trim_end().ends_with(',') || year.find(rest).is_some_and(|y| y.as_str().trim_end().ends_with(','));
    let dated = year.find(rest).map_or(0, |m| m.end());
    rest = &rest[dated..];
    let mut more: Vec<(&'static str, String)> = Vec::new();
    let mut kind = "misc";
    let tidy = |t: &str| t.trim_matches([' ', '.', ',', ':', ';', '“', '”', '"', '«', '»']).to_string();
    let (title, after) = if let Some(c) = quoted.captures(rest).filter(|c| c.name("m").is_some() || quote(rest)) {
        // (The Chinese style: "Li Jiaming, Meng Xiaorong. Title[J].", each name with its surname first.)
        if c.name("m").is_some() && !author.1.contains('.') {
            author.1 = author.1.replace(" and ", ", ").replace(", ", " and ");
        }
        (c.name("t").or(c.name("q")).or(c.name("m"))?.as_str().to_string(), c.name("r")?.as_str().to_string())
    } else if let Some(c) = in_marks.captures(rest).filter(|c| !author.1.is_empty() && stop(&c["t"]).is_none()) {
        kind = "article";
        more.push(("journal", tidy(&c["j"])));
        more.extend(c.name("v").map(|v| ("volume", v.as_str().to_string())));
        more.extend(c.name("p").map(|p| ("pages", bibtex_pages(p.as_str()))));
        (c["t"].to_string(), String::new())
    } else if let Some(c) = editor.captures(rest).filter(|_| dated > 0) {
        (c["t"].to_string(), c["r"].to_string())
    } else if let Some((t, r)) = rest.split_once(", in: ").filter(|(t, _)| t.chars().count() > 7 && stop(t).is_none()) {
        (t.to_string(), r.to_string())
    } else if let Some(c) = commas.captures(rest).filter(|c| commas_part && stop(&c["t"]).is_none()) {
        (c["t"].to_string(), c["r"].to_string())
    } else if let Some(c) = spanish.captures(rest).or_else(|| book.captures(rest)).filter(|c| stop(&c["t"]).is_none() && (commas_part || dated > 0 && c["c"].split(' ').count() < 3 && c.name("b").is_some_and(|b| b.as_str().split(' ').count() < 4) && !c["t"].contains(','))) {
        kind = "book";
        more.extend(c.name("b").map(|b| ("publisher", tidy(b.as_str()))));
        (c["t"].to_string(), String::new())
    } else if let Some((t, town)) = rest.rsplit_once(", ").filter(|(_, t)| dated > 0 && commas_part && stop(rest.trim_end_matches('.')).is_none() && t.split_whitespace().count() < 4) {
        (t.to_string(), town.to_string()) // "MCT, (2009), Indicadores de Ciência e Tecnologia, Maputo"
    } else {
        let end = stop(rest)?;
        (rest[..end].to_string(), rest[end + 1..].trim_start_matches(['.', ' ']).to_string())
    };
    // (Without "…, pp. 745–766", "…, 903 pp., Paris", "…, vol" and "…(Princeton Univ" behind it.)
    static BEHIND: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let behind = BEHIND.get_or_init(|| regex::Regex::new(r",? \(?(?:pp?\.? ?\d|\d+ pp?\b|[Vv]ol(?:ume|\.)?(?: ?\d|$)).*$|\([^)]*$").unwrap());
    let title = tidy(&behind.replace(&title, ""));
    // (More names, a journal alone or a scrap of a sentence are no title.)
    static NAMES: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(|| regex::Regex::new(r"^\p{Lu}[\p{L}'’-]+,? (?:\p{Lu}\.|\p{Lu}{1,3}(?:,|$))|^\p{Lu}{1,3}\.|\p{Lu}[\p{L}'’-]+, (?:\p{Lu}\.[ -]?)+(?:,|$| &| and)|(?:^|[ ,])[Ee]ds?\b|^See |^\p{Lu}\p{Ll}+ \(\d{4}\)|\(\d{4}[a-z]?\)$|^[^,]*(?:Press|Publish)").unwrap());
    let words = title.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() > 2).count();
    let after = after.trim_start_matches([',', '.', ' ', '–', '—', '-']);
    let one_word = title.chars().count() > 3 && !title.contains(' ') && !author.1.is_empty() && town_and_publisher(after, false); // "Microserfs. London: Flamingo, 1995"
    if (title.chars().count() < 8 || words < 2) && !one_word || title.contains("http") || title.starts_with(char::is_lowercase) || title.starts_with('(') || names.is_match(&title) || title.contains(". ") && journal_alone(&title) {
        return None;
    }
    // "GEOUSP: Espaço e Tempo, 19(3), 479-484": no town, but the two halves of a journal's name.
    static HALVES: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let halves = HALVES.get_or_init(|| regex::Regex::new(r"^(\p{Lu}[^:;.\d]{1,45}: \p{Lu}[^;:.\d]{2,80}?), (\d{1,4})(?:\([^)]{1,12}\))?, (\d+(?: ?[–—-] ?\d+)?)\b").unwrap());
    if let Some(c) = halves.captures(after) {
        kind = "article";
        more.extend([("journal", tidy(&c[1])), ("volume", c[2].to_string()), ("pages", bibtex_pages(&c[3]))]);
    } else if let Some(c) = town.captures(after).filter(|c| &c["c"] != "In") {
        kind = "book";
        more.push(("publisher", tidy(&c["b"])));
    } else if let Some(c) = place.captures(after).filter(|c| !full_year(&c["v"]) && !["Part", "Vol", "No", "Nr", "Bd", "Volume", "Band", "Jilid", "Año"].contains(&c["j"].trim_matches([' ', '.'])) && !c["j"].contains("Press") && !["Available", "Retrieved", "Accessed", "Disponible", "Disponível"].iter().any(|w| c["j"].starts_with(w))) {
        kind = "article";
        more.push(("journal", tidy(&c["j"])));
        more.push(("volume", c["v"].to_string()));
        more.extend(c.name("p").map(|p| ("pages", bibtex_pages(p.as_str()))));
    }
    let mut fields = vec![author, ("title", title)];
    fields.retain(|f| !f.0.is_empty());
    fields.extend(more);
    Some((kind, fields))
}

/// The paper's reference list as BibTeX (for Zotero, JabRef, LaTeX). With `online`, entries
/// with a DOI are filled from Crossref. The rest are read from the print: articles, books,
/// chapters, meetings and theses with their fields, others as `@misc`; each holds the text as printed, so nothing is lost.
pub fn references_bibtex(doc: &Document, online: bool) -> crate::error::Result<String> {
    let refs = reference_list(doc);
    if refs.entries.is_empty() {
        return Err(no_list(doc));
    }
    let mut out = String::new();
    let mut before = None; // the journal of the entry before this one
    let mut authors = String::new(); // and its authors as printed
    for (i, r) in refs.entries.iter().enumerate().filter(|(_, r)| !is_thanks(&r.text)) {
        let doi = crate::reference::reference_doi(&r.text);
        if let (true, Some(d)) = (online, &doi) {
            if let Ok(w) = crate::reference::lookup(d) {
                out.push_str(&w.bibtex());
                out.push('\n');
                continue;
            }
        }
        let key = format!("{}{}_{}", r.author.replace([' ', '\''], ""), r.year, i + 1);
        let esc = |s: &str| s.replace('&', "\\&").replace('%', "\\%").replace(['{', '}'], "");
        // (Without the label of a mathematician's list: "[Zim89] …")
        static MARK: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let mark = MARK.get_or_init(|| regex::Regex::new(r"^\s*\[\p{Lu}[^\]\s]*\]\s*").unwrap());
        static SEE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let see = SEE.get_or_init(|| regex::Regex::new(r"^(\s*(?:\[?\d{1,3}[\].)]*\s+)?)(?:Vgl\.|Siehe|Cfr?\.|Véase|Voir|See)(?: auch| dazu| also| por ejemplo| aussi)*:? (\p{Lu})").unwrap());
        let mut text = tidied(&see.replace(&mark.replace(&r.text, ""), "$1$2"));
        if !text.contains(char::is_alphanumeric) {
            continue; // ("Acesso em: 10 de ago. de 2011." in a paragraph of its own)
        }
        if let Some(m) = crate::citations::same_author().find(&text) {
            let year = m.as_str().find(|c: char| c == '(' || c.is_ascii_digit()).unwrap_or(0);
            text = format!("{authors} {}", &text[year..]);
        } else {
            authors = r.year.get(..4).and_then(|y| text.find(y)).map(|i| text[..i].trim_end_matches(['(', ' ']).to_string()).unwrap_or_default();
        }
        let russian = printed_gost(&text);
        let article = if russian.is_some() { None } else { year_first_place_article(&text).or_else(|| printed_article(&text)).or_else(|| year_last_article(&text)) };
        // "ibid." is the journal of the reference before.
        let article = article.and_then(|mut a| {
            if a[2] == "ibid." {
                a[2] = before.take()?;
            }
            Some(a)
        });
        before = article.as_ref().map(|a| a[2].clone());
        let mut fields = vec![];
        let mut kind = if article.is_some() { "article" } else { "misc" };
        let line = |k: &str, v: &str| if k == "corporate" { format!("  author = {{{{{}}}}}", esc(v)) } else if k == "title" { format!("  title = {{{{{}}}}}", esc(v)) } else { format!("  {k} = {{{}}}", esc(v)) };
        if let Some(a) = &article {
            // (Doubled braces keep the capitals of formulas and names.)
            fields.extend(["author", "title", "journal", "volume", "pages"].iter().zip(a).filter(|(_, v)| !v.is_empty()).map(|(k, v)| line(k, v.trim_end_matches([';', ' ']))));
        } else if let Some((k, other)) = russian.or_else(|| {
            let (one, two) = (printed_other(&text), printed_with_title(&text));
            let has = |o: &(&str, Vec<(&'static str, String)>), k: &str| o.1.iter().find(|f| f.0 == k).map(|f| f.1.trim_end_matches('.').to_string());
            match (one, two) {
                (Some(one), _) if one.0 != "misc" => Some(one),
                // The first found authors and title alone: the second adds the journal or the publisher of that title.
                // (A colon among the authors: they were read into the title.)
                (Some(mut one), Some(two)) if has(&one, "title").is_some() && !has(&one, "author").is_some_and(|a| a.contains(':')) => {
                    let same = has(&one, "title") == has(&two, "title");
                    // (Behind a publisher stands the year, "250 p.", an address or nothing: "Gene Networks: Methods and Protocols, 229-248" has none.)
                    let publisher = |p: String| {
                        let after = text.rfind(&p).map_or("-", |i| text[i + p.len()..].trim_start_matches([' ', ',', '.', ';', '(', ')']));
                        let pages = after.trim_start_matches(|c: char| c.is_ascii_digit());
                        after.is_empty() || full_year(after) || pages.len() < after.len() && pages.trim_start().starts_with('p') || ["http", "www", "ISBN", "Dispon", "Available"].iter().any(|w| after.starts_with(w))
                    };
                    if same && (has(&two, "publisher").is_some_and(publisher) || has(&two, "pages").is_some()) {
                        one.0 = two.0;
                        one.1.extend(two.1.into_iter().filter(|f| !matches!(f.0, "author" | "editor" | "corporate" | "title")));
                    }
                    Some(one)
                }
                (one, two) => two.or(one),
            }
        }) {
            kind = k;
            fields.extend(other.iter().map(|(k, v)| line(k, &paired(v))));
            // Nothing but the authors: the title is what stands in quotation marks.
            static QUOTED: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            let quoted = QUOTED.get_or_init(|| regex::Regex::new("“([^“”]{12,300}?)[,.]?[”“]").unwrap());
            if let Some(c) = quoted.captures(&text).filter(|_| other.iter().all(|f| f.0 == "author")) {
                fields.push(line("title", &c[1]));
            }
        }
        fields.push(format!("  {} = {{{}}}", if kind != "misc" { "annote" } else { "note" }, esc(&r.text)));
        // (Not the year in which a web page was looked at.)
        if r.year.get(..4).is_some_and(|y| text.contains(y)) && !fields.iter().any(|f| f.starts_with("  year = ")) {
            fields.push(format!("  year = {{{}}}", r.year.trim_end_matches(char::is_alphabetic)));
        }
        if let Some(d) = doi {
            fields.push(format!("  doi = {{{d}}}"));
        }
        out.push_str(&format!("@{kind}{{{key},\n{}\n}}\n\n", fields.join(",\n")));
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
    fn brazilian_references_are_read() {
        let article = |t: &str| year_last_article(&tidied(t)).map(|a| a[1..].join("|"));
        assert_eq!(article("AFGAN, N.H.; CARVALHO, M.G. Multi-criteria assessment of power plants. Energy, v. 27, n. 8, p. 739-755, 2002. http://dx.doi.org/10.1016/S0360-5442(02)00019-1").unwrap(), "Multi-criteria assessment of power plants|Energy|27|739--755");
        assert_eq!(article("COYLE, I. M. A view of pension plans. Public Administration Review, v. 72, n.6, p. 786-787, 2012.").unwrap(), "A view of pension plans|Public Administration Review|72|786--787");
    }

    #[test]
    fn russian_references_are_read() {
        let read = |t: &str| printed_gost(&tidied(t)).map(|(k, f)| f.iter().fold(k.to_string(), |s, f| s + "|" + &f.1));
        for (text, want) in [
            ("1 . Панин А .В ., Сон А .А . Зарождение дефектов // Физ. мезомех. – 2000. – Т. 3. – № 1. – С. 83–92.", "article|Панин, А.В. and Сон, А.А.|Зарождение дефектов|Физ. мезомех|3|1|83--92|2000"),
            ("Korbel A., Martin P. Microstructural events of strain // Acta metal. – 1988. – V. 36. – P. 2575–2586.", "article|Korbel, A. and Martin, P.|Microstructural events of strain|Acta metal|36|2575--2586|1988"),
            ("3. Kovalenko A.V. Dekompozicija sistemy/ A.V. Kovalenko, M.H. Urtenov // Doklady Akademii nauk. 2014. T. 458. no. 5. P. 526–527.", "article|Kovalenko, A.V. and Urtenov, M.H.|Dekompozicija sistemy|Doklady Akademii nauk|458|526--527|2014"),
            ("Авдонина Т.В. Культура речи на обучение // Материалы Международной конференции. Минск, 22-23 ноября 2012. С. 3-5.", "incollection|Авдонина, Т.В.|Культура речи на обучение|Материалы Международной конференции|3--5|2012"),
            ("Гудзь С.П. Бактерії Chlorobium Ya-2002 // Український журнал. – 2009. – № 5. – Т. 81. – С. 26–33.", "article|Гудзь, С.П.|Бактерії Chlorobium Ya-2002|Український журнал|81|5|26--33|2009"),
        ] {
            assert_eq!(read(text).as_deref(), Some(want));
        }
        assert!(read("Smith A (2015) Ozone. Nature 5, 1–2. https://doi.org/10.1/x").is_none());
    }

    #[test]
    fn authors_end_where_the_title_begins() {
        let read = |t: &str| { let t = tidied(t); printed_with_title(&t).or_else(|| printed_other(&t)).map(|(k, f)| f.iter().fold(k.to_string(), |s, f| s + "|" + &f.1)) };
        assert_eq!(read("MONTEIRO, C.A.F. A Frente Polar Atlântica e as Chuvas. São Paulo: USP/IG, 1969. 68p.").as_deref(), Some("book|MONTEIRO, C.A.F.|A Frente Polar Atlântica e as Chuvas|USP/IG"));
        assert!(read("ZAVATTINI, J.A.; BOIN, M.N. Climatologia Geográfica: teoria e prática. Campinas: Alínea, 2013. 150p.").unwrap().contains("|ZAVATTINI, J.A. and BOIN, M.N.|Climatologia Geográfica: teoria e prática"));
        assert_eq!(read("CESAR NETO, J.C. A crise hídrica no Estado de São Paulo. GEOUSP: Espaço e Tempo (Online), v. 19, n. 3, p. 479-484, 2015.").as_deref(), Some("article|CESAR NETO, J.C.|A crise hídrica no Estado de São Paulo|GEOUSP: Espaço e Tempo|19|479--484"));
        assert_eq!(["Applied to gas turbine engines”, Tech", "Wydawnictwo “Impuls", "The “new” view"].map(paired), ["Applied to gas turbine engines", "Wydawnictwo “Impuls”", "The “new” view"]);
        assert!(read("Csank, J.T. and Simon, D.L., 2013, „Sensor data qualification technique applied to gas turbine engines”, Tech. Rep. NASA/TM-2013, USA.").unwrap().contains("|Csank, J.T. and Simon, D.L.|Sensor data qualification technique applied to gas turbine engines"));
        assert_eq!(bibtex_authors("McDonough, W. F. & Sun, S.-s.").as_deref(), Some("McDonough, W. F. and Sun, S.-s."));
        assert_eq!(bibtex_authors("Calva-Estrada, S.d.J., Simon, D. l.").as_deref(), Some("Calva-Estrada, S.d.J. and Simon, D. l."));
        assert_eq!(bibtex_authors(&tidied("Kwak, H.‐T., Naiman, R. J. … Valone, T. J.")).as_deref(), Some("Kwak, H.-T. and Naiman, R. J. and Valone, T. J."));
        assert_eq!(read("Dudek Antoni, 2005, Pierwsze lata III Rzeczypospolitej 1989–2001, Kraków: Wydawnictwo Arcana.").as_deref(), Some("book|Dudek Antoni|Pierwsze lata III Rzeczypospolitej 1989–2001|Wydawnictwo Arcana"));
        assert_eq!(read("DURAND, Gilbert.1984. Les Structures de l’imaginaire, Paris, Dunod.").as_deref(), Some("book|DURAND, Gilbert|Les Structures de l’imaginaire|Dunod"));
        assert_eq!(read("Stamer, P.: Strukturorientierte Umweltpolitik. - Göttingen 1976.").as_deref(), Some("misc|Stamer, P.|Strukturorientierte Umweltpolitik"));
        assert!(read("FINDIK, Hakkı & ÖZTÜRK, Erkan (2016), “Türkiye’de Muhasebe Eğitimi”, Muhasebe Dergisi, 18(3), 1-25.").unwrap().starts_with("article|FINDIK, Hakkı and ÖZTÜRK, Erkan|Türkiye’de Muhasebe Eğitimi|Muhasebe Dergisi|18"));
    }

    #[test]
    fn access_dates_belong_to_no_field() {
        for (text, clean) in [
            ("Hoja de datos de seguridad. Revisado el 6 de octubre de 2021 en la url https://bit.ly/3aytsIg.", "Hoja de datos de seguridad."),
            ("IBGE. Disponível em: www.ibge.gov.br Acesso em: 02 julho 2018.", "IBGE."),
            ("WHO (2019) Report. https://who.int [Accessed 3 May 2020].", "WHO (2019) Report."),
            ("Statistik. URL: https://x.de (дата обращения: 12.03.2019).", "Statistik."),
            ("Smith J (2015) Ozone retrieved from satellite data in 2014. Nature 5, 1–2", "Smith J (2015) Ozone retrieved from satellite data in 2014. Nature 5, 1–2"),
        ] {
            assert_eq!(tidied(text), clean);
        }
    }

    #[test]
    fn citations_in_the_text_are_found() {
        let t = ["(dyar et al. 1993a, b; el goresy et al. 1974a) porter & white (in press), reid et al. (submitted), ma et al. in press".to_string()];
        for (a, y) in [("dyar", "1993a"), ("dyar", "1993b"), ("el goresy", "1974"), ("porter", "2009"), ("reid", "2010"), ("ma", "2015")] {
            assert!(cites(&t, a, y), "{a} {y}");
        }
        for (a, y) in [("dyar", "1993c"), ("goresy", "1984"), ("olsen", "1999")] {
            assert!(!cites(&t, a, y), "{a} {y}");
        }
        let t = ["(dodd et al. 1982; chen et al. 1996, 1998; xie 2001a)".to_string()];
        assert!(cites_without_letter(&t, "chen", "1996a") && cites_without_letter(&t, "chen", "1998b"));
        assert!(!cites_without_letter(&t, "xie", "2001b") && !cites_without_letter(&t, "dodd", "1996a") && !cites_without_letter(&t, "chen", "1996"));
        assert_eq!(crate::reference::to_ascii("trønnes"), crate::reference::to_ascii("trönnes"));
    }

    #[test]
    fn thanks_among_the_references() {
        assert!(is_thanks("30. We thank Y. Tatsumi, T. Tsuchiya and D. Yuen for discussions."));
        assert!(is_thanks("[41] This work was supported by JSPS."));
        assert!(!is_thanks("12. Weidner, D. J. Phys. Earth Planet. Inter. 3, 4 (1990)."));
    }

    #[test]
    fn printed_books_chapters_and_meetings() {
        let f = |t: &str| {
            let (kind, v) = printed_other(&tidied(t)).unwrap_or_else(|| panic!("not read: {t}"));
            let get = |k: &str| v.iter().find(|f| f.0 == k).map_or("", |f| f.1.as_str()).to_string();
            assert!(!get("author").is_empty(), "{t}");
            (kind, [get("title"), get("booktitle") + &get("school") + &get("journal"), get("editor"), get("publisher"), get("pages")])
        };
        let s = |a: [&str; 5]| a.map(String::from);
        assert_eq!(f("McSween, H.Y., Gosh, A., 2002. Thermal evolution models of asteroids. In: Bottke, W.F., Binzel, R.P. (Eds.), Asteroids III. Univ. of Arizona Press, Tucson, pp. 559–571."), ("incollection", s(["Thermal evolution models of asteroids", "Asteroids III", "Bottke, W.F. and Binzel, R.P.", "Univ. of Arizona Press", "559--571"])));
        assert_eq!(f("Sharp T. G. and DeCarli P. S. 2006. Shock effects in meteorites. In Meteorites and the early solar system II, edited by Lauretta D. S. and McSween H. Y. Tucson, Arizona: The University of Arizona Press. pp. 653–677."), ("incollection", s(["Shock effects in meteorites", "Meteorites and the early solar system II", "", "The University of Arizona Press", "653--677"])));
        assert_eq!(f("Lapen T. J. and Irving A. J. 2018. Compositions for a suite of shergottites (abstract #2773). 49th Lunar and Planetary Science Conference. CD-ROM."), ("inproceedings", s(["Compositions for a suite of shergottites", "49th Lunar and Planetary Science Conference", "", "", ""])));
        assert_eq!(f("Moulik, P. (2016), Earth’s elastic structure from seismological observations, PhD thesis, Columbia Univ., New York."), ("phdthesis", s(["Earth’s elastic structure from seismological observations", "Columbia Univ", "", "", ""])));
        assert_eq!(f("Baldwin, R. B. (1949), The Face of the Moon, Univ. of Chicago Press, Chicago, Ill."), ("book", s(["The Face of the Moon", "", "", "Univ. of Chicago Press", ""])));
        assert_eq!(f("Asay, J.R., and Shahinpoor, M., 1993, High-Pressure Shock Compression of Solids: New York, Springer-Verlag, 389 p."), ("book", s(["High-Pressure Shock Compression of Solids", "", "", "Springer-Verlag", ""])));
        assert_eq!(f("Baziotis, I.P., Yang, L., 2013. The Tissint Martian meteorite as evidence. Nat. Commun. http://dx.doi.org/10.1038/ncomms2414."), ("article", s(["The Tissint Martian meteorite as evidence", "Nat. Commun", "", "", ""])));
        // The year last.
        assert_eq!(f("[1]  M.K. Weisberg, T.J. McCoy, A.N. Krot, Systematics and evaluation of meteorite classification, in: D.S. Lauretta, H.Y. McSween Jr. (Eds.), Meteorites and the Early Solar System II, The University of Arizona Press, Tucson, 2006, pp. 19–52."), ("incollection", s(["Systematics and evaluation of meteorite classification", "Meteorites and the Early Solar System II", "Lauretta, D.S. and McSween, H.Y.", "The University of Arizona Press", "19--52"])));
        assert_eq!(f("29. Stevenson, D. J. in Origin of the Earth (eds Newsom, H. E. & Jones, J. H.) 231–249 (Oxford Univ. Press, Oxford, 1990)."), ("incollection", s(["", "Origin of the Earth", "", "Oxford Univ. Press", "231--249"])));
        assert_eq!(f("[7]  H.J. Melosh, Impact Cratering: A Geologic Process, Oxford University Press, Oxford, 1989, 245 pp."), ("book", s(["Impact Cratering: A Geologic Process", "", "", "Oxford University Press", ""])));
        assert_eq!(f("23. Christian, J. W. Transformations in Metals and Alloys (Pergamon, 1975)."), ("book", s(["Transformations in Metals and Alloys", "", "", "Pergamon", ""])));
        assert_eq!(f("45. P. S. De Carli et al., “Laboratory impact experiments versus natural impact events” in Catastrophic Events and Mass Extinctions, C. Koeberl, K. G. MacLeod, Eds. (Geological Society of America, 2002), pp. 595–605.").1[0], "Laboratory impact experiments versus natural impact events");
        assert!(matches!(printed_other("Asay J. R. and Shahinpoor M., eds. 1993. High-pressure shock compression of solids. New York: Springer. 393 p."), Some(("book", v)) if v[0] == ("editor", "Asay, J. R. and Shahinpoor, M.".to_string())));
        assert_eq!(f("T. G. Sharp and P. S. DeCarli, “Shock effects in meteorites,” Meteorites and the Early Solar System II, Ed. by D. S. Lauretta and H. Y. McSween, Jr., (University of Arizona Press, Tucson, 2006), pp. 653–677."), ("incollection", s(["Shock effects in meteorites", "Meteorites and the Early Solar System II", "", "University of Arizona Press", "653--677"])));
        assert_eq!(f("1. Brearley, A. J. & Krot, A. N. Metasomatism in the early solar system. In Metasomatism and the Chemical Transformation of Rock 659–789 (Springer, 2013).").1[4], "659--789");
        assert!(printed_other("Dreibus, G., Palme, 1996. Cosmochemical constraints on the sulfur content in the Earth's core. Geochim. Cosmochim. Acta 60 (7), 1125–1130.").is_none());
        // ("shocked L6" names no editor.)
        assert_eq!(f("Xie X. and Sharp T. G. (2002) Fayalite-spinel in shocked Umbarger L6 chondrite. 33rd Lunar and Planetary Science Conference, p. 1859."), ("inproceedings", s(["Fayalite-spinel in shocked Umbarger L6 chondrite", "33rd Lunar and Planetary Science Conference", "", "", "1859"])));
        assert_eq!(f("11. Zaisheng, H., Hao, W. & Rui, C. Transboundary Aquifers in Asia 10–18 (United Nations Educational Organization, 2006)."), ("book", s(["Transboundary Aquifers in Asia", "", "", "United Nations Educational Organization", "10--18"])));
        assert_eq!(f("3. Hawthorne, F.C.; Della Ventura, G. Amphibole: Crystal Chemistry; Rosso, J.J., Ed.; Mineralogical Society of America: Chantilly, VA, USA, 2007; Volume 67."), ("book", s(["Amphibole: Crystal Chemistry", "", "Rosso, J.J.", "Mineralogical Society of America", ""])));
        assert_eq!(f("Sklute, E.C. (2006) Spectroscopy of synthetic olivine, 1–38 p. B.A. thesis, Mount Holyoke College, South Hadley.").1[0], "Spectroscopy of synthetic olivine");
        // Nothing certain: the authors alone, and no fields at all without a year or authors.
        assert_eq!(f("Schreinemakers, F. A. H. (1915), In-, Mono-, and Divariant Equilibria, Muller, Amsterdam."), ("misc", s([""; 5])));
        assert!(printed_other("12 August 1991 30 October 1994 20 June 1996").is_none());
        assert!(printed_other("R. M. Thompson, X. Xie, Am. Mineral. 2013, 98, 1585.").is_none());
    }

    #[test]
    fn printed_references_become_articles() {
        let f = |t: &str| printed_article(t).unwrap_or_else(|| panic!("not read: {t}"));
        assert_eq!(f("Lofgren, G., 1974. Plagioclase crystal morphology. Am. J. Sci. 274 (3) 243–273.")[2..], ["Am. J. Sci", "274", "243--273"].map(String::from));
        assert_eq!(f("Albarède, F., Luais, B., 1997. The geochemical regimes of the volcano during the last 530,000 years. J. Petrol. 38, 171–201.")[1..], ["The geochemical regimes of the volcano during the last 530,000 years", "J. Petrol", "38", "171--201"].map(String::from));
        assert_eq!(f("Brigatti, M.F., and Poppi, L. (1991) Effect of Ti substitution in biotite: American Mineralogist, 76, 1174–1183.")[1..], ["Effect of Ti substitution in biotite", "American Mineralogist", "76", "1174--1183"].map(String::from));
        assert_eq!(f("Tomioka N. and Ito M. 2016. Discovery of tetragonal garnet in a meteorite. Science Advances 2:e1501725.")[2..], ["Science Advances", "2", "e1501725"].map(String::from));
        assert_eq!(f(&tidied("Yeomans, D.K., and 12 colleagues, 1997. Estimating the mass of Mathilde. Science 278, 2106–2109."))[0], "Yeomans, D.K. and others");
        assert_eq!(f("Ohtani, E., Kato, T., 1991. Stability of majorite (Mg, Fe)SiO3 at high pressures and 1800 °C. Earth Planet. Sci. Lett. 102, 158–166.")[1..], ["Stability of majorite (Mg, Fe)SiO3 at high pressures and 1800 °C", "Earth Planet. Sci. Lett", "102", "158--166"].map(String::from));
        assert_eq!(f(&tidied("Ito, E., Takahashi, E., 1989. Postspinel transformations in the system. J. Geophys. Res. 94, 10,637– 10,646."))[3..], ["94", "10637--10646"].map(String::from));
        assert_eq!(f("Foley, S.F., 2009. The composition of near-solidus melts. Lithos 112S, 274–283.")[2..], ["Lithos", "112S", "274--283"].map(String::from));
        let a = f("Xie X. and Sharp T. G. (2004) Majorite in shock veins from Kankan, Guinea. Earth Planet. Sci. Lett. 304(1–2), 257–270. http://dx.doi.org/10.1/x");
        assert_eq!(a, ["Xie, X. and Sharp, T. G.", "Majorite in shock veins from Kankan, Guinea", "Earth Planet. Sci. Lett", "304", "257--270"].map(String::from));
        let a = f("Lin, J.-F., D. L. Heinz, and H. K. Mao (2003), Stability of magnesiowustite, J. Geophys. Res., 108, B12345.");
        assert_eq!(a, ["Lin, J.-F. and Heinz, D. L. and Mao, H. K.", "Stability of magnesiowustite", "J. Geophys. Res.", "108", "B12345"].map(String::from));
        let a = f("Ohta, K., et al., 2012. Conductivity of (Mg, Fe)O solid solutions. Nature 439, 192–194.");
        assert_eq!((a[0].as_str(), a[1].as_str(), a[2].as_str()), ("Ohta, K. and others", "Conductivity of (Mg, Fe)O solid solutions", "Nature"));
        let a = f("[12]  Alexander C. M. O’D., Flank A-M, and O'Neill HStC (2004) Conductivity of the solid solutions. Nature 439, 192–194.");
        assert_eq!(a[0], "Alexander, C. M. O’D. and Flank, A-M and O'Neill, HStC");
        assert_eq!(f("Kanamori, H. & Mizutani, H. (1968). Thermal diffusivity of minerals. J. Geophys. Res. 73, No. 2, 595–605.")[2..], ["J. Geophys. Res", "73", "595--605"].map(String::from));
        assert_eq!(f("43. van Thienen P, Lognonné Ph (2006) A top-down origin for martian mantle plumes. Icarus 185:197–210.")[0], "van Thienen, P and Lognonné, Ph");
        assert_eq!(f("Bangerth, W., and the SuperCam Science Team (2017) A raman spectrometer for Mars. Icarus 185:197–210.")[0], "Bangerth, W. and SuperCam Science Team");
        let a = f("Raymond, S. N., & Izidoro, A. 2017, Icar, 297, 134");
        assert_eq!(a, ["Raymond, S. N. and Izidoro, A.", "", "Icar", "297", "134"].map(String::from));
        let a = f("Shim, S.H., Shen, G., 2000. The equation of state of CaSiO3 perovskite to 108 GPa at 300 K. Phys. Earth Planet. Inter. 120, 327–338.");
        assert_eq!(a[2], "Phys. Earth Planet. Inter");
        assert_eq!(f("Xie, X., and Sharp, T.G., 2002, Fayalite in the Umbarger chondrite: Geology, v. 30, p. 18–59.")[2], "Geology");
        let a = f("Nichols, A.R.L., and Hill, J. (2002) Is the Iceland hot spot also wet? Evidence from the water contents of basalts. Earth and Planetary Science Letters, 202, 77–87.");
        assert_eq!((a[1].as_str(), a[2].as_str()), ("Is the Iceland hot spot also wet? Evidence from the water contents of basalts", "Earth and Planetary Science Letters"));
        let a = f("Ahrens TJ, Gregson V Jr (1964) Shock compression of crustal rocks. J Geophys Res 69(22):4839–4874");
        assert_eq!((a[0].as_str(), a[2].as_str()), ("Ahrens, TJ and Gregson, V", "J Geophys Res"));
        let a = f("Abramov, O. and Kring, D.A. (2004) Numerical modeling of an impact-induced hydrothermal system. J Geophys Res 109, doi:10.1029/2003JE002213.");
        assert_eq!((a[2].as_str(), a[3].as_str(), a[4].as_str()), ("J Geophys Res", "109", ""));
        let a = f("McSween H. Y. Jr. and Xie X. (1996) Shock features of chondrites. Antarctic Meteor. Res., 31, 255–264.");
        assert_eq!(a[0], "McSween, H. Y. Jr. and Xie, X.");
        let a = f("Chandra U, Pandey K K and Sharma S M 2016 High-pressure investigations on Piplia Kalan eucrite up to 16 GPa; Geosci. Front. 7 265–271.");
        assert_eq!(a, ["Chandra, U and Pandey, K K and Sharma, S M", "High-pressure investigations on Piplia Kalan eucrite up to 16 GPa", "Geosci. Front.", "7", "265--271"].map(String::from));
        // Books, chapters and lists with the year last are not of this kind.
        for t in ["Lay, T., Wallace, T.C., 1995. Modern Global Seismology. Academic Press.", "Davies, G. F., Mechanics of subducted lithosphere, J. Geophys. Res., 85, 6304-6318, 1980."] {
            assert_eq!(printed_article(t), None, "{t}");
        }
    }

    /// The styles of other fields and languages.
    #[test]
    fn references_of_other_fields_have_their_titles() {
        let of = |t: &str| {
            let (kind, fields) = printed_with_title(t).unwrap_or(("none", vec![]));
            let get = |k: &str| fields.iter().find(|f| f.0 == k).map_or("", |f| f.1.as_str()).to_string();
            [kind.to_string(), get("author") + &get("corporate") + &get("editor"), get("title"), get("journal") + &get("publisher"), get("volume"), get("pages")]
        };
        let is = |t: &str, want: [&str; 6]| assert_eq!(of(t), want.map(String::from), "{t}");
        is("13. Ma B, Zhang K, Liang C: An effective algorithm for peptide de novo sequencing. J Comput Syst Sci 2005, 70:418-430.", ["article", "Ma, B and Zhang, K and Liang, C", "An effective algorithm for peptide de novo sequencing", "J Comput Syst Sci", "70", "418--430"]);
        is("[40] . Li A, Yalkowsky SH. Solubility of organic solutes in ethanol-water mixtures. J Pharm Sci, 83: 1735-1740, 1994.", ["article", "Li, A and Yalkowsky, SH", "Solubility of organic solutes in ethanol-water mixtures", "J Pharm Sci", "83", "1735--1740"]);
        is("16. SL Morgan, RA Oster. The effect of folic acid supplements. Arthritis Rheumatism 2004;50:3104–11.", ["article", "Morgan, SL and Oster, RA", "The effect of folic acid supplements", "Arthritis Rheumatism", "50", "3104--11"]);
        is("22. Pierce WD, Cheney CD. Behavior analysis and learning. 5th ed. New York, NY: Psychology Press; 2013.", ["book", "Pierce, WD and Cheney, CD", "Behavior analysis and learning", "Psychology Press", "", ""]);
        is("16. National Autism Centre. National Standards Report. Randolph, MA: National Autism Centre; 2009.", ["book", "National Autism Centre", "National Standards Report", "National Autism Centre", "", ""]);
        is("Korta, Kepa and John Perry. 2011. Critical Pragmatics. An Inquiry into Reference. Cambridge: Cambridge University Press.", ["misc", "Korta, Kepa and John Perry", "Critical Pragmatics", "", "", ""]);
        is("Recanati, François. 2004. Literal Meaning. Cambridge: Cambridge University Press.", ["book", "Recanati, François", "Literal Meaning", "Cambridge University Press", "", ""]);
        is("Frey, Werner/Pittner, Karin (1998): „Zur Positionierung der Adverbiale im deutschen Mittelfeld“. Linguistische Berichte 176: 489–534.", ["article", "Frey, Werner and Pittner, Karin", "Zur Positionierung der Adverbiale im deutschen Mittelfeld", "Linguistische Berichte", "176", "489--534"]);
        is("Rotter, J.B. [1975]: «Some problems related to the constructs». Journal of Consulting Psychology, 43, 56-67.", ["article", "Rotter, J.B.", "Some problems related to the constructs", "Journal of Consulting Psychology", "43", "56--67"]);
        is("Propp, Vladimir (1968), Morphology of the Folk Tale, Austin, University of Texas Press.", ["book", "Propp, Vladimir", "Morphology of the Folk Tale", "University of Texas Press", "", ""]);
        is("PAZ, Octavio. Corriente alterna. México, Siglo XXI, 1967.", ["misc", "PAZ, Octavio", "Corriente alterna", "", "", ""]);
        is("[14]  Li Jiaming, Meng Xiaorong. High stability manganate used to extract lithium[J]. Chemical Industry and Engineering, 2023, 40(2): 1-12.", ["article", "Li Jiaming and Meng Xiaorong", "High stability manganate used to extract lithium", "Chemical Industry and Engineering", "40", "1--12"]);
        is("Botta R., La norma penale nel diritto della Chiesa, Bologna 2001.", ["book", "Botta, R.", "La norma penale nel diritto della Chiesa", "", "", ""]);
        is("40. Shukla, P. R., Dhar, S. and Mahapatra, D., Low-carbon Society Scenarios for India, Climate Policy, Vol. 8, pp 156-176, 2008", ["article", "Shukla, P. R. and Dhar, S. and Mahapatra, D.", "Low-carbon Society Scenarios for India", "Climate Policy", "8", "156--176"]);
        // Books and footnotes of the humanities.
        is("Franck, Georg, Mentaler Kapitalismus: Eine politische Ökonomie des Geistes. Wien: Carl Hanser Verlag, 2005.", ["book", "Franck, Georg", "Mentaler Kapitalismus: Eine politische Ökonomie des Geistes", "Carl Hanser Verlag", "", ""]);
        is("May, Christopher, The Information Society: A Sceptical View. Cambridge: Polity Press, 2002.", ["book", "May, Christopher", "The Information Society: A Sceptical View", "Polity Press", "", ""]);
        is("Pynchon, Thomas, Inherent Vice. New York: Penguin Press, 2009.", ["book", "Pynchon, Thomas", "Inherent Vice", "Penguin Press", "", ""]);
        is("Coupland, Douglas, Microserfs. London: Flamingo, 1995.", ["book", "Coupland, Douglas", "Microserfs", "Flamingo", "", ""]);
        assert_eq!(of("2 Steven Levy, “Google Throws Open Doors to Its Top-Secret Data Center,” Wired, October 17, 2012.")[1..3], ["Steven Levy", "Google Throws Open Doors to Its Top-Secret Data Center"]);
        assert_eq!(of("Edmund Burke, A Philosophical Enquiry into the Origin of our Ideas of the Sublime, London: Routledge, 1958, originally published in 1757.")[1], "Edmund Burke");
        assert_eq!(of("MCT, (2009), Indicadores de Ciência e Tecnologia de Moçambique, Maputo")[1..3], ["MCT", "Indicadores de Ciência e Tecnologia de Moçambique"]);
        assert_eq!(of("[4] Eko Prasetyo, Data Mining Konsep Dan Aplikasi Menggunakan Matlab, PT.Andi, Yogyakarta, 2012")[..3], ["book", "Eko Prasetyo", "Data Mining Konsep Dan Aplikasi Menggunakan Matlab"]);
        assert_eq!(of("Carlo Ginzburg, Il formaggio e i vermi, Einaudi, Torino 1976.")[..3], ["book", "Carlo Ginzburg", "Il formaggio e i vermi"]);
        assert_eq!(of("[1] Arhami, M., & Nasir, M. (2020). Data Mining (R. Indah utami, Ed.; 1st ed.). cv andi offset.")[1..3], ["Arhami, M. and Nasir, M.", "Data Mining"]);
        is("A. CICCONE, R. HALL (1996), Productivity and the density of economic activity, “American Economic Review”, 86, 1, pp. 54-70.", ["article", "CICCONE, A. and HALL, R.", "Productivity and the density of economic activity", "American Economic Review", "86", "54--70"]);
        assert_eq!(of("PEIRANO BASSO, Luisa. Marcha de Montevideo. Buenos Aires, Ediciones B, 2001.")[1..3], ["PEIRANO BASSO, Luisa", "Marcha de Montevideo"]);
        assert_eq!(of("45. Parrinello CM, Bhatt DL. Finerenone in diabetic kidney disease: A systematic review. Diabetes & Metabolic Syndrome: Clinical Research & Reviews 2022")[1], "Parrinello, CM and Bhatt, DL");
        // (Which is a name and which the title cannot be told.)
        assert_eq!(of("[6] Kusrini, Emha Taufiq Luthfi, Algoritma Data Mining, Penerbit C.V Andi, Yogyakarta 2009")[2], "");
        assert_eq!(of("Costa, Leonardo.(S/D),”Inclusão digital: uma alternativa para o social?”, In Revista Brasileira de Inovação, Vol. 1, n. 2")[1..3], ["Costa, Leonardo", "Inclusão digital: uma alternativa para o social?"]);
        assert_eq!(of("10 H. Schuster-Šewc, Die Luthersche Reformation bei den Lausitzer Sorben, in: Zeitschrift für Slawistik 28 (1983) 6, S. 308–315.")[..5], ["article", "Schuster-Šewc, H.", "Die Luthersche Reformation bei den Lausitzer Sorben", "Zeitschrift für Slawistik", "28"]);
        // (What is no title: more names, a journal and its volume, a scrap.)
        for t in ["Bridges, J.C., Jeffries, T.E., Grady, M.M., 2002. Trace", "[21] J. Alkemper, H. Fuess, Z. Krist. 1998, 213, 282.", "Zinner E., in Treatise on Geochemistry, Holland, H.D., Eds., Elsevier"] {
            is(t, ["none", "", "", "", "", ""]);
        }
        is("19. Tomioka, N. et al. Static amorphization of plagioclase in shock experiments. Meteorit. Planet. Sci. (in the press).", ["misc", "Tomioka, N. and others", "Static amorphization of plagioclase in shock experiments", "", "", ""]);
        let iop = printed_article("[247]  Pospieszczyk A. et al 2003 J. Nucl. Mater. 313 223 https://doi.org/10.1016/S0022-3115").unwrap();
        assert_eq!([&iop[1], &iop[2], &iop[3], &iop[4]], ["", "J. Nucl. Mater.", "313", "223"]);
    }

    #[test]
    fn a_citation_may_go_on_after_the_foot_of_the_page() {
        let lines = |t: &[&str]| t.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let page = lines(&["at permeability boundaries (Rabinowicz et al.,", "Downloaded from academic.oup.com on 22 November 2021", "30 Journal of Petrology", "2002), and during strong shear"]);
        assert!(cites_apart(&page, "Rabinowicz", "2002") && !cites_apart(&page, "Rabinowicz", "2003"));
        assert!(cites_apart(&lines(&["(Franz et al. 1996; Woodland and", "Table 4. Compositions", "Koch 2003; Lazarov et al. 2009)."]), "Woodland", "2003"));
        assert!(!cites_apart(&lines(&["Rabinowicz et al. (1984) found", "2002) and so on"]), "Rabinowicz", "2002"));
    }

    #[test]
    fn references_are_named_with_capitals() {
        let name = |a: &str| label(&Reference { number: None, label: String::new(), author: a.into(), year: "2017".into(), text: String::new(), page: 1, bbox: [0.0; 4] });
        assert_eq!((name("moyano-cambero"), name("van der berg")), ("Moyano-Cambero 2017".into(), "van der Berg 2017".into()));
    }

    #[test]
    fn numbered_references_with_year_and_volume_become_articles() {
        let f = |t: &str| year_first_place_article(t);
        let a = f("[1]  Le Bas MJ, Le Maitre RW, Zanettin B. A chemical classification of volcanic rocks. J Pet 1986;27(3):745–50. https://doi.org/10.1093/petrology/27.3.745.").unwrap();
        assert_eq!(a, ["Le Bas, MJ and Le Maitre, RW and Zanettin, B", "A chemical classification of volcanic rocks", "J Pet", "27", "745--50"].map(String::from));
        let a = f("3 Funamori N, Jeanloz R, Nguyen J H, et al. High-pressure transformations in MgAl2O4. J Geophys Res, 1998, 103: 20813–20818").unwrap();
        assert_eq!(a, ["Funamori, N and Jeanloz, R and Nguyen, J H and others", "High-pressure transformations in MgAl2O4", "J Geophys Res", "103", "20813--20818"].map(String::from));
        assert_eq!(f("Xie X. and Sharp T. G. (2004) Majorite in shock veins. Earth Planet. Sci. Lett. 304, 257–270."), None);
    }

    #[test]
    fn references_with_the_year_last_become_articles() {
        assert_eq!(year_last_article("[31]  J. M. Hughes, B. L. Jolliff, J. Rakovan, Am. Mineral. 2008, 93, 1300.").unwrap()[2..], ["Am. Mineral.", "93", "1300"].map(String::from));
        let f = |t: &str| year_last_article(t).unwrap_or_else(|| panic!("not read: {t}"));
        for (text, want) in [
            ("[2]  A. Putnis, G.D. Price, High-pressure (Mg,Fe)2SiO4 phases in the Tenham chondritic meteorite, Nature 280 (1979) 217^218.", ["Putnis, A. and Price, G.D.", "High-pressure (Mg,Fe)2SiO4 phases in the Tenham chondritic meteorite", "Nature", "280", "217--218"]),
            ("17. W. von Engelhardt, J. Arndt, Shock metamorphism in lunar samples. Science 167, 669–670 (1970).", ["von Engelhardt, W. and Arndt, J.", "Shock metamorphism in lunar samples", "Science", "167", "669--670"]),
            ("6. Terasaki, H., Frost, D. J. & Langenhorst, F. Percolative core formation in planetesimals. Earth Planet. Sci. Lett. 273, 132–137 (2008).", ["Terasaki, H. and Frost, D. J. and Langenhorst, F.", "Percolative core formation in planetesimals", "Earth Planet. Sci. Lett.", "273", "132--137"]),
            ("[5]  V. Buchwald, Philos. Trans. R. Soc. Lond. A 1977, 286, 453.", ["Buchwald, V.", "", "Philos. Trans. R. Soc. Lond. A", "286", "453"]),
            ("Bass, J. D. and Anderson, D. L.: Composition of the upper mantle: geophysical tests, Geophys. Res. Lett., 11, 237–240, https://doi.org/10.1029/GL011i003p00229, 1984.", ["Bass, J. D. and Anderson, D. L.", "Composition of the upper mantle: geophysical tests", "Geophys. Res. Lett.", "11", "237--240"]),
            ("3. Ringwood, A., Reid, A. F., High-pressure KAlSi3O8, an aluminosilicate, Acta Cryst., 1967, 23: 1093.", ["Ringwood, A. and Reid, A. F.", "High-pressure KAlSi3O8, an aluminosilicate", "Acta Cryst.", "23", "1093"]),
            ("7. M. Murakami et al., Geophys. Res. Lett. 32, L03304 (2005).", ["Murakami, M. and others", "", "Geophys. Res. Lett.", "32", "L03304"]),
            ("[11]  L. Gautron, M. Madon, A study of the stability of anorthite in the transition zone, Earth Planet. Sci. Lett. 125 (1994) 281^291.", ["Gautron, L. and Madon, M.", "A study of the stability of anorthite in the transition zone", "Earth Planet. Sci. Lett.", "125", "281--291"]),
            ("Davies, G. F., Mechanics of subducted lithosphere, J. Geophys. Res., 85, 6304-6318, 1980.", ["Davies, G. F.", "Mechanics of subducted lithosphere", "J. Geophys. Res.", "85", "6304--6318"]),
        ] {
            assert_eq!(f(text), want.map(String::from), "{text}");
        }
        assert_eq!(tidied("4. C.A. McCammon, Nature387, 694–-7 (1997). Li ( 1989) 41998) .1995) 41"), "4. C.A. McCammon, Nature387, 694–7 (1997). Li (1989) (1998) (1995) 41".replace("Nature387", "Nature 387"));
        assert_eq!(year_last_article("[22] R.A.F. Grieve, M.R. Dence, Impact and Explosion Cratering, eds. D.J. Roddy (Pergamon, New York, 1977) p. 791."), None);
    }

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
        assert!(has("Figure 2: mentioned before Figure 1"), "{found:?}");
        assert!(has("Table 3: mentioned but has no caption"), "{found:?}");
        assert!(has("Figure 4: never mentioned"), "{found:?}");
        assert!(has("EBSD: abbreviation"), "{found:?}");
        assert!(!has("XRD:"), "every reader knows XRD: {found:?}");
        assert!(has("GPa: written as “GPa” and as “Gpa”"), "{found:?}");
        assert!(has("µm: written as"), "{found:?}");
        assert!(has("Length:"), "{found:?}");
        assert!(!has("Figure 2: never"), "{found:?}");
        assert!(!has("Figure 5:"), "Fig.5. is a caption: {found:?}");
        assert!(!has("Table 6:"), "Table 6 alone on its line is a caption: {found:?}");
        assert!(!has("K2O:"), "an oxide, not an abbreviation: {found:?}");
        // What published papers have and no reader takes for a mistake: other papers' figures, a
        // supplement's, "Figs. 1 and 2", meanings given in words, systems, samples, "wt %".
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let lines = [
            "Veins (Smith et al., 2009; Fig. 1) resemble Fig. 7 of Jones et al. (2012), fig. 14 in van der Molen and Paterson (1979) and Figure 9 of Z. Liu et al. (2017); fig. 12 therein.",
            "More spectra are in Supplementary Fig. 8 and in Figs. 2a, b and 3, and the minerals are listed in Tables 1 and 2.",
            "We used mid-ocean ridge basalt as a glass; MORB is common, and MORB melts at 5 GPa in the CMAS system, CMAS.",
            "Samples NWA 7034 and KLB-1 and KLB-1 were heated at 13-IDD and 13-IDD with the MELTS model, and MELTS is good.",
            "Raman spectroscopy with EBSD (electron backscatter diffraction) and EBSD maps gave 3 wt% and then 4 wt % of it.",
            "Figure 1. The vein.",
            "Figure 2. The grain.",
            "Figure 3. The rim.",
            "Table 1. Compositions.",
            "Table 2. Raman bands.",
            "Table 1. (continued)",
            "The profile runs NNW-SSE and again NNW-SSE; Fig. 3.5b of the third chapter and the list in Table 2018 stay unread.",
            "Figure 3.5. The profile.",
        ];
        crate::stamp::add_text_block(&mut doc, 1, 0.05, 0.05, &lines.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &crate::stamp::TextStyle { size: 8.0, ..Default::default() }, 20.0).unwrap();
        let found: Vec<String> = check_manuscript(&doc).into_iter().map(|i| format!("{}: {}", i.what, i.problem)).collect();
        assert_eq!(found.len(), 1, "only the length: {found:?}");
    }
}
