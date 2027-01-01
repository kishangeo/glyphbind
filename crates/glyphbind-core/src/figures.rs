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

/// Digits as English prints them ("図１", "شکل ۴").
fn plain_digit(c: char) -> char {
    let zero = [0xFF10, 0x6F0, 0x660].into_iter().find(|z| (*z..*z + 10).contains(&(c as u32)));
    zero.map_or(c, |z| (b'0' + (c as u32 - z) as u8) as char)
}

/// A caption in another language said in English, the word it begins with and whether it is a
/// table's: "Рис. 1. Схема" is "Fig. 1. Схема", "2. ábra A meder" is "Fig. 2. A meder".
pub(crate) fn in_english(line: &str) -> Option<(String, String, bool)> {
    static WORD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static NUMBER_FIRST: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let word = WORD.get_or_init(|| {
        let figure = "figuras?|figure?n|figur|figuur|abbildung|abb|рисунок|рис|малюнок|мал|слика|сл(?: ?\\.)|slika|sl(?:\\.)|obrázek|obrázok|obr|rysunek|rys|rycina|ryc|şekil|gambar|gr[áa]fic[oa]s?|joonis|kuva|kuvio|bild|imagen?|imagem|σχήμα|σχημα|εικόνα|εικονα|hình|图|圖|図|그림|شکل|شكل|الشكل";
        let table = "tablas?|tabelas?|tabella|tableau|tabelle|tabell|tabel|tabulka|tabuľka|tablo|tablica|taulukko|таблица|таблиця|табліца|табела|табл|πίνακας|πινακας|çizelge|quadros?|cuadros?|bảng|表|표|جدول|الجدول";
        regex::Regex::new(&format!(r"(?i)^\s*((?:({figure})|{table}) ?\.?)\s*(?:(?:nr|no|n[°º]|№|رقم|شماره)\.?\s*)?(\d{{1,3}}|[(（]\s*\d{{1,3}}\s*[)）])(.*)$")).unwrap()
    });
    if let Some(c) = word.captures(line) {
        let printed = c[1].trim_end().replace(" .", ".");
        // ("показано на / рис. 1, а" is a mention.)
        if printed.starts_with(char::is_lowercase) {
            return None;
        }
        // ("جدول (1)" and "表(1)"; in other languages a number in brackets is a mention.)
        if c[3].starts_with(['(', '（']) && printed.contains(|c: char| c.is_lowercase() || c.is_uppercase()) {
            return None;
        }
        let number: String = c[3].chars().filter(|c| c.is_numeric()).map(plain_digit).collect();
        let rest: String = c[4].chars().map(plain_digit).collect();
        // Letters without capitals begin a title behind a space ("图1 结构", not "图1所示").
        let title = rest.starts_with(char::is_whitespace) && rest.trim_start().starts_with(|c: char| c.is_alphabetic() && !c.is_lowercase() && !c.is_uppercase());
        return Some((format!("{} {number}{}{rest}", if c.get(2).is_some() { "Fig." } else { "Table" }, if title { "." } else { "" }), printed, c.get(2).is_none()));
    }
    let c = NUMBER_FIRST.get_or_init(|| regex::Regex::new(r"^\s*(\d{1,3})\s?\.?\s?(?:(ábra|pav\.|paveikslas|attēls)|táblázat|lentelė|tabula)[.:]?(\s.*)?$").unwrap()).captures(line)?;
    let figure = c.get(2).map(|m| m.as_str().trim_end_matches('.').to_string());
    Some((format!("{} {}.{}", if figure.is_some() { "Fig." } else { "Table" }, &c[1], c.get(3).map_or("", |m| m.as_str())), figure.clone().unwrap_or_default(), figure.is_none()))
}

/// Mentions of figures and tables said in English: "(рис. 1)", "la Tabla 2", "如图3所示", "Table-1", "a 2. ábrán".
pub(crate) fn mentions_in_english(text: &str) -> String {
    static RES: std::sync::OnceLock<[regex::Regex; 4]> = std::sync::OnceLock::new();
    let [figure, table, figure_after, table_after] = RES.get_or_init(|| {
        let near = r"\s*(?:(?:nr|no|n[°º]|№|رقم|شماره)\.?\s*)?[-–]?\s*(?:[(（]\s*)?(\p{Nd}|$)";
        [
            format!(r"(?i)(?:\b(?:figure?|figur(?:as?|en|i|ile|y|ze|er)|figuur|abb\.?|abbildung(?:en)?|рис\.|рисун\p{{L}}+|мал\.|малюн\p{{L}}+|сл\.|слиц\p{{L}}+|слик\p{{L}}+|sl\.|slik\p{{L}}+|slic\p{{L}}+|obr\.|obráz\p{{L}}+|rys\.|rysun\p{{L}}+|ryc\.|rycin\p{{L}}+|şekil\p{{L}}*|gambar|gr[áa]fic[oa]s?|jooni\p{{L}}+|kuvio\p{{L}}*|σχήμα\p{{L}}*|εικόν\p{{L}}+|hình)|图|圖|図|그림|شکل|الشكل|شكل)\.?{near}|\b(?-i:Image[nm]?|Bild|Kuva)\s*(\d)"),
            format!(r"(?i)(?:\b(?:table|tab\.|tabl[ao]s?|tabel\p{{L}}*|tableaux?|tabul(?:k|ie)\p{{L}}*|tablic\p{{L}}+|taulu\p{{L}}+|табл\.|таблиц\p{{L}}*|табел\p{{L}}+|πίνακ\p{{L}}+|çizelge\p{{L}}*|quadros?|cuadros?|bảng)|表|표|جدول|الجدول)\.?{near}"),
            r"\b(\d{1,3})\s?\.?\s?(?:ábr\p{L}+|pav\.|paveiksl\p{L}+|attēl\p{L}+)".to_string(),
            r"\b(\d{1,3})\s?\.?\s?(?:táblázat\p{L}*|lentel\p{L}+|tabul[au]\p{L}*)".to_string(),
        ]
        .map(|r| regex::Regex::new(&r).unwrap())
    });
    let t = figure_after.replace_all(text, "Fig. $1");
    let t = table_after.replace_all(&t, "Table $1");
    // (With a space before it, where Chinese and Japanese set none.)
    let said = |t: &str, re: &regex::Regex, word: &str| {
        re.replace_all(t, |c: &regex::Captures| format!("{}{word} {}", if t[..c.get(0).map_or(0, |m| m.start())].ends_with(char::is_alphabetic) { " " } else { "" }, c.get(1).or(c.get(2)).map_or("", |m| m.as_str()))).into_owned()
    };
    let t = said(&said(&t, figure, "Fig."), table, "Table");
    t.chars().map(plain_digit).collect()
}

/// "Fig. 3", "Figure 12", "FIG. 2" at the start of a line, and its like in other languages.
pub(crate) fn caption_label(line: &str) -> Option<String> {
    if let Some((english, word, table)) = in_english(line) {
        return caption_label(&english).filter(|_| !table).map(|l| format!("{word} {}", number(&l)));
    }
    // (An arrow points to a figure on the page before.)
    let t = line.trim_start_matches(|c: char| c.is_whitespace() || "◂▸◀◄▶►▲▼".contains(c));
    // (… and a comma for the full stop: "Fig, 7. Measured".)
    let stop = t.replacen("ig,", "ig.", 1);
    let t = if t.starts_with("Fig,") { stop.as_str() } else { t };
    // (… and a scan's "Frg.2. The" or "Flg. 3".)
    let read = t.get(4..).filter(|r| ["Frg.", "Flg.", "F1g.", "Ftg."].iter().any(|w| t.starts_with(w)) && r.trim_start().starts_with(|c: char| c.is_ascii_digit())).map(|r| format!("Fig. {}", r.trim_start()));
    let t = read.as_deref().unwrap_or(t);
    let lower = t.to_lowercase();
    let plen = ["figure", "fig.", "fig"].iter().find(|p| lower.starts_with(*p))?.len();
    let after = t.get(plen..)?.trim_start();
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let mut num = digits(after);
    if num == 0 {
        // Text recognition takes the 1 for a letter: "Fig. I. The furnace".
        if t.starts_with('F') && after.get(1..).is_some_and(|r| after.starts_with(['I', 'l']) && r.starts_with('.') && r[1..].trim_start().starts_with(char::is_uppercase)) {
            return Some(format!("{}1", &t[..t.len() - after.len()]));
        }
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
    if t.starts_with('f') && !tail.strip_prefix('.').is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_uppercase() || c == '%')) {
        return None;
    }
    // Its panels may come first: "Fig. 2a-e. The density", "Fig. 1 a Raman spectrum".
    if panels_first(tail) && tail[1..].starts_with(['.', ':']) {
        return Some(t[..t.len() - tail.len() + 1].to_string());
    }
    if panels_first(tail) || t.starts_with("FIG") && tail.strip_prefix(", ").is_some_and(|r| r.starts_with(char::is_uppercase)) {
        return Some(t[..t.len() - tail.len()].trim_end().to_string());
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
        // ("(a)-(e) shows")
        let rest = rest.trim_start_matches(['-', '–']).strip_prefix('(').and_then(|r| r.split_once(')')).map_or(rest, |r| r.1);
        if part.chars().count() <= 3 && rest.trim_start().starts_with(|c: char| ").,;".contains(c) || c.is_lowercase()) {
            return None;
        }
    }
    let label_len = t.len() - tail.len();
    Some(t[..label_len].trim_end_matches(['.', ':', ' ']).to_string())
}

/// "a-e. The density", "b, c The grains", "a Raman spectrum".
fn panels_first(tail: &str) -> bool {
    let panel = |s: &str| s.starts_with(|c: char| ('a'..='l').contains(&c));
    let mut rest = tail;
    loop {
        if !panel(rest) {
            return false;
        }
        rest = &rest[1..];
        match rest.strip_prefix(['-', '–', ',']).map(str::trim_start).filter(|r| panel(r)) {
            Some(more) => rest = more,
            None => break,
        }
    }
    let words = rest.strip_prefix(['.', ':']).unwrap_or(rest);
    words.starts_with(' ') && words.trim_start().starts_with(char::is_uppercase)
}

/// "Fig. 3. Raman spectra" with other text before it on its line: only what no sentence goes on with.
fn caption_inside(rest: &str) -> bool {
    let english = in_english(rest);
    if english.as_ref().is_some_and(|e| e.2) {
        return false;
    }
    let rest = english.as_ref().map_or(rest, |e| e.0.as_str());
    rest.starts_with('F') && caption_label(rest).is_some_and(|l| rest.get(l.len()..).and_then(|r| r.trim_start().strip_prefix(['.', ':'])).unwrap_or_default().trim_start_matches([' ', '-', '—', '–']).starts_with(|c: char| c.is_uppercase() || c == 'a' || c == '('))
}

/// The lines of a page, with every caption of a figure or a table parted from the text beside it.
pub(crate) fn caption_lines(glyphs: &[crate::text::Glyph]) -> Vec<TextLine> {
    let table_inside = |t: &str| crate::tables::caption_label(t).is_some() && t.trim_start_matches(|c: char| !c.is_numeric()).trim_start_matches(char::is_numeric).strip_prefix(['.', ':']).is_some_and(|r| r.trim_start().starts_with(char::is_uppercase));
    crate::text::lines_parted(glyphs, |t| caption_inside(t) || table_inside(t), |t| caption_label(t).is_some() || crate::tables::caption_label(t).is_some())
}

fn in_a_caption(l: &TextLine, captions: &[(String, String, [f64; 4])]) -> bool {
    captions.iter().any(|(_, _, c)| l.bbox[1] >= c[1] - 1.0 && l.bbox[3] <= c[3] + 1.0 && l.bbox[0] >= c[0] - 1.0 && l.bbox[2] <= c[2] + 1.0)
}

/// The lines of a page that are running text.
fn paragraphs<'a>(lines: &'a [TextLine], captions: &[(String, String, [f64; 4])]) -> Vec<&'a [f64; 4]> {
    // Running text: long lines of words (labels in a figure are short).
    let body: Vec<&[f64; 4]> = lines.iter().filter(|l| !in_a_caption(l, captions) && l.text.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count() > 5 && l.bbox[2] - l.bbox[0] > 130.0).map(|l| &l.bbox).collect();
    // (Narrow lines only where a column of them stands.)
    let body: Vec<&[f64; 4]> = body.iter().copied().filter(|b| b[2] - b[0] > 150.0 || body.iter().filter(|o| (o[0] - b[0]).abs() < 2.0).count() >= 4).collect();
    // … and set solid (the entries of a legend stand apart).
    let solid = |b: &[f64; 4]| lines.iter().filter(|l| l.bbox == *b).any(|l| l.text.chars().count() as f64 * l.size * 0.5 > 0.6 * (b[2] - b[0]));
    let mut body: Vec<&[f64; 4]> = body.into_iter().filter(|b| solid(b)).collect();
    // A narrow column of words, even at both edges.
    let words: Vec<&[f64; 4]> = lines.iter().filter(|l| l.bbox[2] - l.bbox[0] > 60.0 && l.text.chars().count() >= 20 && !in_a_caption(l, captions) && l.text.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count() >= 2).map(|l| &l.bbox).collect();
    body.extend(words.iter().copied().filter(|b| !body.contains(b) && words.iter().filter(|o| (o[0] - b[0]).abs() < 1.5 && (o[2] - b[2]).abs() < 1.5).count() >= 7).collect::<Vec<_>>());
    // The first line of a paragraph may have few, long words: it is as wide as the next.
    let first: Vec<&[f64; 4]> = lines.iter().filter(|l| !in_a_caption(l, captions) && !body.contains(&&l.bbox) && l.text.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count() >= 4).map(|l| &l.bbox).filter(|b| b[2] - b[0] > 200.0 && solid(b) && body.iter().any(|o| (o[0] - b[0]).abs() < 2.0 && (o[2] - b[2]).abs() < 2.0 && (b[1] - o[1]).abs() < 1.5 * (b[3] - b[1]))).collect();
    body.extend(first);
    // … in paragraphs: a line on its own is a row of labels.
    body.iter().copied().filter(|b| body.iter().any(|o| *o != *b && overlaps_x(o, b) && (o[1] - b[1]).abs() < 2.0 * (b[3] - b[1]).max(o[3] - o[1]) && (o[1] - b[1]).abs() > 3.0)).collect()
}

/// The tables of a page: from the title down to the last rule as wide as the first under it.
fn tables(lines: &[TextLine], drawn: &[[f64; 4]]) -> Vec<[f64; 4]> {
    let titles = lines.iter().filter(|l| l.text.to_lowercase().strip_prefix("table ").is_some_and(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(['.', ':', ' ']) && r.starts_with(|c: char| c.is_ascii_digit())));
    titles
        .filter_map(|l| {
            let t = l.bbox;
            let mut rules: Vec<&[f64; 4]> = drawn.iter().filter(|b| b[3] - b[1] < 2.0 && b[2] - b[0] > 100.0 && (b[0] - t[0]).abs() < 8.0 && b[3] < t[1] + 2.0).collect();
            rules.sort_by(|a, b| b[1].total_cmp(&a[1]));
            let first = *rules.first().filter(|r| t[1] - r[1] < 60.0)?;
            let last = rules.iter().rfind(|r| (r[2] - first[2]).abs() < 8.0)?;
            // (And the note under it.)
            let note = lines.iter().filter(|l| l.text.to_lowercase().starts_with("note") && (l.bbox[0] - t[0]).abs() < 12.0 && l.bbox[3] < last[1] + 3.0 && last[1] - l.bbox[3] < 12.0).map(|l| l.bbox[1]).fold(last[1], f64::min);
            (rules.len() > 1).then_some([first[0].min(t[0]), note, first[2], t[3]])
        })
        .collect()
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
    let tables = tables(lines, drawn);
    let stops: Vec<&[f64; 4]> = body.iter().copied().chain(&tables).chain(captions.iter().map(|c| &c.2)).filter(|b| *b != cap && overlaps_x(b, cap)).collect();
    let above = (cap[3], stops.iter().filter(|b| b[1] >= cap[3] - 2.0).map(|b| b[1]).fold(page[3], f64::min));
    let below = (stops.iter().filter(|b| b[3] <= cap[1] + 2.0).map(|b| b[3]).fold(page[1], f64::max), cap[1]);
    let labels: Vec<&[f64; 4]> = lines.iter().filter(|l| !in_caption(l) && !body.contains(&&l.bbox)).map(|l| &l.bbox).collect();
    // Set sideways: the figure has the rest of the page.
    if cap[3] - cap[1] > 150.0 && cap[3] - cap[1] > 3.0 * (cap[2] - cap[0]) {
        let edge = (page[2] - page[0]) * 0.05;
        let (left, right) = (cap[0] - page[0], page[2] - cap[2]);
        let (x0, x1) = if left > right { (page[0] + edge, cap[0] - 3.0) } else { (cap[2] + 3.0, page[2] - edge) };
        let area = [x0, page[1] + edge, x1, page[3] - head.max(edge)];
        return (x1 - x0 > 60.0 && !body.iter().any(|b| overlaps_x(b, &area) && b[2] - b[0] > b[3] - b[1])).then_some(area);
    }
    if let Some(area) = (!scan).then(|| beside_in_frame(cap, lines, captions, drawn, page)).flatten() {
        return Some(area);
    }
    // (Beside it, no further than the captions over and under this one.)
    let near = |b: &&[f64; 4]| overlaps_x(b, cap);
    let level = (captions.iter().map(|c| &c.2).filter(near).filter(|b| b[3] <= cap[1]).map(|b| b[3]).fold(page[1], f64::max), captions.iter().map(|c| &c.2).filter(near).filter(|b| b[1] >= cap[3]).map(|b| b[1]).fold(page[3], f64::min));
    [above, below, level].into_iter().enumerate().find_map(|(i, (y0, y1))| {
        // (On a scan nothing tells an empty band below from a figure.)
        if scan && i == 2 {
            return beside_on_scan(cap, &labels, &body, captions, page, head);
        }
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
            let mut left: Vec<&[f64; 4]> = drawn.iter().filter(|b| b[1] >= y0 - 2.0 && b[3] <= y1 + 2.0 && b[0] >= page[0] && b[2] <= page[2] && (i < 2 && overlaps_x(b, cap) || b[3] - b[1] > 1.5 || b[2] - b[0] < 60.0)).collect();
            let mut a = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            let mut near = *cap;
            if i < 2 {
                (near[1], near[3]) = (y0, y1);
            } else {
                // Beside its caption.
                (near[0], near[2]) = (cap[0] - 60.0, cap[2] + 60.0);
            }
            loop {
                let (add, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|b| b[0] <= near[2] && b[2] >= near[0] && b[1] <= near[3] && b[3] >= near[1]);
                if add.is_empty() {
                    break;
                }
                a = add.iter().fold(a, |a: [f64; 4], b: &&[f64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                near = if i < 2 { [a[0].min(cap[0]) - 15.0, y0, a[2].max(cap[2]) + 15.0, y1] } else { [a[0] - 12.0, a[1] - 12.0, a[2] + 12.0, a[3] + 12.0] };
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
        let beside = captions.iter().map(|c| &c.2).filter(|c| (c[3] - cap[3]).abs() < 100.0 || scan && c[1] < high - 8.0 && c[3] > low + 8.0);
        for b in body.iter().copied().chain(&tables).filter(|b| b[1] < high - 8.0 && b[3] > low + 8.0).chain(beside) {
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

/// The figure in a frame that is drawn around it and the caption at its side.
fn beside_in_frame(cap: &[f64; 4], lines: &[TextLine], captions: &[(String, String, [f64; 4])], drawn: &[[f64; 4]], page: [f64; 4]) -> Option<[f64; 4]> {
    let size = |b: &[f64; 4]| (b[2] - b[0]) * (b[3] - b[1]);
    let within = |b: &[f64; 4], f: &[f64; 4]| b[0] >= f[0] - 2.0 && b[1] >= f[1] - 2.0 && b[2] <= f[2] + 2.0 && b[3] <= f[3] + 2.0;
    let frame = drawn.iter().filter(|f| within(cap, f) && f[2] - f[0] > 1.5 * (cap[2] - cap[0]) && size(f) < 0.9 * size(&page)).min_by(|a, b| size(a).total_cmp(&size(b)))?;
    let beside = |b: &[f64; 4]| within(b, frame) && (b[0] >= cap[2] || b[2] <= cap[0]);
    let shapes: Vec<&[f64; 4]> = drawn.iter().filter(|b| beside(b)).collect();
    let words = lines.iter().filter(|l| !in_a_caption(l, captions)).map(|l| &l.bbox).filter(|b| beside(b));
    let a = shapes.iter().copied().chain(words).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
    (shapes.len() >= 5 && a[2] - a[0] > 60.0 && a[3] - a[1] > 60.0).then_some([a[0] - 2.0, a[1] - 2.0, a[2] + 2.0, a[3] + 2.0])
}

/// The figure beside its caption on a scanned page: only its labels tell where it is.
fn beside_on_scan(cap: &[f64; 4], labels: &[&[f64; 4]], body: &[&[f64; 4]], captions: &[(String, String, [f64; 4])], page: [f64; 4], head: f64) -> Option<[f64; 4]> {
    let touch = |a: &[f64; 4], b: &[f64; 4], by: f64| a[0] - by < b[2] && b[0] - by < a[2] && a[1] - by < b[3] && b[1] - by < a[3];
    let foot = page[1] + (page[3] - page[1]) * 0.07;
    let near = |left: bool| {
        let mut rest: Vec<&[f64; 4]> = labels.iter().copied().filter(|b| b[1] > foot && b[3] < page[3] - head && if left { b[2] <= cap[0] + 2.0 } else { b[0] >= cap[2] - 2.0 }).collect();
        let first = rest.iter().position(|b| b[1] < cap[3] && b[3] > cap[1])?;
        let (mut a, mut n) = (*rest.swap_remove(first), 1);
        loop {
            let (add, left): (Vec<_>, Vec<_>) = rest.into_iter().partition(|b| touch(&a, b, 45.0));
            if add.is_empty() {
                break;
            }
            n += add.len();
            a = add.iter().fold(a, |a: [f64; 4], b: &&[f64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
            rest = left;
        }
        // (The frame of a plot reaches past its numbers.)
        let a = [(a[0] - 8.0).max(page[0]), (a[1] - 8.0).max(page[1]), (a[2] + 8.0).min(page[2]), (a[3] + 8.0).min(page[3] - head)];
        let a = if left { [a[0], a[1], a[2].min(cap[0] - 3.0), a[3]] } else { [a[0].max(cap[2] + 3.0), a[1], a[2], a[3]] };
        let taken = body.iter().copied().chain(captions.iter().map(|c| &c.2)).any(|b| touch(b, &a, -9.0));
        (n >= 8 && a[2] - a[0] > 80.0 && a[3] - a[1] > 60.0 && !taken).then_some(a)
    };
    near(true).or_else(|| near(false))
}

fn overlaps_x(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2]
}

/// Whether line `i` goes on with the sentence of the line above it: "… as shown in / Fig. 6.
/// Although this".
pub(crate) fn runs_on(lines: &[TextLine], i: usize) -> bool {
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
    let found = running_beyond(pages, foot, &Default::default());
    // (Again without these: the foot of the paper stands above a note such as "Changes may still
    // occur before final publication".)
    if foot { running_beyond(pages, foot, &found) } else { found }
}

fn running_beyond(pages: &[(u32, Vec<TextLine>)], foot: bool, known: &std::collections::HashMap<u32, f64>) -> std::collections::HashMap<u32, f64> {
    let mut seen: std::collections::HashMap<String, Vec<(u32, [f64; 4])>> = Default::default();
    for (page, lines) in pages {
        let new = |l: &TextLine| known.get(page).is_none_or(|k| if foot { l.bbox[3] > k + 1.0 } else { l.bbox[1] < k - 1.0 });
        // (Not what is set sideways in the margin.)
        let level = || lines.iter().filter(|l| l.bbox[3] - l.bbox[1] < 3.0 * l.size.max(8.0) && new(l));
        let top = level().map(|l| l.bbox[3]).fold(f64::MIN, f64::max);
        let bottom = level().map(|l| l.bbox[1]).fold(f64::MAX, f64::min);
        for l in lines.iter().filter(|l| new(l) && if foot { l.bbox[3] < bottom + 45.0 } else { l.bbox[1] > top - 30.0 }) {
            let letters = |l: &TextLine| l.text.chars().filter(|c| c.is_alphabetic()).collect::<String>();
            let words = letters(l);
            // (Words that come again on their own page are a column of a table.)
            if words.chars().count() >= if foot { 4 } else { 6 } && lines.iter().filter(|o| letters(o) == words).count() == 1 {
                seen.entry(words).or_default().push((*page, l.bbox));
            }
        }
    }
    let mut out = known.clone();
    for places in seen.values() {
        // (The second time on three pages: an axis may have the same name on two.)
        let others = if known.is_empty() { 1 } else { 2 };
        for (page, b) in places.iter().filter(|(p, b)| places.iter().filter(|(o, c)| o != p && (c[1] - b[1]).abs() < 2.0).count() >= others) {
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
    let mut pages: Vec<(u32, Vec<TextLine>)> = crate::text::by_page(1..=ids.len() as u32, |p| Some((p, crate::text::lines_parted(&crate::text::page_glyphs(doc, p).ok()?, caption_inside, |t| caption_label(t).is_some())))).into_iter().flatten().collect();
    // (The hidden text of some scans is stretched past the page.)
    for (page, lines) in &mut pages {
        let sheet = sheet_of(*page);
        for b in lines.iter_mut().map(|l| &mut l.bbox) {
            (b[0], b[2]) = (b[0].max(sheet[0]), b[2].min(sheet[2]));
        }
    }
    // The figures with a caption beyond doubt: other lines with their number may be sentences.
    let captioned: std::collections::HashSet<String> = pages.iter().flat_map(|(_, lines)| (0..lines.len()).filter(|i| !runs_on(lines, *i)).filter_map(|i| caption_label(&lines[i].text))).map(|l| number(&l).trim_end_matches(char::is_lowercase).to_string()).collect();
    let heads = running_heads(&pages);
    let feet = running_feet(&pages);
    let placed = crate::text::by_page(1..=ids.len() as u32, |p| -> Vec<[f64; 4]> { crate::text::picture_areas(&crate::text::page_images(doc, p).unwrap_or_default()).into_iter().filter(|b| b[2] - b[0] > 30.0 && b[3] - b[1] > 30.0).collect() });
    let pictures = |p: u32| placed.get((p as usize).wrapping_sub(1)).cloned().unwrap_or_default();
    let mut pointing: Vec<(Figure, u32)> = Vec::new();
    for (page, lines) in &pages {
        let page = *page;
        let head = heads.get(&page).copied();
        let sheet = sheet_of(page);
        let mut images = pictures(page);
        // (A journal's logo stands at the head or foot of the next pages too.)
        let tall = sheet[3] - sheet[1];
        images.retain(|b| {
            let edge = b[1] > sheet[3] - tall * 0.15 || b[3] < sheet[1] + tall * 0.1;
            !edge || ![page.saturating_sub(2), page.saturating_sub(1), page + 1, page + 2].into_iter().any(|p| pictures(p).iter().any(|o| o.iter().zip(b).all(|(a, b)| (a - b).abs() < 2.0)))
        });
        let mut i = 0;
        let mut captions: Vec<(String, String, [f64; 4])> = Vec::new();
        while i < lines.len() {
            // ("Fig. 1g" on its own over a column of a table.)
            let bare = |l: &String| lines[i].text.trim().strip_prefix(l.as_str()).is_some_and(|r| r.len() == 1 && r.starts_with(char::is_lowercase)) && captioned.contains(number(l).trim_end_matches(char::is_lowercase));
            let Some(label) = caption_label(&lines[i].text).filter(|l| !bare(l)).filter(|l| !runs_on(lines, i) || !captioned.contains(number(l).trim_end_matches(char::is_lowercase))) else {
                i += 1;
                continue;
            };
            // The caption runs on while lines follow closely below, up to the next caption.
            let mut text = lines[i].text.clone();
            let mut bbox = lines[i].bbox;
            let mut neck = None;
            let mut j = i + 1;
            while j < lines.len() && j - i < 45 {
                let (prev, l) = (&lines[j - 1], &lines[j]);
                let gap = prev.bbox[1] - l.bbox[3];
                // The foot of the page, and its number.
                let number = l.text.trim().chars().all(|c| c.is_ascii_digit()) && l.bbox[0] > bbox[0] + 100.0;
                if number || feet.get(&page).is_some_and(|y| l.bbox[3] < y + 1.0) || caption_label(&l.text).is_some() || gap > prev.size.max(l.size) * 0.9 || gap < -prev.size || !overlaps_x(&bbox, &l.bbox) {
                    break;
                }
                if neck.is_none() && j - i >= 4 && l.bbox[2] - l.bbox[0] > 1.5 * (bbox[2] - bbox[0]) && (l.bbox[0] - bbox[0]).abs() < 4.0 {
                    neck = Some((bbox, l.bbox));
                }
                crate::text::join_line(&mut text, &l.text);
                bbox = [bbox[0].min(l.bbox[0]), bbox[1].min(l.bbox[1]), bbox[2].max(l.bbox[2]), bbox[3].max(l.bbox[3])];
                j += 1;
            }
            if let Some(arrow) = text.chars().next().filter(|c| "◀◄▶►".contains(*c)) {
                // It points to the page with its figure.
                let text = text.trim_start_matches(|c: char| c == arrow || c.is_whitespace()).to_string();
                pointing.push((Figure { page, label, caption: text, area: None }, if "◀◄".contains(arrow) { page.saturating_sub(1) } else { page + 1 }));
                i = j;
                continue;
            }
            match neck {
                // It begins beside its figure and ends under it.
                Some((beside, under)) => {
                    captions.push((label, text, beside));
                    captions.push((String::new(), String::new(), [under[0].min(bbox[0]), bbox[1], bbox[2], under[3]]));
                }
                None => captions.push((label, text, bbox)),
            }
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
        let mut from_below = Vec::new();
        for (k, (label, _, cap)) in captions.iter().enumerate() {
            if label.is_empty() {
                from_below.push(true);
                chosen.push(vec![]);
                continue;
            }
            let ceiling = captions[..k].iter().filter(|c| overlaps_x(&c.2, cap) && c.2[1] > cap[3]).map(|c| c.2[1]).fold(f64::MAX, f64::min);
            let above: Vec<usize> = (0..images.len()).filter(|i| { let b = &images[*i]; overlaps_x(b, cap) && !on_scan(b, cap) && b[1] >= cap[3] - slack(b) && b[3] <= ceiling + slack(b) }).collect();
            let below: Vec<usize> = (0..images.len()).filter(|i| { let b = &images[*i]; overlaps_x(b, cap) && !on_scan(b, cap) && b[3] <= cap[1] + slack(b) }).collect();
            from_below.push(above.is_empty());
            chosen.push(if !above.is_empty() {
                above
            } else {
                // Only the nearest band below.
                let top = below.iter().map(|i| images[*i][3]).fold(f64::MIN, f64::max);
                let below: Vec<usize> = below.into_iter().filter(|i| images[*i][3] >= top - 200.0).collect();
                // Or a picture with the caption in an empty corner of it.
                let around = |b: &[f64; 4]| overlaps_x(b, cap) && b[1] < cap[1] - 50.0 && b[3] > cap[3] - 15.0 && (b[0] > cap[0] + 5.0 || b[2] < cap[2] - 5.0) && (b[2] - b[0]) * (b[3] - b[1]) < 0.5 * (sheet[2] - sheet[0]) * (sheet[3] - sheet[1]);
                if below.is_empty() { (0..images.len()).filter(|i| around(&images[*i])).collect() } else { below }
            });
        }
        // A caption at the side of its picture, level with its top or foot, comes before one further down.
        for k in (0..captions.len()).filter(|k| from_below[*k] && !captions[*k].0.is_empty()) {
            let cap = &captions[k].2;
            let level: Vec<usize> = (0..images.len()).filter(|i| { let b = &images[*i]; !overlaps_x(b, cap) && b[1] < cap[3] && cap[1] < b[3] && ((b[3] - cap[3]).abs() < 20.0 || (b[1] - cap[1]).abs() < 20.0) }).collect();
            let alone = |j: usize| j != k && !from_below[j] && chosen[j].iter().all(|i| level.contains(i));
            // (Pictures that no caption has are given out below.)
            let taken = !chosen[k].is_empty() || chosen.iter().flatten().any(|i| level.contains(i));
            if taken && !level.is_empty() && !(0..captions.len()).any(alone) {
                chosen.iter_mut().for_each(|c| c.retain(|i| !level.contains(i)));
                chosen[k] = level;
            }
        }
        let claimed: std::collections::HashSet<usize> = chosen.iter().flatten().copied().collect();
        let mut drawn = None;
        for (k, (label, caption, cap)) in captions.iter().enumerate().filter(|c| !c.1.0.is_empty()) {
            if chosen[k].is_empty() {
                // A caption set beside its figure (common in Science / Nature layouts).
                chosen[k] = (0..images.len()).filter(|i| { let b = &images[*i]; !claimed.contains(i) && !overlaps_x(b, cap) && b[1] < cap[3] && cap[1] < b[3] }).collect();
            }
            // The picture below it stands over the next caption: is its own figure drawn above it?
            let next_ones = from_below[k] && !chosen[k].is_empty() && (0..captions.len()).any(|o| !from_below[o] && chosen[o].iter().any(|i| chosen[k].contains(i)));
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
                let own = next_ones.then(|| drawn_area(cap, lines, &captions, drawn, scan, size, head)).flatten().filter(|a| a[1] >= cap[3] - 5.0);
                // A small picture set into a drawing: the figure is all of it.
                let own = own.or_else(|| {
                    let a = area.filter(|a| !scan && a[1] >= cap[3] && a[2] - a[0] < 0.7 * (cap[2] - cap[0]))?;
                    drawn_area(cap, lines, &captions, drawn, scan, size, head).filter(|d| d[0] <= a[0] + 3.0 && d[1] <= a[1] + 3.0 && d[2] >= a[2] - 3.0 && d[3] >= a[3] - 3.0 && drawn.iter().filter(|b| b[0] >= d[0] && b[1] >= d[1] && b[2] <= d[2] && b[3] <= d[3] && (b[0] < a[0] || b[1] < a[1] || b[2] > a[2] || b[3] > a[3])).count() >= 5)
                });
                area = match area {
                    Some(_) if own.is_some() => own,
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
    for (mut f, p) in pointing {
        let full = pages.iter().find(|q| q.0 == p).filter(|_| !out.iter().any(|f| f.page == p)).and_then(|q| full_page_figure(doc, p, &q.1, heads.get(&p).copied(), sheet_of(p), true));
        if full.is_some() {
            (f.page, f.area) = (p, full);
        }
        let at = out.iter().position(|o| o.page >= f.page).unwrap_or(out.len());
        out.insert(at, f);
    }
    // A caption at the foot of a page of text: its figure fills the next page, or the one before.
    for k in 0..out.len() {
        let page = out[k].page;
        let taken = |p: u32| out.iter().any(|f| f.page == p);
        if out[k].area.is_none() && out.get(k + 1).is_none_or(|f| f.page != page) {
            let full = [page + 1, page.saturating_sub(1)].into_iter().filter(|p| !taken(*p)).find_map(|p| Some((p, full_page_figure(doc, p, &pages.iter().find(|q| q.0 == p)?.1, heads.get(&p).copied(), sheet_of(p), false)?)));
            if let Some((p, area)) = full {
                (out[k].page, out[k].area) = (p, Some(area));
            }
        }
    }
    // A number that comes again without a picture began a sentence.
    // ("Fig. 2a. Almost all …" too, and "Fig. 9" alone at the end of a table's title.)
    // A caption in two languages, "Рис. 1. …" above "Fig. 1. …", is one figure.
    let foreign = |f: &Figure| in_english(&f.caption).is_some();
    let mut k = 0;
    while k < out.len() {
        let twin = (0..k).find(|j| out[*j].page == out[k].page && number(&out[*j].label) == number(&out[k].label) && foreign(&out[*j]) != foreign(&out[k]));
        if let Some(j) = twin {
            let other = out.remove(k);
            out[j].area = out[j].area.or(other.area);
            out[j].caption = format!("{} {}", out[j].caption.trim_end(), other.caption);
        } else {
            k += 1;
        }
    }
    let plain = |f: &Figure| number(&f.label).trim_end_matches(char::is_lowercase).to_string();
    let shown: Vec<(String, u32, usize)> = out.iter().filter(|f| f.area.is_some()).map(|f| (plain(f), f.page, f.caption.len())).collect();
    out.retain(|f| {
        let bare = f.caption.trim().len() <= f.label.len() + 1;
        !(f.area.is_none() || bare) || !shown.iter().any(|(n, p, len)| *n == plain(f) && (bare && f.area.is_none() || p.abs_diff(f.page) <= if bare { 0 } else { 3 }) && (!bare || *len > f.caption.len() + 10))
    });
    // Each has a file name of its own (a scan's 9 may be read as 8).
    for k in 1..out.len() {
        let same = out[..k].iter().filter(|f| f.page == out[k].page && number(&f.label).split(' ').next() == Some(number(&out[k].label))).count();
        if same > 0 {
            out[k].label = format!("{} ({})", out[k].label, same + 1);
        }
    }
    out
}

/// The area of a figure that fills a page without its caption: labels and drawing or a picture,
/// no running text and no table.
fn full_page_figure(doc: &Document, page: u32, lines: &[TextLine], head: Option<f64>, sheet: [f64; 4], sure: bool) -> Option<[f64; 4]> {
    let table = lines.iter().any(|l| l.text.trim_start().to_lowercase().starts_with("table"));
    if table || lines.len() < 5 && !sure || !paragraphs(lines, &[]).is_empty() {
        return None;
    }
    let h = sheet[3] - sheet[1];
    let top = head.map_or(sheet[3] - 0.07 * h, |y| y - 3.0);
    let shown = |b: &[f64; 4]| b[3] <= top && b[1] >= sheet[1] + 0.04 * h && b[0] >= sheet[0] && b[2] <= sheet[2];
    let pictures = crate::text::picture_areas(&crate::text::page_images(doc, page).unwrap_or_default());
    let scan = pictures.iter().any(|b| (b[2] - b[0]) * (b[3] - b[1]) > 0.8 * (sheet[2] - sheet[0]) * h);
    let drawn: Vec<[f64; 4]> = if scan { vec![] } else { crate::plotdata::drawn_boxes(doc, page).into_iter().chain(pictures).filter(|b| shown(b)).collect() };
    if !scan && drawn.len() < if sure { 1 } else { 3 } {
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
    // "Figure 5" and nothing more under a figure on the next page: what was taken above the caption
    // itself is an equation or a rule.
    let alone = |figs: &[Figure], k: usize, j: usize| figs[j].page != figs[k].page && figs[j].caption.trim().len() < figs[j].label.len() + 2 && figs[k].caption.len() > figs[k].label.len() + 25;
    let mut k = 0;
    while k < figs.len() {
        // (On the same page only the label alone, with the whole caption further down.)
        let short = |f: &Figure| f.caption.trim().len() < f.label.len() + if f.page == figs[k].page { 2 } else { 25 };
        let same = |f: &Figure| f.area.is_some() && f.page.abs_diff(figs[k].page) <= 1 && number(&f.label) == number(&figs[k].label) && short(f);
        match figs.iter().position(same).filter(|j| figs[k].area.is_none() || alone(figs, k, *j)) {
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
                let mut painter = snapshot.painter();
                while let Some(page) = pages.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let Ok(img) = painter.page(*page, dpi / 72.0) else { continue };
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
        for (line, label) in [("Fig. 2a-e. The density of grains", "Fig. 2"), ("Fig. 2b. Back-scattered image", "Fig. 2b"), ("Fig. 1 a Raman spectrum of", "Fig. 1"), ("Fig. 4a, b Images of", "Fig. 4"), ("◀ Fig. 2 Backscattered electron", "Fig. 2"), ("FIGURE 2, Thermal conductivity", "FIGURE 2")] {
            assert_eq!(caption_label(line).as_deref(), Some(label), "{line}");
        }
        assert_eq!(caption_label("Fig, 7. Measured and calculated").as_deref(), Some("Fig. 7"));
        for line in ["Fig. 2(a)-(e) shows plots", "Fig. 2a and b show", "Fig. 2a, b, and the", "Fig. 2a, Fig. 3", "Fig. 2a-e show", "Figure 2, The rest"] {
            assert_eq!(caption_label(line), None, "{line}");
        }
        assert_eq!(caption_label("Fig. I. The furnace assemblies").as_deref(), Some("Fig. 1"));
        assert_eq!(caption_label("Frg.2. The spectra of perovskite").as_deref(), Some("Fig. 2"));
        assert_eq!(caption_label("figure 5. %Fo by microprobe").as_deref(), Some("figure 5"));
        assert_eq!(caption_label("Fig. II. The furnace"), None);
        assert_eq!(caption_label("Fig. 3 BSE image of the melt vein").as_deref(), Some("Fig. 3"));
        assert_eq!(caption_label("Figure 12: Raman spectra").as_deref(), Some("Figure 12"));
        assert_eq!(caption_label("FIG. 2. Diffraction pattern").as_deref(), Some("FIG. 2"));
        assert_eq!(caption_label("Fig. 7 Phase transition model").as_deref(), Some("Fig. 7"));
        assert_eq!(caption_label("Fig. 3 shows the melt vein"), None);
        for (line, label) in [
            ("Рис. 1. Схема модели", "Рис. 1"),
            ("Рис . 3 . Вопросы врачей", "Рис. 3"),
            ("Abbildung 1: Propositionale Phasenordnung", "Abbildung 1"),
            ("Figura 2 – Evolução", "Figura 2"),
            ("Şekil 1 Linoleik asitin", "Şekil 1"),
            ("图 ２ 反应时间的影响", "图 2"),
            ("شکل 4- اثرات متقابل", "شکل 4"),
            ("1. ábra A főcsatorna", "ábra 1"),
            ("1 pav. „Stotis ir eiti“", "pav 1"),
        ] {
            assert_eq!(caption_label(line).as_deref(), Some(label), "{line}");
        }
        for line in ["Рис. 1 показывает", "图1所示的结构", "рис. 3. При обсуждении", "Figura 2 muestra que", "Tabela 1. Falantes", "Figurative 3 Words"] {
            assert_eq!(caption_label(line), None, "{line}");
        }
        // Arabic and Persian set the number in brackets.
        assert_eq!(in_english("جدول ( 1): عدد أفراد").map(|e| (e.0, e.2)), Some(("Table 1: عدد أفراد".into(), true)));
        assert_eq!(in_english("شکل شماره ۲ نمودار").map(|e| (e.0, e.2)), Some(("Fig. 2. نمودار".into(), false)));
        assert_eq!(in_english("Figura (1) muestra"), None);
        assert_eq!(mentions_in_english("في الجدول رقم (3)"), "في Table 3)");
        assert_eq!(mentions_in_english("(рис. 1), la Tabla 2, 如图3所示, Table-4, a 5. ábrán, w tabeli nr 6, figura nr. 7, tablets 8, the image"), "(Fig. 1), la Table 2, 如 Fig. 3所示, Table 4, a Fig. 5, w Table 6, Fig. 7, tablets 8, the image");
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
    fn a_caption_may_begin_beside_its_figure_and_end_under_it() {
        let mut doc = crate::pages::blank_document(400.0, 500.0);
        let id = doc.get_pages()[&1];
        let (_, mut ops, _) = crate::text::page_content(&doc, 1).unwrap();
        for v in [[170.0, 270.0, 180.0, 140.0], [200.0, 300.0, 20.0, 60.0]] {
            ops.push(lopdf::content::Operation::new("re", v.iter().map(|x| lopdf::Object::Real(*x)).collect()));
            ops.push(lopdf::content::Operation::new("S", vec![]));
        }
        crate::text::set_page_content(&mut doc, id, ops).unwrap();
        let st = crate::stamp::TextStyle { size: 9.0, ..Default::default() };
        let beside = ["Fig. 2. Powder pattern", "of the new mineral and", "the fit of its peaks. The", "wavelength was 0.3344", "and the residual is", "drawn under the peaks"];
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.34, &beside.map(String::from), &st, 11.0).unwrap();
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.34 + 6.0 * 11.0 / 500.0, &["with the marks of each phase in the melt vein of the meteorite and in the host rock".into()], &st, 11.0).unwrap();
        let figs = find_figures(&doc);
        assert_eq!(figs.len(), 1, "{figs:?}");
        assert!(figs[0].caption.starts_with("Fig. 2. Powder pattern of the new") && figs[0].caption.ends_with("host rock"), "{figs:?}");
        let a = figs[0].area.expect("no area");
        assert!(a[0] > 160.0 && a[0] < 171.0 && a[2] > 349.0 && a[3] > 409.0, "{a:?}");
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
