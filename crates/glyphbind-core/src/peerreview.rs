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

/// Science and Nature number their thanks with the references: "30. We thank Y. Tatsumi …".
fn is_thanks(text: &str) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^\s*[\[(]?\d{1,3}[\]).]*\s+(?:We (?:are|thank|acknowledge|gratefully)|I thank|Thanks|Supported by|Acknowledg|(?:This|The|Our) (?:work|research|study|paper) (?:was|is|has))").unwrap()).is_match(text)
}

fn label(r: &Reference) -> String {
    match r.number {
        Some(n) => format!("[{n}]"),
        None => {
            // The author is kept in small letters, for comparing: "van der berg" → "van der Berg".
            let at = r.author.rfind(' ').map_or(0, |i| i + 1);
            let mut start = true;
            let name: String = r.author[at..].chars().map(|c| if std::mem::replace(&mut start, c == '-') { c.to_ascii_uppercase() } else { c }).collect();
            format!("{}{name} {}", &r.author[..at], r.year)
        }
    }
}

/// Checks the reference list. Without the internet: references never cited in the text.
/// With `online`, every DOI in the list is also looked up on Crossref (only the DOI is
/// sent): DOIs it does not know, and retracted or withdrawn papers.
pub fn check_references(doc: &Document, online: bool) -> crate::error::Result<Vec<RefIssue>> {
    let refs = reference_list(doc);
    if refs.entries.is_empty() {
        return Err(no_list(doc));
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
        let text = crate::citations::plain(&text.split_whitespace().collect::<Vec<_>>().join(" "));
        for (r, c) in refs.entries.iter().zip(cited.iter_mut()) {
            if *c || r.author.chars().count() < 2 || r.year.is_empty() {
                *c = true; // no name or no year to look for: not reported
                continue;
            }
            let pat = format!(r"(?:^|\PL){}\b.{{0,60}}?\b{}\b", regex::escape(&r.author).replace(' ', " ?"), regex::escape(&r.year));
            *c = regex::Regex::new(&pat).is_ok_and(|re| re.is_match(&text));
        }
    }
    let mut out: Vec<RefIssue> = refs
        .entries
        .iter()
        .zip(&cited)
        .filter(|(r, c)| !**c && !is_thanks(&r.text))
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

/// Why there is no reference list: pages that are pictures have no text yet.
fn no_list(doc: &Document) -> crate::error::GlyphbindError {
    let pictures = (1..=doc.get_pages().len() as u32).any(|p| crate::ocr::needs_ocr(doc, p));
    crate::error::GlyphbindError::InvalidArgument(if pictures { "No reference list found: some pages are pictures. Recognize their text (OCR) first." } else { "No reference list found (no \"References\" heading)" }.into())
}

/// A reference without the small faults some PDFs have in their text, so that it can be read:
/// "78–-95", "( 1989)", "41998)" and ".1995)" for "(1995)", "Nature387, 694 (1997)".
fn tidied(text: &str) -> String {
    static RES: std::sync::OnceLock<[(regex::Regex, &str); 7]> = std::sync::OnceLock::new();
    let res = RES.get_or_init(|| {
        [(r"[–—―][-\u{ad}]|―|--", "–"), (r"\b(\d{1,2}),(\d{3})[–-](\d{1,2}),(\d{3})\b", "$1$2–$3$4"), (r"(\p{Lu}\.)(\p{Lu}\p{Ll})", "$1 $2"), (r"^(\p{L}+),(\p{Lu}\.)", "$1, $2"), (r"\( ((?:1[89]|20)\d\d)", "($1"), (r" [./4)]((?:1[89]|20)\d\d[a-z]?\))", " ($1"), (r"(\p{Ll}|\p{Ll}\.)(\d{1,3}, [A-Z]?\d+(?:[–-]\d+)? \((?:1[89]|20)\d\d\))", "$1 $2")].map(|(r, to)| (regex::Regex::new(r).unwrap(), to))
    });
    res.iter().fold(text.to_string(), |t, (r, to)| r.replace_all(&t, *to).into_owned())
}

/// The authors as BibTeX wants them: "Ai Y. and Lange R. A.", "Fei, Y., & Mao, H.-K." and
/// "Lin, J.-F., D. L. Heinz" become "Ai, Y. and Lange, R. A."…
fn bibtex_authors(text: &str) -> Option<String> {
    static INITIALS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static AFTER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static BEFORE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let initials = INITIALS.get_or_init(|| regex::Regex::new(r"^(?:(?:\p{Lu}(?:[a-z]|['’]\p{Lu}|-\p{L})?\.?[ -]*){1,4}|HSt\.?C\.?)$").unwrap());
    let after = AFTER.get_or_init(|| regex::Regex::new(r"^(\D+?) ((?:\p{Lu}(?:[a-z]|['’]\p{Lu}|-\p{L})?\.[ -]*){1,4}|\p{Lu}{1,3}\.?|\p{Lu}(?: \p{Lu}){1,2}|\p{Lu}-\p{L}|HSt\.?C\.?)$").unwrap());
    let before = BEFORE.get_or_init(|| regex::Regex::new(r"^((?:\p{Lu}(?:[a-z]|['’]\p{Lu}|-\p{L})?\.[ -]*){1,4})(\D+)$").unwrap());
    let text = text.strip_suffix(" Jr").unwrap_or(text).replace(" Jr,", ",").replace(" and ", ", ").replace('&', ", ").replace("et al.", ", others").replace("et al", ", others");
    let mut out: Vec<String> = Vec::new();
    let mut bare = false; // the last one is a surname without initials
    for piece in text.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        if matches!(piece, "others" | "Jr" | "Jr.") {
            if piece == "others" {
                out.push("others".into());
            }
            bare = false;
        } else if bare && initials.is_match(piece) {
            let last = out.last_mut()?;
            *last = format!("{last}, {piece}");
            bare = false;
        } else if let Some(c) = after.captures(piece) {
            out.push(format!("{}, {}", &c[1], c[2].trim()));
            bare = false;
        } else if let Some(c) = before.captures(piece) {
            out.push(format!("{}, {}", &c[2], c[1].trim()));
            bare = false;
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
    let place = PLACE.get_or_init(|| regex::Regex::new(r"[,.]? (?:v\. ?|[Vv]ol\. ?)?(\d{1,4}(?:[–-]\d{1,4})?|[A-Z]\d{1,3}) ?(?:\([^)]{1,12}\))?[,:] ?(?:pp?\. ?|no\. ?[\d-]+, p\. ?)?([A-Z]{0,2}\d[\d.]{0,9}(?: ?[–—^e-] ?[A-Z]{0,2}\d+)?)").unwrap());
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
    // (Astronomers print no title: "2017, Icar, 297, 134".)
    let p = place.captures_iter(rest).find(|c| c.get(0).is_some_and(|m| m.start() > 15 || journal_alone(rest[..m.start()].trim())));
    // "J Geophys Res 109, doi:10.1029/2003JE002213": no pages.
    let p = p.or_else(|| VOLUME.get_or_init(|| regex::Regex::new(r"[,.]? (\d{1,4}) ?(?:\([^)]{1,12}\))?[,.:]? ()(?:doi|DOI|https?://)").unwrap()).captures(rest))?;
    let head = rest[..p.get(0)?.start()].trim();
    let (title, journal) = title_and_journal(head, &p[0])?;
    let journal = journal.trim_end_matches(',').trim();
    // A chapter in a book is no article; a name of a journal is short.
    if journal.len() > 90 || journal.len() < 3 || journal.starts_with("In ") || journal.starts_with("In:") || journal.contains("(Ed") || title.split_whitespace().count() == 1 {
        return None;
    }
    Some([author, title.trim_matches(['"', '“', '”', ' ']).to_string(), journal.to_string(), p[1].to_string(), bibtex_pages(&p[2])])
}

/// "217^218", "653e677" and "192–194." as BibTeX writes them: "217--218".
fn bibtex_pages(p: &str) -> String {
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
    let comma = head.rfind(", ").filter(|i| head[i + 2..].starts_with(char::is_uppercase));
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
        _ => head.match_indices(". ").find(|(i, _)| journal_alone(&head[i + 2..])).map(|(i, _)| (&head[..i], &head[i + 2..]))?,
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

/// As `printed_article`, for lists with the year last: "Authors, Title, Journal 280 (1979) 217–218",
/// "Authors, Title. Journal 173, 307–330 (2017)", "Authors, Journal 1977, 286, 453" and
/// "Authors, Title, Journal, 85, 6304–6318, 1980". The title is empty where none is printed.
fn year_last_article(text: &str) -> Option<[String; 5]> {
    static RES: std::sync::OnceLock<(Vec<regex::Regex>, regex::Regex, regex::Regex)> = std::sync::OnceLock::new();
    let (places, name, number) = RES.get_or_init(|| {
        let (vol, pages, year) = (r"(?:[Vv]ol\. ?)?(?P<v>\d{1,4}(?:[–-]\d{1,4})?|[A-Z]\d{1,3})", r"(?:pp?\. ?)?(?P<p>[A-Z]{0,2}\d[\d.]{0,9}(?: ?[–—^e-] ?[A-Z]{0,2}\d+)?)", r"(?:1[89]|20)\d\d");
        let part = r" ?(?:\([^)]{1,12}\))?";
        let surname = r"(?:(?:[Vv][ao]n|[Dd]e[rn]?|[Dd]el|[Dd]i|[Ll][ae]|El|zu|ter) )*(?:[dO]['’])?\p{Lu}[\p{L}'’-]+(?: Jr\.?)?";
        let initials = r"(?:\p{Lu}[a-z]?\.[ -]*)";
        (
            [format!(r"[, ]{vol}{part}, {pages}(?:,? (?:https?://|doi:)\S+)? ?\({year}\)"), format!(r"[, ]{vol} ?\({year}\),? {pages}"), format!(r"[, ]{year}, {vol},(?: \d+,)? {pages}"), format!(r"[, ]{vol}{part}, {pages}(?:, (?:https?://|doi:) ?\S+)?, {year}\b"), format!(r"[, ]{year}, {vol}{part}: ?{pages}")].iter().map(|r| regex::Regex::new(r).unwrap()).collect(),
            regex::Regex::new(&format!(r"^(?:(?P<i>{initials}{{1,4}})(?P<s>{surname})|(?P<t>{surname}),? (?P<j>{initials}{{1,4}})|(?P<o>et al\.?))(?P<sep>,? ?(?:and|&) |[,;] ?(?:and |& )?|[.:]? ?)")).unwrap(),
            regex::Regex::new(r"^\s*[\[(]?\d{1,3}[\]).]*\s+").unwrap(),
        )
    });
    let text = &text[number.find(text).map_or(0, |m| m.end())..];
    let p = places.iter().filter_map(|r| r.captures(text)).min_by_key(|c| c.get(0).unwrap().start())?;
    let mut rest = &text[..p.get(0)?.start()];
    let mut authors: Vec<String> = Vec::new();
    while let Some(n) = name.captures(rest) {
        let get = |k: &str| n.name(k).map_or("", |m| m.as_str().trim());
        authors.push(if n.name("o").is_some() { "others".into() } else { format!("{}{}, {}{}", get("s"), get("t"), get("i"), get("j")) });
        rest = &rest[n[0].len()..];
        if !n["sep"].contains([',', ';', '&']) && !n["sep"].contains("and") && !rest.starts_with("et al") {
            break;
        }
    }
    let rest = rest.trim().trim_end_matches(',').trim_start_matches([',', '.', ':', ' ']);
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

/// The paper's reference list as BibTeX (for Zotero, JabRef, LaTeX). With `online`, entries
/// with a DOI are filled from Crossref. The rest are read from the print: articles with their
/// fields, others as `@misc`; each holds the text as printed, so nothing is lost.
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
        let mut text = tidied(&r.text);
        if let Some(m) = crate::citations::same_author().find(&text) {
            let year = m.as_str().find(|c: char| c == '(' || c.is_ascii_digit()).unwrap_or(0);
            text = format!("{authors} {}", &text[year..]);
        } else {
            authors = r.year.get(..4).and_then(|y| text.find(y)).map(|i| text[..i].trim_end_matches(['(', ' ']).to_string()).unwrap_or_default();
        }
        let article = year_first_place_article(&text).or_else(|| printed_article(&text)).or_else(|| year_last_article(&text));
        // "ibid." is the journal of the reference before.
        let article = article.and_then(|mut a| {
            if a[2] == "ibid." {
                a[2] = before.take()?;
            }
            Some(a)
        });
        before = article.as_ref().map(|a| a[2].clone());
        let mut fields = vec![];
        if let Some(a) = &article {
            // (Doubled braces keep the capitals of formulas and names.)
            fields.extend(["author", "title", "journal", "volume", "pages"].iter().zip(a).filter(|(_, v)| !v.is_empty()).map(|(k, v)| if *k == "title" { format!("  title = {{{{{}}}}}", esc(v)) } else { format!("  {k} = {{{}}}", esc(v)) }));
        }
        fields.push(format!("  {} = {{{}}}", if article.is_some() { "annote" } else { "note" }, esc(&r.text)));
        if !r.year.is_empty() {
            fields.push(format!("  year = {{{}}}", r.year.trim_end_matches(char::is_alphabetic)));
        }
        if let Some(d) = doi {
            fields.push(format!("  doi = {{{d}}}"));
        }
        out.push_str(&format!("@{}{{{key},\n{}\n}}\n\n", if article.is_some() { "article" } else { "misc" }, fields.join(",\n")));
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
    fn thanks_among_the_references() {
        assert!(is_thanks("30. We thank Y. Tatsumi, T. Tsuchiya and D. Yuen for discussions."));
        assert!(is_thanks("[41] This work was supported by JSPS."));
        assert!(!is_thanks("12. Weidner, D. J. Phys. Earth Planet. Inter. 3, 4 (1990)."));
    }

    #[test]
    fn printed_references_become_articles() {
        let f = |t: &str| printed_article(t).unwrap_or_else(|| panic!("not read: {t}"));
        let a = f("Xie X. and Sharp T. G. (2004) Majorite in shock veins from Kankan, Guinea. Earth Planet. Sci. Lett. 304(1–2), 257–270. http://dx.doi.org/10.1/x");
        assert_eq!(a, ["Xie, X. and Sharp, T. G.", "Majorite in shock veins from Kankan, Guinea", "Earth Planet. Sci. Lett", "304", "257--270"].map(String::from));
        let a = f("Lin, J.-F., D. L. Heinz, and H. K. Mao (2003), Stability of magnesiowustite, J. Geophys. Res., 108, B12345.");
        assert_eq!(a, ["Lin, J.-F. and Heinz, D. L. and Mao, H. K.", "Stability of magnesiowustite", "J. Geophys. Res.", "108", "B12345"].map(String::from));
        let a = f("Ohta, K., et al., 2012. Conductivity of (Mg, Fe)O solid solutions. Nature 439, 192–194.");
        assert_eq!((a[0].as_str(), a[1].as_str(), a[2].as_str()), ("Ohta, K. and others", "Conductivity of (Mg, Fe)O solid solutions", "Nature"));
        let a = f("[12]  Alexander C. M. O’D., Flank A-M, and O'Neill HStC (2004) Conductivity of the solid solutions. Nature 439, 192–194.");
        assert_eq!(a[0], "Alexander, C. M. O’D. and Flank, A-M and O'Neill, HStC");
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

    #[test]
    fn references_are_named_with_capitals() {
        let name = |a: &str| label(&Reference { number: None, author: a.into(), year: "2017".into(), text: String::new(), page: 1, bbox: [0.0; 4] });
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
