//! Tables of a paper as they are printed: found by their caption, their ruled lines or their
//! columns, also when set sideways, and read with header, spanning heads, bold, italic, small and
//! raised letters, alignment and notes, for Excel and Word.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;

use lopdf::{Document, Object, ObjectId};

use crate::text::Glyph;

/// A piece of a cell's text in one style.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    /// 1 raised, -1 lowered, 0 on the line.
    pub script: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    pub col: usize,
    pub span: usize,
    pub runs: Vec<Run>,
    pub align: Align,
}

impl Cell {
    /// The text as printed, raised digits as "⁻³" so that no power is read as a number.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for r in &self.runs {
            let power = r.script > 0 && r.text.chars().all(|c| c.is_ascii_digit() || "-−–+".contains(c)) && out.ends_with(|c: char| c.is_ascii_digit() || "⁺⁻".contains(c));
            if power { out.push_str(&crate::text::as_raised(&r.text)) } else { out.push_str(&r.text) }
        }
        out.trim().to_string()
    }

    /// Its number, if it is one a spreadsheet can calculate with (see [`number`]).
    pub fn number(&self) -> Option<(f64, usize)> {
        number(&self.text())
    }
}

/// The number a spreadsheet can calculate with, and its decimals: "−0.150" is (-0.15, 3).
pub(crate) fn number(text: &str) -> Option<(f64, usize)> {
    let t = text.replace(['−', '–'], "-").replace("- ", "-");
    let digits = t.strip_prefix('-').unwrap_or(&t);
    // "1,234" but not the decimal comma of "0,12" or the list "1,2".
    let mut groups = digits.split('.').next()?.split(',');
    let grouped = groups.next().is_some_and(|g| (1..=3).contains(&g.len()) && g != "0") && digits.contains(',') && groups.all(|g| g.len() == 3);
    let plain = if grouped { t.replace(',', "") } else { t.clone() };
    let digits = plain.strip_prefix('-').unwrap_or(&plain);
    // A sample called "0012" is a name.
    let name = digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.") || digits.len() > 15;
    if name || !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') || !digits.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    Some((plain.parse().ok()?, digits.split_once('.').map_or(0, |d| d.1.len())))
}

/// [`number`] where a comma stands before the decimals and dots part the thousands ("1.234,5"), and
/// whether its thousands are parted.
pub(crate) fn number_in(text: &str, commas: bool) -> Option<(f64, usize, bool)> {
    let point = |t: &str| number(t).map(|(v, d)| (v, d, t.contains(',')));
    if !commas {
        return point(text);
    }
    let (whole, decimals) = text.split_once(',').map_or((text, None), |(w, d)| (w, Some(d)));
    let digits = whole.trim_start_matches(['-', '−', '–', ' ']);
    let groups: Vec<&str> = digits.split('.').collect();
    let parted = groups.len() > 1 && groups[0] != "0" && (1..=3).contains(&groups[0].len()) && groups[1..].iter().all(|g| g.len() == 3);
    if groups.len() > 1 && !parted {
        return if decimals.is_none() { point(text) } else { None };
    }
    if decimals.is_some_and(|d| d.is_empty() || !d.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let plain = format!("{}{}", whole.replace('.', ""), decimals.map_or(String::new(), |d| format!(".{d}")));
    number(&plain).map(|(v, d)| (v, d, parted))
}

/// "1,2,5", "3, 4, 7": numbers one after another, as of references.
fn is_list(text: &str) -> bool {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    parts.len() > 2 && parts.iter().all(|p| !p.is_empty() && p.len() < 4 && p.chars().all(|c| c.is_ascii_digit())) && parts[1..].iter().any(|p| p.len() < 3)
}

/// How the numbers of a text are written: how many with a decimal comma ("0,12") or with dots between
/// the thousands ("1.131.058"), how many of those can be nothing else (one "1,2" may be two
/// references, "3,1" is none), and how many the other way ("0.12", "1,131,058").
#[derive(Clone, Copy, Default)]
pub(crate) struct Written(usize, usize, usize);

impl Written {
    pub(crate) fn add(&mut self, text: &str) {
        for w in text.split(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').map(|w| w.trim_matches(['.', ','])).filter(|w| w.contains(['.', ','])) {
            let sign = if w.contains(',') { ',' } else { '.' };
            let parts: Vec<&str> = w.split(sign).collect();
            let thousands = parts.len() > 2 && parts[1..].iter().all(|p| p.len() == 3);
            let one = parts.len() == 2 && (parts[1].len() != 3 || parts[0] == "0");
            let list = parts[0].parse::<u32>().is_ok_and(|a| parts[1].parse::<u32>().is_ok_and(|b| b > a)) && !parts[1].starts_with('0');
            match sign {
                ',' if one => (self.0, self.1) = (self.0 + 1, self.1 + usize::from(!list)),
                '.' if thousands => (self.0, self.1) = (self.0 + 1, self.1 + 2),
                _ if one || thousands => self.2 += 1,
                _ => {}
            }
        }
    }
    /// As in much of Europe, Asia and South America.
    pub(crate) fn commas(&self) -> bool {
        self.1 > 1 && self.0 > self.2 * 2
    }
}

/// Tells each of the tables of a document how its numbers are written.
fn decimal_commas(tables: &mut [Table]) {
    let mut all = Written::default();
    for t in &mut *tables {
        let mut own = Written::default();
        t.rows.iter().flatten().for_each(|c| own.add(&c.text()));
        t.commas = own.0 >= own.2 && (own.1 > 0 || !t.rows.iter().flatten().any(|c| is_list(&c.text())));
        (all.0, all.1, all.2) = (all.0 + own.0, all.1 + own.1, all.2 + own.2);
    }
    tables.iter_mut().for_each(|t| t.commas &= all.commas());
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    /// Its numbers are written "0,12" and "1.131.058".
    pub commas: bool,
    pub page: u32,
    /// "Table 3" as printed; empty for a table without a caption.
    pub label: String,
    /// The whole caption with its label.
    pub caption: Vec<Run>,
    pub notes: Vec<Vec<Run>>,
    /// Cells with text, row by row; the first `header` rows are the head.
    pub rows: Vec<Vec<Cell>>,
    pub header: usize,
    pub columns: usize,
    /// Width of each column on the page, in points.
    pub widths: Vec<f64>,
    /// Where the first column begins, as the table is read.
    pub(crate) left: f64,
    /// Where it stands on the page (user space), without caption and notes.
    pub area: [f64; 4],
    /// Which glyphs of [`crate::text::page_glyphs`] its cells are made of.
    pub(crate) members: Vec<usize>,
}

impl Table {
    /// The number in a cell as this table writes numbers, its decimals, and whether its thousands are parted.
    pub fn number(&self, c: &Cell) -> Option<(f64, usize, bool)> {
        // (In a column with "1,2,5", or one headed the same, a "1,4" is a list as well.)
        let head = |col: usize| self.rows.iter().flatten().filter(move |h| h.col == col).map(Cell::text).find(|t| t.chars().any(char::is_alphabetic));
        let lists = || self.rows.iter().flatten().any(|o| is_list(&o.text()) && (o.col == c.col || head(o.col).is_some_and(|h| head(c.col) == Some(h))));
        number_in(&c.text(), self.commas).filter(|_| !c.text().contains(',') || !lists())
    }

    /// The number before the percent sign of a cell ("12.5%", "12,5 %"), and its decimals.
    pub fn percent(&self, c: &Cell) -> Option<(f64, usize)> {
        number_in(c.text().strip_suffix('%')?.trim_end(), self.commas).map(|(v, d, _)| (v, d))
    }

    /// Rows of plain text, empty strings where there is no cell.
    pub fn grid(&self) -> Vec<Vec<String>> {
        self.rows
            .iter()
            .map(|r| {
                let mut row = vec![String::new(); self.columns];
                for c in r {
                    row[c.col] = match self.number(c) {
                        Some(_) => c.text().replace(['−', '–'], "-").replace("- ", "-"),
                        None => c.text(),
                    };
                }
                row
            })
            .collect()
    }

    /// "Table 3", or "Table (p. 7)" for one without a caption.
    pub fn name(&self) -> String {
        if self.label.is_empty() { format!("Table (p. {})", self.page) } else { self.label.clone() }
    }
}

pub fn plain(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect::<String>().trim().to_string()
}

/// The caption in plain text, or the name of a table without one.
pub fn title(t: &Table) -> String {
    if t.caption.is_empty() { t.name() } else { plain(&t.caption) }
}

/// "Table 3" of a line that begins a caption: "Table 3. Olivine", "TABLE III", "Table S2 | …",
/// "Table 3 (continued)". Not "Table 3 shows that".
pub fn caption_label(line: &str) -> Option<String> {
    // "Таблица 1", "Tabelle 2", "3 lentelė" are Tables 1, 2 and 3; Portuguese and Spanish count their "Quadros" apart.
    if let Some((english, word, table)) = crate::figures::in_english(line) {
        let apart = ["quadro", "cuadro"].iter().any(|w| word.to_lowercase().starts_with(w));
        return caption_label(&english).filter(|_| table).map(|l| if apart { l.replacen("Table", &word, 1) } else { l });
    }
    let t = line.trim_start();
    // (Scans and small capitals part the first letter, wide-set capitals all of them.)
    let whole = ["T able ", "T ABLE ", "T A B L E "].iter().find_map(|p| t.strip_prefix(p)).map(|t| format!("Table {t}"));
    let t = whole.as_deref().unwrap_or(t);
    let lower = t.to_lowercase();
    let before = ["supplementary ", "extended data ", "appendix "].iter().find(|p| lower.starts_with(*p)).map_or(0, |p| p.len());
    let word = ["table", "tab."].iter().find(|w| lower.get(before..).is_some_and(|l| l.starts_with(*w)))?.len();
    if !t.starts_with(char::is_uppercase) {
        return None;
    }
    let rest = t.get(before + word..)?;
    let after = rest.trim_start();
    let number: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '–')).collect();
    // ("Table 1- Results")
    let number = number.trim_end_matches(['-', '–']);
    let roman = !number.is_empty() && number.chars().all(|c| "IVXl".contains(c));
    let digits = number.trim_start_matches(|c: char| c.is_ascii_uppercase() || c == '-');
    let numbered = digits.starts_with(|c: char| c.is_ascii_digit()) && number.len() - digits.len() <= if digits.len() < number.len() && number[..number.len() - digits.len()].ends_with('-') { 3 } else { 2 } && digits.len() <= 5;
    if !(numbered || roman) {
        return None;
    }
    // Books and theses number by chapter: "Table 4.2".
    let mut end = number.len();
    let tail = &after[end..];
    if let Some(sub) = tail.strip_prefix('.') {
        let n = sub.bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 && n <= 2 {
            end += 1 + n;
        }
    }
    let tail = after[end..].trim_start();
    // "Table 2 (rows 5 to 9) and Figs. 3-6 summarize" is running text.
    let beyond = tail.strip_prefix('(').and_then(|t| t.split_once(')')).map_or("", |t| t.1.trim_start());
    if beyond.starts_with(char::is_lowercase) {
        return None;
    }
    // "… as listed in / Table 3. There / appears to be" is too.
    if tail.strip_prefix('.').is_some_and(|t| ["There", "The", "This", "These", "It", "In", "We", "As", "For"].contains(&t.trim())) {
        return None;
    }
    let starts = tail.is_empty() || tail.starts_with(['.', ':', '|', '(', '—', '–', '-', '*', '†']) || tail.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()) || tail.to_lowercase().starts_with("contin") || tail.to_lowercase().starts_with("cont.");
    let label = format!("{}Table {}", ["", "Supplementary ", "Extended Data ", "Appendix "][match before { 0 => 0, 14 => 1 + usize::from(lower.starts_with('e')), _ => 3 }], &after[..end]);
    starts.then_some(label)
}

/// A horizontal line on the page: y, left, right.
type Rule = (f64, f64, f64);

/// Letters of a page turned upright, and the lines drawn on it.
struct Side {
    glyphs: Vec<Glyph>,
    /// Which glyph of the page each one is.
    from: Vec<usize>,
    /// Lines across, joined where they touch, top to bottom.
    across: Vec<Rule>,
    /// Lines down: x, bottom, top.
    down: Vec<Rule>,
    dir: (i8, i8),
}

/// A box turned so that text of this direction runs left to right.
fn turned(b: [f64; 4], dir: (i8, i8)) -> [f64; 4] {
    match dir {
        (0, 1) => [b[1], -b[2], b[3], -b[0]],
        (0, -1) => [-b[3], b[0], -b[1], b[2]],
        (-1, 0) => [-b[2], -b[3], -b[0], -b[1]],
        _ => b,
    }
}

/// … and back.
fn turned_back(b: [f64; 4], dir: (i8, i8)) -> [f64; 4] {
    match dir {
        (0, 1) => [-b[3], b[0], -b[1], b[2]],
        (0, -1) => [b[1], -b[2], b[3], -b[0]],
        (-1, 0) => [-b[2], -b[3], -b[0], -b[1]],
        _ => b,
    }
}

fn sides(glyphs: &[Glyph], drawn: &[[f64; 4]]) -> Vec<Side> {
    let of = |g: &Glyph| (g.dir.0.round() as i8, g.dir.1.round() as i8);
    let mut out = Vec::new();
    for dir in [(1, 0), (0, 1), (0, -1), (-1, 0)] {
        let from: Vec<usize> = (0..glyphs.len()).filter(|i| of(&glyphs[*i]) == dir && !glyphs[*i].text.trim().is_empty() && !glyphs[*i].cropped).collect();
        // (The label of an axis or a stamp in the margin is no table.)
        if from.len() < 40 {
            continue;
        }
        let up = from.iter().map(|i| Glyph { bbox: turned(glyphs[*i].bbox, dir), dir: (1.0, 0.0), ..glyphs[*i].clone() }).collect();
        let boxes: Vec<[f64; 4]> = drawn.iter().map(|b| turned(*b, dir)).collect();
        let flat = boxes.iter().filter(|b| b[3] - b[1] < 2.5 && b[2] - b[0] > 8.0).map(|b| ((b[1] + b[3]) / 2.0, b[0], b[2])).collect();
        let tall = boxes.iter().filter(|b| b[2] - b[0] < 2.5 && b[3] - b[1] > 8.0).map(|b| ((b[0] + b[2]) / 2.0, b[1], b[3])).collect();
        out.push(Side { glyphs: up, from, across: joined(flat), down: joined(tall), dir });
    }
    out
}

/// Pieces of a line that touch are one line.
fn joined(mut rules: Vec<Rule>) -> Vec<Rule> {
    rules.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<Rule> = Vec::new();
    for r in rules {
        match out.iter_mut().rev().take(60).find(|o| (o.0 - r.0).abs() < 1.6 && r.1 <= o.2 + 1.5 && o.1 <= r.2 + 1.5) {
            Some(o) => *o = (o.0, o.1.min(r.1), o.2.max(r.2)),
            None => out.push(r),
        }
    }
    out
}

/// A word of a line.
#[derive(Clone)]
struct Word<'g> {
    x0: f64,
    x1: f64,
    glyphs: Vec<&'g Glyph>,
}

struct Line<'g> {
    y: f64,
    /// Top and bottom.
    top: f64,
    bottom: f64,
    size: f64,
    words: Vec<Word<'g>>,
}

impl<'g> Line<'g> {
    fn of(glyphs: Vec<&'g Glyph>) -> Option<Self> {
        let size = middle(glyphs.iter().map(|g| g.size).collect())?.max(1.0);
        let gap = crate::text::word_gap(&glyphs).min(0.25);
        let mut words: Vec<Word> = Vec::new();
        for g in &glyphs {
            match words.last_mut() {
                Some(w) if !g.starts_word(w.glyphs[w.glyphs.len() - 1], g.bbox[0] - w.x1, gap) => {
                    w.x1 = w.x1.max(g.bbox[2]);
                    w.glyphs.push(g);
                }
                _ => words.push(Word { x0: g.bbox[0], x1: g.bbox[2], glyphs: vec![g] }),
            }
        }
        let main = || glyphs.iter().filter(|g| g.size > size * 0.85);
        Some(Line {
            y: middle(main().map(|g| (g.bbox[1] + g.bbox[3]) / 2.0).collect())?,
            top: main().map(|g| g.bbox[3]).fold(f64::MIN, f64::max),
            bottom: main().map(|g| g.bbox[1]).fold(f64::MAX, f64::min),
            size,
            words,
        })
    }
    fn x0(&self) -> f64 {
        self.words[0].x0
    }
    fn x1(&self) -> f64 {
        self.words[self.words.len() - 1].x1
    }
    /// Groups of words with gaps of more than `gap` letter heights between them.
    fn chunks(&self, gap: f64) -> Vec<(usize, usize)> {
        let mut out = vec![(0, 0)];
        for i in 1..self.words.len() {
            if self.words[i].x0 - self.words[i - 1].x1 > self.size * gap {
                out.push((i, i));
            } else if let Some(o) = out.last_mut() {
                o.1 = i;
            }
        }
        out
    }
    fn text(&self) -> String {
        self.text_from(0)
    }
    fn text_from(&self, i: usize) -> String {
        self.text_of(i..self.words.len())
    }
    fn text_of(&self, words: std::ops::Range<usize>) -> String {
        let text = self.words[words.clone()].iter().map(|w| w.glyphs.iter().map(|g| g.text.as_str()).collect::<String>()).collect::<Vec<_>>().join(" ");
        if text.contains(crate::text::is_rtl) { from_right(&self.words[words]) } else { text }
    }
    /// A line of running text: words close together, most of them in letters.
    fn prose(&self) -> bool {
        let words = self.words.iter().filter(|w| w.glyphs.iter().filter(|g| g.text.chars().all(char::is_alphabetic)).count() >= 2).count();
        words >= 6 && words * 3 > self.words.len() * 2 && self.chunks(1.2).len() == 1
    }
}

fn middle(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

/// Bold and italic of the fonts of a document, by their names and flags.
struct Faces<'d> {
    doc: &'d Document,
    known: HashMap<ObjectId, (bool, bool)>,
}

impl Faces<'_> {
    fn of(&mut self, g: &Glyph) -> (bool, bool) {
        let Some(id) = g.font else { return (false, false) };
        let doc = self.doc;
        *self.known.entry(id).or_insert_with(|| face(doc, id))
    }
}

fn face(doc: &Document, id: ObjectId) -> (bool, bool) {
    let Ok(font) = doc.get_dictionary(id) else { return (false, false) };
    let below = font.get(b"DescendantFonts").ok().map(|o| crate::inspect::deref(doc, o)).and_then(|o| o.as_array().ok()).and_then(|a| a.first()).map(|o| crate::inspect::deref(doc, o)).and_then(|o| o.as_dict().ok());
    let font = below.unwrap_or(font);
    let name = |d: &lopdf::Dictionary, k: &[u8]| d.get(k).and_then(Object::as_name).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
    let descriptor = font.get(b"FontDescriptor").ok().map(|o| crate::inspect::deref(doc, o)).and_then(|o| o.as_dict().ok());
    let mut names = name(font, b"BaseFont");
    if let Some(d) = descriptor {
        names.push(' ');
        names.push_str(&name(d, b"FontName"));
    }
    let names = names.split(' ').map(|n| n.split_once('+').map_or(n, |s| s.1)).collect::<Vec<_>>().join(" ").to_lowercase();
    let has = |of: &[&str]| of.iter().any(|w| names.contains(w));
    let number = |k: &[u8]| descriptor.and_then(|d| d.get(k).ok()).map(|o| crate::inspect::deref(doc, o)).and_then(|o| o.as_float().ok().or(o.as_i64().ok().map(|i| i as f32)));
    let flags = number(b"Flags").unwrap_or(0.0) as i64;
    // (".B" and ".I" of Elsevier's "AdvOT…", "-Bd", "-It" of others.)
    let ends = |of: &[&str]| names.split(' ').any(|n| of.iter().any(|e| n.ends_with(e)));
    let bold = has(&["bold", "black", "heavy", "demi"]) || ends(&[".b", "-b", "-bd", ".bi", "-bi", "cmbx10", "cmbx8", "cmbx9", "cmbx12"]) || flags & (1 << 18) != 0 || number(b"FontWeight").is_some_and(|w| w >= 600.0) || number(b"StemV").is_some_and(|w| w >= 130.0);
    let italic = has(&["italic", "oblique", "slanted", "kursiv"]) || ends(&[".i", "-i", "-it", ".bi", "-bi", "cmmi10", "cmti10"]) || flags & (1 << 6) != 0 || number(b"ItalicAngle").is_some_and(|a| a.abs() > 3.0);
    (bold, italic)
}

/// Words of Arabic, Persian or Hebrew in the order in which they are read.
fn from_right(words: &[Word]) -> String {
    let parts: Vec<&str> = words.iter().enumerate().flat_map(|(i, w)| (i > 0).then_some(" ").into_iter().chain(w.glyphs.iter().map(|g| g.text.as_str()))).collect();
    crate::text::as_written(&parts)
}

/// Words as runs of one style each; `line` is the line they stand in.
fn runs_of(words: &[Word], line: &Line, faces: &mut Faces) -> Vec<Run> {
    // Arabic, Persian and Hebrew in the order in which they are read, as one piece.
    if words.iter().flat_map(|w| &w.glyphs).any(|g| g.text.contains(crate::text::is_rtl)) {
        let (bold, italic) = words.iter().flat_map(|w| &w.glyphs).next().map_or((false, false), |g| faces.of(g));
        return vec![Run { text: from_right(words), bold, italic, script: 0 }];
    }
    let mut out: Vec<Run> = Vec::new();
    let size = words.iter().flat_map(|w| &w.glyphs).map(|g| g.size).fold(0.0, f64::max).max(line.size * 0.9);
    for (i, w) in words.iter().enumerate() {
        for (k, g) in w.glyphs.iter().enumerate() {
            let (bold, italic) = faces.of(g);
            let at = (g.bbox[1] + g.bbox[3]) / 2.0 - line.y;
            let small = g.size < size * 0.85;
            let script = if small && at > size * 0.1 { 1 } else if small && at < -size * 0.08 { -1 } else { 0 };
            let space = if k == 0 && i > 0 { " " } else { "" };
            match out.last_mut() {
                Some(r) if (r.bold, r.italic, r.script) == (bold, italic, script) => {
                    r.text.push_str(space);
                    r.text.push_str(&g.text);
                }
                last => {
                    // The space belongs to the letters before it.
                    if let (Some(r), " ") = (last, space) {
                        r.text.push(' ');
                    }
                    out.push(Run { text: g.text.clone(), bold, italic, script });
                }
            }
        }
    }
    out
}

/// Joins the text of two lines; a word broken at the end of the first is put together.
fn join(a: &mut Vec<Run>, b: Vec<Run>) {
    if b.is_empty() {
        return;
    }
    if let (Some(last), Some(first)) = (a.last_mut(), b.first()) {
        crate::text::join_line(&mut last.text, &first.text);
        last.text.truncate(last.text.len() - first.text.len());
    }
    for r in b {
        match a.last_mut() {
            Some(l) if (l.bold, l.italic, l.script) == (r.bold, r.italic, r.script) => l.text.push_str(&r.text),
            _ => a.push(r),
        }
    }
}

/// A place on a page that looks like a table.
struct Region {
    /// Left, bottom, right, top.
    area: [f64; 4],
    caption: Option<Caption>,
    /// The lines across its whole width, top to bottom.
    rules: Vec<f64>,
}

#[derive(Clone)]
struct Caption {
    label: String,
    runs: Vec<Run>,
}

/// The tables of these pages, in order. A table that goes on over the next page under the same
/// head and columns is one table. `sure` marks pages the user names: what looks least unlike a
/// table there is read as one.
pub fn find_tables(doc: &Document, pages: &[u32], sure: bool) -> Vec<Table> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
    let next = std::sync::atomic::AtomicUsize::new(0);
    // The tables of each page; or (true) what its lines give when read as one, for a page that may
    // go on with the table before it.
    let found: Vec<std::sync::Mutex<(bool, Vec<Table>)>> = pages.iter().map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for _ in 0..workers.min(pages.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(page) = pages.get(i) else { break };
                let glyphs = crate::text::page_glyphs(doc, *page).unwrap_or_default();
                let tables = page_tables(doc, *page, &glyphs, sure);
                *found[i].lock().unwrap() = if tables.is_empty() && !sure { (true, page_tables(doc, *page, &glyphs, true)) } else { (false, tables) };
            });
        }
    });
    let mut out: Vec<Table> = Vec::new();
    let mut page = 0;
    let found = found.into_iter().map(|t| t.into_inner().unwrap()).flat_map(|(guess, t)| t.into_iter().map(move |t| (guess, t)));
    for (guess, mut t) in found {
        let follows = t.page == page + 1;
        if guess && !(follows && out.last().is_some_and(|b| fits(b, &mut t.clone()))) {
            continue;
        }
        page = t.page;
        match out.last_mut() {
            Some(before) if goes_on(before, &t) || follows && fits(before, &mut t) => {
                let skip = if t.header > 0 && head(before) == head(&t) { t.header } else { 0 };
                before.rows.extend(t.rows.into_iter().skip(skip));
                for n in t.notes {
                    if !before.notes.contains(&n) {
                        before.notes.push(n);
                    }
                }
            }
            _ => out.push(t),
        }
    }
    decimal_commas(&mut out);
    out
}

fn head(t: &Table) -> Vec<Vec<String>> {
    t.grid().into_iter().take(t.header).collect()
}

fn goes_on(before: &Table, t: &Table) -> bool {
    !t.label.is_empty() && before.label == t.label && before.columns == t.columns && before.page != t.page
}

/// A table without a caption on the page after `before` whose columns stand where those of
/// `before` do: more rows of it. They are put in its columns.
fn fits(before: &Table, t: &mut Table) -> bool {
    let columns = |t: &Table| -> Vec<(f64, f64)> {
        t.widths.iter().scan(t.left, |x, w| {
            *x += w;
            Some((*x - w, *x))
        }).collect()
    };
    let (a, b) = (columns(before), columns(t));
    if !t.label.is_empty() || t.columns < 4 || t.columns * 10 < before.columns * 7 || (before.left - t.left).abs() > 12.0 {
        return false;
    }
    if head(before) != head(t) && t.rows.iter().take(t.header).any(|r| r.iter().any(|c| c.col > 0)) {
        return false;
    }
    let to: Vec<usize> = b.iter().filter_map(|x| (0..a.len()).max_by(|p, q| overlap(a[*p], *x).total_cmp(&overlap(a[*q], *x)))).collect();
    if to.len() != b.len() || to.windows(2).any(|w| w[0] >= w[1]) {
        return false;
    }
    for c in t.rows.iter_mut().flatten() {
        let last = to[c.col + c.span - 1];
        c.col = to[c.col];
        c.span = last - c.col + 1;
    }
    t.columns = before.columns;
    true
}

/// The tables of one page, whose glyphs are given.
pub(crate) fn page_tables(doc: &Document, page: u32, glyphs: &[Glyph], sure: bool) -> Vec<Table> {
    let mut drawn = crate::plotdata::drawn_boxes(doc, page);
    // Older files draw their lines as pictures of one dot, pulled long.
    let thin = |b: &[f64; 4]| (b[2] - b[0]).min(b[3] - b[1]) < 2.0 && (b[2] - b[0]).max(b[3] - b[1]) > 20.0;
    drawn.extend(crate::text::page_images(doc, page).unwrap_or_default().into_iter().map(|i| i.shown).filter(thin));
    let mut faces = Faces { doc, known: HashMap::new() };
    let mut out: Vec<Table> = Vec::new();
    for side in sides(glyphs, &drawn) {
        for region in regions(&side, &mut faces, sure) {
            for mut t in stacked(&side, &region, &mut faces) {
                // Labels of a plot stand here and there: no table, unless it is called one.
                let cells = t.rows.iter().flatten().count();
                let rare = (0..t.columns).filter(|c| t.rows.iter().flatten().filter(|x| x.col == *c).count() < 2).count();
                let numbers = t.rows.iter().flatten().filter(|c| c.number().is_some()).count();
                let full = cells >= 9 && cells == t.rows.len() * t.columns && t.rows.iter().flatten().all(|c| c.text().len() < 40);
                let figures = cells >= 15 && numbers * 10 >= cells * 7 || full && numbers * 2 >= cells;
                let poor = t.rows.iter().filter(|r| r.iter().map(|c| c.span).sum::<usize>() * 2 < t.columns).count() * 2 > t.rows.len();
                // Plot labels and equations: few rows, half empty, few numbers.
                let filled: usize = t.rows.iter().flatten().map(|c| c.span).sum();
                let loose = t.rows.len() < 13 && filled * 100 < t.rows.len() * t.columns * 56 && numbers * 2 < cells;
                let small = t.rows.len() < if region.rules.is_empty() { 5 } else { 3 };
                // Nor is text without its letters (a font that does not name them) of any use.
                let text: String = t.rows.iter().flatten().map(|c| c.text()).collect();
                let signs = text.chars().filter(|c| "!\"#$%&'*;=?@[\\]^_`{|}~•’".contains(*c)).count();
                let junk = signs * 5 > text.chars().filter(|c| !c.is_whitespace()).count() && signs * 2 > text.chars().filter(char::is_ascii_digit).count();
                // Two columns of running text (the table called so may be a picture above them).
                let texts: Vec<String> = t.rows.iter().flatten().map(|c| c.text()).collect();
                let on = texts.iter().filter(|t| t.contains(' ') && (t.starts_with(char::is_lowercase) || t.ends_with('-'))).count();
                let words: usize = texts.iter().map(|t| t.split_whitespace().count()).sum();
                let prose = !sure && region.rules.len() < 3 && t.columns < 4 && numbers * 5 < cells && words >= cells * 3 && on * 3 > cells;
                if prose || t.label.is_empty() && !sure && (junk || loose || !figures && (small || poor) || cells * 5 < t.rows.len() * t.columns * 2 || rare * 3 > t.columns) {
                    continue;
                }
                t.page = page;
                if let Some(r) = t.caption.first_mut() {
                    r.text = r.text.replacen("T A B L E", "TABLE", 1);
                }
                t.members.iter_mut().for_each(|m| *m = side.from[*m]);
                t.area = turned_back(t.area, side.dir);
                // A caption in two languages, each claiming the table under it: one table with both.
                let same = |o: &Table| o.rows.len() == t.rows.len() && o.columns == t.columns && o.area.iter().zip(&t.area).all(|(a, b)| (a - b).abs() < 2.0);
                if let Some(i) = out.iter().position(same) {
                    let other = out.remove(i);
                    if other.label != t.label {
                        let between = Run { text: " / ".into(), ..Run::default() };
                        t.caption = other.caption.into_iter().chain([between]).chain(t.caption).collect();
                    }
                }
                out.push(t);
            }
        }
    }
    out
}

/// Captions whose table is a picture on the page (a scan without its text): page and label.
pub fn pictured(doc: &Document, pages: &[u32], found: &[Table]) -> Vec<(u32, String)> {
    pictures(doc, pages, found).into_iter().map(|p| (p.0, p.1)).collect()
}

/// [`pictured`] with the place of the picture on the page (user space).
fn pictures(doc: &Document, pages: &[u32], found: &[Table]) -> Vec<(u32, String, [f64; 4])> {
    let mut out: Vec<(u32, String, [f64; 4])> = Vec::new();
    for &p in pages {
        let glyphs = crate::text::page_glyphs(doc, p).unwrap_or_default();
        for l in crate::text::reading_lines(&glyphs) {
            let Some(label) = caption_label(&l.text) else { continue };
            let known = |x: &str| x == label;
            if found.iter().any(|t| known(&t.label)) || out.iter().any(|o| known(&o.1)) {
                continue;
            }
            let c = l.bbox;
            // (Beside a caption that stands sideways.)
            let beside = |b: [f64; 4]| c[3] - c[1] > c[2] - c[0] && overlap((b[1], b[3]), (c[1], c[3])) > 0.0 && b[0] < c[2] + 60.0 && b[2] > c[0] - 60.0;
            let under = |b: [f64; 4]| overlap((b[0], b[2]), (c[0], c[2])) > 0.0 && b[3] > c[1] - 60.0 && b[1] < c[1];
            let near = |b: [f64; 4]| b[2] - b[0] > 100.0 && b[3] - b[1] > 30.0 && (under(b) || beside(b));
            let areas = crate::text::picture_areas(&crate::text::page_images(doc, p).unwrap_or_default());
            if let Some(b) = areas.into_iter().find(|b| near(*b)) {
                out.push((p, label, b));
            }
        }
    }
    out
}

/// The tables of [`pictured`], read by the built-in text recognition from the picture, in a copy
/// of the document. Each carries a note that says so: a digit may be misread.
pub fn read_pictured(doc: &Document, pages: &[u32], found: &[Table]) -> crate::error::Result<Vec<Table>> {
    let places = pictures(doc, pages, found);
    if places.is_empty() {
        return Ok(vec![]);
    }
    let snapshot = crate::render::RenderSnapshot::from_document(doc)?;
    let mut out = Vec::new();
    for (page, label, b) in places {
        // Only the picture: small letters are found better than on the whole page.
        let img = snapshot.render_page(page, crate::ocr::OCR_DPI / 72.0)?;
        let (p, q) = (crate::stamp::page_user_to_frac(doc, page, b[0], b[1])?, crate::stamp::page_user_to_frac(doc, page, b[2], b[3])?);
        let Some((w, h, rgb)) = img.crop(p, q) else { continue };
        let corner = |a: f64, b: f64, n: u32| (a.min(b).max(0.0) * n as f64).round() as f32;
        let (dx, dy) = (corner(p.0, q.0, img.width), corner(p.1, q.1, img.height));
        let mut words = crate::reader::read(&crate::reader::Picture { rgb, w: w as usize, h: h as usize })?;
        words.iter_mut().for_each(|w| w.bbox = [w.bbox[0] + dx, w.bbox[1] + dy, w.bbox[2] + dx, w.bbox[3] + dy]);
        let mut copy = doc.clone();
        crate::ocr::apply_ocr_layer(&mut copy, page, &crate::ocr::words_pdf(&words, img.width as usize, img.height as usize)?)?;
        let glyphs = crate::text::page_glyphs(&copy, page)?;
        let read = |sure| page_tables(&copy, page, &glyphs, sure).into_iter().find(|t| t.label == label && overlap((t.area[1], t.area[3]), (b[1], b[3])) > 0.0);
        if let Some(mut t) = read(false).or_else(|| read(true)) {
            t.notes.push(vec![Run { text: PICTURE_NOTE.into(), ..Default::default() }]);
            t.members.clear(); // glyphs of the copy
            out.push(t);
        }
    }
    decimal_commas(&mut out);
    Ok(out)
}

/// The note under a table read from a picture.
pub const PICTURE_NOTE: &str = "Read from a picture by text recognition: check the numbers.";

fn overlap(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0.0)
}

/// Lines of a page column by column.
fn column_lines(side: &Side) -> Vec<Line<'_>> {
    let mut out: Vec<Line> = Vec::new();
    // Where a caption begins inside a line, two columns were read as one: they are parted there.
    let mut at: Option<(f64, usize)> = None;
    let mut near = false;
    let read: Vec<Line> = crate::text::reading_glyph_lines(&side.glyphs).into_iter().filter_map(Line::of).collect();
    let starts: Vec<f64> = read.iter().map(Line::x0).collect();
    for mut l in read {
        let chunks = l.chunks(0.8);
        let cut = chunks.iter().skip(1).map(|c| c.0).find(|i| caption_label(&l.text_from(*i)).is_some());
        // "Table 3" alone, beside running text of the next column.
        let alone = || (chunks.len() == 2 && caption_label(&l.text()).is_none() && caption_label(&l.text_of(0..chunks[0].1 + 1)).is_some()).then(|| chunks[1].0);
        let cut = cut.or_else(alone);
        // … or right where the lines of the next column start, however near the first one ends.
        let gutter = cut.is_none();
        let cut = cut.or_else(|| (1..l.words.len()).find(|i| l.words[*i].glyphs[0].text.starts_with(['T', 't']) && starts.iter().filter(|x| (**x - l.words[*i].x0).abs() < 2.5).count() >= 8 && caption_label(&l.text_from(*i)).is_some()));
        if let Some(i) = cut {
            at = Some((l.words[i].x0, 14));
            near = gutter;
        }
        let here = cut.or_else(|| at.filter(|a| a.1 > 0).and_then(|a| l.chunks(0.8).into_iter().skip(1).map(|c| c.0).find(|i| (l.words[*i].x0 - a.0).abs() < l.size * 2.0).or_else(|| near.then(|| (1..l.words.len()).find(|i| (l.words[*i].x0 - a.0).abs() < 2.5))?)));
        at = at.map(|a| (a.0, a.1.saturating_sub(1)));
        match here {
            Some(i) => {
                let right = l.words.split_off(i);
                let right = Line { words: right, ..l };
                out.push(l);
                out.push(right);
            }
            None => out.push(l),
        }
    }
    out
}

/// Left and right of the text, and between them the end of the left and the start of the right
/// column of the page, as their full lines have them (else its middle).
fn page_columns(lines: &[Line]) -> [f64; 4] {
    let (left, right) = lines.iter().fold((f64::MAX, f64::MIN), |a, l| (a.0.min(l.x0()), a.1.max(l.x1())));
    let half = (left + right) / 2.0;
    let wide = |l: &&Line| l.x1() - l.x0() > (right - left) * 0.3 && l.x1() - l.x0() < (right - left) * 0.6;
    let end = middle(lines.iter().filter(wide).filter(|l| l.x0() < half - 30.0).map(|l| l.x1()).collect()).unwrap_or(half);
    let start = middle(lines.iter().filter(wide).filter(|l| l.x1() > half + 30.0).map(|l| l.x0()).collect()).unwrap_or(half);
    [left, end.min(half * 1.1), start.max(half * 0.9), right]
}

/// The column of the page that this box stands in, else the whole width.
fn own_column(page: [f64; 4], b: &[f64; 4]) -> (f64, f64) {
    let [left, end, start, right] = page;
    if b[2] < end + 6.0 { (left, end + 6.0) } else if b[0] > start - 6.0 { (start - 6.0, right) } else { (left, right) }
}

fn regions(side: &Side, faces: &mut Faces, sure: bool) -> Vec<Region> {
    let lines = column_lines(side);
    let captions: Vec<(usize, String)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let label = caption_label(&l.text())?;
            // "… are given in / Table 2. The" is running text.
            let runs_on = i > 0 && {
                let p = &lines[i - 1];
                let gap = p.bottom - l.top;
                gap < l.size * 0.45 && gap > -l.size && (p.size - l.size).abs() < 0.3 && (p.x0() - l.x0()).abs() < l.size * 2.0 && p.prose() && (l.prose() || l.words.len() < 5) && !p.text().ends_with(['.', ':'])
                    // (Under a line that ends early begins a new paragraph.)
                    && p.x1() > l.x1() - l.size * 5.0
            };
            (!runs_on).then_some((i, label))
        })
        .collect();
    let page = page_columns(&lines);
    let mut out: Vec<Region> = Vec::new();
    // By caption and ruled lines.
    for (i, label) in &captions {
        let cap = &lines[*i];
        let others: Vec<&Line> = captions.iter().filter(|c| c.0 != *i).map(|c| &lines[c.0]).collect();
        if let Some((rules, x0, x1, place)) = ruled(side, cap, &others, &lines) {
            let (mut top, mut bottom) = (rules[0], rules[rules.len() - 1]);
            // Lines round the head alone, and no last one: the table goes on on the next page.
            let within: Vec<&Glyph> = side.glyphs.iter().filter(|g| g.bbox[1] > bottom - 1.0 && g.bbox[3] < top + 1.0 && g.bbox[0] > x0 - 3.0 && g.bbox[2] < x1 + 3.0).collect();
            if place == Place::Above && head_only(&within) {
                if let Some(more) = grown(side, (x0 - 3.0, x1 + 3.0), bottom, &within, false).filter(|m| bottom - m[1] > cap.size * 4.0) {
                    bottom = more[1];
                }
            }
            let above = place != Place::Above;
            let mut runs = Vec::new();
            let mut area = [cap.x0(), cap.bottom, cap.x1(), cap.top];
            for l in lines.iter().skip(*i).filter(|l| if above { l.y <= cap.y + 1.0 && l.y > cap.y - cap.size * 9.0 } else { l.y <= cap.y + 1.0 && l.y > top } && if place == Place::Left { l.x1() < x0 + 2.0 && l.x0() > cap.x0() - cap.size * 2.0 } else { overlap((l.x0(), l.x1()), (x0, x1)) > 0.0 }) {
                if !runs.is_empty() && aside(l, cap, area[1]) || !runs.is_empty() && l.chunks(2.0).len() > 1 && l.words.len() < l.chunks(2.0).len() * 3 || above && (area[1] - l.top > l.size * 0.8 || (l.size - cap.size).abs() > cap.size * 0.2) {
                    break;
                }
                join(&mut runs, runs_of(&l.words, l, faces));
                area = [area[0].min(l.x0()), area[1].min(l.bottom), area[2].max(l.x1()), area[3].max(l.top)];
            }
            // No line over the head: it stands between the caption and the line under it.
            if place == Place::Above && lines.iter().any(|l| l.y > top && l.top < area[1] + 1.0 && l.x0() > x0 - 3.0 && l.x1() < x1 + 3.0 && l.chunks(1.2).len() > 1) {
                top = area[1];
            }
            out.push(Region { area: [x0, bottom, x1, top], caption: Some(Caption { label: label.clone(), runs }), rules });
        }
    }
    // By lined-up columns.
    let place = |g: &&Glyph| g.bbox;
    for (_, members) in crate::accessibility::tables_of(&side.glyphs) {
        let b = members.iter().map(place).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        let of = |r: &[f64; 4]| overlap((r[0] - 4.0, r[2] + 4.0), (b[0], b[2])) * overlap((r[1] - 4.0, r[3] + 4.0), (b[1], b[3])) / ((b[2] - b[0]) * (b[3] - b[1])).max(1.0);
        if out.iter().any(|r| of(&r.area) > 0.3) {
            continue;
        }
        // … with the rows that come after a line of its own or a gap.
        let b = match grown(side, (b[0] - 3.0, b[2] + 3.0), b[1], &members, false) {
            Some(more) => [b[0].min(more[0]), more[1], b[2].max(more[2]), b[3]],
            None => b,
        };
        // … and the columns beside it with cells in few rows.
        let own = own_column(page, &b);
        let beyond: Vec<&Glyph> = side.glyphs.iter().filter(|g| g.bbox[1] > b[1] - 1.0 && g.bbox[3] < b[3] + 1.0 && g.bbox[0] > own.0 - 1.0 && g.bbox[2] < own.1 + 1.0 && (g.bbox[0] > b[2] || g.bbox[2] < b[0])).collect();
        let more: Vec<Line> = crate::text::lines_of(&beyond).into_iter().filter_map(Line::of).collect();
        let words = |l: &Line| l.words.iter().filter(|w| w.glyphs.iter().filter(|g| g.text.chars().all(char::is_alphabetic)).count() >= 2).count();
        let b = if more.len() >= 3 && more.iter().all(|l| words(l) < 4) && !captions.iter().any(|c| lines[c.0].y < b[3] && lines[c.0].y > b[1] && lines[c.0].x1() > own.0 && lines[c.0].x0() < own.1) {
            more.iter().fold(b, |b, l| [b[0].min(l.x0()), b[1], b[2].max(l.x1()), b[3]])
        } else {
            b
        };
        let rest = out.iter().any(|r| of(&r.area) > 0.3);
        if !rest {
            for b in at_captions(b, &lines, &captions) {
                let b = without_text(b, &lines, page);
                out.push(with_caption(side, b, &lines, &captions, &out, page, faces));
            }
        }
    }
    // By a caption with rows of cells under it.
    for (i, label) in &captions {
        let cap = &lines[*i];
        if out.iter().any(|r| r.caption.as_ref().is_some_and(|c| c.label == *label)) {
            continue;
        }
        let [left, end, start, right] = page;
        let own = if cap.x0() < (left + right) / 2.0 - 9.0 { (left, end + 3.0) } else { (start - 3.0, right) };
        // (The lower part of it alone may have been found already.)
        let part = |r: &Region, b: &[f64; 4]| r.caption.is_none() && r.area[0] > b[0] - 6.0 && r.area[2] < b[2] + 6.0 && r.area[1] > b[1] - 6.0 && r.area[3] < b[3] + 6.0;
        let free = |b: &[f64; 4]| !out.iter().any(|r| overlap((r.area[0], r.area[2]), (b[0], b[2])) > 9.0 && overlap((r.area[1], r.area[3]), (b[1], b[3])) > 9.0 && !part(r, b));
        let whole = grown(side, (left, right), cap.bottom, &[], true);
        // Only its own column of the page, where little of the other one stands beside its rows.
        let of_one = |x: (f64, f64)| {
            let b = grown(side, x, cap.bottom, &[], true).filter(free)?;
            // (Running text beside it is no part of a table.)
            let beside = |lo: f64, hi: f64| crate::text::lines_of(&side.glyphs.iter().filter(|g| g.bbox[0] >= lo && g.bbox[2] <= hi && g.bbox[1] > b[1] - 1.0 && g.bbox[3] < b[3] + 1.0).collect::<Vec<_>>()).into_iter().filter_map(Line::of).filter(|l| !l.prose()).count();
            let other = if x.0 == left { beside(x.1, right + 1.0) } else { beside(left - 1.0, x.0) };
            (whole.is_none() || other * 5 < beside(x.0, x.1) * 3).then_some(b)
        };
        // (A line of running text that begins with "Table 12" has more of it below, and no table.)
        let b = of_one(own).or_else(|| whole.filter(free)).map(|b| without_text(b, &lines, page));
        if let Some(b) = b.filter(|b| b[3] - b[1] > cap.size * 2.0) {
            out.retain(|r| !part(r, &b));
            out.push(with_caption(side, b, &lines, &captions, &out, page, faces));
        }
    }
    if out.is_empty() && sure {
        // The page as it is, below its caption if it has one.
        let texts: Vec<&Line> = lines.iter().filter(|l| !l.prose()).collect();
        if texts.len() > 1 {
            let b = texts.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, l| [a[0].min(l.x0()), a[1].min(l.bottom), a[2].max(l.x1()), a[3].max(l.top)]);
            let top = captions.first().map_or(b[3], |c| lines[c.0].bottom);
            out.push(with_caption(side, [b[0], b[1], b[2], top], &lines, &captions, &[], page, faces));
        }
    }
    continued_below(&mut out, &lines);
    // The second line of a name beside the last row, half a line under its values.
    for r in &mut out {
        let inside = |l: &&Line| l.x0() > r.area[0] - 3.0 && l.x1() < r.area[2] + 3.0;
        let last = lines.iter().filter(inside).filter(|l| l.y > r.area[1]).min_by(|a, b| a.y.total_cmp(&b.y));
        if let Some(l) = last.and_then(|last| lines.iter().filter(inside).find(|l| l.y < r.area[1] && last.y - l.y < last.size * 0.9 && l.chunks(1.0).len() == 1)) {
            r.area[1] = l.bottom;
        }
    }
    // An edge that cuts through the words of line after line stands in the next column of the page.
    for r in out.iter_mut().filter(|r| r.rules.is_empty() && r.caption.is_some()) {
        let [x0, y0, x1, y1] = r.area;
        let cut: Vec<f64> = lines.iter().filter(|l| l.y > y0 && l.y < y1).flat_map(|l| l.chunks(1.2).into_iter().map(|(a, b)| (l.words[a].x0, l.words[b].x1))).filter(|w| w.0 < x1 - 1.0 && w.1 > x1 + 6.0).map(|w| w.0).collect();
        // (Where most of its lines start.)
        let level = |x: f64| cut.iter().filter(|c| (**c - x).abs() < 2.0).count();
        if let Some(from) = cut.iter().copied().max_by_key(|x| level(*x)).filter(|x| level(*x) >= 5 && *x > (x0 + x1) / 2.0) {
            r.area[2] = from - 8.0;
        }
    }
    out.sort_by(|a, b| b.area[3].total_cmp(&a.area[3]));
    out
}

/// A block of rows without the running text of a page in two columns beside or under it.
fn without_text(b: [f64; 4], lines: &[Line], page: [f64; 4]) -> [f64; 4] {
    let [left, end, start, right] = page;
    let text = |l: &Line, (lo, hi): (f64, f64)| l.x0() > lo - 6.0 && l.x1() < hi + 6.0 && l.x1() - l.x0() > (hi - lo) * 0.8 && l.prose();
    let columns = [(left, end), (start, right)];
    if columns.iter().any(|c| lines.iter().filter(|l| text(l, *c)).count() < 5) {
        return b;
    }
    let mut b = b;
    let inside = |b: &[f64; 4]| {
        let mut v: Vec<&Line> = lines.iter().filter(|l| l.y > b[1] && l.y < b[3] && overlap((l.x0(), l.x1()), (b[0], b[2])) > 0.0).collect();
        v.sort_by(|p, q| p.y.total_cmp(&q.y));
        v
    };
    // Under it: from the bottom up, as far as most lines are text.
    let (mut texts, mut cut) = (0, None);
    for (n, l) in inside(&b).iter().enumerate() {
        if columns.iter().any(|c| text(l, *c)) {
            texts += 1;
            if texts >= 4 && texts * 5 >= (n + 1) * 3 {
                cut = Some(l.top);
            }
        }
    }
    b[1] = cut.unwrap_or(b[1]).min(b[3]);
    // Beside it.
    if b[0] < end - 30.0 && b[2] > start + 30.0 {
        for (k, c) in columns.iter().enumerate() {
            let beside: Vec<&Line> = inside(&b).into_iter().filter(|l| l.x0() > c.0 - 6.0 && l.x1() < c.1 + 6.0).collect();
            if beside.len() >= 3 && beside.iter().filter(|l| l.chunks(1.2).len() == 1 && l.x1() - l.x0() > (c.1 - c.0) * 0.8).count() * 5 >= beside.len() * 3 {
                if k == 0 { b[0] = start - 3.0 } else { b[2] = end + 3.0 }
                break;
            }
        }
    }
    b
}

/// A block of rows parted where the caption of another table stands in it, or beside it.
fn at_captions(b: [f64; 4], lines: &[Line], captions: &[(usize, String)]) -> Vec<[f64; 4]> {
    let rows = |b: &[f64; 4]| lines.iter().filter(|l| l.y > b[1] && l.y < b[3] && overlap((l.x0(), l.x1()), (b[0], b[2])) > 0.0).count();
    let caps: Vec<&Line> = captions.iter().map(|c| &lines[c.0]).collect();
    let mut out = vec![b];
    for c in &caps {
        let Some(k) = out.iter().position(|b| c.y > b[1] && c.y < b[3]) else { continue };
        let b = out[k];
        let within = overlap((c.x0(), c.x1()), (b[0], b[2])) > (c.x1() - c.x0()) * 0.6;
        let left = c.x1() < b[0] + 2.0 && b[0] - c.x1() < c.size * 14.0;
        if !within && !left {
            continue;
        }
        let mut end = c.bottom;
        for l in lines.iter().skip_while(|l| !std::ptr::eq(*l, *c)).skip(1) {
            if l.chunks(1.4).len() > 1 || end - l.top > l.size * 0.9 || l.y > c.y || (l.size - c.size).abs() > c.size * 0.25 || overlap((l.x0(), l.x1()), (c.x0(), c.x1())) <= 0.0 {
                break;
            }
            end = l.bottom;
        }
        let (above, below) = ([b[0], c.top, b[2], b[3]], [b[0], b[1], b[2], if left { c.top + c.size * 0.5 } else { end }]);
        if rows(&below) < 3 {
            continue;
        }
        out[k] = below;
        // (A heading of the page over the caption is no table.)
        if rows(&above) >= 3 {
            out.insert(k, above);
        }
    }
    // Two captions side by side over it.
    for c in &caps {
        let Some(first) = caps.iter().find(|o| (o.y - c.y).abs() < 2.0 && o.x1() < c.x0() - 2.0) else { continue };
        let Some(k) = out.iter().position(|b| c.y > b[3] - c.size && c.y < b[3] + c.size * 6.0 && c.x0() > b[0] + 40.0 && c.x0() < b[2] - 40.0) else { continue };
        let [x0, y0, x1, y1] = out[k];
        // A caption in the middle over its table: the table ends as far right of it as it begins
        // left of it, at the free strip nearest to there.
        let mut edge = c.x0() - 3.0;
        if first.x0() > x0 + 9.0 {
            let mut words: Vec<(f64, f64)> = lines.iter().filter(|l| l.y > y0 && l.y < y1).flat_map(|l| &l.words).map(|w| (w.x0, w.x1)).filter(|w| w.1 > first.x1() && w.0 < c.x0()).collect();
            words.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (end, mut to, mut free) = (first.x0() + first.x1() - x0, first.x1(), Vec::new());
            for w in words {
                if w.0 - to > c.size * 0.8 {
                    free.push((to + w.0) / 2.0);
                }
                to = to.max(w.1);
            }
            edge = free.into_iter().min_by(|a, b| (a - end).abs().total_cmp(&(b - end).abs())).unwrap_or(edge);
        }
        out[k] = [x0, y0, edge, y1];
        out.insert(k + 1, [edge, y0, x1, y1]);
    }
    out
}

/// Rows without a caption whose cells stand in the columns of the table right above them, after
/// a line such as "Number of ions on the basis of eight oxygens", are more of that table.
fn continued_below(out: &mut Vec<Region>, lines: &[Line]) {
    let cells_in = |b: &[f64; 4]| -> Vec<Vec<(f64, f64)>> {
        lines.iter().filter(|l| l.y > b[1] && l.y < b[3] && l.x0() > b[0] - 3.0 && l.x1() < b[2] + 3.0).map(|l| l.chunks(0.8).iter().skip(1).map(|c| (l.words[c.0].x0, l.words[c.1].x1)).collect()).collect()
    };
    for k in (0..out.len()).rev().filter(|k| *k < out.len()).collect::<Vec<_>>() {
        if out[k].caption.is_some() {
            continue;
        }
        let low = out[k].area;
        let between = |r: &Region| lines.iter().filter(|l| l.y < r.area[1] && l.y > low[3] && overlap((l.x0(), l.x1()), (low[0], low[2])) > 0.0).collect::<Vec<_>>();
        // (With a head of its own it is another table.)
        let first = lines.iter().filter(|l| l.y > low[1] && l.y < low[3] && l.x0() > low[0] - 3.0 && l.x1() < low[2] + 3.0).map(|l| l.chunks(0.8).iter().map(|c| numeric(&l.text_of(c.0..c.1 + 1))).collect::<Vec<_>>()).find(|c| c.len() > 2);
        if !first.is_some_and(|c| c.iter().filter(|n| **n).count() * 2 > c.len()) {
            continue;
        }
        let up = (0..out.len()).find(|j| {
            let a = out[*j].area;
            let gap = between(&out[*j]);
            let (over, rows) = (cells_in(&a), cells_in(&low));
            let cells: Vec<(f64, f64)> = rows.concat();
            *j != k && a[1] > low[3] - 2.0 && a[1] - low[3] < 60.0 && (a[0] - low[0]).abs() < 12.0
                && gap.len() <= 2 && gap.iter().all(|l| caption_label(&l.text()).is_none() && l.x1() - l.x0() < (a[2] - a[0]) * 0.85)
                && cells.len() * 2 >= rows.len() * 3
                && cells.iter().filter(|x| over.iter().flatten().filter(|o| overlap(**o, **x) > (x.1 - x.0) * 0.4).count() > 1).count() * 10 >= cells.len() * 9
        });
        if let Some(j) = up {
            let r = out.remove(k);
            let a = &mut out[if j > k { j - 1 } else { j }];
            a.area = [a.area[0].min(low[0]), low[1], a.area[2].max(low[2]), a.area[3]];
            a.rules.extend(r.rules);
        }
    }
}

/// Where a caption stands, seen from its table.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Above,
    Below,
    Left,
}

/// Rows of cells under `from`, between left and right: the box around them. A table already begun
/// has the glyphs `begun`. `caption`: more lines of the caption may come first.
fn grown(side: &Side, band: (f64, f64), from: f64, begun: &[&Glyph], caption: bool) -> Option<[f64; 4]> {
    let below: Vec<&Glyph> = side.glyphs.iter().filter(|g| g.bbox[3] < from + g.size * 0.3 && (g.bbox[0] + g.bbox[2]) / 2.0 > band.0 && (g.bbox[0] + g.bbox[2]) / 2.0 < band.1).collect();
    let mut starts: Vec<f64> = crate::text::lines_of(begun).into_iter().filter_map(Line::of).flat_map(|l| l.chunks(1.0).iter().map(|c| l.words[c.0].x0).collect::<Vec<_>>()).collect();
    let mut area = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let (mut rows, mut single, mut edge) = (0, 0, from);
    for l in crate::text::lines_of(&below).into_iter().filter_map(Line::of) {
        let chunks = l.chunks(1.0);
        let words = |c: &(usize, usize)| l.words[c.0..=c.1].iter().filter(|w| w.glyphs.iter().filter(|g| g.text.chars().all(char::is_alphabetic)).count() >= 2).count();
        let begins = rows > 0 || !begun.is_empty();
        let known = |x: f64| starts.iter().any(|s| (s - x).abs() < 3.0);
        let text = chunks.iter().any(|c| words(c) >= 7) && !(chunks.len() > 1 && starts.len() > 2 && chunks.iter().all(|c| known(l.words[c.0].x0)));
        let gap = edge - l.top;
        if begins && (text || gap > l.size * 3.2) || caption_label(&l.text()).is_some() || crate::figures::caption_label(&l.text()).is_some() {
            break;
        }
        if chunks.len() < 2 || text {
            single += 1;
            // A few lines of caption, or one or two heads between the rows.
            if single > if begins || !caption { 2 } else { 7 } {
                break;
            }
            edge = l.bottom;
            continue;
        }
        if !begins && gap > l.size * 6.0 {
            break;
        }
        single = 0;
        rows += 1;
        edge = l.bottom;
        starts.extend(chunks.iter().map(|c| l.words[c.0].x0));
        area = [area[0].min(l.x0()), area[1].min(l.bottom), area[2].max(l.x1()), area[3].max(l.top)];
    }
    (rows >= if begun.is_empty() { 3 } else { 1 }).then_some(area)
}

/// Only the head of a table: few lines, none with numbers in several columns.
fn head_only(glyphs: &[&Glyph]) -> bool {
    let lines: Vec<Line> = crate::text::lines_of(glyphs).into_iter().filter_map(Line::of).collect();
    let numbers = |l: &Line| l.chunks(0.8).iter().filter(|c| numeric(&l.text_of(c.0..c.1 + 1))).count();
    lines.len() <= 3 || lines.len() <= 9 && lines.iter().all(|l| numbers(l) < 2)
}

/// The lines across a table that belong to this caption, top to bottom, with its left and right.
fn ruled(side: &Side, cap: &Line, others: &[&Line], lines: &[Line]) -> Option<(Vec<f64>, f64, f64, Place)> {
    // Lines at one height, as wide as together.
    let mut levels: Vec<(f64, f64, f64, f64)> = Vec::new(); // y, left, right, drawn
    // (Not over the gap between two tables whose captions stand side by side.)
    let gaps: Vec<f64> = others.iter().filter(|o| (o.y - cap.y).abs() < cap.size * 4.0 && (o.x0() > cap.x1() + 2.0 || o.x1() < cap.x0() - 2.0)).map(|o| o.x0().max(cap.x0()) - 3.0).collect();
    for r in &side.across {
        let apart = |l: &(f64, f64, f64, f64)| gaps.iter().any(|g| l.2 < *g + 1.0 && r.1 > *g - 1.0 || r.2 < *g + 1.0 && l.1 > *g - 1.0);
        match levels.iter_mut().find(|l| (l.0 - r.0).abs() < 1.6 && r.1 - l.2 < 40.0 && l.1 - r.2 < 40.0 && !apart(l)) {
            Some(l) => *l = (l.0, l.1.min(r.1), l.2.max(r.2), l.3 + r.2 - r.1),
            None => levels.push((r.0, r.1, r.2, r.2 - r.1)),
        }
    }
    levels.retain(|l| l.2 - l.1 > 60.0);
    let c = (cap.x0(), cap.x1());
    let near = |l: &&(f64, f64, f64, f64)| overlap((l.1 - 6.0, l.2 + 6.0), c) > 0.0;
    let same = |a: &(f64, f64, f64, f64), b: &(f64, f64, f64, f64)| (a.1 - b.1).abs() < 9.0 && (a.2 - b.2).abs() < 9.0;
    // Another table's caption, or running text, between two lines ends the table.
    let parted = |from: f64, to: f64, x: (f64, f64)| {
        let within = |l: &&Line| l.y < from && l.y > to && overlap((l.x0(), l.x1()), x) > (l.x1() - l.x0()) * 0.6;
        others.iter().any(|l| l.y < from && l.y > to && overlap((l.x0(), l.x1()), x) > 5.0) || {
            // (Of the whole width, or of a column of the page.)
            let most = |part: f64| {
                let (mut row, mut most) = (0, 0);
                for l in lines.iter().filter(within) {
                    row = if l.prose() && l.x1() - l.x0() > (x.1 - x.0) * part { row + 1 } else { 0 };
                    most = most.max(row);
                }
                most
            };
            most(0.75) >= 3 || most(0.4) >= 6
        }
    };
    // Two captions side by side: each has its half of the lines.
    let beside = |l: &&&Line| (l.y - cap.y).abs() < 2.0;
    let (from, to) = (others.iter().filter(beside).any(|l| l.x0() < cap.x0()), others.iter().filter(beside).map(|l| l.x0()).filter(|x| *x > cap.x0()).fold(f64::MAX, f64::min));
    for l in &mut levels {
        if from && l.1 < cap.x0() - 9.0 && l.2 > cap.x0() {
            l.1 = cap.x0() - 2.0;
        }
        if l.1 < to && l.2 > to {
            l.2 = to - 6.0;
        }
    }
    for place in [Place::Above, Place::Below, Place::Left] {
        let up = place == Place::Below;
        let mut levels = levels.clone();
        levels.sort_by(|a, b| if up { a.0.total_cmp(&b.0) } else { b.0.total_cmp(&a.0) });
        let Some(first) = levels.iter().find(|l| match place {
            Place::Above => near(l) && l.0 < cap.y && cap.bottom - l.0 < cap.size * 14.0,
            Place::Below => near(l) && l.0 > cap.y && l.0 - cap.top < cap.size * 3.0,
            Place::Left => l.1 > cap.x1() - 2.0 && l.1 - cap.x1() < cap.size * 12.0 && l.0 < cap.top + cap.size * 1.5 && l.0 > cap.top - cap.size * 2.5,
        }) else { continue };
        let mut found = vec![*first];
        for l in levels.iter().filter(|l| if up { l.0 > first.0 + 2.0 } else { l.0 < first.0 - 2.0 }) {
            let last = found[found.len() - 1];
            if !same(first, l) {
                continue;
            }
            let (from, to) = if up { (l.0, last.0) } else { (last.0, l.0) };
            if parted(from, to, (first.1, first.2)) {
                break;
            }
            found.push(*l);
        }
        let mut ys: Vec<f64> = found.iter().map(|l| l.0).collect();
        ys.sort_by(|a, b| b.total_cmp(a));
        let (top, bottom) = (ys[0], ys[ys.len() - 1]);
        // (By its letters: the lines may have been cut between two of its columns.)
        let within: Vec<&Glyph> = side.glyphs.iter().filter(|g| g.bbox[3] < top + 1.0 && g.bbox[1] > bottom - 1.0 && g.bbox[0] > first.1 - 9.0 && g.bbox[2] < first.2 + 9.0).collect();
        let rows = crate::text::lines_of(&within).len();
        if ys.len() >= 2 && rows >= 2 {
            return Some((ys, first.1, first.2, place));
        }
    }
    None
}

/// "Mineral" over "phase" is a head, set neither at the left of the caption above nor in its
/// middle, and a little apart from it (`bottom`: where the caption ends so far).
fn aside(l: &Line, cap: &Line, bottom: f64) -> bool {
    bottom - l.bottom > l.size * 1.35 && l.x0() > cap.x0() + cap.size * 4.0 && (l.x0() + l.x1() - cap.x0() - cap.x1()).abs() > cap.size * 4.0
}

/// A table found by its columns, with the caption nearest to it, and its head up to there.
fn with_caption(side: &Side, b: [f64; 4], lines: &[Line], captions: &[(usize, String)], taken: &[Region], page: [f64; 4], faces: &mut Faces) -> Region {
    let used = |label: &str| taken.iter().any(|r| r.caption.as_ref().is_some_and(|c| c.label == *label));
    let height = b[3] - b[1];
    let size = middle(lines.iter().filter(|l| l.y < b[3] && l.y > b[1]).map(|l| l.size).collect()).unwrap_or(8.0);
    let best = captions
        .iter()
        .filter(|(i, label)| {
            let l = &lines[*i];
            // Beside the table, at its top.
            let left = l.x1() < b[0] + 2.0 && b[0] - l.x1() < size * 14.0 && l.top < b[3] + size * 4.0 && l.top > b[3] - size * 3.0;
            !used(label) && (left || overlap((l.x0(), l.x1()), (b[0] - 20.0, b[2] + 20.0)) > 0.0 && (l.y > b[3] - size && l.y - b[3] < size * 22.0 || l.y < b[1] && b[1] - l.y < size * 4.0))
        })
        .min_by(|p, q| {
            let far = |i: usize| if lines[i].y > b[3] - size { lines[i].y - b[3] } else { b[1] - lines[i].y + height };
            far(p.0).total_cmp(&far(q.0))
        });
    let mut area = b;
    let mut caption = None;
    if let Some((i, label)) = best {
        let cap = &lines[*i];
        let mut runs = Vec::new();
        let mut at = [cap.x0(), cap.bottom, cap.x1(), cap.top];
        for l in lines.iter().skip(*i) {
            // The caption ends where there are columns, a gap or the table itself.
            let next = !std::ptr::eq(l, cap);
            // (A line of the column before it, read between its own.)
            if next && l.x1() < cap.x0() - 2.0 && l.prose() && l.y < cap.y {
                continue;
            }
            let part = l.chunks(1.4).len() > 1 || at[1] - l.top > l.size * 0.9 || l.y > cap.y + 1.0 || (l.size - cap.size).abs() > cap.size * 0.25 && !(runs.len() == 1) || cap.y > b[3] && l.y < b[3] && l.x1() > b[0] + 2.0;
            if next && (part || aside(l, cap, at[1])) {
                break;
            }
            join(&mut runs, runs_of(&l.words, l, faces));
            at = [at[0].min(l.x0()), at[1].min(l.bottom), at[2].max(l.x1()), at[3].max(l.top)];
        }
        let own = own_column(page, &b);
        if at[1] <= b[3] && at[1] > (b[1] + b[3]) / 2.0 && at[2] > b[0] {
            // (The caption was taken for a row.)
            area[3] = at[1];
        } else if at[1] > b[3] {
            // The head stands between the caption and the rows found.
            let head: Vec<&Glyph> = side.glyphs.iter().filter(|g| g.bbox[3] < at[1] + size * 0.3 && g.bbox[1] > b[3] - size * 0.3).filter(|g| g.bbox[0] > (b[0] - size * 6.0).max(own.0) && g.bbox[2] < (b[2] + size * 6.0).min(own.1)).collect();
            area[3] = at[1];
            area[0] = head.iter().map(|g| g.bbox[0]).fold(area[0], f64::min);
            area[2] = head.iter().map(|g| g.bbox[2]).fold(area[2], f64::max);
        }
        caption = Some(Caption { label: label.clone(), runs });
    }
    let rules = side.across.iter().filter(|r| r.0 < area[3] + size && r.0 > area[1] - size && r.2 - r.1 > (area[2] - area[0]) * 0.85 && r.2 - r.1 < (area[2] - area[0]) * 1.4).map(|r| r.0).collect();
    Region { area, caption, rules }
}

/// A piece of a line and the columns it stands in.
struct Piece<'g> {
    words: Vec<Word<'g>>,
    col: usize,
    span: usize,
}

impl Piece<'_> {
    fn x(&self) -> (f64, f64) {
        (self.words[0].x0, self.words[self.words.len() - 1].x1)
    }
    fn text(&self) -> String {
        self.words.iter().map(|w| w.glyphs.iter().map(|g| g.text.as_str()).collect::<String>()).collect::<Vec<_>>().join(" ")
    }
    fn number(&self) -> bool {
        numeric(&self.text())
    }
}

/// "12.3", "<0.01", "12.3 ± 0.4", "1.2(3)", "n.d.", "–": what stands in the body of a table of data.
fn numeric(t: &str) -> bool {
    let t = t.trim();
    if matches!(t.to_lowercase().trim_matches('.'), "-" | "–" | "—" | "−" | "…" | "n.d" | "nd" | "b.d" | "bd" | "bdl" | "b.d.l" | "n.a" | "na") {
        return true;
    }
    let digits = t.chars().filter(char::is_ascii_digit).count();
    let letters = t.chars().filter(|c| c.is_alphabetic()).count();
    digits > 0 && letters <= 1 && t.starts_with(|c: char| c.is_ascii_digit() || "-−–+±<>~≤≥(.≈∼".contains(c))
}

/// Parts numbers set a single space apart ("13 10.43 21") where that space runs straight down the
/// table: they are columns. Not the space of "1 099", "25 600.5" or "24.2± 4.57".
fn part_tight(lines: &[Line], cut: &mut [Vec<(usize, usize)>]) {
    let value = |t: &str| numeric(t) && t.contains(|c: char| c.is_ascii_digit()) && !t.starts_with(['±', '(']) && !t.ends_with(['±', '×', '–', '-', '/', ',']);
    // ("12.5", and "12,5" but not "12,500")
    let point = |t: &str| t.contains('.') || t.split_once(',').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && b.len() != 3 && b.chars().all(|c| c.is_ascii_digit()));
    let thousands = |a: &str, b: &str| {
        let (whole, digits) = (b.split(['.', ',']).next().unwrap_or(b), a.trim_start_matches(|c: char| !c.is_ascii_digit()));
        whole.len() == 3 && whole.chars().all(|c| c.is_ascii_digit()) && digits.len() <= 3 && !point(a)
    };
    // Every such space: its line, the word after it, from where to where, and whether it can part two
    // columns (nothing known where a name, "120 NNO", stands among the numbers of the second one).
    let mut gaps: Vec<(usize, usize, f64, f64, Option<bool>)> = Vec::new();
    let mut numbers: Vec<(f64, f64)> = Vec::new();
    for (k, l) in lines.iter().enumerate() {
        let t: Vec<String> = l.words.iter().map(|w| w.glyphs.iter().map(|g| g.text.as_str()).collect()).collect();
        numbers.extend(t.iter().zip(&l.words).filter(|(t, _)| value(t)).map(|(_, w)| (w.x0, w.x1)));
        for i in (1..t.len()).filter(|i| value(&t[i - 1]) && l.words[*i].x0 - l.words[i - 1].x1 < l.size * 1.2) {
            // (In a cell of numbers only, or with a name at its end.)
            let cell = cut[k].iter().find(|(a, b)| (*a..=*b).contains(&i)).copied().unwrap_or((i, i));
            let parts = match value(&t[i]) {
                true if t[cell.0..cell.1].iter().all(|t| value(t)) => Some(!thousands(&t[i - 1], &t[i]) && (point(&t[i - 1]) || point(&t[i]))),
                false if cell.1 == i && t[i].starts_with(|c: char| c.is_uppercase()) && t[cell.0..i].iter().all(|t| value(t)) => None,
                _ => continue,
            };
            gaps.push((k, i, l.words[i - 1].x1, l.words[i].x0, parts));
        }
    }
    let runs_down = |g: &(usize, usize, f64, f64, Option<bool>)| {
        // (Numbers set left leave the gap wider after the short ones: near the next word as well.)
        [0.5, 0.85].iter().any(|f| {
            let x = g.2 + (g.3 - g.2) * f;
            let with: Vec<bool> = gaps.iter().filter(|o| o.2 < x && x < o.3).filter_map(|o| o.4).collect();
            let across = numbers.iter().filter(|n| n.0 < x && x < n.1).count();
            with.len() >= 4 && across * 10 <= with.len() && with.iter().filter(|o| **o).count() * 2 > with.len()
        })
    };
    for g in gaps.iter().filter(|g| runs_down(g)) {
        if let Some(i) = cut[g.0].iter().position(|(a, b)| *a < g.1 && g.1 <= *b) {
            let (a, b) = cut[g.0][i];
            cut[g.0].splice(i..=i, [(a, g.1 - 1), (g.1, b)]);
        }
    }
}

/// The left and right of each column: where the pieces of most lines stand, parted by gaps that
/// hardly any line crosses, and by the lines drawn down the table.
fn columns(lines: &[Vec<(f64, f64)>], down: &[f64]) -> Vec<(f64, f64)> {
    let many: Vec<&Vec<(f64, f64)>> = lines.iter().filter(|l| l.len() > 1).collect();
    if many.is_empty() {
        return vec![];
    }
    // The fullest rows tell: heads over several columns and values set between two do not.
    let mut counts: Vec<usize> = many.iter().map(|l| l.len()).collect();
    counts.sort_unstable();
    let usual = counts[(counts.len() * 9 / 10).min(counts.len() - 1)];
    let full: Vec<_> = many.iter().filter(|l| l.len() * 10 >= usual * 7).collect();
    // The odd cell that runs into the next crosses a gap.
    let few = if full.len() < 4 { 0 } else { (full.len() as f64 * 0.12).ceil() as usize };
    let mut edges: Vec<f64> = full.iter().flat_map(|l| l.iter().flat_map(|c| [c.0, c.1])).chain(down.iter().copied()).collect();
    edges.sort_by(f64::total_cmp);
    edges.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for w in edges.windows(2) {
        let x = (w[0] + w[1]) / 2.0;
        if full.iter().filter(|l| l.iter().any(|c| c.0 < x && x < c.1)).count() <= few {
            continue;
        }
        match out.last_mut() {
            Some(o) if (o.1 - w[0]).abs() < 0.01 && !down.iter().any(|d| (d - w[0]).abs() < 0.01) => o.1 = w[1],
            _ => out.push((w[0], w[1])),
        }
    }
    // A column with few cells: pieces that stand in none of the others. (Over the first full row
    // they are heads set over the middle of several columns.)
    let begin = many.iter().position(|l| l.len() * 10 >= usual * 7).unwrap_or(0);
    let mut rare: Vec<(f64, f64)> = many[begin..].iter().flat_map(|l| l.iter().copied()).filter(|c| !out.iter().any(|o| overlap(*o, *c) > 0.0)).collect();
    // Names on two lines beside their row stand on lines of their own.
    let alone: Vec<(f64, f64)> = lines.iter().filter(|l| l.len() == 1).map(|l| l[0]).filter(|c| !out.iter().any(|o| overlap(*o, *c) > 0.0)).collect();
    if alone.len() > 2 {
        rare.extend(alone);
    }
    rare.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spare: Vec<(f64, f64)> = Vec::new();
    for c in rare {
        match spare.last_mut() {
            Some(o) if c.0 < o.1 => o.1 = o.1.max(c.1),
            _ => spare.push(c),
        }
    }
    // A value for two columns, set at the middle between them, is no column.
    spare.retain(|s| {
        let Some(k) = (1..out.len()).find(|k| out[k - 1].1 <= s.0 && s.1 <= out[*k].0) else { return true };
        let (a, b) = (out[k - 1], out[k]);
        let off = (s.0 + s.1) / 2.0 - (a.0 + a.1 + b.0 + b.1) / 4.0;
        let with: Vec<_> = many[begin..].iter().filter(|l| l.iter().any(|c| overlap(*c, *s) > 0.0)).collect();
        off.abs() > (b.0 - a.1) * 0.2 || with.len() * 4 > lines.len() || with.iter().any(|l| l.iter().any(|c| overlap(*c, a) > (a.1 - a.0) * 0.3 || overlap(*c, b) > (b.1 - b.0) * 0.3))
    });
    out.extend(spare);
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// The table of a region; two when a ruled line parts it into two with columns and heads of their
/// own, printed one under the other to save width.
fn stacked(side: &Side, region: &Region, faces: &mut Faces) -> Vec<Table> {
    let Some(whole) = read(side, region, faces) else { return vec![] };
    let heads = |t: &Table| {
        let value = |c: &&Cell| c.col > 0 && numeric(&c.text());
        let (head, body) = t.rows.split_at(t.header.min(t.rows.len()));
        let Some(first) = body.iter().find(|r| r.iter().any(|c| c.col > 0)) else { return false };
        !head.is_empty() && head.iter().flatten().filter(|c| c.col > 0 && !value(c)).count() > 1 && !head.iter().flatten().any(|c| value(&c) && c.text().len() > 2) && first.iter().filter(value).count() * 2 > first.iter().filter(|c| c.col > 0).count()
    };
    if whole.columns > 5 && whole.rows.len() > 5 {
        let mut ys = region.rules.clone();
        ys.sort_by(|a, b| b.total_cmp(a));
        for y in ys.iter().skip(1).filter(|y| **y > region.area[1] + 20.0) {
            let part = |low: f64, high: f64| Region { area: [region.area[0], low, region.area[2], high], caption: region.caption.clone(), rules: region.rules.iter().copied().filter(|r| *r > low - 1.0 && *r < high + 1.0).collect() };
            let (Some(mut a), Some(b)) = (read(side, &part(*y, region.area[3]), faces), read(side, &part(region.area[1], *y), faces)) else { continue };
            if heads(&a) && heads(&b) && a.columns != b.columns && a.columns.max(b.columns) != whole.columns {
                a.notes.clear();
                let mut all = vec![a];
                all.extend(stacked(side, &part(region.area[1], *y), faces));
                return all;
            }
        }
    }
    vec![whole]
}

/// Reads the cells of a region.
fn read(side: &Side, region: &Region, faces: &mut Faces) -> Option<Table> {
    let [x0, y0, x1, y1] = region.area;
    let inside: Vec<&Glyph> = side
        .glyphs
        .iter()
        .filter(|g| {
            let c = ((g.bbox[0] + g.bbox[2]) / 2.0, (g.bbox[1] + g.bbox[3]) / 2.0);
            c.0 > x0 - 6.0 && c.0 < x1 + 6.0 && c.1 > y0 - 0.5 && c.1 < y1 + 0.5
        })
        .collect();
    let mut lines: Vec<Line> = crate::text::lines_of(&inside).into_iter().filter_map(Line::of).collect();
    let mut notes: Vec<Vec<Run>> = Vec::new();
    // Notes set above the last ruled line.
    while lines.len() > 2 && lines[lines.len() - 1].prose() {
        let Some(l) = lines.pop() else { break };
        notes.insert(0, runs_of(&l.words, &l, faces));
    }
    let size = middle(lines.iter().map(|l| l.size).collect())?;
    let word = |w: &Word| w.glyphs.iter().map(|g| g.text.as_str()).collect::<String>();
    let gap = |a: &Word, b: &Word| if numeric(&word(a)) && numeric(&word(b)) { 0.42 } else { crate::accessibility::cell_gap(a.glyphs.last(), b.glyphs.first()) };
    let pieces = |l: &Line| -> Vec<(usize, usize)> {
        let mut out = vec![(0, 0)];
        for i in 1..l.words.len() {
            if l.words[i].x0 - l.words[i - 1].x1 > l.size * gap(&l.words[i - 1], &l.words[i]) {
                out.push((i, i));
            } else if let Some(o) = out.last_mut() {
                o.1 = i;
            }
        }
        out
    };
    let mut cut: Vec<Vec<(usize, usize)>> = lines.iter().map(pieces).collect();
    let down: Vec<f64> = side.down.iter().filter(|d| d.0 > x0 + 4.0 && d.0 < x1 - 4.0 && overlap((d.1, d.2), (y0, y1)) > (y1 - y0) * 0.5).map(|d| d.0).collect();
    // (Where lines are drawn between the columns, they tell.)
    if down.is_empty() {
        part_tight(&lines, &mut cut);
    }
    let spans: Vec<Vec<(f64, f64)>> = lines.iter().zip(&cut).map(|(l, c)| c.iter().map(|(a, b)| (l.words[*a].x0, l.words[*b].x1)).collect()).collect();
    let mut cols = columns(&spans, &down);
    if cols.len() < 2 || lines.len() < 2 {
        return None;
    }
    // Pieces in their columns.
    let mut rows: Vec<Vec<Piece>> = Vec::new();
    for (l, cut) in lines.iter().zip(&cut) {
        let mut row: Vec<Piece> = Vec::new();
        let mut parts: Vec<(usize, usize)> = Vec::new();
        for &(a, b) in cut {
            // A head set tight, a word to each column: "(0001) {1013} {1012} {1011} {1010}".
            let over = |i: usize| {
                let mid = l.words[i].x0 + l.words[i].x1;
                (0..cols.len()).min_by(|p, q| (cols[*p].0 + cols[*p].1 - mid).abs().total_cmp(&(cols[*q].0 + cols[*q].1 - mid).abs()))
            };
            let figures = l.words[a..=b].iter().filter(|w| word(w).contains(|c: char| c.is_ascii_digit())).count();
            let each = b - a >= 4 && figures * 2 > b - a && (a + 1..=b).all(|i| over(i - 1) < over(i));
            // "Internal External Stability", each over the middle of its own column.
            let each = each || b - a >= 2 && (a + 1..=b).all(|i| over(i) == over(i - 1).map(|c| c + 1)) && (a..=b).all(|i| {
                over(i).is_some_and(|c| (cols[c].0 + cols[c].1 - l.words[i].x0 - l.words[i].x1).abs() < l.size * 2.4) && !word(&l.words[i]).starts_with(char::is_lowercase)
            });
            // Two cells closer than usual: parted between their columns, where both are numbers
            // or the gap is the widest by far.
            let mut from = a;
            for i in a + 1..=b {
                let (p, q) = (&l.words[i - 1], &l.words[i]);
                let between = cols.windows(2).any(|c| p.x1 < c[1].0 + 1.0 && q.x0 > c[0].1 - 1.0 && overlap((p.x0, p.x1), c[0]) > 0.0 && overlap((q.x0, q.x1), c[1]) > 0.0);
                let usual = middle((a + 1..=b).filter(|k| *k != i).map(|k| l.words[k].x0 - l.words[k - 1].x1).collect()).unwrap_or(l.size * 0.25);
                if each || between && (numeric(&word(p)) && numeric(&word(q)) || q.x0 - p.x1 > usual * 1.6 || down.iter().any(|d| p.x1 <= d + 1.0 && *d <= q.x0 + 1.0)) {
                    parts.push((from, i - 1));
                    from = i;
                }
            }
            parts.push((from, b));
        }
        for (a, b) in parts {
            let x = (l.words[a].x0, l.words[b].x1);
            let hit: Vec<usize> = (0..cols.len()).filter(|c| overlap(cols[*c], x) > (cols[*c].1 - cols[*c].0).min(x.1 - x.0) * 0.25).collect();
            let near = |c: &usize| {
                let (l, r) = cols[*c];
                if x.1 < l { l - x.1 } else { x.0 - r }
            };
            let (col, span) = match (hit.first(), hit.last()) {
                (Some(f), Some(t)) => (*f, t - f + 1),
                // Over the middle of two columns.
                _ if (1..cols.len()).any(|c| cols[c - 1].1 <= x.0 && x.1 <= cols[c].0) => {
                    let c = (1..cols.len()).find(|c| cols[c - 1].1 <= x.0 && x.1 <= cols[*c].0)?;
                    let (l, r) = (near(&(c - 1)), near(&c));
                    if l.max(r) < l.min(r) * 2.5 + size * 0.5 { (c - 1, 2) } else if l < r { (c - 1, 1) } else { (c, 1) }
                }
                _ => ((0..cols.len()).min_by(|p, q| near(p).total_cmp(&near(q)))?, 1),
            };
            match row.last_mut() {
                Some(p) if p.col + p.span > col => {
                    p.span = p.span.max(col + span - p.col);
                    p.words.extend(l.words[a..=b].iter().cloned());
                }
                _ => row.push(Piece { words: l.words[a..=b].to_vec(), col, span }),
            }
        }
        rows.push(row);
    }
    // The head ends at the first ruled line under the top one, or where the numbers begin.
    let data = |r: &[Piece]| {
        let body: Vec<&Piece> = r.iter().filter(|p| p.col > 0).collect();
        !body.is_empty() && body.iter().filter(|p| p.number()).count() * 2 > body.len()
    };
    let first = rows.iter().position(|r| data(r));
    // (What crosses the letters is the edge of a shading.)
    let crosses = |y: f64| lines.iter().any(|l| y > l.y + 0.3 && y < l.top - l.size * 0.3);
    let mut drawn: Vec<f64> = side.across.iter().filter(|r| r.2 - r.1 > (x1 - x0) * 0.6 && overlap((r.1, r.2), (x0, x1)) > (x1 - x0) * 0.6 && !crosses(r.0)).map(|r| r.0).collect();
    drawn.sort_by(|a, b| b.total_cmp(a));
    drawn.dedup_by(|a, b| (*a - *b).abs() < 2.0);
    let ruled = region.rules.iter().filter(|y| !crosses(**y)).filter(|y| **y < lines[0].y && **y > lines[lines.len() - 1].y).map(|y| lines.iter().filter(|l| l.y > *y).count()).filter(|n| *n > 0);
    // Under a line with something over most columns, if there is one: "Seismic" alone is no whole head.
    let under: Vec<usize> = ruled.collect();
    let ruled = under.iter().find(|n| **n <= first.unwrap_or(8).min(8) && rows[..**n].iter().any(|r| r.len() * 2 > cols.len() || r.iter().map(|p| p.span).sum::<usize>() * 2 > cols.len())).or(under.first()).copied();
    let head = match (ruled, first) {
        // (The line under it and the first row of numbers agree.)
        (Some(n), Some(f)) if n == f && n <= 8 && n < lines.len() => n,
        (Some(n), _) if n <= 8 && n * 2 <= lines.len() + 1 => n,
        (_, Some(n)) if n <= 8 && n * 2 <= lines.len() + 1 => n,
        (_, None) => 1,
        _ => 0,
    };
    // A line drawn under a head tells the columns it stands over.
    for k in 0..head.min(rows.len() - 1) {
        let mut over: Vec<Piece> = std::mem::take(&mut rows[k]);
        let places: Vec<(f64, f64)> = over.iter().map(Piece::x).collect();
        for p in &mut over {
            let x = p.x();
            let below = |r: &&Rule| r.0 < lines[k].y && r.0 > lines[k + 1].y - 1.0 && r.1 < x.0 + 3.0 && r.2 > x.1 - 3.0 && r.2 - r.1 < (x1 - x0) * 0.9
                // (One under several heads groups none of them.)
                && places.iter().filter(|q| overlap(**q, (r.1, r.2)) > 0.0).count() == 1;
            if let Some(r) = side.across.iter().find(below) {
                let on: Vec<usize> = (0..cols.len()).filter(|c| overlap(cols[*c], (r.1, r.2)) > (cols[*c].1 - cols[*c].0) * 0.5).collect();
                if let (Some(a), Some(b)) = (on.first(), on.last()) {
                    if *a <= p.col && b + 1 >= p.col + p.span {
                        (p.col, p.span) = (*a, b - a + 1);
                    }
                }
            }
        }
        for p in over {
            match rows[k].last_mut() {
                Some(l) if l.col + l.span > p.col => {
                    l.span = l.span.max(p.col + p.span - l.col);
                    l.words.extend(p.words);
                }
                _ => rows[k].push(p),
            }
        }
    }
    // A head set over the middle of a wide column whose entries mostly end before it: one column.
    let mut c = 1;
    while c < cols.len() && head > 0 && region.caption.is_some() {
        let on = |r: &[Piece], c: usize| r.iter().any(|p| p.col <= c && c < p.col + p.span);
        let (top, body) = rows.split_at(head);
        let alone = !body.iter().flatten().any(|p| p.col == c) && top.iter().any(|r| r.iter().any(|p| p.col == c && p.span == 1));
        let nameless = |n: usize| body.iter().any(|r| on(r, n)) && !top.iter().any(|r| r.iter().any(|p| p.col <= n && n < p.col + p.span && !(p.col <= c && c < p.col + p.span)));
        let Some(to) = [Some(c - 1), (c + 1 < cols.len()).then_some(c + 1)].into_iter().flatten().find(|n| alone && nameless(*n)) else {
            c += 1;
            continue;
        };
        let k = c.min(to);
        cols[k] = (cols[k].0, cols[k + 1].1);
        cols.remove(k + 1);
        for p in rows.iter_mut().flatten() {
            if p.col > k {
                p.col -= 1;
            } else if p.col + p.span > k + 1 {
                p.span -= 1;
            }
        }
    }
    // Numbers in fewer than a third of the cells: a table of words, whose cells may have several lines.
    let cells = || rows.iter().skip(head).flatten().filter(|p| p.col > 0);
    let words = cells().filter(|p| p.number()).count() * 3 < cells().count();
    let step: Vec<f64> = lines.windows(2).map(|w| w[0].y - w[1].y).collect();
    let least = step.iter().skip(head).copied().fold(f64::MAX, f64::min);
    let spaced = step.iter().skip(head).filter(|s| **s > least * 1.25).count();
    let parted = |k: usize| drawn.iter().any(|y| *y < lines[k - 1].y && *y > lines[k].y);
    // A line under every row: what stands between two of them is one row.
    let between = (head + 1..lines.len()).filter(|k| parted(*k)).count();
    // … unless every line there begins with an entry of its own.
    let entries = |k: usize| {
        let begins = |i: usize| parted(i) || step[i - 1] >= least * 1.15;
        let from = (head + 1..=k).rev().find(|i| begins(*i)).unwrap_or(head);
        let band = &rows[from..(k + 1..rows.len()).find(|i| begins(*i)).unwrap_or(rows.len())];
        band.len() > 2 && band.iter().all(|r| r.len() > 1 && r[0].col == 0 && !r[0].text().starts_with(|c: char| c.is_lowercase() || c == '('))
    };
    let grid = between >= 5 && between * 5 >= (lines.len() - head) * 2;
    // Lists set line by line: two columns with an entry on every line of nearly all groups.
    // (Of cells whose text is wrapped, some are always longer than others.)
    let listed = {
        let (mut groups, mut level, mut k) = (0, 0, head);
        while k < rows.len() {
            let n = 1 + (k + 1..rows.len()).take_while(|i| step[i - 1] < least * 1.15 && !rows[*i].first().is_some_and(|p| p.col == 0)).count();
            if n >= 3 {
                groups += 1;
                let on_all = (1..cols.len()).filter(|c| rows[k..k + n].iter().filter(|r| r.iter().any(|p| p.col == *c)).count() * 8 >= n * 7).count();
                level += usize::from(on_all >= 2);
            }
            k += n;
        }
        groups >= 2 && level * 3 >= groups * 2
    };
    let words = words && !listed;
    // Text goes on below only when its next word had no room: "n.o." over "n.o." are two entries.
    let room: Vec<f64> = (0..cols.len()).map(|c| rows.iter().flatten().filter(|p| p.col == c && p.span == 1).map(|p| p.x().1 - p.x().0).fold(0.0, f64::max)).collect();
    let had_room = |k: usize| {
        let pairs: Vec<bool> = rows[k].iter().filter(|p| p.span == 1).filter_map(|p| {
            let above = rows[k - 1].iter().find(|q| q.col == p.col && q.span == 1)?;
            let next = p.words.first()?;
            Some(above.x().1 - above.x().0 + size * 0.3 + next.x1 - next.x0 < room[p.col])
        }).collect();
        // (With something in every column of both lines, one is enough.)
        let full = |r: &[Piece]| r.len() == cols.len();
        full(&rows[k]) && full(&rows[k - 1]) && pairs.contains(&true) || pairs.len() > 1 && pairs.iter().filter(|f| **f).count() * 2 >= pairs.len() && rows[k].first().is_some_and(|p| p.col == 0)
    };
    let mut out: Vec<Vec<Cell>> = Vec::new();
    let mut header = 0;
    // For each printed row, the columns that hold text.
    for k in 0..rows.len() {
        let on = k > 0 && !parted(k) && {
            let (above, row) = (&rows[k - 1], &rows[k]);
            if grid && k > head {
                row.iter().filter(|p| p.number()).count() < 2 && !entries(k)
            } else if k < head {
                // Under a head over several columns begin the heads of each.
                // "Region", "Mineral", "Setting", each with its values, are rows of their own.
                let full = |r: &[Piece]| r[0].col == 0 && r.len() * 5 >= cols.len() * 4;
                // A line over several of them parts the two (one over a single column is a fraction's).
                let several = |r: &Rule| cols.iter().filter(|c| overlap(**c, (r.1, r.2)) > (c.1 - c.0) * 0.5).count() > 1;
                let line = side.across.iter().any(|r| r.0 < lines[k - 1].y && r.0 > lines[k].y && !crosses(r.0) && several(r) && row.iter().any(|p| overlap(p.x(), (r.1, r.2)) > 0.0));
                // "T °C", "750", "715" is a row of its own.
                let values = row[0].col == 0 && row.len() > 2 && row.iter().skip(1).filter(|p| p.number()).count() * 2 > row.len();
                !line && !values && above.iter().all(|p| p.span == 1) && row.iter().all(|p| p.span == 1) && !(full(above) && full(row) && cols.len() > 2)
            } else if k == head {
                false
            } else {
                let near = step[k - 1] < size * 1.6;
                let first = row.first().is_some_and(|p| p.col == 0);
                let filled = |c: usize| out.last().is_some_and(|r: &Vec<Cell>| r.iter().any(|q| q.col <= c && c < q.col + q.span));
                let small = row[0].text().starts_with(|c: char| c.is_lowercase() || c == '(') || above[0].text().ends_with(['-', ',', '/']);
                // ("B. X-ray diffraction data" under a number is a heading.)
                let heads = row.len() == 1 && row[0].words.len() > 2 && above.iter().any(|p| p.col == row[0].col && p.number()) && !row[0].text().starts_with(|c: char| c.is_lowercase() || c == '(');
                // ("A. Fixed costs" under "Operating costs" is a row, "B. Jones" under "A. Smith," is not.)
                let item = |t: &str| {
                    let mut c = t.trim_start_matches('(').chars();
                    c.next().is_some_and(char::is_alphanumeric) && c.next().is_some_and(|c| c == '.' || c == ')') && c.next() == Some(' ') && c.next().is_some_and(char::is_alphabetic)
                };
                let heads = heads || row.len() == 1 && item(&row[0].text()) && above.iter().any(|p| p.col == row[0].col && !p.text().ends_with([',', '&', '-', ';']) && !p.text().ends_with(" and"));
                let wraps = !listed && !heads && !first && row.len() < cols.len() && row.iter().all(|p| !p.number() && filled(p.col));
                let name = first && row.len() == 1 && row[0].span == 1 && above.len() > 1 && small && above[0].col == 0;
                // A name on two lines, with the row's values at the middle of them.
                let named = |r: &[Piece]| r.len() == 1 && r[0].col == 0 && r[0].span == 1 && (!r[0].number() || r[0].text().starts_with('('));
                let beside = step[k - 1] < size * 0.9 && (named(row) || named(above) && !row.iter().any(|p| filled(p.col)));
                beside || near && (wraps || name || words && spaced >= 2 && step[k - 1] < least * 1.15 && !entries(k) && !had_room(k) && !(first && above.len() == 1 && row.len() > 1))
            }
        };
        if !on {
            out.push(Vec::new());
            header += usize::from(k < head);
        }
        let row = out.last_mut()?;
        for p in &rows[k] {
            let runs = runs_of(&p.words, &lines[k], faces);
            match row.iter_mut().find(|c| c.col < p.col + p.span && p.col < c.col + c.span) {
                Some(c) => join(&mut c.runs, runs),
                None => row.push(Cell { col: p.col, span: p.span, runs, align: Align::Left }),
            }
        }
        row.sort_by_key(|c| c.col);
    }
    // Set to the edge that varies least.
    let aligned: Vec<Align> = (0..cols.len())
        .map(|c| {
            let xs: Vec<(f64, f64)> = rows.iter().skip(head).flatten().filter(|p| p.col == c && p.span == 1).map(Piece::x).collect();
            let spread = |f: &dyn Fn(&(f64, f64)) -> f64| {
                let v: Vec<f64> = xs.iter().map(f).collect();
                let m = middle(v.clone()).unwrap_or(0.0);
                v.iter().map(|x| (x - m).abs()).sum::<f64>()
            };
            let (l, m, r) = (spread(&|x| x.0), spread(&|x| (x.0 + x.1) / 2.0), spread(&|x| x.1));
            if l <= m + 0.5 && l <= r + 0.5 { Align::Left } else if r < m { Align::Right } else { Align::Center }
        })
        .collect();
    for (k, row) in out.iter_mut().enumerate() {
        for c in row {
            c.align = if c.span > 1 && k < header { Align::Center } else { aligned[c.col] };
        }
    }
    let edge = |i: usize| (cols[i - 1].1 + cols[i].0) / 2.0;
    let widths = (0..cols.len()).map(|i| (if i + 1 < cols.len() { edge(i + 1) } else { x1.max(cols[i].1) }) - (if i > 0 { edge(i) } else { x0.min(cols[0].0) })).collect();
    let at: HashMap<*const Glyph, usize> = side.glyphs.iter().enumerate().map(|(i, g)| (std::ptr::from_ref(g), i)).collect();
    let members = lines.iter().flat_map(|l| &l.words).flat_map(|w| &w.glyphs).filter_map(|g| at.get(&std::ptr::from_ref(*g)).copied()).collect();
    notes.extend(notes_under(side, region, size, faces));
    let (label, caption) = region.caption.as_ref().map_or_else(Default::default, |c| (c.label.clone(), c.runs.clone()));
    Some(Table { commas: false, page: 0, label, caption, notes, columns: cols.len(), widths, left: x0.min(cols[0].0), area: region.area, rows: out, header, members })
}

/// The notes in small type under a table.
fn notes_under(side: &Side, region: &Region, size: f64, faces: &mut Faces) -> Vec<Vec<Run>> {
    let [x0, y0, x1, _] = region.area;
    let body = middle(side.glyphs.iter().map(|g| g.size).collect()).unwrap_or(size);
    let below: Vec<&Glyph> = side.glyphs.iter().filter(|g| g.bbox[3] < y0 + 1.0 && g.bbox[1] > y0 - size * 18.0 && g.bbox[0] > x0 - 8.0 && g.bbox[2] < x1 + 8.0).collect();
    let mut out: Vec<Vec<Run>> = Vec::new();
    let mut edge = y0;
    let mut ended = false;
    for l in crate::text::lines_of(&below).into_iter().filter_map(Line::of) {
        let text = l.text();
        let lower = text.to_lowercase();
        let marked = ["note", "abbrev", "source", "data from", "n.d", "bdl", "b.d", "*", "†", "‡", "§"].iter().any(|m| lower.starts_with(m)) || l.words[0].glyphs[0].size < l.size * 0.85;
        let small = l.size < body * 0.95 && l.size < size * 1.1;
        if edge - l.top > l.size * if out.is_empty() { 1.6 } else { 0.9 } || caption_label(&text).is_some() || crate::figures::caption_label(&text).is_some() || !(marked || small || !out.is_empty() && l.size < size * 1.05) || out.len() > 14 {
            break;
        }
        edge = l.bottom;
        let runs = runs_of(&l.words, &l, faces);
        match out.last_mut() {
            Some(last) if !marked && !ended => join(last, runs),
            _ => out.push(runs),
        }
        // A line that stops short with a full stop ends its note.
        ended = l.x1() < x1 - (x1 - x0) * 0.2 && text.ends_with('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    /// A page with a captioned table, heads over two columns, ruled lines, a note and text under it.
    fn paper(sideways: bool) -> Document {
        let mut c = String::from(if sideways { "q 0 1 -1 0 600 0 cm " } else { "q " });
        let mut put = |x: i32, y: i32, size: f32, font: &str, t: &str| c.push_str(&format!("BT /{font} {size} Tf {x} {y} Td ({t}) Tj ET "));
        put(50, 700, 10.0, "F2", "Table 3.");
        put(95, 700, 10.0, "F1", "Olivine in the melt vein, in weight percent.");
        put(190, 680, 9.0, "F1", "Core");
        put(330, 680, 9.0, "F1", "Rim");
        for (x, t) in [(50, "Oxide"), (150, "Mean"), (220, "SD"), (290, "Mean"), (360, "SD")] {
            put(x, 664, 9.0, "F1", t);
        }
        for (r, row) in [["SiO", "38.20", "0.15", "39.10", "0.20"], ["FeO", "21.7", "0.3", "18.3", "0.4"], ["Total", "-0.150", "1,234", "n.d.", "100"]].iter().enumerate() {
            for (k, t) in row.iter().enumerate() {
                put([50, 150, 220, 290, 360][k], 646 - 14 * r as i32, 9.0, "F1", t);
            }
        }
        put(65, 644, 6.0, "F1", "2");
        put(50, 604, 7.0, "F1", "SD is one standard deviation.");
        for k in 0..5 {
            put(50, 570 - 12 * k, 10.0, "F1", "The composition of the olivine grains in the vein changes from core to rim as shown here.");
        }
        for (x0, x1, y) in [(50, 400, 692), (140, 250, 676), (280, 400, 676), (50, 400, 658), (50, 400, 612)] {
            c.push_str(&format!("{x0} {y} m {x1} {y} l S "));
        }
        c.push('Q');
        let mut doc = Document::with_version("1.7");
        let f1 = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let f2 = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica-Bold" });
        let content = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), c.into_bytes()));
        let pages = doc.new_object_id();
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Contents" => content, "Resources" => dictionary! { "Font" => dictionary! { "F1" => f1, "F2" => f2 } } });
        doc.objects.insert(pages, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", cat);
        doc
    }

    #[test]
    fn a_table_is_read_as_printed_upright_and_sideways() {
        for sideways in [false, true] {
            let found = find_tables(&paper(sideways), &[1], false);
            assert_eq!(found.len(), 1, "sideways: {sideways}");
            let t = &found[0];
            assert_eq!((t.label.as_str(), t.columns, t.header, t.rows.len()), ("Table 3", 5, 2, 5), "{:?}", t.grid());
            assert!(t.caption[0].bold && !t.caption[t.caption.len() - 1].bold);
            assert_eq!(t.rows[0].iter().map(|c| (c.text(), c.col, c.span)).collect::<Vec<_>>(), [("Core".to_string(), 1, 2), ("Rim".to_string(), 3, 2)]);
            assert_eq!(t.grid()[2], ["SiO2", "38.20", "0.15", "39.10", "0.20"]);
            assert_eq!(t.rows[2][0].runs.last().map(|r| (r.text.as_str(), r.script)), Some(("2", -1)));
            assert_eq!(t.rows[2][1].number(), Some((38.2, 2)));
            assert_eq!(t.rows[4].iter().map(Cell::number).collect::<Vec<_>>(), [None, Some((-0.15, 3)), Some((1234.0, 0)), None, Some((100.0, 0))]);
            assert_eq!(t.notes.iter().map(|n| plain(n)).collect::<Vec<_>>(), ["SD is one standard deviation."]);
        }
    }

    /// The caption is text, the table under it a picture.
    #[test]
    fn a_table_printed_as_a_picture_is_read() {
        let mut doc = paper(false);
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 200.0 / 72.0).unwrap();
        let (from, to) = ((0.05, 1.0 - 696.0 / 792.0), (0.7, 1.0 - 608.0 / 792.0));
        let (width, height, rgb) = img.crop(from, to).unwrap();
        let rgba = rgb.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect();
        let png = crate::render::RenderedPage { width, height, rgba, scale: 1.0 }.to_png().unwrap();
        let id = doc.get_pages()[&1];
        doc.change_page_content(id, b"BT /F1 10 Tf 50 700 Td (Table 3. Olivine in the melt vein, in weight percent.) Tj ET".to_vec()).unwrap();
        crate::media::add_image(&mut doc, 1, from, to, &png).unwrap();
        assert!(find_tables(&doc, &[1], false).is_empty());
        assert_eq!(pictured(&doc, &[1], &[]), [(1, "Table 3".to_string())]);
        let t = read_pictured(&doc, &[1], &[]).unwrap().remove(0);
        assert_eq!((t.label.as_str(), t.columns), ("Table 3", 5));
        assert!(t.grid().contains(&["FeO", "21.7", "0.3", "18.3", "0.4"].map(String::from).to_vec()), "{:?}", t.grid());
        assert_eq!(plain(t.notes.last().unwrap()), PICTURE_NOTE);
    }

    /// Rows without a caption on the next page, names on two lines beside the middle of their row.
    #[test]
    fn a_table_goes_on_over_the_page() {
        let mut doc = paper(false);
        let page = |rows: std::ops::Range<i32>, top: &str| {
            let mut c = String::from(top);
            for r in rows {
                let y = 640 - 22 * (r % 6);
                for (x, dy, t) in [(50, 5, "Masotta et al.".to_string()), (50, -5, format!("({})", 2000 + r)), (150, 0, format!("{r}.25")), (220, 0, format!("0.{r}1")), (290, 0, format!("9.{r}")), (360, 0, format!("7{r}"))] {
                    c.push_str(&format!("BT /F1 9 Tf {x} {} Td ({t}) Tj ET ", y + dy));
                }
            }
            c.into_bytes()
        };
        let heads: String = [(50, "Reference"), (150, "SiO"), (220, "TiO"), (290, "FeO"), (360, "MgO")].iter().map(|(x, t)| format!("BT /F1 9 Tf {x} 664 Td ({t}) Tj ET ")).collect();
        let first = doc.get_pages()[&1];
        let mut second = doc.get_object(first).unwrap().as_dict().unwrap().clone();
        second.set("Contents", Object::Null);
        let second = doc.add_object(second);
        let pages = doc.objects.values_mut().filter_map(|o| o.as_dict_mut().ok()).find(|d| d.has(b"Kids")).unwrap();
        pages.set("Kids", vec![first.into(), second.into()]);
        pages.set("Count", 2);
        doc.change_page_content(first, page(0..6, &format!("BT /F1 10 Tf 50 700 Td (Table 1. The dataset.) Tj ET 50 680 m 400 680 l S 50 656 m 400 656 l S {heads}"))).unwrap();
        let more = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), page(6..12, "")));
        doc.get_object_mut(second).unwrap().as_dict_mut().unwrap().set("Contents", more);
        let found = find_tables(&doc, &[1, 2], false);
        assert_eq!(found.len(), 1, "{:?}", found.iter().map(Table::grid).collect::<Vec<_>>());
        let grid = found[0].grid();
        assert_eq!((grid.len(), found[0].header), (13, 1), "{grid:?}");
        assert_eq!(grid[1], ["Masotta et al. (2000)", "0.25", "0.01", "9.0", "70"]);
        assert_eq!(grid[12], ["Masotta et al. (2011)", "11.25", "0.111", "9.11", "711"]);
    }

    /// A page of its own with this content.
    fn page_with(c: &str) -> Vec<Table> {
        let mut doc = paper(false);
        let id = doc.get_pages()[&1];
        doc.change_page_content(id, c.as_bytes().to_vec()).unwrap();
        find_tables(&doc, &[1], false)
    }

    fn put(x: i32, y: i32, t: &str) -> String {
        format!("BT /F1 9 Tf {x} {y} Td ({t}) Tj ET ")
    }

    /// "0,12" and "1.131.058" are numbers where the tables of a paper write them so. The caption
    /// stands right under the short last line of a paragraph, and "A. Fixed" is a row of its own.
    #[test]
    fn decimal_commas_and_dots_between_thousands() {
        let mut c = put(50, 712, "In this business there are three parts of the costs that have to be paid by each of the farmers,") + &put(50, 701, "and they are shown in the Table") + &put(50, 690, "Table 6. Mean costs of production, receipts and income of the pig farms of the district in the year 2026");
        let mut row = |y: i32, t: [&str; 4]| (0..4).filter(|k| !t[*k].is_empty()).for_each(|k| c.push_str(&put([50, 80, 220, 300][k], y, t[k])));
        row(670, ["No", "Description", "Cost", "Share"]);
        for (k, t) in [["I", "Housing", "1.106.225", "0,69"], ["II", "Operating costs", "", ""], ["", "A. Fixed", "", ""], ["", "Shed", "221.245", "12,50"], ["", "Tools", "\\2612.853.513", "3,125"], ["", "Total", "854", "n.d."]].into_iter().enumerate() {
            row(655 - 12 * k as i32, t);
        }
        for y in [682, 666, 588] {
            c.push_str(&format!("50 {y} m 340 {y} l S "));
        }
        let t = &page_with(&c)[0];
        assert_eq!((t.label.as_str(), t.rows.len(), t.commas), ("Table 6", 7, true), "{:?}", t.grid());
        let n: Vec<_> = t.rows.iter().flatten().filter_map(|c| t.number(c)).collect();
        assert_eq!(n, [(1106225.0, 0, true), (0.69, 2, false), (221245.0, 0, true), (12.5, 2, false), (-2853513.0, 0, true), (3.125, 3, false), (854.0, 0, false)]);
        let list = Table { rows: [["1,4", "3,1"], ["1,2,5", "4,2"]].map(|r| r.into_iter().enumerate().map(|(col, t)| Cell { col, span: 1, runs: vec![Run { text: t.into(), ..Run::default() }], ..Cell::default() }).collect()).to_vec(), commas: true, ..Table::default() };
        assert_eq!((list.number(&list.rows[0][0]), list.number(&list.rows[0][1])), (None, Some((3.1, 1, false))));
        // Two references are no number, and one such paper writes the others with a point.
        assert_eq!((number_in("1,2", false), number_in("1.234,56", true), number_in("0.5", true), number_in("1.2.3", true), number_in("4,", true)), (None, Some((1234.56, 2, true)), Some((0.5, 1, false)), None, None));
        let mut c = put(50, 700, "Table 1. Runs");
        for i in 0..6 {
            c += &(put(50, 680 - 12 * i, &format!("SF{i}7")) + &put(150, 680 - 12 * i, &format!("{i},{}", i + 1)) + &put(300, 680 - 12 * i, &format!("1,{i}00")));
        }
        let t = &page_with(&c)[0];
        assert_eq!((t.commas, t.number(&t.rows[2][1]), t.number(&t.rows[2][2])), (false, None, Some((1200.0, 0, true))));
    }

    /// Two tables side by side whose lines stand at one height are two tables.
    #[test]
    fn tables_side_by_side_are_read_apart() {
        let mut c = String::new();
        for (x, name) in [(50, "Table 1. Olivine of the vein"), (310, "Table 2. Pyroxene of the vein")] {
            c.push_str(&put(x, 700, name));
            for y in [690, 672, 600] {
                c.push_str(&format!("{x} {y} m {} {y} l S ", x + 235));
            }
            for (k, h) in ["Oxide", "Core", "Rim"].iter().enumerate() {
                c.push_str(&put(x + 80 * k as i32, 678, h));
            }
            for (r, o) in ["SiO", "FeO", "MgO", "CaO"].iter().enumerate() {
                for (k, t) in [o.to_string(), format!("{}.25", 10 + r), format!("{}.75", 20 + r)].iter().enumerate() {
                    c.push_str(&put(x + 80 * k as i32, 660 - 14 * r as i32, t));
                }
            }
        }
        let found = page_with(&c);
        assert_eq!(found.iter().map(|t| (t.label.as_str(), t.rows.len(), t.columns)).collect::<Vec<_>>(), [("Table 1", 5, 3), ("Table 2", 5, 3)]);
    }

    /// The same without lines, each caption over the middle of its table; and a head set so tight
    /// that only the columns under it tell its cells apart.
    #[test]
    fn captions_in_the_middle_and_tight_heads() {
        let mut c = String::new();
        for (x, name) in [(50, "Table 1. Runs"), (320, "Table 2. Runs")] {
            c.push_str(&put(x + 90, 700, name));
            for r in 0..7 {
                for (k, t) in [format!("E{}", 520 + r), format!("{}.25", 10 + r), format!("{}.75", 20 + r), "Pv".to_string()].iter().enumerate() {
                    c.push_str(&put(x + 75 * k as i32, 670 - 12 * r, t));
                }
            }
        }
        let found = page_with(&c);
        assert_eq!(found.iter().map(|t| (t.label.as_str(), t.rows.len(), t.columns)).collect::<Vec<_>>(), [("Table 1", 7, 4), ("Table 2", 7, 4)]);
        let mut c = put(50, 700, "Table 1. Orientations of the lamellae") + &put(50, 670, "Index") + &put(150, 670, "{1013} {1012} {1011} {1010} {1122}");
        for r in 0..5 {
            c.push_str(&put(50, 655 - 12 * r, "Grain"));
            for k in 0..5 {
                c.push_str(&put(161 + 32 * k, 655 - 12 * r, "7"));
            }
        }
        for y in [682, 666, 600] {
            c.push_str(&format!("50 {y} m 340 {y} l S "));
        }
        assert_eq!(page_with(&c)[0].grid()[0], ["Index", "{1013}", "{1012}", "{1011}", "{1010}", "{1122}"]);
        // The caption in two languages: one table, under both.
        let found = page_with(&(put(50, 712, "Tabla 1. Orientaciones de las lamelas") + &c));
        assert_eq!(found.iter().map(|t| (t.label.as_str(), t.rows.len())).collect::<Vec<_>>(), [("Table 1", 6)]);
        let mut c = put(50, 700, "Table 3. Correlations") + &put(130, 676, "Attribution Attribution Stability Instability") + &put(135, 665, "internal") + &put(177, 665, "external") + &put(50, 650, "Academic success");
        for (x, t) in [(141, "0.42"), (184, "0.25"), (223, "0.36"), (260, "0.18")] {
            c.push_str(&put(x, 650, t));
        }
        for y in [688, 660, 645] {
            c.push_str(&format!("50 {y} m 340 {y} l S "));
        }
        assert_eq!(page_with(&c)[0].grid()[0], ["", "Attribution internal", "Attribution external", "Stability", "Instability"]);
    }

    /// Rows after a line of words, with their cells in the same columns, are of the same table.
    #[test]
    fn a_table_goes_on_after_a_heading_between_its_rows() {
        let mut c = put(50, 700, "Table 1. Composition of the olivine");
        let mut rows = |from: i32, names: &[&str]| {
            for (r, o) in names.iter().enumerate() {
                c.push_str(&put(50, from - 11 * r as i32, o));
                for k in 0..5 {
                    c.push_str(&put(120 + 60 * k, from - 11 * r as i32, &format!("{}.{}5", 10 + r, k)));
                }
            }
        };
        rows(680, &["SiO", "TiO", "FeO", "MgO", "CaO", "Total"]);
        rows(590, &["Si", "Ti", "Fe", "Mg", "Ca", "Sum"]);
        c.push_str(&put(50, 607, "Number of ions on the basis of four oxygens"));
        let found = page_with(&c);
        assert_eq!(found.len(), 1, "{:?}", found.iter().map(Table::grid).collect::<Vec<_>>());
        assert_eq!((found[0].rows.len(), found[0].columns), (13, 6));
    }

    /// Entries in groups with some space between: each is a row of its own, a wrapped name is not.
    #[test]
    fn entries_set_close_together_are_rows() {
        let mut c = put(50, 700, "Table 1. Jadeite in ordinary chondrites");
        let mut row = |y: i32, t: [&str; 4]| (0..4).filter(|k| !t[*k].is_empty()).for_each(|k| c.push_str(&put([50, 190, 290, 400][k], y, t[k])));
        row(680, ["Meteorite", "Coexistence", "Mechanism", "Reference"]);
        row(660, ["Chelyabinsk", "n.o.", "c.f.m.", "Ozawa et al. (2014)"]);
        row(649, ["Chug Chug 011", "n.o.", "", ""]);
        row(638, ["(this study)", "", "", ""]);
        row(616, ["GRV 052082", "n.o.", "n.p.", "Feng et al. (2017)"]);
        row(605, ["Novosibirsk", "n.o.", "c.f.m.", "Bazhan et al. (2017)"]);
        row(583, ["Peace River and more", "gl", "possible s.s.t.", "Miyahara et al. (2008b)"]);
        row(572, ["Taiban", "n.o.", "c.f.m.", "Acosta et al. (2013)"]);
        let found = page_with(&c);
        let first: Vec<String> = found[0].rows.iter().map(|r| r[0].text()).collect();
        assert_eq!(first, ["Meteorite", "Chelyabinsk", "Chug Chug 011 (this study)", "GRV 052082", "Novosibirsk", "Peace River and more", "Taiban"]);
    }

    /// "10 28.29 12" down a table is three columns, "24.1– 4.57" one range.
    #[test]
    fn numbers_a_space_apart_are_columns() {
        let mut c = put(50, 700, "Table 1. Runs") + &put(50, 680, "Run") + &put(150, 680, "Results") + &put(300, 680, "Age");
        for i in 0..6 {
            c += &(put(50, 660 - 12 * i, &format!("SF{i}7")) + &put(150, 660 - 12 * i, &format!("1{i} 28.{i}9 12")) + &put(300, 660 - 12 * i, &format!("24.{i}\\261 4.57")));
        }
        let t = page_with(&c);
        let row: Vec<String> = t[0].rows[2].iter().map(|c| c.text()).collect();
        assert_eq!(row, ["SF17", "11", "28.19", "12", "24.1– 4.57"]);
    }

    /// A caption over running text (its table is a picture) names no table.
    #[test]
    fn a_head_beside_the_entries_is_theirs() {
        let mut c = put(50, 700, "Table 1. Symbols") + &put(50, 680, "Name") + &put(160, 680, "Symbol") + &put(330, 680, "Name") + &put(420, 680, "Symbol");
        for (i, (a, b)) in [("Albite", "Ab"), ("Aenigmatite", "Aen"), ("Augite", "Aug"), ("Axinite", "Ax"), ("Azurite", "Azu"), ("Barite", "Brt")].into_iter().enumerate() {
            let y = 660 - 12 * i as i32;
            c += &(put(50, y, a) + &put(160, y, b) + &put(240, y, a) + &put(420, y, b));
        }
        let t = page_with(&c);
        assert_eq!((t.len(), t[0].columns), (1, 4));
        assert!(t[0].rows[0].iter().map(|c| c.col).eq(0..4));
    }

    #[test]
    fn running_text_in_two_columns_is_no_table() {
        let mut c = put(50, 700, "Table 1. Composition of the olivine");
        for k in 0..20 {
            c.push_str(&put(50, 680 - 12 * k, "of the olivine grains in the vein are not"));
            c.push_str(&put(320, 680 - 12 * k, "as the melt cooled below the liquidus and"));
        }
        assert!(page_with(&c).is_empty());
    }

    #[test]
    fn captions_are_told_from_mentions() {
        for (line, label) in [("Table 3. Olivine", "Table 3"), ("TABLE II Results", "Table II"), ("Tabela 1- Distribuição", "Table 1"), ("Таблица 2 – Состав", "Table 2"), ("3 lentelė. Tyrimo medžiaga", "Table 3"), ("Quadro 1 – Conjuntos", "Quadro 1"), ("Table S4 (continued)", "Table S4"), ("Table EA-2 (next three pages). Olivine", "Table EA-2"), ("T A B L E 1 Olivine", "Table 1"), ("T able 2. Olivine", "Table 2"), ("Table 4.2 Ages", "Table 4.2"), ("Table 1", "Table 1")] {
            assert_eq!(caption_label(line).as_deref(), Some(label), "{line}");
        }
        for line in ["Table 3 shows that olivine", "Table 3. There", "table 3. Olivine", "Tables 1 and 2", "Table 2 (rows 5 to 9) and Figs. 3-6 summarize", "Tablet 1"] {
            assert_eq!(caption_label(line), None, "{line}");
        }
    }

    #[test]
    fn only_real_numbers_are_numbers() {
        let n = |t: &str| Cell { runs: vec![Run { text: t.into(), ..Run::default() }], ..Cell::default() }.number();
        assert_eq!(n("\u{2212}0.150"), Some((-0.15, 3)));
        assert_eq!(n("12"), Some((12.0, 0)));
        for t in ["0012", "1,2", "0,12", "12.3(4)", "<0.01", "1.2.3", "3e5", "", ".", "12 13"] {
            assert_eq!(n(t), None, "{t}");
        }
        // A power is not a longer number.
        let power = Cell { runs: vec![Run { text: "10".into(), ..Run::default() }, Run { text: "3".into(), script: 1, ..Run::default() }], ..Cell::default() };
        assert_eq!((power.text().as_str(), power.number()), ("10³", None));
    }

    #[test]
    fn nothing_is_made_of_plain_text() {
        let mut doc = paper(false);
        let id = doc.get_pages()[&1];
        let text: String = (0..20).map(|k| format!("BT /F1 10 Tf 50 {} Td (The composition of the olivine grains in the vein changes from core to rim.) Tj ET ", 700 - 12 * k)).collect();
        doc.change_page_content(id, text.into_bytes()).unwrap();
        assert!(find_tables(&doc, &[1], false).is_empty());
        // (Nor does a page the user names make a table of one column.)
        assert!(find_tables(&doc, &[1], true).is_empty());
    }
}
