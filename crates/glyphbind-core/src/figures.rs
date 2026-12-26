//! Figures with their captions: finds "Fig. 3 …" / "Figure 3 …" captions, the images
//! they belong to, and exports each figure as a picture plus its caption text.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

use crate::render::{RenderSnapshot, RenderedPage};
use crate::text::TextLine;

/// A figure found in the document.
#[derive(Debug, Clone)]
pub struct Figure {
    pub page: u32,
    /// "Fig. 3", "Figure 2a" … as printed.
    pub label: String,
    pub caption: String,
    /// The figure's area on the page (user space); None when nothing was found for it.
    pub area: Option<[f64; 4]>,
}

impl Figure {
    /// The name its picture is saved under: "Fig 3 (p4).png", "Figure 15-6 (p9).png".
    pub fn file_name(&self) -> String {
        let n = number(&self.label);
        let word = self.label[..self.label.len() - n.len()].replace('.', "");
        format!("{} {} (p{}).png", word.trim(), n.replace(['.', ':', '/', '\\', '–'], "-"), self.page)
    }
}

/// "Fig. 3", "Figure 12", "FIG. 2" at the start of a line.
pub(crate) fn caption_label(line: &str) -> Option<String> {
    let t = line.trim_start();
    let lower = t.to_lowercase();
    let plen = ["figure", "fig.", "fig"].iter().find(|p| lower.starts_with(*p))?.len();
    let after = t.get(plen..)?.trim_start();
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let mut num = digits(after);
    if num == 0 {
        return None;
    }
    // Books number by chapter: "Figure 15.6", "Fig. 3-2".
    if after[num..].starts_with(['.', '-', '–']) {
        let sep = after[num..].chars().next().map_or(0, char::len_utf8);
        let part = digits(&after[num + sep..]);
        if (1..=2).contains(&part) {
            num += sep + part;
        }
    }
    // "Fig. 3 shows…" in running text is not a caption: captions follow the number with
    // punctuation or a capital, e.g. "Fig. 3." / "Figure 3:" / "Fig. 3 BSE image".
    let tail = after[num..].trim_start();
    let next = tail.chars().next();
    // "fig. 7" is a mention in running text, unless it is a small-capitals "figure 7. Raman spectra".
    if t.starts_with('f') && !tail.strip_prefix('.').is_some_and(|r| r.trim_start().starts_with(char::is_uppercase)) {
        return None;
    }
    // So are "Fig. 8). In fact", "Fig. 2D, Fig. 3" and "Fig. 2. (".
    let mut letter = tail.chars();
    letter.next();
    if next == Some(')') || next.is_some_and(char::is_alphabetic) && matches!(letter.next(), Some(',' | ')')) && !letter.as_str().trim_start().starts_with(|c: char| c.is_alphabetic() && c.is_lowercase()) {
        return None;
    }
    if !matches!(next, None | Some('.' | ':' | '|' | '-' | '–' | '—' | '(' | ')')) && !next.is_some_and(|c| c.is_uppercase() || c.is_ascii_lowercase() && tail.len() < 3) {
        return None;
    }
    // … and "Figure 2(c). For the rest", "Figure 2(f) shows".
    if let Some((part, rest)) = tail.strip_prefix('(').and_then(|r| r.split_once(')')) {
        if part.chars().count() <= 3 && rest.trim_start().starts_with(|c: char| ").,;".contains(c) || c.is_lowercase()) {
            return None;
        }
    }
    let label_len = t.len() - tail.len();
    Some(t[..label_len].trim_end_matches(['.', ':', ' ']).to_string())
}

fn in_a_caption(l: &TextLine, captions: &[(String, String, [f64; 4])]) -> bool {
    captions.iter().any(|(_, _, c)| l.bbox[1] >= c[1] - 1.0 && l.bbox[3] <= c[3] + 1.0 && l.bbox[0] >= c[0] - 1.0 && l.bbox[2] <= c[2] + 1.0)
}

/// The lines of a page that are running text.
fn paragraphs<'a>(lines: &'a [TextLine], captions: &[(String, String, [f64; 4])]) -> Vec<&'a [f64; 4]> {
    // Running text: long lines of words (labels in a figure are short).
    let body: Vec<&[f64; 4]> = lines.iter().filter(|l| !in_a_caption(l, captions) && l.text.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count() > 5 && l.bbox[2] - l.bbox[0] > 150.0).map(|l| &l.bbox).collect();
    // … in paragraphs: a line on its own is a row of labels.
    body.iter().copied().filter(|b| body.iter().any(|o| *o != *b && overlaps_x(o, b) && (o[1] - b[1]).abs() < 2.0 * (b[3] - b[1]).max(o[3] - o[1]) && (o[1] - b[1]).abs() > 3.0)).collect()
}

/// The area of a figure's pictures with the axis numbers, titles and labels set around them.
fn with_labels(pictures: [f64; 4], others: &[[f64; 4]], lines: &[TextLine], captions: &[(String, String, [f64; 4])], drawn: &[[f64; 4]], page: [f64; 4], head: f64) -> [f64; 4] {
    let touch = |a: &[f64; 4], b: &[f64; 4], by: f64| a[0] - by < b[2] && b[0] - by < a[2] && a[1] - by < b[3] && b[1] - by < a[3];
    let body = paragraphs(lines, captions);
    let margin = (page[3] - page[1]) * 0.07;
    let free = |b: &[f64; 4]| {
        b[0] >= page[0] && b[2] <= page[2] && b[1] >= page[1] + margin && b[3] <= page[3] - head && !body.iter().copied().chain(captions.iter().map(|c| &c.2)).chain(others).any(|t| touch(t, b, 0.0))
    };
    // (Not a rule across the column.)
    let shapes = drawn.iter().filter(|b| b[3] - b[1] > 1.5 || b[2] - b[0] < 60.0);
    let words = lines.iter().filter(|l| !in_a_caption(l, captions) && l.text.chars().count() <= 40).map(|l| &l.bbox);
    let mut left: Vec<&[f64; 4]> = shapes.chain(words).filter(|b| free(b)).collect();
    let mut area = pictures;
    // (Raised and lowered letters reach over their line's box.)
    let room = |a: [f64; 4]| [0, 1, 2, 3].map(|i| if a[i] == pictures[i] { a[i] } else if i < 2 { a[i] - 2.0 } else { a[i] + 2.0 });
    loop {
        let (add, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|b| touch(&area, b, 8.0));
        // Nor so far that it takes in what is not the figure's.
        let wider = add.iter().fold(area, |a: [f64; 4], b: &&[f64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        let far = (pictures[0] - wider[0]).max(wider[2] - pictures[2]).max(pictures[1] - wider[1]).max(wider[3] - pictures[3]);
        if wider == area || far > 45.0 || body.iter().copied().chain(captions.iter().map(|c| &c.2)).chain(others).any(|t| touch(t, &wider, -1.0) && !touch(t, &pictures, -1.0)) {
            return room(area);
        }
        area = wider;
        left = rest;
    }
}

/// The area of a figure drawn as lines and shapes, or on a scanned page (`scan`): between its
/// caption and the running text above it, else below it.
fn drawn_area(cap: &[f64; 4], lines: &[TextLine], captions: &[(String, String, [f64; 4])], drawn: &[[f64; 4]], scan: bool, page: [f64; 4], head: f64) -> Option<[f64; 4]> {
    let (in_caption, body) = (|l: &TextLine| in_a_caption(l, captions), paragraphs(lines, captions));
    let stops: Vec<&[f64; 4]> = body.iter().copied().chain(captions.iter().map(|c| &c.2)).filter(|b| *b != cap && overlaps_x(b, cap)).collect();
    let above = (cap[3], stops.iter().filter(|b| b[1] >= cap[3] - 2.0).map(|b| b[1]).fold(page[3], f64::min));
    let below = (stops.iter().filter(|b| b[3] <= cap[1] + 2.0).map(|b| b[3]).fold(page[1], f64::max), cap[1]);
    let labels: Vec<&[f64; 4]> = lines.iter().filter(|l| !in_caption(l) && !body.contains(&&l.bbox)).map(|l| &l.bbox).collect();
    [above, below, (page[1], page[3])].into_iter().enumerate().find_map(|(i, (y0, y1))| {
        // (On a scan nothing tells an empty band below from a figure.)
        if y1 - y0 < 40.0 || scan && i > 0 {
            return None;
        }
        let mut area = if scan {
            // The width of the column (or of the caption, when it is wider).
            let x = stops.iter().fold((cap[0], cap[2]), |x, b| (x.0.min(b[0]), x.1.max(b[2])));
            // (The running head is not part of it.)
            // … or of the labels, when no text stands beside.
            let columns = body.iter().any(|b| b[0] >= cap[2] - 2.0 || b[2] <= cap[0] + 2.0);
            let x = labels.iter().filter(|b| !columns && b[1] >= y0 && b[3] <= y1.min(page[3] - head)).fold(x, |x, b| (x.0.min(b[0] - 5.0), x.1.max(b[2] + 5.0)));
            // (The caption's letters reach over the box that text recognition gave them.)
            [x.0, y0 + 4.0, x.1, y1.min(page[3] - head)]
        } else {
            // What is drawn over the caption, and all that touches it.
            let mut left: Vec<&[f64; 4]> = drawn.iter().filter(|b| b[1] >= y0 - 2.0 && b[3] <= y1 + 2.0 && b[0] >= page[0] && b[2] <= page[2] && (i < 2 || b[3] - b[1] > 1.5 || b[2] - b[0] < 60.0)).collect();
            let mut a = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            let mut near = *cap;
            if i < 2 {
                (near[1], near[3]) = (y0, y1);
            } else {
                // Beside its caption.
                (near[0], near[2]) = (cap[0] - 40.0, cap[2] + 40.0);
            }
            loop {
                let (add, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|b| b[0] <= near[2] && b[2] >= near[0] && b[1] <= near[3] && b[3] >= near[1]);
                if add.is_empty() {
                    break;
                }
                a = add.iter().fold(a, |a: [f64; 4], b: &&[f64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                near = if i < 2 { [a[0].min(cap[0]) - 12.0, y0, a[2].max(cap[2]) + 12.0, y1] } else { [a[0] - 12.0, a[1] - 12.0, a[2] + 12.0, a[3] + 12.0] };
                left = rest;
            }
            // Its axis titles and labels.
            let shapes = a;
            for l in lines.iter().filter(|l| !in_caption(l) && !body.contains(&&l.bbox) && l.bbox[1] >= y0 - 2.0 && l.bbox[3] <= y1 + 2.0) {
                let b = &l.bbox;
                // (Beside its caption nothing stops them from running into the foot of the page.)
                let a0 = if i < 2 { a } else { shapes };
                if i == 2 && overlaps_x(b, cap) {
                    continue;
                }
                if b[0] <= a0[2] + 25.0 && b[2] >= a0[0] - 25.0 && b[1] <= a0[3] + 15.0 && b[3] >= a0[1] - 25.0 {
                    a = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
                }
            }
            a
        };
        let (low, high) = (area[1], area[3]);
        // Not into the text of the next column, nor the figure beside this one.
        let beside = captions.iter().map(|c| &c.2).filter(|c| (c[3] - cap[3]).abs() < 100.0);
        for b in body.iter().copied().filter(|b| b[1] < high && b[3] > low).chain(beside) {
            if b[0] >= cap[2] - 2.0 {
                area[2] = area[2].min(b[0] - 4.0);
            } else if b[2] <= cap[0] + 2.0 {
                area[0] = area[0].max(b[2] + 4.0);
            }
        }
        area = [(area[0] - 2.0).max(page[0]), area[1].max(y0), (area[2] + 2.0).min(page[2]), area[3].min(y1)];
        let text = || body.iter().filter(|b| b[0] >= area[0] && b[2] <= area[2] && b[1] >= area[1] && b[3] <= area[3]).count();
        (area[2] - area[0] > 40.0 && area[3] - area[1] > 40.0 && (i < 2 || !overlaps_x(&area, cap) && text() < 3)).then_some(area)
    })
}

fn overlaps_x(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2]
}

/// Whether line `i` goes on with the sentence of the line above it: "… as shown in / Fig. 6.
/// Although this".
fn runs_on(lines: &[TextLine], i: usize) -> bool {
    let Some(above) = i.checked_sub(1).map(|a| &lines[a]) else { return false };
    let l = &lines[i];
    (above.size - l.size).abs() < 0.3 && (above.bbox[1] - l.bbox[3]).abs() < l.size * 0.9 && overlaps_x(&above.bbox, &l.bbox) && above.text.split_whitespace().count() > 3 && !above.text.trim_end().ends_with(['.', ':', '?', '!', ')', ']', '"', '”'])
}

/// "6" of "Fig. 6" and "Figure 6".
fn number(label: &str) -> &str {
    label.trim_start_matches(|c: char| !c.is_ascii_digit())
}

/// Where the running head of each page ends that has one: a line near the top that stands at the
/// same height on another page, but for its numbers.
pub(crate) fn running_heads(pages: &[(u32, Vec<TextLine>)]) -> std::collections::HashMap<u32, f64> {
    running(pages, false)
}

/// The same at the foot of the pages: where the repeated line starts.
pub(crate) fn running_feet(pages: &[(u32, Vec<TextLine>)]) -> std::collections::HashMap<u32, f64> {
    running(pages, true)
}

fn running(pages: &[(u32, Vec<TextLine>)], foot: bool) -> std::collections::HashMap<u32, f64> {
    let mut seen: std::collections::HashMap<String, Vec<(u32, [f64; 4])>> = Default::default();
    for (page, lines) in pages {
        let top = lines.iter().map(|l| l.bbox[3]).fold(f64::MIN, f64::max);
        let bottom = lines.iter().map(|l| l.bbox[1]).fold(f64::MAX, f64::min);
        for l in lines.iter().filter(|l| if foot { l.bbox[3] < bottom + 45.0 } else { l.bbox[1] > top - 30.0 }) {
            let letters = |l: &TextLine| l.text.chars().filter(|c| c.is_alphabetic()).collect::<String>();
            let words = letters(l);
            // (Words that come again on their own page are a column of a table.)
            if words.chars().count() >= if foot { 4 } else { 6 } && lines.iter().filter(|o| letters(o) == words).count() == 1 {
                seen.entry(words).or_default().push((*page, l.bbox));
            }
        }
    }
    let mut out = std::collections::HashMap::new();
    for places in seen.values() {
        for (page, b) in places.iter().filter(|(p, b)| places.iter().any(|(o, c)| o != p && (c[1] - b[1]).abs() < 2.0)) {
            let end = out.entry(*page).or_insert(if foot { b[3] } else { b[1] });
            *end = if foot { b[3].max(*end) } else { b[1].min(*end) };
        }
    }
    out
}

/// Captions and figure areas on every page.
pub fn find_figures(doc: &Document) -> Vec<Figure> {
    let mut out = Vec::new();
    let ids = doc.get_pages();
    let sheet_of = |page: u32| {
        let id = ids.get(&page).copied().unwrap_or_default();
        crate::inspect::page_box(doc, id, b"CropBox").or_else(|| crate::inspect::page_box(doc, id, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0])
    };
    let mut pages: Vec<(u32, Vec<TextLine>)> = (1..=ids.len() as u32).filter_map(|p| Some((p, crate::text::reading_lines(&crate::text::page_glyphs(doc, p).ok()?)))).collect();
    // (The hidden text of some scans is stretched past the page.)
    for (page, lines) in &mut pages {
        let sheet = sheet_of(*page);
        for b in lines.iter_mut().map(|l| &mut l.bbox) {
            (b[0], b[2]) = (b[0].max(sheet[0]), b[2].min(sheet[2]));
        }
    }
    // The figures with a caption beyond doubt: other lines with their number may be sentences.
    let captioned: std::collections::HashSet<String> = pages.iter().flat_map(|(_, lines)| (0..lines.len()).filter(|i| !runs_on(lines, *i)).filter_map(|i| caption_label(&lines[i].text))).map(|l| number(&l).to_string()).collect();
    let heads = running_heads(&pages);
    for (page, lines) in &pages {
        let page = *page;
        let head = heads.get(&page).copied();
        let images: Vec<[f64; 4]> = crate::text::picture_areas(&crate::text::page_images(doc, page).unwrap_or_default()).into_iter().filter(|b| b[2] - b[0] > 30.0 && b[3] - b[1] > 30.0).collect();
        let sheet = sheet_of(page);
        let mut i = 0;
        let mut captions: Vec<(String, String, [f64; 4])> = Vec::new();
        while i < lines.len() {
            let Some(label) = caption_label(&lines[i].text).filter(|l| !runs_on(lines, i) || !captioned.contains(number(l))) else {
                i += 1;
                continue;
            };
            // The caption runs on while lines follow closely below, up to the next caption.
            let mut text = lines[i].text.clone();
            let mut bbox = lines[i].bbox;
            let mut j = i + 1;
            while j < lines.len() && j - i < 25 {
                let (prev, l) = (&lines[j - 1], &lines[j]);
                let gap = prev.bbox[1] - l.bbox[3];
                if caption_label(&l.text).is_some() || gap > prev.size.max(l.size) * 0.9 || gap < -prev.size || !overlaps_x(&bbox, &l.bbox) {
                    break;
                }
                if text.ends_with('-') {
                    text.pop();
                } else {
                    text.push(' ');
                }
                text.push_str(&l.text);
                bbox = [bbox[0].min(l.bbox[0]), bbox[1].min(l.bbox[1]), bbox[2].max(l.bbox[2]), bbox[3].max(l.bbox[3])];
                j += 1;
            }
            captions.push((label, text, bbox));
            i = j;
        }
        // First the images above / below each caption; then side captions may use only
        // images no other caption has claimed.
        // (The white margin of a picture may reach into the caption.)
        let slack = |b: &[f64; 4]| 2.0 + 0.1 * (b[3] - b[1]);
        // (The picture of a scanned page is not a figure on it.)
        let whole = |b: &[f64; 4]| (b[2] - b[0]) * (b[3] - b[1]) > 0.8 * (sheet[2] - sheet[0]) * (sheet[3] - sheet[1]);
        let on_scan = |b: &[f64; 4], cap: &[f64; 4]| whole(b) && b[0] <= cap[0] && b[1] <= cap[1] && b[2] >= cap[2] && b[3] >= cap[3];
        let mut chosen: Vec<Vec<usize>> = Vec::new();
        for (k, (_, _, cap)) in captions.iter().enumerate() {
            let ceiling = captions[..k].iter().filter(|c| overlaps_x(&c.2, cap) && c.2[1] > cap[3]).map(|c| c.2[1]).fold(f64::MAX, f64::min);
            let above: Vec<usize> = (0..images.len()).filter(|i| { let b = &images[*i]; overlaps_x(b, cap) && !on_scan(b, cap) && b[1] >= cap[3] - slack(b) && b[3] <= ceiling + slack(b) }).collect();
            let below: Vec<usize> = (0..images.len()).filter(|i| { let b = &images[*i]; overlaps_x(b, cap) && !on_scan(b, cap) && b[3] <= cap[1] + slack(b) }).collect();
            chosen.push(if !above.is_empty() {
                above
            } else {
                // Only the nearest band below.
                let top = below.iter().map(|i| images[*i][3]).fold(f64::MIN, f64::max);
                below.into_iter().filter(|i| images[*i][3] >= top - 200.0).collect()
            });
        }
        let claimed: std::collections::HashSet<usize> = chosen.iter().flatten().copied().collect();
        let mut drawn = None;
        for (k, (label, caption, cap)) in captions.iter().enumerate() {
            if chosen[k].is_empty() {
                // A caption set beside its figure (common in Science / Nature layouts).
                chosen[k] = (0..images.len()).filter(|i| { let b = &images[*i]; !claimed.contains(i) && !overlaps_x(b, cap) && b[1] < cap[3] && cap[1] < b[3] }).collect();
            }
            let mut area = (!chosen[k].is_empty()).then(|| chosen[k].iter().map(|i| images[*i]).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]));
            {
                // The page ends below its running head, and the rule under that.
                let (size, head) = match head {
                    Some(h) => ([sheet[0], sheet[1], sheet[2], sheet[3].min(h - 3.0)], 0.0),
                    None => (sheet, (sheet[3] - sheet[1]) * 0.07),
                };
                let scan = images.iter().any(|b| b[0] <= cap[0] && b[1] <= cap[1] && b[2] >= cap[2] && b[3] >= cap[3]);
                let drawn = drawn.get_or_insert_with(|| crate::plotdata::drawn_boxes(doc, page));
                // (Nor the rule under the running head.)
                drawn.retain(|b| b[3] - b[1] > 4.0 || b[2] - b[0] < 60.0 || b[1] < size[3] - 10.0);
                area = match area {
                    Some(a) if !scan => {
                        let others: Vec<[f64; 4]> = (0..images.len()).filter(|i| !chosen[k].contains(i)).map(|i| images[i]).collect();
                        Some(with_labels(a, &others, lines, &captions, drawn, size, head))
                    }
                    // What the scanner took for a picture may be without the legend under it.
                    Some(a) if a[1] >= cap[3] => {
                        let body = paragraphs(lines, &captions);
                        let legend = lines.iter().filter(|l| !in_a_caption(l, &captions) && !body.contains(&&l.bbox)).map(|l| &l.bbox).filter(|b| b[1] >= cap[3] - 2.0 && b[3] <= a[1] + 2.0 && overlaps_x(b, &a));
                        // (With the patches of colour before its words.)
                        Some(legend.fold(a, |a, b| [a[0].min(b[0] - 25.0).max(sheet[0]), a[1].min(b[1] - 2.0), a[2].max(b[2] + 3.0).min(sheet[2]), a[3]]))
                    }
                    None => drawn_area(cap, lines, &captions, drawn, scan, size, head),
                    a => a,
                };
            }
            out.push(Figure { page, label: label.clone(), caption: caption.clone(), area });
        }
    }
    one_caption_each(&mut out);
    // A caption at the foot of a page of text: its figure fills the next page, or the one before.
    for k in 0..out.len() {
        let page = out[k].page;
        let taken = |p: u32| out.iter().any(|f| f.page == p);
        if out[k].area.is_none() && out.iter().filter(|f| f.page == page).count() == 1 {
            let full = [page + 1, page.saturating_sub(1)].into_iter().filter(|p| !taken(*p)).find_map(|p| Some((p, full_page_figure(doc, p, &pages.iter().find(|q| q.0 == p)?.1, heads.get(&p).copied(), sheet_of(p))?)));
            if let Some((p, area)) = full {
                (out[k].page, out[k].area) = (p, Some(area));
            }
        }
    }
    out
}

/// The area of a figure that fills a page without its caption: labels and drawing or a picture,
/// no running text and no table.
fn full_page_figure(doc: &Document, page: u32, lines: &[TextLine], head: Option<f64>, sheet: [f64; 4]) -> Option<[f64; 4]> {
    let table = lines.iter().any(|l| l.text.trim_start().to_lowercase().starts_with("table"));
    if table || lines.len() < 5 || !paragraphs(lines, &[]).is_empty() {
        return None;
    }
    let h = sheet[3] - sheet[1];
    let top = head.map_or(sheet[3] - 0.07 * h, |y| y - 3.0);
    let shown = |b: &[f64; 4]| b[3] <= top && b[1] >= sheet[1] + 0.04 * h && b[0] >= sheet[0] && b[2] <= sheet[2];
    let pictures = crate::text::picture_areas(&crate::text::page_images(doc, page).unwrap_or_default());
    let scan = pictures.iter().any(|b| (b[2] - b[0]) * (b[3] - b[1]) > 0.8 * (sheet[2] - sheet[0]) * h);
    let drawn: Vec<[f64; 4]> = if scan { vec![] } else { crate::plotdata::drawn_boxes(doc, page).into_iter().chain(pictures).filter(|b| shown(b)).collect() };
    if !scan && drawn.len() < 3 {
        return None;
    }
    let all = drawn.iter().chain(lines.iter().map(|l| &l.bbox).filter(|b| shown(b)));
    let a = all.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
    // (On a scan only the labels tell where it is.)
    let by = if scan { 25.0 } else { 3.0 };
    let a = [(a[0] - by).max(sheet[0]), (a[1] - by).max(sheet[1]), (a[2] + by).min(sheet[2]), (a[3] + by).min(top)];
    ((a[2] - a[0]) * (a[3] - a[1]) > 0.3 * (sheet[2] - sheet[0]) * h).then_some(a)
}

/// A large figure may stand on the page before or after its caption, with only "Figure 8" under
/// it: the two are one figure.
fn one_caption_each(figs: &mut Vec<Figure>) {
    let mut k = 0;
    while k < figs.len() {
        let same = |f: &Figure| f.area.is_some() && f.page.abs_diff(figs[k].page) == 1 && number(&f.label) == number(&figs[k].label) && f.caption.len() < f.label.len() + 25;
        match figs.iter().position(same).filter(|_| figs[k].area.is_none()) {
            Some(j) => {
                figs[j].caption = std::mem::take(&mut figs[k].caption);
                figs.remove(k);
            }
            None => k += 1,
        }
    }
}

/// Each figure's area rendered as a picture (`dpi` dots per inch), including anything drawn over
/// the images (labels, arrows, scale bars), and what `make` turns it into. `None` for a figure
/// without a picture, or on a page that cannot be drawn. Every page is drawn once, a few at the same time.
pub fn render_figures<T: Send>(doc: &Document, snapshot: &RenderSnapshot, figs: &[Figure], dpi: f32, make: impl Fn(&Figure, RenderedPage) -> T + Sync) -> Vec<Option<T>> {
    let mut pages: Vec<u32> = figs.iter().filter(|f| f.area.is_some()).map(|f| f.page).collect();
    pages.sort_unstable();
    pages.dedup();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(figs.iter().map(|_| None).collect::<Vec<Option<T>>>());
    // (Four pages at 600 dpi are already half a gigabyte.)
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4).min(pages.len());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                while let Some(page) = pages.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let Ok(img) = snapshot.render_page(*page, dpi / 72.0) else { continue };
                    for (i, f) in figs.iter().enumerate().filter(|(_, f)| f.page == *page) {
                        let made = cut_out(doc, &img, f).map(|cut| make(f, cut));
                        done.lock().unwrap()[i] = made;
                    }
                }
            });
        }
    });
    done.into_inner().unwrap()
}

/// The figure's part of its page's picture.
fn cut_out(doc: &Document, img: &RenderedPage, fig: &Figure) -> Option<RenderedPage> {
    let a = fig.area?;
    let corners = [(a[0], a[1]), (a[2], a[3]), (a[0], a[3]), (a[2], a[1])];
    let fr: Vec<(f64, f64)> = corners.iter().filter_map(|(x, y)| crate::stamp::page_user_to_frac(doc, fig.page, *x, *y).ok()).collect();
    if fr.len() < 4 {
        return None;
    }
    let (w, h) = (img.width as f64, img.height as f64);
    let x0 = (fr.iter().map(|f| f.0).fold(f64::MAX, f64::min) * w).floor().clamp(0.0, w) as u32;
    let x1 = (fr.iter().map(|f| f.0).fold(f64::MIN, f64::max) * w).ceil().clamp(0.0, w) as u32;
    let y0 = (fr.iter().map(|f| f.1).fold(f64::MAX, f64::min) * h).floor().clamp(0.0, h) as u32;
    let y1 = (fr.iter().map(|f| f.1).fold(f64::MIN, f64::max) * h).ceil().clamp(0.0, h) as u32;
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return None;
    }
    let mut rgba = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0..y1 {
        let row = (y * img.width) as usize * 4;
        rgba.extend_from_slice(&img.rgba[row + x0 as usize * 4..row + x1 as usize * 4]);
    }
    Some(RenderedPage { width: x1 - x0, height: y1 - y0, rgba, scale: img.scale })
}

/// Captions as Markdown, linking each exported picture (file names from `files`).
pub fn figures_markdown(figs: &[Figure], files: &[Option<String>], title: &str) -> String {
    let mut md = format!("# Figures: {title}\n");
    for (f, file) in figs.iter().zip(files) {
        md.push_str(&format!("\n## {} (page {})\n\n", f.label, f.page));
        if let Some(name) = file {
            md.push_str(&format!("![{}]({})\n\n", f.label, name.replace(' ', "%20")));
        }
        md.push_str(&f.caption);
        md.push('\n');
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_heads_are_told_from_labels() {
        let line = |text: &str, y: f64| TextLine { text: text.into(), bbox: [50.0, y, 250.0, y + 10.0], size: 10.0 };
        let pages = vec![
            (1, vec![line("Journal of Petrology, 2024", 750.0), line("Pressure (GPa)", 735.0)]),
            (2, vec![line("2 Journal of Petrology, 2024", 751.0), line("Pressure (GPa)", 400.0)]),
            (3, vec![line("Temperature", 750.0)]),
        ];
        let heads = running_heads(&pages);
        assert_eq!((heads.get(&1), heads.get(&2), heads.get(&3)), (Some(&750.0), Some(&751.0), None));
        let feet = running_feet(&[(1, vec![line("Text", 700.0), line("Published by Elsevier 1", 40.0)]), (2, vec![line("Text", 700.0), line("Published by Elsevier 2", 40.0)])]);
        assert_eq!((feet.get(&1), feet.get(&2)), (Some(&50.0), Some(&50.0)));
        let column = |page| (page, vec![line("Carroll (2008)", 750.0), line("Carroll (2008)", 735.0)]);
        assert!(running_heads(&[column(1), column(2)]).is_empty());
    }

    #[test]
    fn a_picture_brings_its_axis_labels() {
        let line = |text: &str, bbox: [f64; 4]| TextLine { text: text.into(), bbox, size: 8.0 };
        let caption = [100.0, 280.0, 300.0, 290.0];
        let words = "running text of the paper goes on here in long lines";
        let lines = vec![
            line("2000", [80.0, 490.0, 97.0, 498.0]),
            line("Time (s)", [180.0, 293.0, 215.0, 299.0]),
            line("Fig. 1. Cooling", caption),
            line(words, [100.0, 512.0, 300.0, 520.0]),
            line(words, [100.0, 524.0, 300.0, 532.0]),
            line("far", [20.0, 400.0, 40.0, 408.0]),
        ];
        let captions = vec![("Fig. 1".to_string(), "Fig. 1. Cooling".to_string(), caption)];
        let (picture, beside) = ([100.0, 300.0, 300.0, 505.0], [306.0, 300.0, 500.0, 505.0]);
        let drawn = [[96.0, 300.0, 100.0, 301.0], [302.0, 400.0, 310.0, 402.0]];
        assert_eq!(with_labels(picture, &[beside], &lines, &captions, &drawn, [0.0, 0.0, 600.0, 800.0], 56.0), [78.0, 291.0, 300.0, 505.0]);
    }

    #[test]
    fn a_caption_facing_its_figure_is_joined() {
        let fig = |page, caption: &str, drawn: bool| Figure { page, label: "Figure 8".into(), caption: caption.into(), area: drawn.then_some([0.0, 0.0, 100.0, 100.0]) };
        let mut f = vec![fig(14, "Figure 8. Snapshots of a run without phase transformation.", false), fig(15, "Figure 8", true)];
        one_caption_each(&mut f);
        assert_eq!((f.len(), f[0].page), (1, 15));
        assert!(f[0].caption.ends_with("transformation."));
        // (Another figure of that number with a caption of its own stays.)
        let mut f = vec![fig(14, "Figure 8. Snapshots.", false), fig(15, "Figure 8. Another paper's figure in the same file.", true)];
        one_caption_each(&mut f);
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn caption_labels() {
        assert_eq!(caption_label("Fig. 3 BSE image of the melt vein").as_deref(), Some("Fig. 3"));
        assert_eq!(caption_label("Figure 12: Raman spectra").as_deref(), Some("Figure 12"));
        assert_eq!(caption_label("FIG. 2. Diffraction pattern").as_deref(), Some("FIG. 2"));
        assert_eq!(caption_label("Fig. 7 Phase transition model").as_deref(), Some("Fig. 7"));
        assert_eq!(caption_label("Fig. 3 shows the melt vein"), None);
        assert_eq!(caption_label("Figures are shown"), None);
        assert_eq!(caption_label("Fig. 8). In fact, SEETalk2012"), None);
        assert_eq!(caption_label("Fig. 2D, Fig. 3, and Table 1)."), None);
        assert_eq!(caption_label("fig. 7). This"), None);
        assert_eq!(caption_label("figure 1. Room-temperature Raman spectra").as_deref(), Some("figure 1"));
        assert_eq!(caption_label("Figure 2(c). For the rest of this work"), None);
        assert_eq!(caption_label("Figure 2(f) shows the PDF"), None);
        assert_eq!(caption_label("Figure 2 (a) Map of the crater").as_deref(), Some("Figure 2"));
        assert_eq!(caption_label("Fig. 2 A, optical image").as_deref(), Some("Fig. 2"));
        assert_eq!(caption_label("The figure 3 shows"), None);
        let line = |text: &str, y: f64| TextLine { text: text.into(), bbox: [50.0, y, 250.0, y + 10.0], size: 10.0 };
        assert!(runs_on(&[line("the melt fraction is as shown in", 112.0), line("Fig. 6. Although this", 100.0)], 1));
        assert!(!runs_on(&[line("which ends this long paragraph.", 112.0), line("Fig. 6. BSE image", 100.0)], 1));
        assert!(!runs_on(&[line("a label drawn in the figure", 160.0), line("Fig. 6. BSE image", 100.0)], 1));
        let named = |label: &str| Figure { page: 9, label: label.into(), caption: String::new(), area: None }.file_name();
        assert_eq!((named("Fig. 3"), named("Figure 15.6")), ("Fig 3 (p9).png".to_string(), "Figure 15-6 (p9).png".to_string()));
        assert_eq!(caption_label("Figure 15.6. (a) The escape fraction").as_deref(), Some("Figure 15.6"));
        assert_eq!(caption_label("Figure 18.5 Trivalent cations").as_deref(), Some("Figure 18.5"));
    }

    #[test]
    fn a_plot_drawn_as_lines_is_found() {
        let mut doc = crate::pages::blank_document(400.0, 500.0);
        let id = doc.get_pages()[&1];
        let (_, mut ops, _) = crate::text::page_content(&doc, 1).unwrap();
        for v in [[100.0, 260.0, 200.0, 150.0], [150.0, 300.0, 20.0, 60.0]] {
            ops.push(lopdf::content::Operation::new("re", v.iter().map(|x| lopdf::Object::Real(*x)).collect()));
            ops.push(lopdf::content::Operation::new("S", vec![]));
        }
        crate::text::set_page_content(&mut doc, id, ops).unwrap();
        let st = crate::stamp::TextStyle { size: 9.0, ..Default::default() };
        crate::stamp::add_text_at(&mut doc, 1, 0.4, 0.5, "0 10 20 30 40", &st).unwrap();
        crate::stamp::add_text_block(&mut doc, 1, 0.2, 0.56, &["Fig. 4. Density of the melt against".into(), "pressure at three temperatures".into()], &st, 11.0).unwrap();
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.7, &["The density of the melt grows with the pressure (see".into(), "Fig. 4). In fact it grows faster than that of the solid".into()], &st, 11.0).unwrap();
        let figs = find_figures(&doc);
        assert_eq!(figs.len(), 1, "{figs:?}");
        let a = figs[0].area.expect("no area");
        // The frame of the plot and the numbers below it, not the caption.
        assert!(a[0] < 101.0 && a[2] > 299.0 && a[3] > 409.0 && a[3] < 420.0 && a[1] < 252.0 && a[1] > 215.0, "{a:?}");
    }

    #[test]
    fn figure_with_caption_is_found_and_cut_out() {
        let mut doc = crate::pages::blank_document(400.0, 500.0);
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 8, 8);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&[200, 30, 30].repeat(64)).unwrap();
        }
        // Image in the upper part, caption right below it, body text further down.
        crate::media::add_image(&mut doc, 1, (0.2, 0.1), (0.8, 0.5), &png).unwrap();
        let st = crate::stamp::TextStyle { size: 9.0, ..Default::default() };
        crate::stamp::add_text_block(&mut doc, 1, 0.2, 0.52, &["Fig. 1 Red test square used to".into(), "check figure export".into()], &st, 11.0).unwrap();
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.8, "Body text continues here.", &st).unwrap();
        let figs = find_figures(&doc);
        assert_eq!(figs.len(), 1, "{figs:?}");
        assert_eq!(figs[0].label, "Fig. 1");
        assert_eq!(figs[0].caption, "Fig. 1 Red test square used to check figure export");
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let img = render_figures(&doc, &snap, &figs, 72.0, |_, img| img).remove(0).unwrap();
        // The square image fitted (aspect kept) into a 240 × 200 pt box: 200 × 200 px at 72 dpi.
        assert!((img.width as i32 - 200).abs() <= 2 && (img.height as i32 - 200).abs() <= 2, "{}x{}", img.width, img.height);
        let red = img.rgba.chunks(4).filter(|p| p[0] > 150 && p[1] < 80).count();
        assert!(red as f64 > 0.9 * (img.width * img.height) as f64);
        let md = figures_markdown(&figs, &[Some("Fig 1 (p1).png".into())], "Test");
        assert!(md.contains("![Fig. 1](Fig%201%20(p1).png)") && md.contains("check figure export"));
    }
}
