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
    /// The label of a list that has those instead of numbers, as mathematicians do: "Zim89" of "[Zim89]".
    pub label: String,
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
    /// The paper cites "[12]", not with raised numbers: those are powers, isotopes or addresses.
    pub in_brackets: bool,
    /// Page and top of the "References" heading: citations are not looked for below it.
    pub start: Option<(u32, f64)>,
    /// Left edge of that heading when it stands in the right column: the left column goes on below.
    pub column: Option<f64>,
}

/// A citation in the text and the references it points to (indices into `entries`).
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub bbox: [f64; 4],
    pub refs: Vec<usize>,
}

pub(crate) fn is_heading(text: &str) -> bool {
    // Also with a section number before it ("7. References") or the gaps small capitals leave
    // ("R eferences").
    let t = text.trim().trim_start_matches(|c: char| c.is_ascii_digit() || ".- [【〔".contains(c)).trim_end_matches([':', '.', ']', '】', '〕', ' ', '：']);
    let t: String = t.to_lowercase().split_whitespace().collect();
    matches!(t.as_str(), "references" | "referencesandnotes" | "bibliography" | "literaturecited" | "referencescited" | "citedliterature" | "referencelist" | "supplementaryreferences" | "supplementalreferences")
        // (As misspelt in print.)
        || matches!(t.as_str(), "refrences" | "refernces" | "refereces" | "referances" | "referrences" | "refferences" | "referencess")
}

/// As `is_heading`, in the languages papers are written in, and words that may also head a column.
pub(crate) fn is_foreign_heading(text: &str) -> bool {
    let t = text.trim().trim_start_matches(|c: char| c.is_ascii_digit() || ".- [【〔".contains(c)).trim_end_matches([':', '.', ']', '】', '〕', ' ', '：']);
    let t: String = t.to_lowercase().split_whitespace().collect();
    const OTHERS: &str = " référence références référencesbibliographiques bibliographie literatur literaturverzeichnis literaturhinweise schrifttum quellenverzeichnis referencias referenciasbibliográficas referenciasbibliograficas \
        bibliografía bibliografia bibliografíacitada literaturacitada referências referênciasbibliográficas referenciasbibliográficas riferimentibibliografici bibliografiaessenziale referințe referințebibliografice bibliografie \
        литература списоклитературы библиографическийсписок библиография использованнаялитература списокиспользованнойлитературы литературы література списоклітератури списоквикористанихджерел списоквикористаноїлітератури литератураиизточници референце \
        daftarpustaka daftarrujukan daftarreferensi rujukan pustaka kaynaklar kaynakça 参考文献 引用文献 引用・参考文献 参考文献： 參考文獻 참고문헌 인용문헌 piśmiennictwo literatura literaturacytowana bibliografija literatūra irodalom irodalomjegyzék hivatkozások \
        kirjallisuus lähteet viitteet lähdeluettelo referenser litteratur litteraturförteckning referanser litteraturliste kildeliste källor literatuur literatuurlijst referenties منابع فهرستمنابع المراجع المصادر المصادروالمراجع المراجعوالمصادر قائمةالمراجع مراجع מקורות \
        tàiliệuthamkhảo เอกสารอ้างอิง βιβλιογραφία viri workscited listofreferences reference literature citedreferences bibliographicreferences referencesandfurtherreading ";
    !t.is_empty() && OTHERS.split(' ').any(|h| h == t)
}

/// The year of a whole reference: the one in brackets where it ends with such a year ("52, 1903
/// (2017)"; of two papers the first one's), else the first.
fn reference_year(text: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let last = RE.get_or_init(|| regex::Regex::new(r"\((?:19|20)\d\d[a-z]?\)\.?(?:\s*(?:https?:|doi)\s*\S*)?\s*$").unwrap());
    if !last.is_match(text) {
        return year_in(text);
    }
    text.match_indices('(').find_map(|(i, _)| Some(year_in(text[i + 1..].split_once(')')?.0)).filter(|y| !y.is_empty())).unwrap_or_default()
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
    // "2-Stravynski A", "8- Antony MM": a dash too, before a name.
    let dashed = rest.strip_prefix(['-', '–', '—']).filter(|r| r.trim_start().starts_with(char::is_uppercase));
    if let Some(name) = dashed {
        return Some((n, name.trim_start()));
    }
    let rest = rest.strip_prefix([']', '.', ')']).unwrap_or(rest);
    (rest.starts_with(' ') || rest.is_empty()).then_some((n, rest.trim_start()))
}

/// The label at the start of an entry, and what follows: "[Zim89] A. Zimmermann".
fn label_of(line: &str) -> Option<(&str, &str)> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let c = RE.get_or_init(|| regex::Regex::new(r"^\s*\[(\p{Lu}[\p{L}+]{0,7}’?\d\d[a-z]?)\]\s*(.*)$").unwrap()).captures(line)?;
    Some((c.get(1)?.as_str(), c.get(2)?.as_str()))
}

/// The first year-like token, e.g. "1999" or "2004a".
fn year_in(text: &str) -> String {
    let b = text.as_bytes();
    for i in 0..b.len().saturating_sub(3) {
        let four = &b[i..i + 4];
        // Bytes only: years are ASCII, and slicing a str mid-character would panic.
        if (four.starts_with(b"19") || four.starts_with(b"20")) && four.iter().all(u8::is_ascii_digit) && four <= b"2040".as_slice() && (i == 0 || !b[i - 1].is_ascii_digit()) && b.get(i + 4).is_none_or(|c| !c.is_ascii_digit()) {
            let mut y: String = four.iter().map(|c| *c as char).collect();
            if let Some(c) = b.get(i + 4).filter(|c| c.is_ascii_lowercase() && b.get(i + 5).is_none_or(|d| !d.is_ascii_alphabetic())) {
                y.push(*c as char);
            }
            return y;
        }
    }
    String::new()
}

/// Lower case, with straight apostrophes ("O’Keefe" = "O'Keefe"), one character for one.
pub(crate) fn plain(text: &str) -> String {
    text.chars().map(|c| if matches!(c, '’' | '‘' | '´') { '\'' } else { c.to_lowercase().next().unwrap_or(c) }).collect()
}

fn first_surname(text: &str) -> String {
    let word = |t: &str| t.chars().take_while(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’')).collect::<String>();
    static INITIALS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let mut t = text.trim_start();
    // "D. E. Cox, B. H. Toby": the initials may come first.
    if let Some(m) = INITIALS.get_or_init(|| regex::Regex::new(r"^(?:\p{Lu}[a-z]?\.[\s-]*(?:[OD]['’]D\.[\s-]*)?)+").unwrap()).find(t) {
        t = &t[m.end()..];
    }
    let mut name = String::new();
    loop {
        let w = word(t);
        name.push_str(&w);
        t = &t[w.len()..];
        // "El Goresy A.", "van der Berg": the name goes on after these.
        let particle = matches!(plain(&w).as_str(), "el" | "de" | "da" | "di" | "du" | "la" | "le" | "van" | "von" | "der" | "den" | "ter" | "del" | "dos");
        match t.strip_prefix(' ') {
            Some(next) if particle && word(next).chars().count() >= 3 => {
                name.push(' ');
                t = next;
            }
            _ => break,
        }
    }
    plain(&name).trim_end_matches(['\'', '-']).to_string()
}

/// Where columns start, from the left edges of a page's lines: edges at which at least three
/// lines start, grouped while less than 40 pt apart (a hanging indent stays in its column). A
/// stray word (in a figure, a margin mark) neither starts a column nor joins two.
fn column_starts(mut xs: Vec<f64>) -> Vec<f64> {
    xs.sort_by(f64::total_cmp);
    let near = |x: f64| xs.iter().filter(|y| (*y - x).abs() <= 2.0).count();
    let common: Vec<f64> = xs.iter().copied().filter(|x| near(*x) >= 3).collect();
    // Groups of common edges less than 40 pt apart; each starts at its first edge that carries
    // a tenth of the group's lines (three stray marks in a figure do not).
    let mut starts: Vec<f64> = Vec::new();
    for group in common.chunk_by(|a, b| b - a <= 40.0) {
        let lines = xs.iter().filter(|x| **x >= group[0] - 2.0 && **x <= group[group.len() - 1] + 2.0).count();
        starts.extend(group.iter().find(|x| near(**x) * 10 >= lines).or(group.first()));
    }
    // Lines well left of every common edge: a column of their own (a few lines are still one).
    match (starts.first().copied(), xs.first().copied()) {
        (Some(first), Some(min)) if min < first - 40.0 => starts.insert(0, min),
        (None, Some(min)) => starts.push(min),
        _ => {}
    }
    starts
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
    // A manuscript's margin line numbers are neither text nor a column of their own.
    let margin = crate::peerreview::line_numbers(doc, page);
    let numbers_a_line = |text: &str, b: &[f64; 4]| margin.iter().any(|(n, y)| (y - (b[1] + b[3]) / 2.0).abs() < 1.0 && text == n.to_string());
    let lines = crate::text::glyph_lines(&glyphs);
    // Where text begins after a gap or at a line's start: many times at the same place, it is the
    // edge of a column, however narrow the gutter (three columns 10 pt apart, as the GSA prints).
    let begins: Vec<f64> = lines.iter().flat_map(|l| (0..l.len()).filter(|&i| i == 0 || l[i].bbox[0] - l[i - 1].bbox[2] > 0.9 * l[i].size).map(|i| l[i].bbox[0])).collect();
    let edge = |x: f64| begins.iter().filter(|y| (*y - x).abs() <= 1.0).count() >= 8;
    for line in lines {
        let mut start = 0;
        for i in 1..=line.len() {
            // A wide gap cuts the line; in the middle of the page a narrower one does too, since
            // gutters can be only about 1 em wide (the right column's "References" heading
            // otherwise joins the left column's line).
            let cut = i == line.len() || {
                let gap = line[i].bbox[0] - line[i - 1].bbox[2];
                // A list number set apart from its entry ("1.   Smyth, J. R."), as Nature does.
                let label = line[start..i].iter().map(|g| g.text.as_str()).collect::<String>();
                let label = label.trim_end_matches(['.', ']', ')']).trim_start_matches('[');
                let number = !label.is_empty() && label.len() <= 3 && label.chars().all(|c| c.is_ascii_digit()) && gap < line[i].size * 3.0;
                start == 0 && numbers_a_line(label, &line[0].bbox) || !number && (gap > (line[i].size * 1.5).max(6.0) || (gap > line[i].size.min(line[i - 1].size).max(4.0) && middle(line[i].bbox[0] - gap / 2.0)) || (gap > 0.9 * line[i].size && edge(line[i].bbox[0])))
            };
            if cut {
                let seg = &line[start..i];
                let (text, _) = line_string(seg);
                segs.push(TextLine { text: text.trim().to_string(), bbox: union(seg), size: seg.iter().map(|g| g.size).fold(0.0, f64::max) });
                start = i;
            }
        }
    }
    segs.retain(|s| !(s.text.chars().all(|c| c.is_ascii_digit()) && margin.iter().any(|(_, y)| (y - (s.bbox[1] + s.bbox[3]) / 2.0).abs() < 1.0)));
    // Stray sub/superscripts (e.g. the "2" of SiO2 sitting apart from its line) are dropped.
    let mut sizes: Vec<f64> = segs.iter().map(|s| s.size).collect();
    sizes.sort_by(f64::total_cmp);
    let median = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    segs.retain(|s| s.text.chars().filter(|c| c.is_alphanumeric()).count() >= 3 || s.size >= median * 0.85);
    let mut starts = column_starts(segs.iter().map(|s| s.bbox[0]).collect());
    // The last two or three lines of a list, on top of a column of their own.
    if let Some(&last) = starts.last() {
        let right = segs.iter().filter(|s| (last - 2.0..last + 20.0).contains(&s.bbox[0])).map(|s| s.bbox[2]).fold(last, f64::max);
        let beyond: Vec<f64> = segs.iter().map(|s| s.bbox[0]).filter(|x| *x > right).collect();
        if beyond.len() >= 2 {
            starts.push(beyond.into_iter().fold(f64::MAX, f64::min));
        }
    }
    let col = |x: f64| starts.iter().rposition(|s| *s <= x + 0.5).unwrap_or(0);
    segs.sort_by(|a, b| col(a.bbox[0]).cmp(&col(b.bbox[0])).then(b.bbox[3].total_cmp(&a.bbox[3])));
    segs.retain(|s| !s.text.is_empty());
    segs
}

/// "References: [1] Ma C. (2018) ..." as abstracts print it: what follows the heading on its line.
pub(crate) fn run_in_heading(text: &str) -> Option<&str> {
    let t = text.trim_start();
    let rest = t.get(..10).filter(|h| h.eq_ignore_ascii_case("references")).map(|_| t[10..].trim_start_matches([':', '.', ' ']))?;
    // ("References: 1. Jarosewich (1990); 2. ..." under a table is a footnote, not the list.)
    rest.starts_with("[1]").then_some(rest)
}

/// Entries that follow each other within a line ("... 240-256. [4] Ma C. et al."), cut apart.
fn cut_at_numbers(body: Vec<(u32, TextLine)>) -> Vec<(u32, TextLine)> {
    let (mut out, mut next) = (Vec::new(), 1);
    for (p, l) in body {
        let mut rest = l.text.as_str();
        while !rest.is_empty() {
            // The next number, or one shortly after it when one could not be read.
            let cut = (next..next + 3).filter_map(|k| rest.find(&format!("[{k}]")).map(|i| (i, k))).min();
            let (before, after) = match cut {
                Some((0, k)) => {
                    next = k + 1;
                    let mark = format!("[{k}]").len();
                    let end = (next..next + 3).filter_map(|k| rest[mark..].find(&format!("[{k}]"))).min().map_or(rest.len(), |e| e + mark);
                    (rest[..end].replacen(']', "] ", 1), &rest[end..])
                }
                Some((i, _)) => (rest[..i].to_string(), &rest[i..]),
                None => (rest.to_string(), ""),
            };
            // ponytail: the place within the line goes by the share of its letters.
            let at = 1.0 - rest.len() as f64 / l.text.len() as f64;
            let bbox = [l.bbox[0] + at * (l.bbox[2] - l.bbox[0]), l.bbox[1], l.bbox[2], l.bbox[3]];
            out.push((p, TextLine { text: before.trim().to_string(), bbox, size: l.size }));
            rest = after;
        }
    }
    out
}

/// A numbered list without a heading (PNAS, Nature, Science): where its lines begin in `pages`.
/// The lines must count 1, 2, 3... and most must carry a year.
fn unheaded_list(pages: &[(u32, Vec<TextLine>)]) -> Option<(u32, usize)> {
    let lines: Vec<(u32, usize, u32, bool)> = pages
        .iter()
        .flat_map(|(p, ls)| {
            ls.iter().enumerate().filter_map(|(i, l)| {
                let (n, rest) = numbered_prefix(&l.text)?;
                let near: String = ls[i..ls.len().min(i + 4)].iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
                rest.chars().next().is_some_and(|c| c.is_alphabetic()).then(|| (*p, i, n, !year_in(&near).is_empty()))
            })
        })
        .collect();
    let mut best = (0, None);
    for (s, l) in lines.iter().enumerate().filter(|(_, l)| l.2 == 1) {
        let (mut next, mut count, mut years) = (1, 0, 0);
        for m in &lines[s..] {
            if m.2 >= next && m.2 <= next + 2 {
                next = m.2 + 1;
                count += 1;
                years += m.3 as usize;
            }
        }
        // The last proper list (an article may begin on the page where another ends), else the longest.
        if count >= 5 && years * 10 >= count * 7 && count.min(8) >= best.0 {
            best = (count.min(8), Some((l.0, l.1)));
        }
    }
    best.1
}

/// "Surname, A." / "Le Bas, M.J." / "SMITH J.": how an entry of an author-year list starts.
fn author_start() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^\p{Lu}[\p{L}'’-]+(?:\s+[\p{L}'’-]+){0,2},?\s+(?:\p{Lu}\.|\p{Lu}\p{Ll}?\.?-?\p{Lu}?\.)").unwrap())
}

/// "Bodinier JL, Garrido CJ": initials without full stops, among entries that have them.
fn bare_initials_start() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^\p{Lu}[\p{L}'’-]+(?: [\p{L}'’-]+)?,? \p{Lu}{1,3}(?:, \p{Lu}|\. (?:19|20)\d\d| \((?:19|20)\d\d)").unwrap())
}

/// Whether a reference begins with its author, one way or another.
pub(crate) fn begins_with_author(text: &str) -> bool {
    // ("Gratton RG and Sneden C (1991)": too close to "Sample A and Sample B" to divide a list by.)
    static TWO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let two = TWO.get_or_init(|| regex::Regex::new(r"^\p{Lu}[\p{L}'’-]+,? \p{Lu}{1,3},? (?:and|&) \p{Lu}[\p{L}'’-]+,? \p{Lu}{1,3}\b").unwrap());
    [author_start(), bare_initials_start(), initials_start(), two].iter().any(|r| r.is_match(text.trim()))
}

/// "30 July 2014; accepted 22 October 2014": no reference 30.
fn received() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^\s*\d{1,2} \p{Lu}\p{L}+ (?:19|20)\d\d; (?:accepted|revised|resubmitted)").unwrap())
}

/// "— (2001): Title" / "(1992) Title": another work of the author before.
pub(crate) fn same_author() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^(?:[—–―_-][—–―_ -]*[,.]? ?(?:19|20)\d\d[a-z]?[:,.]|(?:19|20)\d\d[a-z]?\.|(?:[—–―_-][—–―_ -]*)?[,.]? ?\((?:19|20)\d\d[a-z]?\)[:,.]?) ?\p{Lu}").unwrap())
}

/// "N.M. Abreu, A.J. Brearley, …" / "M. Van Thiel. (1977)": an entry with the initials first
/// (but not "J. Geophys. Res.").
fn initials_start() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^(?:\p{Lu}[a-z]?\.(?:[OD]['’]D\.)?[ -]?){1,4}[\p{L}!][\p{L}'’-]+(?:[ ,(]|\. \(|$)").unwrap())
}

/// An author-year list whose heading cannot be read (small capitals in old scans): the last
/// place where at least ten entries with a year follow each other.
fn unheaded_authors(pages: &[(u32, Vec<TextLine>)]) -> Option<(u32, usize)> {
    let lines: Vec<(u32, usize, &TextLine)> = pages.iter().flat_map(|(p, ls)| ls.iter().enumerate().map(|(i, l)| (*p, i, l))).collect();
    let starts: Vec<usize> = (0..lines.len())
        .filter(|&i| author_start().is_match(&lines[i].2.text) && lines[i..lines.len().min(i + 3)].iter().any(|l| !year_in(&l.2.text).is_empty()))
        .collect();
    let runs = starts.chunk_by(|a, b| b - a <= 10);
    runs.filter(|r| r.len() >= 10).last().map(|r| (lines[r[0]].0, lines[r[0]].1))
}

/// Finds the reference list (the last "References" heading and what follows it, or a numbered
/// list at the end without a heading).
pub fn reference_list(doc: &Document) -> References {
    let ids = doc.get_pages();
    let n = ids.len() as u32;
    let mut pages: Vec<(u32, Vec<TextLine>)> = crate::text::by_page(1..=n, |p| (p, column_lines(doc, p)));
    // The sheet Science adds to a download has a heading "REFERENCES" too, over "This article cites 31 articles".
    for (_, lines) in &mut pages {
        if lines.iter().any(|l| l.text.contains("This article cites ")) {
            lines.clear();
        }
    }
    // Elsevier's running header, which ended up inside a reference: "46 Y. Nishihara et al. / Physics
    // of the Earth and Planetary Interiors 143–144 (2004) 33–46".
    static HEADER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let header = HEADER.get_or_init(|| regex::Regex::new(r"^(?:\d{1,5} )?\p{Lu}[^/]{0,80}?\.[- ]?\p{Lu}[\p{L}’'-]+(?: et al\.)? ?/ ?\p{Lu}[^/]{3,80} \d{1,4}(?:[–-]\d{1,4})? \((?:19|20)\d\d\) \d+ ?[–—-] ?\d+(?: \d{1,5})?$").unwrap());
    for (_, lines) in &mut pages {
        lines.retain(|l| !header.is_match(l.text.trim()));
    }
    // The last heading in the document.
    let headings = |is: fn(&str) -> bool| -> Vec<(u32, usize)> { pages.iter().rev().flat_map(|(p, lines)| (0..lines.len()).rev().filter(|i| is(&lines[*i].text)).map(|i| (*p, i))).collect() };
    let headings = Some(headings(is_heading)).filter(|h| !h.is_empty()).unwrap_or_else(|| headings(is_foreign_heading));
    let mut list = list_after(doc, &pages, headings.first().copied());
    // Nature prints a second list after the Methods, which goes on with the numbers of the first.
    if let Some(first) = list.entries.first().and_then(|e| e.number).filter(|n| list.numbered && *n > 5) {
        let one = headings.iter().skip(1).take(3).map(|h| list_after(doc, &pages, Some(*h)).entries).find(|e| e.first().is_some_and(|e| e.number == Some(1)) && e.iter().any(|e| e.number == Some(first - 1)));
        if let Some(mut one) = one {
            one.retain(|e| e.number.is_some_and(|n| n < first));
            one.append(&mut list.entries);
            list.entries = one;
        }
    }
    if list.entries.len() < 5 {
        // (Or one before, with a real list: "References" may also stand in a note on the supplement.)
        let whole = |r: &References| r.entries.len() >= 10 && r.entries.iter().filter(|e| !e.year.is_empty()).count() * 10 >= r.entries.len() * 7;
        list = headings.iter().skip(1).take(3).map(|h| list_after(doc, &pages, Some(*h))).find(whole).unwrap_or(list);
    }
    if list.numbered {
        let end = list.start.unwrap_or((u32::MAX, 0.0));
        let body = pages.iter().flat_map(|(p, lines)| lines.iter().filter(move |l| *p < end.0 || *p == end.0 && l.bbox[1] >= end.1));
        (list.numbered, list.in_brackets) = way_of_citing(body.map(|l| l.text.as_str()), &list, || {
            let on_page = |p| crate::text::page_glyphs(doc, p).map_or(vec![], |glyphs| superscripts(&glyphs, p).iter().filter_map(|run| raised_numbers(run)).flatten().collect::<Vec<u32>>());
            let all: std::collections::HashSet<u32> = crate::text::by_page(1..=n.min(end.0), on_page).into_iter().flatten().collect();
            list.entries.iter().filter(|e| e.number.is_some_and(|n| all.contains(&n))).count()
        });
    }
    list
}

/// Whether a paper with a numbered list cites by number, and that in brackets: some with one cite by
/// name and year, "(Sharma et al., 2018)". `raised` counts the entries cited by raised numbers: those
/// papers have numbers in brackets too, of their equations.
fn way_of_citing<'a>(body: impl Iterator<Item = &'a str>, list: &References, raised: impl FnOnce() -> usize) -> (bool, bool) {
    let names = References { numbered: false, ..list.clone() };
    let (mut by_name, mut by_number) = (vec![false; list.entries.len()], vec![false; list.entries.len()]);
    for line in body {
        for (seen, refs) in [(&mut by_name, &names), (&mut by_number, list)] {
            for i in citations_in(line, refs).into_iter().flat_map(|c| c.2) {
                seen[i] = true;
            }
        }
    }
    let count = |v: &[bool]| v.iter().filter(|c| **c).count();
    let (names, numbers, all) = (count(&by_name), count(&by_number), list.entries.len());
    (names * 10 < all * 3 || names <= 2 * numbers, numbers * 2 >= all && numbers > 2 * raised())
}

/// The list under the heading `headed` (page, line), or one without a heading of its own.
fn list_after(doc: &Document, pages: &[(u32, Vec<TextLine>)], headed: Option<(u32, usize)>) -> References {
    let ids = doc.get_pages();
    let last = |is: &dyn Fn(&str) -> bool| pages.iter().rev().find_map(|(p, lines)| lines.iter().rposition(|l| is(&l.text)).map(|i| (*p, i)));
    let run_in = last(&|t| run_in_heading(t).is_some()).filter(|r| headed.is_none_or(|h| *r > h));
    let unheaded = if headed.is_none() && run_in.is_none() { unheaded_list(pages).or_else(|| unheaded_authors(pages)) } else { None };
    let Some((hp, hi)) = run_in.or(headed).or(unheaded) else {
        return References::default();
    };
    let heading = &pages[(hp - 1) as usize].1[hi];
    let start_top = heading.bbox[3];
    let frame = |p: u32| crate::stamp::page_frame(doc, ids[&p]).0; // what is shown of the sheet
    let middle = (frame(hp)[0] + frame(hp)[2]) / 2.0;
    let column = Some(heading.bbox[0]).filter(|x| *x > middle - 10.0);
    // Lines after the heading, without running headers and footers (top / bottom 6 % of a page).
    // (Of the whole sheet; 4 % of what is shown, where much of the sheet is cut off.)
    let band = |p: u32| {
        let f = frame(p);
        let m = crate::inspect::page_box(doc, ids[&p], b"MediaBox").unwrap_or(f);
        let cut = m[3] - m[1] > f[3] - f[1] + 20.0;
        let (b, edge) = if cut { (f, 0.04) } else { (m, 0.06) };
        (b[1] + (b[3] - b[1]) * edge, b[3] - (b[3] - b[1]) * edge)
    };
    // A manuscript's margin line numbers are not reference numbers.
    let margin: std::collections::HashMap<u32, Vec<f64>> =
        pages.iter().filter(|(p, _)| *p >= hp).map(|(p, _)| (*p, crate::peerreview::line_numbers(doc, *p).into_iter().map(|n| n.1).collect())).collect();
    let is_line_number = |p: u32, l: &TextLine| {
        l.text.chars().all(|c| c.is_ascii_digit()) && margin.get(&p).is_some_and(|ys| ys.iter().any(|y| (y - (l.bbox[1] + l.bbox[3]) / 2.0).abs() < 1.0))
    };
    let centred = headed == Some((hp, hi));
    let mut first = if run_in.is_some() || unheaded.is_some() { hi } else { hi + 1 };
    // A heading centred over its list starts further right, so it was read after it.
    if headed == Some((hp, hi)) {
        let lines = &pages[(hp - 1) as usize].1;
        let below = |l: &TextLine| l.bbox[3] < heading.bbox[1] + 3.0 && l.bbox[0] < heading.bbox[2] && l.bbox[2] > heading.bbox[0];
        // Under a heading across two columns, the first line of the left one.
        let top = lines.iter().filter(|l| below(l)).map(|l| l.bbox[3]).fold(f64::MIN, f64::max);
        if let Some(i) = lines.iter().position(|l| below(l) && l.bbox[3] > top - 1.5 * l.size) {
            first = first.min(i);
        }
    }
    let mut body: Vec<(u32, TextLine)> = pages
        .iter()
        .filter(|(p, _)| *p >= hp)
        .flat_map(|(p, lines)| lines.iter().enumerate().filter(move |(i, _)| *p > hp || *i >= first).map(move |(_, l)| (*p, l)))
        .filter(|(p, l)| {
            let (lo, hi) = band(*p);
            // Text above a heading centred in its column, which was read after it, is not the list.
            let above = *p == hp && l.bbox[1] > start_top && l.bbox[0] < heading.bbox[2] + 20.0 && l.bbox[2] > heading.bbox[0] - 20.0;
            l.bbox[1] > lo && l.bbox[3] < hi && !received().is_match(&l.text) && !is_line_number(*p, l) && !is_heading(&l.text) && !is_foreign_heading(&l.text) && !(above && centred)
        })
        .map(|(p, l)| (p, l.clone()))
        .collect();
    if let Some(rest) = body.first().and_then(|(_, l)| run_in_heading(&l.text)).map(str::to_string) {
        body[0].1.text = rest;
    }
    // The notes of the text behind a bibliography are no part of it.
    let notes = |t: &str| matches!(t.trim().trim_end_matches([':', '.']).to_lowercase().as_str(), "notes" | "endnotes" | "end notes" | "notas" | "notas finales" | "notas finais" | "anmerkungen");
    if let Some(end) = body.iter().position(|(_, l)| notes(&l.text)).filter(|i| *i >= 5) {
        body.truncate(end);
    }
    // In a scan, "[5]" may have been read as "(5]" or "[5)".
    if body.iter().take(40).filter(|(_, l)| l.text.starts_with('[')).count() >= 3 {
        for (_, l) in &mut body {
            let t = l.text.trim_start();
            let Some(end) = t.find([']', ')']).filter(|e| (2..=4).contains(e) && t.starts_with(['[', '(']) && t[1..*e].chars().all(|c| c.is_ascii_digit())) else { continue };
            l.text = format!("[{}]{}", &t[1..end], &t[end + 1..]);
        }
    }
    let bracketed = body.first().is_some_and(|(_, l)| l.text.starts_with("[1]"));
    if bracketed {
        body = cut_at_numbers(body);
    }
    if body.is_empty() {
        return References::default();
    }
    let labelled = body.iter().filter(|(_, l)| label_of(&l.text).is_some()).count() >= 5;
    if labelled {
        // A label that hangs left of its entry was read as a line of its own.
        while let Some(i) = body.iter().position(|(_, l)| label_of(&l.text).is_some_and(|(_, rest)| rest.is_empty())) {
            let (p, mark) = body.remove(i);
            let beside = |l: &TextLine| (l.bbox[1] - mark.bbox[1]).abs() < mark.size * 0.5 && l.bbox[0] > mark.bbox[0];
            let Some(j) = body.iter().position(|(q, l)| *q == p && beside(l) && label_of(&l.text).is_none()) else { continue };
            body[j].1.text = format!("{} {}", mark.text.trim(), body[j].1.text.trim());
        }
    }
    // Numbered when the first lines count 1, 2, 3…
    // (A line of a table, "3 3.073 67", is no entry.)
    let words = |t: &str| t.is_empty() || t.chars().filter(|c| c.is_alphabetic()).count() >= 3;
    let entry_number = |t: &str| numbered_prefix(t).filter(|(_, rest)| words(rest)).map(|(n, _)| n);
    // A list that begins at the foot of a page may go on after a table: then all lines count.
    let reach = if body.first().is_some_and(|(_, l)| entry_number(&l.text) == Some(1)) { body.len() } else { 40 };
    let firsts: Vec<u32> = body.iter().filter(|(_, l)| !bracketed || l.text.starts_with('[')).take(reach).filter_map(|(_, l)| entry_number(&l.text)).collect();
    let numbered = !labelled && firsts.len() >= 3 && firsts.windows(2).filter(|w| w[1] == w[0] + 1).count() >= 2;

    let mut entries: Vec<Reference> = Vec::new();
    let push_line = |entries: &mut Vec<Reference>, l: &TextLine| {
        if let Some(e) = entries.last_mut() {
            // "37, 165-" over "204."
            let pages = || e.text.strip_suffix('-').is_some_and(|t| t.ends_with(|c: char| c.is_ascii_digit())) && l.text.trim().starts_with(|c: char| c.is_ascii_digit());
            let line = l.text.trim();
            if doi_goes_on(&e.text, line) || pages() {
                // (With its hyphen, if it has one.)
                e.text.push_str(line);
                return;
            }
            // Names in capitals: "KRO-" "NBERG".
            if e.text.ends_with('-') && line.chars().take(2).filter(|c| c.is_uppercase()).count() == 2 {
                e.text.pop();
                e.text.push_str(line);
                return;
            }
            crate::text::join_line(&mut e.text, line);
        }
    };
    // A table or figure in the middle of a list, or behind it, goes with its caption's lines; so does
    // what a journal prints at the end: "Manuscript received June 19, 2016", "Printed in USA".
    static END: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let end = END.get_or_init(|| regex::Regex::new(r"(?i)^\W*(?:(?:(?:(?:revised|modified|final|original) )?(?:manuscript|version|paper|article) )?(?:version )?(?:received|accepted|revised|handled by|available online)\b.{0,60}$|(?:Fig|Figure|Table)s?\.? S\d+\b|printed in (?:the )?\p{L}+\b|e-?mail alerting services|para citar este|how to cite|cite this (?:article|paper)|como citar)").unwrap());
    let captioned = |l: &TextLine| end.is_match(&l.text) || crate::tables::caption_label(&l.text).or_else(|| crate::figures::caption_label(&l.text)).is_some();
    let mut aside = false;
    if labelled {
        for (p, l) in &body {
            match label_of(&l.text) {
                Some((label, rest)) => entries.push(Reference { number: None, label: label.into(), author: first_surname(rest), year: String::new(), text: l.text.trim().to_string(), page: *p, bbox: l.bbox }),
                None => push_line(&mut entries, l),
            }
        }
    } else if numbered {
        let mut next = firsts[0];
        let mut lines = 0;
        for (p, l) in &body {
            aside |= captioned(l);
            match numbered_prefix(&l.text).filter(|_| !bracketed || l.text.starts_with('[')) {
                // Tolerate a few numbers that could not be read.
                Some((k, rest)) if k >= next && k <= next + 3 && words(rest) => {
                    aside = false;
                    entries.push(Reference { number: Some(k), label: String::new(), author: first_surname(rest), year: String::new(), text: l.text.trim().to_string(), page: *p, bbox: l.bbox });
                    next = k + 1;
                    lines = 0;
                }
                // Without a heading the list shares its pages with the text, which is not part of it.
                _ if aside || unheaded.is_some() && lines > 8 => {}
                _ => {
                    lines += 1;
                    push_line(&mut entries, l);
                }
            }
        }
    } else {
        // Author–year: entries start at the column's left edge, continuation lines are indented.
        // Each column's left edge: where the left edges of a page, in order, leave a gap of more
        // than 40 pt (the middle of the page is no guide: a right column may start before it).
        let mut edges: std::collections::HashMap<u32, Vec<f64>> = std::collections::HashMap::new();
        for (p, l) in &body {
            edges.entry(*p).or_default().push(l.bbox[0]);
        }
        for xs in edges.values_mut() {
            *xs = column_starts(std::mem::take(xs));
        }
        let left_of = |p: u32, x: f64| edges[&p].iter().rev().find(|s| **s <= x + 0.5).copied().unwrap_or(x);
        // Lists without hanging indents (manuscripts) are told apart by the authors alone.
        let count = |re: &regex::Regex| body.iter().filter(|(p, l)| (l.bbox[0] - left_of(*p, l.bbox[0])).abs() < 2.5 && re.is_match(l.text.trim())).count();
        let author_start = if count(initials_start()) > count(author_start()).max(2) { initials_start() } else { author_start() };
        let strict = body.iter().filter(|(_, l)| author_start.is_match(l.text.trim())).count() >= 3;
        // Where the entries plainly hang (their other lines are indented), or stand further apart than
        // their lines do, that tells where they begin: "Krótki rys działalności…" has no author.
        let indented = body.iter().filter(|(p, l)| (2.5..60.0).contains(&(l.bbox[0] - left_of(*p, l.bbox[0])))).count();
        let hanging = indented * 4 >= body.len() && indented * 10 <= body.len() * 9;
        let step = |i: usize| {
            let ((p, a), (q, b)) = (body.get(i.checked_sub(1)?)?, body.get(i)?);
            Some(a.bbox[1] - b.bbox[1]).filter(|d| p == q && *d > 0.0 && *d < 4.0 * b.size && (a.bbox[0] - b.bbox[0]).abs() < 40.0)
        };
        let mut steps: Vec<f64> = (1..body.len()).filter_map(step).collect();
        steps.sort_by(f64::total_cmp);
        let pitch = steps.get(steps.len() / 4).copied().unwrap_or(f64::MAX);
        let wide = steps.iter().filter(|d| **d > pitch * 1.3).count();
        let authors: Vec<f64> = (0..body.len()).filter(|i| author_start.is_match(body[*i].1.text.trim())).filter_map(step).collect();
        let spaced = !hanging && wide >= 5 && wide * 5 >= steps.len() && authors.iter().filter(|d| **d > pitch * 1.3).count() * 10 >= authors.len() * 4;
        // Entries that only their place tells.
        let mut unnamed: Vec<usize> = Vec::new();
        for (i, (p, l)) in body.iter().enumerate() {
            // The list ends at the figure captions or an appendix that may follow it.
            let t = l.text.trim().to_lowercase();
            if ["figure captions", "list of figures", "list of tables", "table captions", "appendix", "supplementary"].iter().any(|h| t.starts_with(h)) {
                break;
            }
            let left = left_of(*p, l.bbox[0]);
            let at_left = (l.bbox[0] - left).abs() < 2.5 && l.text.chars().next().is_some_and(|c| c.is_uppercase());
            // (After a comma or "and" the authors go on: a manuscript's list may have no hanging indents.)
            let authors_go_on = entries.last().is_some_and(|e| year_in(&e.text).is_empty() && [",", "-", " and", " &"].iter().any(|w| e.text.ends_with(w)));
            let named = author_start.is_match(l.text.trim()) || bare_initials_start().is_match(l.text.trim());
            let complete = || entries.last().is_some_and(|e| e.text.ends_with(['.', ')', ']', '/']) || e.text.ends_with(|c: char| c.is_ascii_digit()));
            let starts = match step(i) {
                Some(d) if spaced => at_left && (d > pitch * 1.3 && (named || complete()) || named && complete()),
                _ if hanging && !aside => at_left && !authors_go_on && (!strict || named || complete()),
                _ => at_left && !authors_go_on && (!strict && !aside || named),
            };
            let caption = captioned(l);
            aside = caption || aside && !starts;
            if aside {
                continue;
            }
            // (The one before must be complete: a year may also begin the second line of an entry.)
            let t = l.text.trim();
            let bare = t.starts_with(|c: char| c.is_ascii_digit()); // "1978. Title", the dash drawn as a line
            let again = same_author().is_match(t) && entries.last().is_some_and(|e| !year_in(&e.text).is_empty() && (!bare && e.text.ends_with('.') || e.text.trim_end_matches('.').ends_with(|c: char| c.is_ascii_digit())));
            if again {
                let author = entries.last().map(|e| e.author.clone()).unwrap_or_default();
                entries.push(Reference { number: None, label: String::new(), author, year: String::new(), text: l.text.trim().to_string(), page: *p, bbox: l.bbox });
            } else if starts || entries.is_empty() {
                if !named {
                    unnamed.push(entries.len());
                }
                entries.push(Reference { number: None, label: String::new(), author: first_surname(&l.text), year: String::new(), text: l.text.trim().to_string(), page: *p, bbox: l.bbox });
            } else {
                push_line(&mut entries, l);
            }
        }
        // Without a year it is the rest of the one before: "American Mineralogist, 98, 859–869." on a new page.
        for i in unnamed.into_iter().rev().filter(|i| *i > 0) {
            if reference_year(&entries[i].text).is_empty() && !["n.d.", "http", "(18", "(17"].iter().any(|w| entries[i].text.contains(w)) {
                let rest = entries.remove(i).text;
                crate::text::join_line(&mut entries[i - 1].text, &rest);
            }
        }
        // A list without hanging indents: one "entry" per line is meaningless, so give up.
        if entries.len() > body.len() * 9 / 10 && body.len() > 10 {
            entries.clear();
        }
    }
    // After the last one the text of the next article may follow, or the end of the page.
    if let (Some(longest), true) = (entries.iter().rev().skip(1).map(|e| e.text.chars().count()).max(), entries.len() > 5) {
        let last = &mut entries.last_mut().expect("more than five").text;
        if let Some((cut, _)) = last.char_indices().nth(longest * 2) {
            last.truncate(last[..cut].rfind(' ').unwrap_or(cut));
        }
        if let Some(cut) = ["Acknowledg", "ACKNOWLEDG", "Supplementary Information"].iter().filter_map(|w| last.find(w)).filter(|c| *c > 30).min() {
            last.truncate(last[..cut].trim_end().len());
        }
    }
    for e in &mut entries {
        close_doi_gaps(&mut e.text);
        e.year = reference_year(&e.text);
    }
    linked_dois(doc, &body, &mut entries);
    // Without a heading, only a list whose entries mostly carry a year (not a figure's labels).
    if unheaded.is_some() && entries.iter().filter(|e| !e.year.is_empty()).count() * 10 < entries.len() * 7 {
        return References::default();
    }
    References { entries, numbered, in_brackets: false, start: Some((hp, start_top)), column }
}

/// The DOI the publisher linked an entry to, for those that print none ("[CrossRef]" in MDPI's
/// journals, links over the whole entry in others), put at its end.
fn linked_dois(doc: &Document, body: &[(u32, TextLine)], entries: &mut [Reference]) {
    let mut links: Option<(u32, Vec<([f64; 4], String)>)> = None;
    let mut k = 0;
    for (p, l) in body {
        if entries.get(k + 1).is_some_and(|e| e.page == *p && e.bbox == l.bbox) {
            k += 1;
        }
        let Some(e) = entries.get_mut(k) else { return };
        // (Text after the list is in no entry.)
        let start: String = l.text.trim().chars().take(12).collect();
        if crate::reference::reference_doi(&e.text).is_some() || !e.text.contains(start.trim_end_matches('-')) {
            continue;
        }
        if links.as_ref().is_none_or(|(of, _)| of != p) {
            let dois = crate::outline::page_links(doc, *p).into_iter().filter_map(|(r, to)| match to {
                crate::outline::LinkTo::Web(u) if u.to_lowercase().contains("doi.org/10.") => {
                    static ESC: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
                    let esc = ESC.get_or_init(|| regex::Regex::new("%([2-7][0-9A-Fa-f])").unwrap());
                    let u = esc.replace_all(&u, |c: &regex::Captures| u8::from_str_radix(&c[1], 16).map_or(' ', char::from).to_string());
                    crate::reference::find_doi(&u).map(|d| (r, d))
                }
                _ => None,
            });
            links = Some((*p, dois.collect()));
        }
        let on = |r: &[f64; 4]| {
            let (x, y) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            l.bbox[0] <= x && x <= l.bbox[2] && l.bbox[1] <= y && y <= l.bbox[3]
        };
        if let Some((_, d)) = links.iter().flat_map(|(_, v)| v).find(|(r, _)| on(r)) {
            let kept = e.text.trim_end_matches(|c: char| c == ' ').trim_end_matches("[PubMed]").trim_end().trim_end_matches("[CrossRef]").trim_end().len();
            e.text.truncate(kept);
            e.text.push_str(&format!(" https://doi.org/{d}"));
        }
    }
}

/// Whether the DOI at the end of a line goes on at the start of the next ("10.1016/j.pepi." over
/// "2010.02.002."): cut there, it would be another paper's or nobody's.
fn doi_goes_on(line: &str, next: &str) -> bool {
    let last = line.rsplit(' ').next().unwrap_or(line);
    let next = next.split(' ').next().unwrap_or(next);
    let more = next.starts_with(|c: char| c.is_ascii_alphanumeric());
    if last.ends_with("doi.") && next.starts_with("org/") || last.ends_with("doi.org/") && next.starts_with("10.") {
        return true;
    }
    // Springer's, set with spaces to break it at: "https:// doi. org/ 10. 1111/j. 1525-".
    if line.ends_with('-') && next.starts_with(|c: char| c.is_ascii_digit()) && line.rfind("https:// doi. org/ 10. ").is_some_and(|i| line.len() - i < 60) {
        return true;
    }
    let Some(at) = last.find("10.").filter(|at| *at == 0 || last[..*at].ends_with(['/', ':'])) else { return false };
    let doi = &last[at..];
    let Some((_, name)) = doi.split_once('/') else { return more && doi == "10." && next.contains('/') };
    // "10.1130/0091-7613(2002)030<0231:FWS>2.0.CO;2", broken before, in or after its "<…>".
    if next.starts_with('<') && name.ends_with(|c: char| c.is_ascii_digit()) || name.contains('<') && more && (!name.contains('>') || name.ends_with('>')) {
        return true;
    }
    let numbers = name.split('.').filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())).count();
    match last.chars().last() {
        Some('/' | '-' | '_' | '(') => more,
        // A full stop may end the reference: it goes on when the DOI has no number yet, or is
        // Elsevier's "j.epsl.2014.01.056" without all of its three.
        Some('.') => next.starts_with(|c: char| c.is_ascii_digit()) && (!name.contains(|c: char| c.is_ascii_digit()) || name.starts_with("j.") && numbers < 3),
        _ => next.starts_with('.') && next[1..].starts_with(|c: char| c.is_ascii_digit()),
    }
}

/// Springer prints a reference's DOI with spaces to break it at ("https:// doi. org/ 10. 1016/j.
/// gca. 2012. 12. 021"): closes them, up to a word that is not part of it, or the year after it.
fn close_doi_gaps(text: &mut String) {
    let Some(at) = text.find("https:// doi. org/ 10. ") else { return };
    let tail = text.split_off(at);
    let mut words = tail.split(' ').peekable();
    let year = |w: &str| w.starts_with('(') && w.trim_end_matches(['.', ',', ';']).len() == 6 && !year_in(w).is_empty();
    while let Some(w) = words.next_if(|w| !year(w) && (w.len() < 6 || !w.chars().all(char::is_alphabetic))) {
        text.push_str(w);
    }
    for w in words {
        text.push(' ');
        text.push_str(w);
    }
}

/// One line as a string, with the glyph behind every character.
pub(crate) fn line_string<'a>(line: &[&'a Glyph]) -> (String, Vec<&'a Glyph>) {
    let mut s = String::new();
    let mut map = Vec::new();
    let visible = crate::text::word_gap(line);
    let mut starts = Vec::new();
    for (i, g) in line.iter().enumerate() {
        if i > 0 && g.starts_word(line[i - 1], crate::text::gap_before(line, i), visible) {
            starts.push(s.len());
            s.push(' ');
            map.push(line[i - 1]);
        }
        starts.push(s.len());
        for c in g.text.chars() {
            s.push(c);
            map.push(*g);
        }
    }
    // Arabic, Persian and Hebrew: as they are read, not from left to right.
    if s.contains(crate::text::is_rtl) {
        let parts: Vec<&str> = starts.iter().zip(starts.iter().skip(1).chain([&s.len()])).map(|(a, b)| &s[*a..*b]).collect();
        let before: Vec<usize> = parts.iter().scan(0, |n, p| { let at = *n; *n += p.chars().count(); Some(at) }).collect();
        map = crate::text::reading_order(&parts).into_iter().flat_map(|i| map[before[i]..before[i] + parts[i].chars().count()].to_vec()).collect();
        s = crate::text::as_written(&parts);
    }
    (s, map)
}

pub(crate) fn union(gs: &[&Glyph]) -> [f64; 4] {
    gs.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, g| [a[0].min(g.bbox[0]), a[1].min(g.bbox[1]), a[2].max(g.bbox[2]), a[3].max(g.bbox[3])])
}

/// Numbers in "12", "3, 5", "9–12", "27,28".
fn number_list(inner: &str) -> Option<Vec<u32>> {
    // (With the page meant: "[24, с. 654]", "[3, p. 12–15; 7]".)
    static PAGE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // Mathematicians: "[6, Section 4.2]", "[10, Theorem 1.3; 12]".
    let page = PAGE.get_or_init(|| regex::Regex::new(r"(\d)\s*[,:]\s*(?:(?:[сcpsσ]|pp|стор|стр|pág|str|ss)\.\s*\d+(?:\s*[–-]\s*\d+)?|(?:§|(?:Section|Sect|Sec|Proposition|Prop|Theorem|Thm|Lemma|Corollary|Cor|Definition|Def|Chapter|Chap|Ch|Example|Remark|Appendix|App|Eq|Equation|Fig|Figure|Table|Page|page|Part|Kapitel|Satz)s?\b)[^;]*)").unwrap());
    let inner = page.replace_all(inner, "$1");
    // (Mistyped: "[13. 14, 15]".)
    let inner = if inner.contains(',') { inner.replace(". ", ", ") } else { inner.into_owned() };
    let mut out = Vec::new();
    for part in inner.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        // Some of Elsevier's fonts say "e" or "^" for their dash ("[8e11]").
        if let Some((a, b)) = part.split_once(['–', '-', '—', '‐', '‑', '−', 'e', '^']) {
            let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            if b < a || b - a > 60 {
                return None;
            }
            out.extend(a..=b);
        } else {
            out.push(part.parse().ok()?);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The numbers of a run found by `superscripts`.
fn raised_numbers(run: &[&Glyph]) -> Option<Vec<u32>> {
    let text: String = run.iter().map(|g| g.text.as_str()).collect();
    number_list(text.trim_end_matches([',', '–', '-', '—']))
}

/// Superscript numbers on a page ("Mars¹⁻³", "fall⁵,⁶" in Nature-style papers): runs of small
/// digits raised above the glyph just before them. Found glyph by glyph rather than per line,
/// since a raised number can be grouped with the line above. Not unit exponents (µm², m²/s),
/// ion charges (Fe²⁺) or the affiliation numbers of an author list.
fn superscripts(glyphs: &[Glyph], page: u32) -> Vec<Vec<&Glyph>> {
    let mid = |g: &Glyph| (g.bbox[1] + g.bbox[3]) / 2.0;
    let digit = |g: &Glyph| !g.text.is_empty() && g.text.chars().all(|c| c.is_ascii_digit());
    let num_part = |g: &Glyph| !g.text.is_empty() && g.text.chars().all(|c| c.is_ascii_digit() || ",–-—‑".contains(c));
    // Raised by a third to a half of the letters' size; the "3" of "SiO₃" in the line above stands higher.
    let raised = |g: &Glyph, h: &Glyph| g.size < h.size * 0.85 && mid(g) > mid(h) + h.size * 0.12 && (g.bbox[1] + g.size * 0.2) - (h.bbox[1] + h.size * 0.2) < h.size * 0.65;
    // The glyph just left of `g`: of the same size on its baseline, or (a host) larger and lower.
    let left_of = |g: &Glyph, same_size: bool| -> Option<&Glyph> {
        glyphs
            .iter()
            .filter(|h| !std::ptr::eq(*h, g) && !h.text.trim().is_empty())
            .filter(|h| {
                let d = g.bbox[0] - h.bbox[2];
                // (A citation may stand behind a space: "color. ²³,²⁴".)
                let near = d > -0.5 && d < h.size.max(g.size) * if same_size { 0.3 } else { 0.6 };
                near && if same_size {
                    (h.size - g.size).abs() < g.size * 0.15 && (mid(h) - mid(g)).abs() < g.size * 0.3
                } else {
                    raised(g, h)
                }
            })
            .min_by(|a, b| (g.bbox[0] - a.bbox[2]).abs().total_cmp(&(g.bbox[0] - b.bbox[2]).abs()))
    };
    let next_of = |g: &Glyph| -> Option<&Glyph> {
        glyphs
            .iter()
            .filter(|h| !std::ptr::eq(*h, g) && !h.text.trim().is_empty() && (h.size - g.size).abs() < g.size * 0.15 && (mid(h) - mid(g)).abs() < g.size * 0.3)
            // ("athletes⁶, ³⁴, ³⁵": with spaces behind the commas.)
            .filter(|h| h.bbox[0] - g.bbox[2] > -0.5 && h.bbox[0] - g.bbox[2] < g.size * if g.text == "," { 0.7 } else { 0.3 })
            .min_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]))
    };
    let word_before = |host: &Glyph| -> String {
        let mut w = vec![host.text.as_str()];
        let mut cur = host;
        while let Some(p) = left_of(cur, true).filter(|p| p.text.chars().all(char::is_alphabetic) && cur.bbox[0] - p.bbox[2] < cur.size * 0.18) {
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
            .filter(|h| !std::ptr::eq(*h, g) && !h.text.trim().is_empty() && raised(g, h))
            .filter(|h| h.bbox[0] - g.bbox[2] > -0.5 && h.bbox[0] - g.bbox[2] < h.size * 0.5)
            .min_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]))
    };
    for g in glyphs.iter().filter(|g| digit(g)) {
        let behind_comma = || glyphs.iter().any(|h| h.text == "," && (h.size - g.size).abs() < g.size * 0.15 && (mid(h) - mid(g)).abs() < g.size * 0.5 && g.bbox[0] - h.bbox[2] > -0.5 && g.bbox[0] - h.bbox[2] < g.size * 0.7 && left_of(h, true).is_some_and(digit));
        // (Or behind a sign: "mol⁻¹".)
        if left_of(g, true).is_some() || behind_comma() && left_of(g, false).is_none() {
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
        let word_of = |h: &Glyph| if h.bbox[2] <= g.bbox[0] + 0.5 && h.text.chars().all(char::is_alphabetic) { word_before(h) } else { String::new() };
        let word = word_of(host);
        let unit = ["m", "cm", "mm", "km", "µm", "μm", "um", "nm", "s", "g", "kg", "l", "sin", "cos", "tan", "log", "ln", "exp"].contains(&word.as_str());
        let one = run.iter().all(|g| digit(g));
        let small = run.len() == 1;
        // "10⁵"; "R²", "πR²", "χ²", "Å³"; "¹⁸O", "¹Department" (a citation has a space behind it, or starts a line in small letters).
        let ten = || host.text == "0" && left_of(host, true).is_some_and(|h| h.text == "1");
        let symbol = word.chars().count() == 1 || word.chars().any(|c| matches!(c, '\u{370}'..='\u{3ff}' | '\u{c5}' | '\u{212b}')) && word.chars().count() < 4;
        let before_capital = || after(run[run.len() - 1]).filter(|h| line_start || h.bbox[0] - run[run.len() - 1].bbox[2] < h.size * 0.12).is_some_and(|h| h.text.starts_with(char::is_uppercase));
        // (But "at 1350 °C²³".)
        if !charge && !(small && (unit || symbol)) && !(one && (ten() || before_capital())) {
            // ("heated.²": the word before the full stop.)
            let word = if ".,;:)".contains(host.text.as_str()) { left_of(host, true).map_or(String::new(), word_of) } else { word };
            runs.push((run, word, mid(host)));
        }
    }
    // An author list: several names on one line, each followed by its affiliation number; not
    // "by Apollo¹³ and Luna¹⁴", nor what stands in the other column of the page.
    let named = |y: f64| runs.iter().filter(|(_, w, m)| (m - y).abs() < 2.0 && w.starts_with(char::is_uppercase)).count();
    let keep: Vec<bool> = runs.iter().map(|(_, w, m)| named(*m) < if page == 1 { 2 } else { 3 } || w.starts_with(char::is_lowercase)).collect();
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

/// Citations in a piece of text: first and last character, and what they point to.
/// Where `text` cites `year` ("1993b"): also as one of several, "1993a, b", "1993a–c", "1993a and b".
/// Gives the start of the year and the end of its letter.
pub(crate) fn cited_year(text: &str, year: &str) -> Option<(usize, usize)> {
    let digits = year.get(..4).filter(|d| d.bytes().all(|b| b.is_ascii_digit()));
    let (Some(digits), Some(wanted), true) = (digits, year.chars().nth(4), year.len() == 5) else {
        return text.find(year).map(|p| (p, p + year.len()));
    };
    text.match_indices(digits).find_map(|(p, _)| {
        let mut at = p + 4;
        let mut last: Option<char> = None;
        loop {
            let rest = &text[at..];
            let sep = rest.trim_start_matches([' ', ',', '&', '–', '-']);
            let sep = sep.strip_prefix("and ").unwrap_or(sep);
            let gap = &rest[..rest.len() - sep.len()];
            let mut c = sep.chars();
            // A letter alone, after the one before it in the alphabet's order.
            let l = c.next().filter(|l| l.is_ascii_lowercase() && (last.is_some() || gap.is_empty()) && last.is_none_or(|b| b < *l))?;
            if c.next().is_some_and(char::is_alphanumeric) {
                return None;
            }
            at += gap.len() + 1;
            if l == wanted || gap.contains(['–', '-']) && last.is_some_and(|b| b < wanted) && wanted < l {
                return Some((p, at));
            }
            last = Some(l);
        }
    })
}

fn citations_in(s: &str, refs: &References) -> Vec<(usize, usize, Vec<usize>)> {
    let mut out = Vec::new();
    if refs.numbered {
        let by_number = |n: u32| refs.entries.iter().position(|e| e.number == Some(n));
        // "ref. 37", "refs 43–45" written in the text.
        for m in ref_word().find_iter(s) {
            let nums_at = m.as_str().find(|c: char| c.is_ascii_digit()).unwrap_or(0);
            let Some(nums) = number_list(&m.as_str()[nums_at..]) else { continue };
            let idx: Vec<usize> = nums.iter().filter_map(|n| by_number(*n)).collect();
            if idx.len() == nums.len() {
                out.push((s[..m.start()].chars().count(), s[..m.end()].chars().count() - 1, idx));
            }
        }
        let chars: Vec<char> = s.chars().collect();
        // (In a line written from right to left the brackets are turned round: "]9[".)
        let rtl = chars.iter().any(|c| crate::text::is_rtl(*c));
        for (ci, open) in chars.iter().enumerate() {
            let close = match open {
                ']' if rtl => '[',
                '[' => ']',
                '(' => ')',
                _ => continue,
            };
            let Some(cj) = chars[ci + 1..].iter().position(|c| *c == close).map(|k| ci + 1 + k) else { continue };
            let inner: String = chars[ci + 1..cj].iter().collect();
            // "(ref. 4)", "(refs 4,5)" as well as "(4)".
            let t = inner.trim();
            let t = ["refs.", "refs", "ref.", "ref"].iter().find_map(|p| t.strip_prefix(p)).unwrap_or(t);
            let Some(nums) = number_list(t) else { continue };
            let idx: Vec<usize> = nums.iter().filter_map(|n| by_number(*n)).collect();
            // "(2004)" or "(1)" style numbers that are not references are ignored. (One entry of a
            // long list may be missing: "[2–6, 8, 9]".)
            if (idx.len() == nums.len() || nums.len() > 2 && idx.len() * 2 > nums.len()) && !(nums.len() == 1 && nums[0] > 1800) {
                out.push((ci, cj, idx));
            }
        }
        return out;
    }
    // "[Zim89, p. 67]", "[DH80, Zim89]".
    if refs.entries.iter().any(|e| !e.label.is_empty()) {
        let chars: Vec<char> = s.chars().collect();
        for (ci, _) in chars.iter().enumerate().filter(|(_, c)| **c == '[') {
            let Some(cj) = chars[ci + 1..].iter().position(|c| *c == ']').map(|k| ci + 1 + k) else { continue };
            let inner: String = chars[ci + 1..cj].iter().collect();
            let idx: Vec<usize> = inner.split([',', ';']).filter_map(|t| refs.entries.iter().position(|e| e.label == t.trim())).collect();
            if !idx.is_empty() {
                out.push((ci, cj, idx));
            }
        }
        return out;
    }
    let lower = plain(s);
    for (k, e) in refs.entries.iter().enumerate() {
        let letters = e.author.chars().count();
        if letters < 2 || e.year.is_empty() {
            continue;
        }
        // "De Carli" is also printed "DeCarli".
        let joined = Some(e.author.replace(' ', "")).filter(|j| *j != e.author);
        for name in std::iter::once(&e.author).chain(&joined) {
            let mut from = 0;
            while let Some(pos) = lower[from..].find(name.as_str()) {
                let a = from + pos;
                from = a + name.len();
                let ci = lower[..a].chars().count();
                // Not inside a longer word; the raised letter of a table's note may touch the name ("kAshida").
                let mut before = lower[..a].chars().rev();
                let touches = before.next().is_some_and(char::is_alphabetic);
                let upper = || s.chars().nth(ci).is_some_and(char::is_uppercase) && s.chars().nth(ci - 1).is_some_and(char::is_lowercase);
                if touches && (before.next().is_some_and(char::is_alphabetic) || !upper()) {
                    continue;
                }
                // The year within 40 characters (e.g. "Sharp et al. (1999)", "Sharp and Chen 1999").
                let mut we = (from + 40).min(lower.len());
                while !lower.is_char_boundary(we) {
                    we -= 1;
                }
                let Some((yp, ye)) = cited_year(&lower[from..we], &e.year) else { continue };
                let end = from + ye;
                // "1999a" must not match a citation of "1999b".
                if e.year.len() == 4 && lower[end..].chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
                    continue;
                }
                // "Ma" and "Hu" are also a unit and the start of words: only a plain citation counts.
                if letters < 3 && !(s.chars().nth(ci).is_some_and(char::is_uppercase) && between_name_and_year().is_match(&lower[from..from + yp])) {
                    continue;
                }
                out.push((ci, lower[..end].chars().count() - 1, vec![k]));
            }
        }
    }
    out
}

/// What may stand between a surname and its year: "et al.", "and Sharp", other years.
fn between_name_and_year() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^(?:\s+et\.?\s+al\.?|\s+(?:and|&)\s+[^\s,(]+(?:\s[^\s,(]+)?)?[\s,(\[]*(?:(?:19|20)\d\d[a-z]?[,\s]+)*$").unwrap())
}

/// The line under `part` in its column: same size of text, starting or ending near it.
fn line_below<'a>(lines: &[Vec<&'a Glyph>], li: usize, part: &[&Glyph]) -> Option<Vec<&'a Glyph>> {
    let b = union(part);
    let size = part[0].size;
    lines[li + 1..].iter().take(4).flat_map(|l| cells(l)).find(|c| {
        let n = union(c);
        n[0] < b[2] && n[2] > b[0] && (n[0] - b[0]).abs() < 3.0 * size && (c[0].size - size).abs() < 0.5 && b[1] - n[1] > 0.5 * size && b[1] - n[1] < 2.2 * size
    })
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
        for run in if refs.in_brackets { vec![] } else { superscripts(&glyphs, page) } {
            let Some(nums) = raised_numbers(&run) else { continue };
            let idx: Vec<usize> = nums.iter().filter_map(|n| refs.entries.iter().position(|e| e.number == Some(*n))).collect();
            // (Of a long run one entry may be missing from the list, as above.)
            if idx.len() == nums.len() || nums.len() > 2 && idx.len() * 2 > nums.len() {
                out.push(Spot { bbox: union(&run), refs: idx });
            }
        }
    }
    let before = out.len();
    if refs.start.is_none_or(|(hp, _)| page <= hp) {
        let lines = crate::text::glyph_lines(&glyphs);
        for (li, line) in lines.iter().enumerate() {
            let (s, map) = line_string(line);
            for (ci, cj, idx) in citations_in(&s, refs) {
                if cj < map.len() {
                    out.push(Spot { bbox: union(&map[ci..=cj]), refs: idx });
                }
            }
            // Citations broken across two lines of a column ("Floran et / al., 1978").
            for part in cells(line) {
                let Some(next) = line_below(&lines, li, &part) else { continue };
                let (mut s, mut map) = line_string(&part);
                let (s2, map2) = line_string(&next);
                if s.ends_with('-') && !refs.numbered {
                    // (Not that of "Peucker-" "Ehrenbrink".)
                    if !s2.starts_with(char::is_uppercase) {
                        s.pop();
                        map.pop();
                    }
                } else if !s.ends_with(' ') {
                    s.push(' ');
                    map.push(part[part.len() - 1]);
                }
                let first = map.len();
                s.push_str(&s2);
                map.extend(map2);
                for (ci, cj, idx) in citations_in(&s, refs) {
                    if ci < first && cj >= first && cj < map.len() {
                        let parts = [union(&map[ci..first]), union(&map[first..=cj])];
                        let over = |a: &[f64; 4], b: &[f64; 4]| a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1];
                        if !out.iter().any(|o| o.refs == idx && parts.iter().any(|p| over(p, &o.bbox))) {
                            out.extend(parts.map(|bbox| Spot { bbox, refs: idx.clone() }));
                        }
                    }
                }
            }
        }
    }
    // Not inside the reference list itself.
    if let Some((_, top)) = refs.start.filter(|(hp, _)| *hp == page) {
        let mut i = 0;
        out.retain(|s| {
            i += 1;
            i <= before || s.bbox[3] > top + 1.0 || refs.column.is_some_and(|x| s.bbox[2] < x)
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "[CrossRef]" with the DOI in its link only.
    #[test]
    fn dois_of_the_publishers_links_belong_to_their_entries() {
        let mut p2 = vec![("References".to_string(), 0.1, 0.1), ("204.".to_string(), 0.12, 0.355)];
        for i in 1..=8 {
            let end = if i == 8 { "18, 165-" } else { "45, 11. [CrossRef]" };
            p2.push((format!("{i}. Author, A.B.; Other, C. A title. J. Petrol. 200{i}, {end}"), 0.1, 0.1 + 0.03 * i as f64));
        }
        let mut doc = doc_with(&[], &p2.iter().map(|(t, x, y)| (t.as_str(), *x, *y)).collect::<Vec<_>>());
        for i in [2, 5] {
            let b = reference_list(&doc).entries[i].bbox;
            let url = format!("http://dx.doi.org/10.1130/0091-7613(2002)03{i}%3C0231:FWS%3E2.0.CO;2");
            crate::annotations::add_link(&mut doc, 2, ((b[2] - 30.0) / 500.0, 1.0 - b[3] / 700.0), (b[2] / 500.0, 1.0 - b[1] / 700.0), &crate::annotations::LinkTarget::Url(url)).unwrap();
        }
        let refs = reference_list(&doc);
        assert_eq!(refs.entries.len(), 8);
        for (i, e) in refs.entries.iter().enumerate() {
            let doi = [2, 5].contains(&i).then(|| format!("10.1130/0091-7613(2002)03{i}<0231:FWS>2.0.CO;2"));
            assert_eq!(crate::reference::reference_doi(&e.text), doi, "{}", e.text);
            assert_eq!(e.text.contains("18, 165-204."), i == 7, "{}", e.text);
        }
    }

    /// The list ends two lines into the right column.
    #[test]
    fn the_last_lines_of_a_list_stand_in_a_column_of_their_own() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let style = crate::stamp::TextStyle { size: 9.0, ..Default::default() };
        let mut put = |x: f64, y: f64, t: &str| crate::stamp::add_text_at(&mut doc, 1, x / 600.0, y / 800.0, t, &style).unwrap();
        for i in 0..8 {
            put(50.0, 80.0 + 24.0 * i as f64, &format!("Author{i} AB (200{i}) The title of a paper on minerals"));
            put(58.0, 92.0 + 24.0 * i as f64, &format!("that goes on. J Petrol {i}:1–9"));
        }
        put(320.0, 80.0, "pelitic rocks of the allochthon. US Geol");
        put(320.0, 92.0, "Surv Prof Pap 1113");
        let lines: Vec<String> = column_lines(&doc, 1).into_iter().map(|l| l.text).collect();
        assert_eq!(lines.len(), 18);
        assert!(lines[15].ends_with("7:1–9") && lines[16].starts_with("pelitic"), "{lines:?}");
    }

    #[test]
    fn dois_go_on_over_a_line() {
        for (a, b) in [
            ("8–153. http://dx.doi.org/10.1016/j.pepi.", "2010.02.002."),
            ("186. http://dx.doi.org/10.1016/j.epsl.2014.", "01.056."),
            ("doi:10.1016/S0031-", "9201(02)00063-8."),
            ("380. http://dx.doi.org/10.1038/", "nature03825."),
            ("m. 79. http://dx.doi.org/10.", "1063/1.2902506. 045110."),
            ("52:1–45. https://doi.org/10.1111/maps.", "12912."),
            ("52:1–45. https://doi.", "org/10.1111/maps.12912."),
            ("doi:10.1126/science.273", ".5281.1528."),
            ("8:493–506. https:// doi. org/ 10. 1111/j. 1525-", "1314. 1990. tb00482. x"),
            ("doi:10.1130/0091-7613(2002)030", "<0231:FWS>2.0.CO;2."),
            ("doi:10.1130/0091-7613(1997)025<0731:", "MSAALI>2.3.CO;2."),
            ("doi:10.1130/0091-7613(1998)026<0543:DSAOTR>", "2.3.CO;2."),
        ] {
            assert!(doi_goes_on(a, b), "{a} {b}");
        }
        for (a, b) in [
            ("http://dx.doi.org/10.1016/j.epsl.2008.02.001.", "2 more"),
            ("http://dx.doi.org/10.1029/2004GL021956.", "3304."),
            ("doi:10.1126/science.1095932", "Accessed 3 May"),
            ("pressures of 10.", "5 GPa"),
            ("high-", "pressure"),
        ] {
            assert!(!doi_goes_on(a, b), "{a} {b}");
        }
    }

    #[test]
    fn line_numbers_do_not_break_a_reference_list() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let style = crate::stamp::TextStyle { size: 12.0, ..Default::default() };
        let mut put = |x: f64, y: f64, t: &str| crate::stamp::add_text_at(&mut doc, 1, x / 600.0, y / 800.0, t, &style).unwrap();
        put(72.0, 80.0, "References");
        for (i, name) in ["Akaogi", "Binns", "Chen", "Dera", "Feng", "Gillet"].iter().enumerate() {
            let y = 110.0 + 42.0 * i as f64;
            put(36.0, y, &(285 + 2 * i).to_string());
            put(72.0, y, &format!("{name}, M., Tschauner, O., Yang, S., Humayun, M., Liu, W., and"));
            put(36.0, y + 21.0, &(286 + 2 * i).to_string());
            put(94.0, y + 21.0, &format!("Bechtel, H.A. (20{:02}) A title. Journal, 5{i}, 11{i}.", i + 10));
        }
        let refs = reference_list(&doc);
        assert_eq!(refs.entries.iter().map(|e| (e.author.as_str(), e.year.as_str())).collect::<Vec<_>>(), [("akaogi", "2010"), ("binns", "2011"), ("chen", "2012"), ("dera", "2013"), ("feng", "2014"), ("gillet", "2015")]);
    }

    #[test]
    fn authors_over_two_lines_are_one_entry_without_hanging_indents() {
        let mut lines = vec![("References", 72.0, 80.0)];
        for (i, l) in ["Byrne, S.A., Dyar, M.D., Bessette, E.E., Garbe-", "Schonberg, D., Hoff, C.M.,", "Marchand, M.N., and Parente, M. (2015) Pure minerals.", "Chen, M., and El Goresy, A. (2000) Maskelynite. EPSL, 179, 489.", "Fritz, J., Greshake, A., Borg, L., Nishiizumi, K., and", "Caffee, M. (2017) The martian meteorite. GCA, 1, 26.", "Kubo, T. (2010) Plagioclase. Nature Geoscience, 3, 41."].into_iter().enumerate() {
            lines.push((l, 72.0, 110.0 + 16.0 * i as f64));
        }
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let style = crate::stamp::TextStyle { size: 12.0, ..Default::default() };
        for (t, x, y) in lines {
            crate::stamp::add_text_at(&mut doc, 1, x / 600.0, y / 800.0, t, &style).unwrap();
        }
        assert_eq!(reference_list(&doc).entries.iter().map(|e| (e.author.clone(), e.year.clone())).collect::<Vec<_>>(), [("byrne", "2015"), ("chen", "2000"), ("fritz", "2017"), ("kubo", "2010")].map(|(a, y)| (a.to_string(), y.to_string())));
    }

    /// A bibliography parted by white space, its heading misspelt, with the notes of the text behind it.
    #[test]
    fn a_bibliography_ends_at_the_notes() {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        let style = crate::stamp::TextStyle { size: 10.0, ..Default::default() };
        let mut y = 80.0;
        let mut put = |t: &str, step: f64| {
            crate::stamp::add_text_at(&mut doc, 1, 72.0 / 600.0, y / 800.0, t, &style).unwrap();
            y += step;
        };
        put("REFRENCES", 14.0);
        for (i, name) in ["Berger, John", "Castells, Manuel", "Coupland, Douglas", "Franck, Georg", "Halpin, Harry", "Lefebvre, Henri", "Winner, Langdon"].iter().enumerate() {
            put(&format!("{name}, The space of flows and the space of places in"), 12.0);
            put(&format!("Rethinking Technology. London: Penguin, 200{i}."), 19.0);
        }
        put("Endnotes", 12.0);
        for i in 1..20 {
            put(&format!("{i} Steven Levy, Google throws open doors, Wired, accessed 2013."), 12.0);
        }
        let refs = reference_list(&doc);
        assert_eq!(refs.entries.iter().map(|e| e.author.as_str()).collect::<Vec<_>>(), ["berger", "castells", "coupland", "franck", "halpin", "lefebvre", "winner"]);
        assert!(refs.entries.iter().all(|e| e.text.ends_with('.') && !e.text.contains("Levy")));
    }

    #[test]
    fn a_list_as_science_prints_it() {
        // The list, a note on the supplement with a line "References", and the sheet added to downloads.
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        crate::pages::insert_blank_page(&mut doc, 1, 600.0, 800.0).unwrap();
        let style = crate::stamp::TextStyle { size: 10.0, ..Default::default() };
        let mut put = |p: u32, y: f64, t: &str| crate::stamp::add_text_at(&mut doc, p, 72.0 / 600.0, y / 800.0, t, &style).unwrap();
        put(1, 80.0, "References and Notes");
        for i in 1..=12 {
            put(1, 80.0 + 16.0 * i as f64, &format!("{i}. A. Coradini et al., Space Sci. Rev. {}, 529 (20{:02}).", 120 + i, i + 1));
        }
        for (i, t) in ["Supporting Online Material", "Figs. S1 to S3", "References", "13 July 2014; accepted 22 October 2014"].iter().enumerate() {
            put(1, 400.0 + 16.0 * i as f64, t);
        }
        put(2, 100.0, "REFERENCES");
        put(2, 116.0, "This article cites 31 articles, 1 of which you can access for free");
        put(2, 132.0, "2017 The Authors, some rights reserved");
        let refs = reference_list(&doc);
        assert_eq!((refs.entries.len(), refs.entries[11].year.as_str()), (12, "2013"));
    }

    #[test]
    fn years_with_several_letters_cite_each() {
        for (text, year, end) in [("1993b)", "1993b", Some(5)), ("1993a, b;", "1993b", Some(8)), ("1993a,b", "1993b", Some(7)), ("1993a–c", "1993b", Some("1993a–c".len())), ("1993a and b", "1993b", Some(11)), ("1993a, 1993b", "1993b", Some(12)), ("1993", "1993", Some(4))] {
            assert_eq!(cited_year(text, year).map(|e| e.1), end, "{text}");
        }
        for (text, year) in [("1993a", "1993b"), ("1993", "1993b"), ("1993a, but", "1993b"), ("1993a, 1997b", "1993b"), ("1993 b", "1993b")] {
            assert_eq!(cited_year(text, year), None, "{text}");
        }
    }

    #[test]
    fn doi_gaps_are_closed() {
        for (a, b) in [
            ("Acta 107:299–315. https:// doi. org/ 10. 1016/j. gca. 2012. 12. 021", "Acta 107:299–315. https://doi.org/10.1016/j.gca.2012.12.021"),
            ("Early View 1, 1\u{2013}16. https:// doi. org/ 10. 1111/ maps. 13716 (2021).", "Early View 1, 1\u{2013}16. https://doi.org/10.1111/maps.13716 (2021)."),
            ("Science 271. https:// doi. org/ 10. 1126/ scien ce. 271. 5255. 1570 Accessed 3 May", "Science 271. https://doi.org/10.1126/science.271.5255.1570 Accessed 3 May"),
            ("Sci Rep 8. https://doi.org/10.1038/s41598-018-28191-6 (open access)", "Sci Rep 8. https://doi.org/10.1038/s41598-018-28191-6 (open access)"),
        ] {
            let mut t = a.to_string();
            close_doi_gaps(&mut t);
            assert_eq!(t, b);
        }
    }

    #[test]
    fn parsing_helpers() {
        assert_eq!(first_surname("D. E. Cox, B. H. Toby"), "cox");
        assert_eq!(first_surname("J.-A.\u{a0}Barrat et al."), "barrat");
        assert_eq!(first_surname("Mg. Van Schmus"), "van schmus");
        assert_eq!(numbered_prefix("12. S. K. Saxena, Science"), Some((12, "S. K. Saxena, Science")));
        assert_eq!(numbered_prefix("[3] Chao E.C.T."), Some((3, "Chao E.C.T.")));
        assert_eq!(numbered_prefix("1999 was"), None);
        assert_eq!(number_list("27, 28"), Some(vec![27, 28]));
        assert_eq!(number_list("9–12"), Some(vec![9, 10, 11, 12]));
        assert_eq!((number_list("7,12e14"), number_list("1^3")), (Some(vec![7, 12, 13, 14]), Some(vec![1, 2, 3])));
        assert_eq!(number_list("Fig. 1"), None);
        assert_eq!(year_in("Sharp TG, Chen M (2004a) Title"), "2004a");
        assert_eq!(year_in("Science 288, 1632 (2000)."), "2000");
        assert_eq!(year_in("pressure of 12000 bar"), "");
        assert_eq!(year_in("Chao – Fahey ‐ 1961 ‐"), "1961");
        assert!(is_heading("References") && is_heading("REFERENCES AND NOTES") && !is_heading("References were checked"));
        assert!(["6. Bibliografia", "[参考文献]", "DAFTAR PUSTAKA", "СПИСОК ЛИТЕРАТУРЫ", "KAYNAKÇA", "Reference:"].iter().all(|h| is_foreign_heading(h)) && !is_foreign_heading("Literatura polska") && !is_foreign_heading("12"));
        assert!(is_heading("7. References") && !is_heading("References (31-35)") && is_heading("R EFERENCES CITED"));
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
    fn lists_run_into_the_text_or_without_a_heading() {
        // An abstract: entries follow each other within a line, in the right column.
        let doc = doc_with(
            &[],
            &[("Ringwoodite [2] occurs in veins.", 0.1, 0.6), ("References: [1] Ma C. (2018) Am. Mineral., 103.", 0.52, 0.5), ("[2] Sharp T. (2015) EPSL, 422. [3] Chen", 0.52, 0.52), ("M. (1996) Science, 271.", 0.52, 0.54)],
        );
        let refs = reference_list(&doc);
        assert_eq!(refs.entries.iter().map(|e| (e.number.unwrap(), e.year.as_str())).collect::<Vec<_>>(), [(1, "2018"), (2, "2015"), (3, "1996")], "{refs:?}");
        assert_eq!(page_citations(&doc, 2, &refs).iter().map(|s| s.refs.clone()).collect::<Vec<_>>(), [vec![1]]);
        // PNAS and Nature: no heading.
        let list: Vec<(String, f64)> = (1..=6).map(|k| (format!("{k}. Author{k} A, Other B (200{k}) A title. Nature 4{k}:1."), 0.4 + 0.02 * k as f64)).collect();
        let mut p2: Vec<(&str, f64, f64)> = list.iter().map(|(t, y)| (t.as_str(), 0.1, *y)).collect();
        p2.push(("1. Introduction to the methods", 0.1, 0.1));
        let refs = reference_list(&doc_with(&[], &p2));
        assert_eq!((refs.entries.len(), refs.numbered, refs.entries[5].year.as_str()), (6, true, "2006"), "{refs:?}");
        // Nature sets the numbers apart from their entries, here in the right column.
        let nums: Vec<String> = (1..=6).map(|k| format!("{k}.")).collect();
        let mut p2: Vec<(&str, f64, f64)> = Vec::new();
        for (k, (t, y)) in list.iter().enumerate() {
            p2.extend([(nums[k].as_str(), 0.5, *y), (&t[3..], 0.555, *y)]);
        }
        let refs = reference_list(&doc_with(&[], &p2));
        assert_eq!((refs.entries.len(), refs.numbered), (6, true), "{refs:?}");
        // A heading centred over the list, and a list whose heading is lost.
        let names = ["Akaogi", "Binns", "Chen", "Dann", "Ito", "Liu", "Madon", "Ohtani", "Price", "Sharp"];
        let list: Vec<(String, f64)> = names.iter().enumerate().map(|(i, n)| (format!("{n}, M., 19{}. A title that is long enough to be a line.", 80 + i), 0.2 + 0.05 * i as f64)).collect();
        for heading in ["REFERENCES", "RrrnnnNcns"] {
            let mut p2 = vec![(heading, 0.4, 0.15)];
            for (t, y) in &list {
                p2.extend([(t.as_str(), 0.1, *y), ("Journal of Geophysics, 12, 1-10.", 0.13, y + 0.02)]);
            }
            let d = doc_with(&[], &p2);
            let refs = reference_list(&d);
            assert_eq!((refs.entries.len(), refs.numbered), (10, false), "{refs:?} {:?}", column_lines(&d, 2).iter().map(|l| (l.text.clone(), l.bbox[0] as i32, l.bbox[3] as i32)).collect::<Vec<_>>());
        }
        // Initials first, with the journal at the left edge of a later line.
        let list: Vec<(String, f64)> = names.iter().enumerate().map(|(i, n)| (format!("A.B. {n}, C. Other, Title that is long. J. Geophys."), 0.2 + 0.05 * i as f64)).collect();
        let mut p2 = vec![("References", 0.1, 0.15)];
        for (t, y) in &list {
            p2.extend([(t.as_str(), 0.1, *y), ("Res. 12, 1-10 (1987)", 0.13, y + 0.02)]);
        }
        let refs = reference_list(&doc_with(&[], &p2));
        assert_eq!((refs.entries.len(), refs.entries[1].author.as_str(), refs.entries[1].year.as_str()), (10, "binns", "1987"), "{refs:?}");
        assert_eq!((first_surname("C.M.O’D. Alexander, G.D. Cody"), reference_year("J. Moyano, Meteorit. Planet. Sci. 52, 1903 (2017).")), ("alexander".into(), "2017".into()));
        assert_eq!(reference_year("I. Jackson, J. Geophys. Res. 91, 2005 (1986); S. L. Webb, Phys. Earth 52, 117 (1988)."), "1986");
        assert!(!initials_start().is_match("J. Geophys. Res. 12") && initials_start().is_match("C.M.O’D. Alexander, C.M. Cody"));
        // Another work of the same author, and initials with and without full stops.
        let lines = ["Birch, F., 1952. Elasticity of the interior. J. Geophys. 57, 227.", "Bodinier JL, Garrido CJ. 2008. Origin of veins. J. Petrol. 49, 999.", "Hofmeister, A.M. (1999) Mantle values. Science 283, 1699-1706.", "— (2001) Thermal conductivity. Am. Mineral. 86, 1188.", "(2005) Radiative transfer. J. Geodynam. 40, 51-72.", "2007. Diffusivity. Phys. Chem. Minerals 33, 45-62.", "Ito, E., 1989. Transformations in the system. J. Geophys. 94, 10637.", "Katsura, T., 1989. The system again. J. Geophys. 94, 15663."];
        let mut p2 = vec![("References", 0.1, 0.1)];
        for (i, t) in lines.iter().enumerate() {
            p2.extend([(*t, 0.1, 0.15 + 0.09 * i as f64), ("and what follows, 99.", 0.13, 0.17 + 0.09 * i as f64)]);
        }
        let refs = reference_list(&doc_with(&[], &p2));
        assert_eq!(refs.entries.iter().map(|e| (e.author.as_str(), e.year.as_str())).collect::<Vec<_>>(), [("birch", "1952"), ("bodinier", "2008"), ("hofmeister", "1999"), ("hofmeister", "2001"), ("hofmeister", "2005"), ("hofmeister", "2007"), ("ito", "1989"), ("katsura", "1989")], "{refs:?}");
        // Numbered sections are not a list.
        let sections = ["1. Introduction", "2. Methods", "3. Results", "4. Discussion", "5. Summary", "6. Outlook"];
        let p2: Vec<(&str, f64, f64)> = sections.iter().enumerate().map(|(i, t)| (*t, 0.1, 0.1 + 0.1 * i as f64)).collect();
        assert!(reference_list(&doc_with(&[], &p2)).entries.is_empty());
    }

    #[test]
    fn columns_start_where_many_lines_start() {
        let mut xs = vec![49.0, 63.0, 49.0, 63.0, 49.0, 221.0, 239.0, 272.0, 276.0, 303.0, 317.0, 303.0, 317.0, 303.0, 317.0];
        xs.push(20.0);
        assert_eq!(column_starts(xs), [49.0, 303.0]);
        // A column of only two lines left of the list.
        assert_eq!(column_starts(vec![43.0, 54.0, 311.0, 311.0, 311.0, 322.0, 322.0, 322.0]), [43.0, 311.0]);
        // Three stray marks just left of a column of forty lines.
        let mut xs = vec![306.0, 306.5, 307.0];
        xs.extend([326.0; 14].iter().chain(&[334.0; 26]));
        assert_eq!(column_starts(xs), [326.0]);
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
        // No citations: "10³", "R²"; but one behind a space is: "colour. ²".
        for (text, width, y, number) in [("grew by 10", 44.5, 0.46, "3"), ("so that R", 36.5, 0.5, "2"), ("colour. of", 30.5, 0.54, "2")] {
            crate::stamp::add_text_at(&mut doc, 1, 0.1, y + 0.004, text.trim_end_matches(" of"), &crate::stamp::TextStyle { size: 9.0, margin: 0.0, ..Default::default() }).unwrap();
            crate::stamp::add_text_at(&mut doc, 1, 0.1 + width / 500.0, y, number, &st).unwrap();
        }
        let refs = reference_list(&doc);
        let spots = page_citations(&doc, 1, &refs);
        let mut got: Vec<Vec<usize>> = spots.iter().map(|s| s.refs.clone()).collect();
        got.sort();
        assert_eq!(got, vec![vec![0, 1], vec![0, 2], vec![1], vec![1], vec![2]], "{spots:?}");
        assert_eq!(number_list("6, Section 4.2"), Some(vec![6]));
        assert_eq!(number_list("7, Theorem 1.3; 12"), Some(vec![7, 12]));
        assert_eq!(number_list("13. 14, 15"), Some(vec![13, 14, 15]));
        assert_eq!(number_list("0.5"), None);
        assert_eq!(citations_in(".تسا یرورض ]1[ و ]2,3[", &refs).iter().map(|c| c.2.clone()).collect::<Vec<_>>(), [vec![0], vec![1, 2]]);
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
    fn short_and_two_part_surnames() {
        assert_eq!(first_surname("El Goresy A., Chen M."), "el goresy");
        assert_eq!(first_surname("van der Bogert C. H."), "van der bogert");
        assert_eq!((first_surname("O’Keefe J. D."), first_surname("Le T."), first_surname("Golub' A. P.")), ("o'keefe".into(), "le".into(), "golub".into()));
        let entry = |author: &str, year: &str| Reference { number: None, label: String::new(), author: author.into(), year: year.into(), text: String::new(), page: 2, bbox: [0.0; 4] };
        let refs = References { entries: vec![entry("ma", "2015"), entry("hu", "2016"), entry("de carli", "2004")], ..Default::default() };
        let found = |s: &str| citations_in(s, &refs).into_iter().map(|c| c.2[0]).collect::<Vec<_>>();
        assert_eq!(found("(Ma et al. 2015; Hu and Sharp 2016; DeCarli et al., 2004)"), [0, 1, 2]);
        assert_eq!(found("Ma et al. (2014, 2015)"), [0]);
        assert_eq!(found("kDeCarli [2004]"), [2]);
        assert!(found("at 470 Ma (Smith 2015), human 2016, Hugoniot of 2016").is_empty());
    }

    #[test]
    fn citations_broken_across_lines() {
        // Two columns: the rest of each citation is under it, not to its right.
        let doc = doc_with(
            &[("were described before (Floran et", 0.1, 0.1), ("a phase of the right column", 0.55, 0.1), ("al., 1978) in many meteorites", 0.1, 0.12), ("with other text there", 0.55, 0.12)],
            &[("References", 0.1, 0.05), ("Floran R. J. (1978) Rose City. Meteoritics 13.", 0.1, 0.08), ("   Continued here", 0.1, 0.1), ("Rubin A. E. (2004) Postshock annealing. GCA 68.", 0.1, 0.12), ("   Continued here", 0.1, 0.14)],
        );
        let spots = page_citations(&doc, 1, &reference_list(&doc));
        assert_eq!(spots.iter().map(|s| s.refs[0]).collect::<Vec<_>>(), [0, 0], "{spots:?}");
        assert!(spots[1].bbox[3] < spots[0].bbox[3] && spots[1].bbox[2] < 250.0);
    }

    #[test]
    fn entries_that_hang_stand_apart_or_have_labels() {
        assert!(begins_with_author("Gratton RG and Sneden C (1991) Abundances") && !begins_with_author("Sample A and the others"));
        let list = |lines: &[(&str, f64, f64)]| reference_list(&doc_with(&[("Text", 0.1, 0.1)], lines));
        let texts = |r: &References| r.entries.iter().map(|e| e.text.chars().take(9).collect::<String>()).collect::<Vec<_>>();
        // The second and fifth have no author.
        let hang = list(&[("References", 0.1, 0.05), ("Gromski M., Stan opieki, 1923, nr 7. Wydawnictwo", 0.1, 0.08), ("Akademickie, Warszawa.", 0.14, 0.1), ("Kronika krajowa, Opieka 1930, nr 11.", 0.1, 0.12), ("Rusin A., Porzuceni i powierzeni. Dom, 1931, nr", 0.1, 0.14), ("Socjalnego, Katowice.", 0.14, 0.16),
            ("Krakowski B., Stan i potrzeby, 1925, nr 7.", 0.1, 0.18), ("Ognisko dla matek w Lublinie, Opieka 1923, nr 4,", 0.1, 0.2), ("s. 194.", 0.14, 0.22)]);
        assert_eq!(texts(&hang), ["Gromski M", "Kronika k", "Rusin A.,", "Krakowski", "Ognisko d"]);
        // Each entry a little below the last; "Technology. A Reader" is no author.
        let apart = list(&[("References", 0.1, 0.05), ("Castells, Manuel, Space of Flows. In Rethinking", 0.1, 0.08), ("Technology. A Reader, 450-456. Routledge, 2007.", 0.1, 0.1), ("Coupland, Douglas, Microserfs. Flamingo, 1995.", 0.1, 0.13), ("Franck, Georg, Mentaler Kapitalismus: Eine", 0.1, 0.16), ("Geistes. Wien, 2005.", 0.1, 0.18),
            ("Berger, John, Ways of Seeing, Penguin, 2008.", 0.1, 0.21), ("Burke, Edmund, A Philosophical Enquiry into", 0.1, 0.24), ("Sublime. Routledge, 1958.", 0.1, 0.26), ("Hale, Jonathan, Building. Verso, 1999.", 0.1, 0.29)]);
        assert_eq!(texts(&apart), ["Castells,", "Coupland,", "Franck, G", "Berger, J", "Burke, Ed", "Hale, Jon"]);
        let dashed = list(&[("References", 0.1, 0.05), ("1- Sadock HS. Synopsis of psychiatry; 2007.", 0.1, 0.08), ("2-Stravynski A. Cognitive causes, 2004.", 0.1, 0.1), ("3- Acarturk C. Economic costs, 2009.", 0.1, 0.12), ("Table 7: Results of iterations", 0.1, 0.14), ("4 3 6 1 0,51", 0.1, 0.16)]);
        assert_eq!((dashed.numbered, dashed.entries.len(), dashed.entries[1].author.as_str(), dashed.entries[2].text.ends_with("2009.")), (true, 3, "stravynski", true), "{dashed:?}");
        let labels = list(&[("References", 0.1, 0.05), ("[And72] P. Andrews. General models, 1972.", 0.1, 0.08), ("[AtC06]", 0.1, 0.1), ("C. Areces. Hybrid logics, 2006.", 0.2, 0.1), ("[Zim89]", 0.1, 0.12), ("E. Zimmermann. Intensional logic, 1989.", 0.2, 0.12), ("[DH80] D. Dowty. Montague, 1980.", 0.1, 0.14), ("[Gal75] D. Gallin. Modal logic, 1975.", 0.1, 0.16)]);
        assert_eq!(labels.entries.iter().map(|e| (e.label.as_str(), e.year.as_str())).collect::<Vec<_>>(), [("And72", "1972"), ("AtC06", "2006"), ("Zim89", "1989"), ("DH80", "1980"), ("Gal75", "1975")]);
        assert_eq!(citations_in("in [Zim89, p. 67] and [DH80, Gal75], not [x]", &labels).into_iter().map(|c| c.2).collect::<Vec<_>>(), [vec![2], vec![3, 4]]);
    }

    #[test]
    fn a_numbered_list_may_be_cited_by_name() {
        let entry = |n: u32, author: &str, year: &str| Reference { number: Some(n), label: String::new(), author: author.into(), year: year.into(), text: String::new(), page: 9, bbox: [0.0; 4] };
        let refs = References { entries: vec![entry(1, "geng", "2021"), entry(2, "sharma", "2018"), entry(3, "zheng", "2017"), entry(4, "nyman", "2018")], numbered: true, ..Default::default() };
        assert_eq!(way_of_citing(["as shown by Geng et al. (2021) in case (2)", "were studied (Sharma et al., 2018; Zheng et al. 2017)."].into_iter(), &refs, || 0), (false, false));
        assert_eq!(way_of_citing(["as shown by Geng et al. [1]", "were studied [2,3] by Nyman (2018) [4]."].into_iter(), &refs, || 1), (true, true));
        // Raised numbers, with an equation's or a list's beside them.
        assert_eq!(way_of_citing(["of the minerals1–3 that were heated.4", "follows from (1) and (2)"].into_iter(), &refs, || 4), (true, false));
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
