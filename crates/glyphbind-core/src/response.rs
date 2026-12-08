//! Response to reviewers: the reviewers' points, from a decision letter (pasted text) or from
//! the comments reviewers left in the manuscript PDF, laid out point by point with room for the
//! authors' response and the changes made, as text or a Word document.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

use crate::office::{docx_from_paragraphs, Para};

/// One point a reviewer made.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// "Reviewer 1", "Editor", or a commenter's name.
    pub reviewer: String,
    pub text: String,
    /// Where in the manuscript, e.g. "L42–45" or "p. 3" (empty when not known).
    pub place: String,
}

/// A heading that starts one reviewer's comments: "Reviewer #1:", "Reviewer 2 (Remarks to the
/// Author)", "Referee B", "Editor's comments". Returns the name to use ("Reviewer 1").
fn reviewer_heading(line: &str) -> Option<String> {
    let t = line.trim().trim_end_matches(':').trim();
    if t.is_empty() || t.chars().count() > 80 {
        return None;
    }
    let lower = t.to_lowercase();
    let lower = lower.strip_prefix("comments from ").or_else(|| lower.strip_prefix("comments of ")).unwrap_or(&lower);
    for (word, name) in [("reviewer", "Reviewer"), ("referee", "Referee")] {
        if let Some(rest) = lower.strip_prefix(word).filter(|r| !r.starts_with(char::is_alphabetic)) {
            let id: String = rest.trim_start_matches([' ', '#', '№', '.']).chars().take_while(|c| c.is_alphanumeric()).collect();
            // "Reviewer 1", "Reviewer B"; a sentence such as "Reviewers agree that…" is not one.
            if !id.is_empty() && (id.chars().all(|c| c.is_ascii_digit()) || id.chars().count() == 1) {
                return Some(format!("{name} {}", id.to_uppercase()));
            }
            if rest.trim().is_empty() {
                return Some(name.into());
            }
        }
    }
    let editor = ["editor", "associate editor", "handling editor", "editor's comments", "editor comments", "editorial comments"];
    editor.iter().any(|e| lower == *e || lower.starts_with(&format!("{e} ")) || lower.starts_with(&format!("{e}'s"))).then(|| "Editor".into())
}

/// The text after a point's number or bullet ("1.", "2)", "(3)", "Q4:", "Comment 5:", "-", "•").
fn numbered(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if let Some(r) = t.strip_prefix(['-', '•', '*', '–']) {
        return r.starts_with(' ').then(|| r.trim_start());
    }
    let lower = t.to_lowercase();
    let skip = ["comment", "point", "q"].iter().find(|p| lower.starts_with(*p)).map_or(0, |p| p.len());
    let r = t[skip..].trim_start();
    let r = r.strip_prefix('(').unwrap_or(r);
    let digits = r.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let r = &r[digits..];
    // "1.2" (a sub-number) stays with the number; "1.5 GPa" is a value, not a point.
    let r = r.strip_prefix(['.', ')', ':']).filter(|r| r.is_empty() || r.starts_with(' '))?;
    let r = r.trim_start();
    (!r.is_empty()).then_some(r)
}

/// Where a point refers to, from "line 42", "lines 42-45", "L42–45", "page 3".
fn place_in(text: &str) -> String {
    let re = regex::Regex::new(r"(?i)\b(?:lines?|l\.?)\s*(\d{1,5})(?:\s*(?:-|–|to|and)\s*(\d{1,5}))?\b").unwrap();
    if let Some(c) = re.captures(text) {
        return match c.get(2) {
            Some(b) => format!("L{}–{}", &c[1], b.as_str()),
            None => format!("L{}", &c[1]),
        };
    }
    let re = regex::Regex::new(r"(?i)\b(?:page|p\.)\s*(\d{1,4})\b").unwrap();
    re.captures(text).map(|c| format!("p. {}", &c[1])).unwrap_or_default()
}

/// The points of a decision letter (pasted text). Each "Reviewer 1" / "Editor" heading starts
/// a reviewer; within one, numbered or bulleted items are the points (text before the first
/// number is a general point), else each paragraph is one. Text before the first heading (the
/// letter's greeting) is left out; with no heading at all, everything is one reviewer's.
pub fn parse_letter(text: &str) -> Vec<Point> {
    let text = text.replace("\r\n", "\n");
    let has_heading = text.lines().any(|l| reviewer_heading(l).is_some());
    // Blocks of (reviewer, lines).
    let mut blocks: Vec<(String, Vec<&str>)> = if has_heading { vec![] } else { vec![("Reviewer".into(), vec![])] };
    // A sign-off ("Sincerely,", "Best regards") ends a block: the name under it is not a point.
    // Editors often sign before the reviewers' comments, so the next heading starts a new block.
    let sign_off = |l: &str| {
        let t = l.trim().trim_end_matches([',', '.', '!']).to_lowercase();
        ["sincerely", "yours sincerely", "sincerely yours", "best regards", "kind regards", "regards", "with best regards", "with kind regards", "best wishes", "with best wishes", "yours truly", "yours faithfully", "respectfully", "warm regards"].contains(&t.as_str())
    };
    let mut ended = false;
    for line in text.lines() {
        match reviewer_heading(line) {
            Some(name) => {
                blocks.push((name, vec![]));
                ended = false;
            }
            None if sign_off(line) => ended = true,
            None => {
                if let Some(b) = blocks.last_mut().filter(|_| !ended) {
                    b.1.push(line);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (reviewer, lines) in blocks {
        let any_numbered = lines.iter().any(|l| numbered(l).is_some());
        let mut cur = String::new();
        let mut flush = |cur: &mut String| {
            let t = cur.split_whitespace().collect::<Vec<_>>().join(" ");
            if !t.is_empty() {
                out.push(Point { reviewer: reviewer.clone(), place: place_in(&t), text: t });
            }
            cur.clear();
        };
        for l in lines {
            if any_numbered {
                if let Some(rest) = numbered(l) {
                    flush(&mut cur);
                    cur.push_str(rest);
                    continue;
                }
            } else if l.trim().is_empty() {
                flush(&mut cur);
                continue;
            }
            cur.push(' ');
            cur.push_str(l.trim());
        }
        flush(&mut cur);
    }
    out
}

/// The points reviewers left as comments in the manuscript PDF: one reviewer per comment
/// author, points in page order, placed by the margin line numbers when there are any.
pub fn points_from_comments(doc: &Document) -> Vec<Point> {
    let mut numbers = std::collections::HashMap::new();
    let mut list: Vec<(u32, f64, Point)> = crate::review::comments(doc)
        .into_iter()
        .filter(|c| !c.reply && (!c.contents.trim().is_empty() || !c.marked_text.trim().is_empty()))
        .map(|c| {
            let nums = numbers.entry(c.page).or_insert_with(|| crate::peerreview::line_numbers(doc, c.page));
            let reviewer = if c.author.trim().is_empty() { "Reviewer".to_string() } else { c.author.trim().to_string() };
            (c.page, -c.rect[3], Point { reviewer, text: crate::peerreview::comment_body(&c), place: crate::peerreview::place(&c, nums) })
        })
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    // Reviewers in the order they first comment.
    let mut order: Vec<String> = Vec::new();
    for (_, _, p) in &list {
        if !order.contains(&p.reviewer) {
            order.push(p.reviewer.clone());
        }
    }
    order.iter().flat_map(|r| list.iter().filter(move |x| &x.2.reviewer == r).map(|x| x.2.clone())).collect()
}

/// Each reviewer with their points numbered E.1 (editor), R1.1, R1.2 (Reviewer 1), RB.1
/// (Referee B), or 1.1, 2.1 by order for reviewers known by name (reviewer, label, point).
fn numbered_points(points: &[Point]) -> Vec<(String, Vec<(String, &Point)>)> {
    let mut groups: Vec<(String, Vec<(String, &Point)>)> = Vec::new();
    for p in points {
        if groups.last().map(|g| &g.0) != Some(&p.reviewer) {
            groups.push((p.reviewer.clone(), Vec::new()));
        }
        let gi = groups.len();
        let g = groups.last_mut().unwrap();
        let id = g.0.strip_prefix("Reviewer ").or_else(|| g.0.strip_prefix("Referee "));
        let prefix = match (g.0.as_str(), id) {
            ("Editor", _) => "E".to_string(),
            (_, Some(id)) => format!("R{id}"),
            _ => gi.to_string(),
        };
        g.1.push((format!("{prefix}.{}", g.1.len() + 1), p));
    }
    groups
}

const RESPONSE: &str = "Response: [Your reply.]";
const CHANGES: &str = "Changes: [What was changed, with page and line numbers in the revised manuscript.]";

/// The response letter as plain text (paste into the journal's form or a word processor).
pub fn response_text(points: &[Point], title: &str) -> String {
    let mut out = format!("Response to reviewers: {title}\n\nWe thank the editor and the reviewers for their careful reading and helpful comments. Our point-by-point responses follow; the reviewers' comments are quoted, and line numbers refer to the revised manuscript.\n");
    for (reviewer, list) in numbered_points(points) {
        out.push_str(&format!("\n{reviewer}\n"));
        for (n, p) in list {
            let at = if p.place.is_empty() { String::new() } else { format!(" ({})", p.place) };
            out.push_str(&format!("\nComment {n}{at}: {}\n{RESPONSE}\n{CHANGES}\n", p.text));
        }
    }
    out
}

/// The response letter as a Word document: a heading per reviewer, each comment quoted, then
/// the response and the changes to fill in.
pub fn response_docx(points: &[Point], title: &str) -> crate::error::Result<Vec<u8>> {
    let mut paras = vec![
        (format!("Response to reviewers: {title}"), Para::Heading1),
        ("We thank the editor and the reviewers for their careful reading and helpful comments. Our point-by-point responses follow; the reviewers' comments are quoted, and line numbers refer to the revised manuscript.".into(), Para::Normal),
    ];
    for (reviewer, list) in numbered_points(points) {
        paras.push((reviewer, Para::Heading2));
        for (n, p) in list {
            let at = if p.place.is_empty() { String::new() } else { format!(" ({})", p.place) };
            paras.push((format!("Comment {n}{at}: {}", p.text), Para::Quote));
            paras.push((RESPONSE.into(), Para::Normal));
            paras.push((CHANGES.into(), Para::Normal));
        }
    }
    docx_from_paragraphs(&paras)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: &str = "Dear Dr. Tiwari,\r\n\r\nYour manuscript needs revision.\r\n\r\nEditor's comments:\r\nPlease shorten the abstract.\r\n\r\nReviewer #1 (Remarks to the Author):\r\nThe paper is interesting.\r\n1. Line 42-45: the pressure of 1.5 GPa seems low.\r\n   Please justify it.\r\n2) Fig. 3 lacks a scale bar.\r\n\r\nReviewer 2:\r\nThe Raman spectra on page 7 are noisy.\r\n\r\nThe conclusions go too far.\r\n";

    #[test]
    fn letters_split_into_reviewers_and_points() {
        let p = parse_letter(LETTER);
        let got: Vec<(&str, &str, &str)> = p.iter().map(|p| (p.reviewer.as_str(), p.text.as_str(), p.place.as_str())).collect();
        assert_eq!(
            got,
            vec![
                ("Editor", "Please shorten the abstract.", ""),
                ("Reviewer 1", "The paper is interesting.", ""),
                ("Reviewer 1", "Line 42-45: the pressure of 1.5 GPa seems low. Please justify it.", "L42–45"),
                ("Reviewer 1", "Fig. 3 lacks a scale bar.", ""),
                ("Reviewer 2", "The Raman spectra on page 7 are noisy.", "p. 7"),
                ("Reviewer 2", "The conclusions go too far.", ""),
            ]
        );
        // No headings: every paragraph is a point of one reviewer.
        let q = parse_letter("First point.\n\nSecond point\nwraps here.");
        assert_eq!(q.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["First point.", "Second point wraps here."]);
        assert!(reviewer_heading("Reviewers agree that the data are new.").is_none());
        assert_eq!(reviewer_heading("Referee B"), Some("Referee B".into()));
        assert_eq!(numbered("1.5 GPa is low"), None);
        assert_eq!(numbered("Comment 3: too long"), Some("too long"));
        // The editor's sign-off is not a reviewer's point, wherever it stands.
        let r = parse_letter("Reviewer 2:
The introduction is too long.

Sincerely,
The Editor
");
        assert_eq!(r.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["The introduction is too long."]);
        let r = parse_letter("Editor:
Please revise.
Best regards,
A. Editor

Reviewer 1:
1. Add a scale bar.
");
        assert_eq!(r.iter().map(|p| (p.reviewer.as_str(), p.text.as_str())).collect::<Vec<_>>(), [("Editor", "Please revise."), ("Reviewer 1", "Add a scale bar.")]);
    }

    #[test]
    fn response_letter_numbers_points_per_reviewer() {
        let p = parse_letter(LETTER);
        let t = response_text(&p, "Shocked olivine");
        assert!(t.starts_with("Response to reviewers: Shocked olivine"));
        assert!(t.contains("\nEditor\n\nComment E.1: Please shorten the abstract.\nResponse: "));
        assert!(t.contains("Comment R1.2 (L42–45): Line 42-45:"));
        assert!(t.contains("\nReviewer 2\n\nComment R2.1 (p. 7): "));
        let docx = response_docx(&p, "Shocked olivine").unwrap();
        assert!(docx.starts_with(b"PK"));
    }

    #[test]
    fn points_from_pdf_comments_group_by_reviewer() {
        let mut doc = crate::pages::blank_document(595.0, 842.0);
        let id = doc.page_iter().next().unwrap();
        let mut annots = Vec::new();
        for (author, y, text) in [("Referee A", 700.0, "Too long."), ("Referee B", 600.0, "Cite Smith 2010."), ("Referee A", 500.0, "Typo.")] {
            use lopdf::Object;
            let a = doc.add_object(lopdf::Dictionary::from_iter(vec![
                ("Type", Object::Name(b"Annot".to_vec())),
                ("Subtype", Object::Name(b"Text".to_vec())),
                ("Rect", Object::Array(vec![100.into(), Object::Real(y), 120.into(), Object::Real(y + 20.0)])),
                ("T", Object::string_literal(author)),
                ("Contents", Object::string_literal(text)),
            ]));
            annots.push(lopdf::Object::Reference(a));
        }
        doc.get_object_mut(id).unwrap().as_dict_mut().unwrap().set("Annots", annots);
        let p = points_from_comments(&doc);
        let got: Vec<(&str, &str, &str)> = p.iter().map(|p| (p.reviewer.as_str(), p.text.as_str(), p.place.as_str())).collect();
        assert_eq!(got, vec![("Referee A", "Too long.", "p. 1"), ("Referee A", "Typo.", "p. 1"), ("Referee B", "Cite Smith 2010.", "p. 1")]);
    }
}
