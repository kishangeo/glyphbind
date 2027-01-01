//! References: find a paper's DOI, look it up on Crossref, and write the citation,
//! BibTeX, RIS and a file name such as "Ballaran_2012_EPSL_Effect of chemistry….pdf".
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;
use serde_json::Value;

use crate::error::{GlyphbindError, Result};

/// Citation styles for [`Work::cite`]: Glyphbind's own, APA 7, Nature, Elsevier journals
/// (EPSL, GCA: name-year), Vancouver (medicine).
pub const STYLES: [&str; 5] = ["Glyphbind", "APA", "Nature", "Elsevier", "Vancouver"];

/// A published work, as Crossref describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Work {
    pub doi: String,
    pub title: String,
    /// (family, given) names in order.
    pub authors: Vec<(String, String)>,
    pub year: Option<i32>,
    pub journal: String,
    pub journal_short: String,
    pub volume: String,
    pub issue: String,
    pub pages: String,
    pub publisher: String,
    /// Crossref type, e.g. "journal-article", "book-chapter".
    pub kind: String,
}

/// The DOI in one printed reference, also when a line break left a gap in it ("10.1016/j. epsl.2004. 08.018").
pub fn reference_doi(text: &str) -> Option<String> {
    static GAP: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let gap = GAP.get_or_init(|| regex::Regex::new(r"(10\.\d{4,9}/|10\.\d{4,9}/\S*[a-z]\.|10\.\d{4,9}/\S*\.\d{4}\.) ([a-z]+\.\d|\d\d\.\d{3})").unwrap());
    let (mut t, mut n) = (text.to_string(), 0);
    while n < 3 && gap.is_match(&t) {
        t = gap.replace(&t, "$1$2").into_owned();
        n += 1;
    }
    find_doi(&t)
}

/// A DOI (or its address) as it stands in a web address: "<" and ">" of older ones escaped, and the
/// hyphens a typesetter put in it as plain ones.
pub fn doi_in_url(doi: &str) -> String {
    plain_hyphens(doi).replace('<', "%3C").replace('>', "%3E")
}

pub(crate) fn plain_hyphens(s: &str) -> String {
    s.replace(['\u{2010}', '\u{2011}', '\u{2013}'], "-")
}

/// The first DOI in `text` ("10.xxxx/…"), without trailing punctuation.
pub fn find_doi(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("10.") {
        let start = from + i;
        from = start + 3;
        // Registrant code: 4–9 digits, then "/".
        let rest = &text[start + 3..];
        let digits = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').count();
        if digits < 4 || !rest[digits..].starts_with('/') {
            continue;
        }
        if start > 0 && text[..start].chars().last().is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue; // part of a longer number
        }
        // ("<" and ">" before a digit are its own: "10.1130/0091-7613(2002)030<0231:FWS>2.0.CO;2".)
        let own = |i: usize| text[i + 1..].starts_with(|c: char| c.is_ascii_digit());
        let end = text[start..].char_indices().map(|(i, c)| (start + i, c)).find(|&(i, c)| c.is_whitespace() || matches!(c, '"' | '{' | '}' | '|' | '\\' | '^' | '`') || matches!(c, '<' | '>') && !own(i)).map_or(text.len(), |(i, _)| i);
        let mut doi = text[start..end].trim_end_matches(['.', ',', ';', ':', ']', '\'']);
        // ")" ends a DOI only when it opened in it: "10.1130/2007.2421(05)" keeps its own.
        while doi.ends_with(')') && doi.matches(')').count() > doi.matches('(').count() {
            doi = doi[..doi.len() - 1].trim_end_matches(['.', ',', ';', ':']);
        }
        // A link to a paper's supplement: "10.1073/pnas.2108736118/-/DCSupplemental".
        let doi = doi.split("/-/").next().unwrap_or(doi);
        let year = |s: &str| s.len() == 4 && (s.starts_with("19") || s.starts_with("20")) && s.bytes().all(|b| b.is_ascii_digit());
        // A list of them ("10.1029/GM074p0073,doi:10.…"), and thousands separators a journal
        // set in the number ("10.1029/2007JB005,010").
        let doi = match doi.split_once(',') {
            Some((a, b)) if b.len() == 3 && b.chars().all(|c| c.is_ascii_digit()) => format!("{a}{b}"),
            // (Or the year of the reference: "10.1002/jcc.21259,2009", "10.1111/maps.13716(2021)".)
            Some((a, b)) if !b.starts_with(|c: char| c.is_ascii_digit()) || year(b) => a.to_string(),
            _ => doi.strip_suffix(')').and_then(|d| d.rsplit_once('(')).filter(|(_, y)| year(y)).map_or(doi, |(a, _)| a).to_string(),
        };
        if doi.len() > 8 + digits {
            return Some(plain_hyphens(&doi));
        }
    }
    None
}

/// Where a numbered reference list starts that has no heading on a line of its own, as in
/// conference abstracts: "… [1] Author A. … [2] Author B. …".
fn numbered_list(text: &str) -> Option<usize> {
    let entry = |n: u32, from: usize| {
        let mark = format!("[{n}]");
        text[from..].match_indices(&mark).map(|(i, m)| (from + i, from + i + m.len())).find(|(_, e)| text[*e..].trim_start().starts_with(char::is_uppercase))
    };
    let mut from = 0;
    while let Some((start, end)) = entry(1, from) {
        if entry(2, end).is_some_and(|(second, _)| text[end..second].chars().count() < 600) {
            return Some(start);
        }
        from = end;
    }
    None
}

/// A line with references of different years: a table's footnotes, a poster's small print.
fn several_references(line: &str) -> bool {
    let years: std::collections::HashSet<&str> = line.match_indices('(').filter_map(|(i, _)| line.get(i + 1..i + 6)).filter(|y| y.ends_with(')') && y[..4].parse::<u16>().is_ok_and(|n| (1800..2100).contains(&n))).collect();
    years.len() > 1
}

/// The last DOI of Science in `text` that stands without "doi:" or a link before it.
fn bare_science_doi(text: &str) -> Option<String> {
    const START: &str = "10.1126/science.";
    let (i, _) = text.match_indices(START).filter(|(i, _)| !text[..*i].trim_end().ends_with([':', '/'])).last()?;
    find_doi(&text[i..])
}

/// The DOI in the line that ends a letter in Nature ("Received …; doi:10.1038/nature02413.").
fn nature_doi(text: &str) -> Option<String> {
    // (The line may be joined with the one beside it in the next column.)
    text.lines().rev().filter_map(|l| l.find("Received ").map(|i| &l[i..])).find(|l| l.contains("accepted") && l.contains("10.1038/nature")).and_then(find_doi)
}

/// The document's DOI: from its metadata, else from the text of its first pages.
pub fn document_doi(doc: &Document) -> Option<String> {
    let m = crate::inspect::extract_metadata(doc);
    let meta = format!("{} {} {}", m.title, m.subject, m.keywords);
    // The first pages up to a reference list: a short paper's list holds the DOIs of others.
    let mut text = String::new();
    for p in 1..=doc.get_pages().len().min(3) as u32 {
        let page = crate::text::page_text(doc, p);
        match page.lines().position(|l| crate::citations::is_heading(l) || crate::citations::is_foreign_heading(l) || l.trim_start().to_lowercase().starts_with("references:")) {
            Some(i) => {
                text.extend(page.lines().take(i).map(|l| format!("{l}\n")));
                break;
            }
            None => text.push_str(&page),
        }
    }
    text.truncate(numbered_list(&text).unwrap_or(text.len()));
    let text: String = text.lines().filter(|l| !several_references(l)).map(|l| format!("{l}\n")).collect();
    // PNAS until 2009: the font of the footer has no "/" ("www.pnas.org cgi doi 10.1073 pnas.0405048101").
    let text = text.replace("10.1073 pnas.", "10.1073/pnas.");
    let found = find_doi(&meta).or_else(|| find_doi(&text));
    // So did Nature with its letters: "Received 15 July; accepted 22 December 2003; doi:10.1038/nature02309."
    if found.as_ref().is_some_and(|d| text.lines().any(|l| nature_doi(l).as_ref() == Some(d))) {
        let pages = doc.get_pages().len() as u32;
        return (1..=pages.min(12)).rev().find_map(|p| nature_doi(&crate::text::page_text(doc, p))).or(found);
    }
    // Science prints a report's DOI, bare, after its last line, often past the references; the
    // first page may start with the end of the article before, and its DOI. The last one counts.
    let science = match &found {
        Some(d) => text.find(d.as_str()).is_some_and(|i| bare_science_doi(&text[..i + d.len()]).as_ref() == Some(d)),
        None => text.contains("SCIENCE") || text.contains("sciencemag"),
    };
    if science {
        let pages = doc.get_pages().len() as u32;
        return (1..=pages.min(12)).rev().find_map(|p| bare_science_doi(&crate::text::page_text(doc, p))).or(found);
    }
    found
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.first().map(text_of).unwrap_or_default(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Plain text of a Crossref field: tags (<i>, <sub>…) go, codes such as "&amp;" (in
/// "Meteoritics &amp; Planetary Science") become their characters, typographic hyphens plain
/// ones, spaces single ones.
fn clean(s: &str) -> String {
    // A line break before <sub> is Crossref's own: "SiO\n  <sub>2</sub>\n  glass".
    let broken = regex::Regex::new(r"\s*\n\s*(<su[bp]>)").unwrap();
    let mut out = String::new();
    let mut in_tag = false;
    for c in broken.replace_all(s, "$1").chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            '\u{2010}' | '\u{2011}' if !in_tag => out.push('-'),
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    // (Twice: some records hold "&amp;amp;".)
    for _ in 0..2 {
        for (code, c) in [("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&nbsp;", " ")] {
            out = out.replace(code, c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses a Crossref `/works/{doi}` response.
pub fn parse_crossref(json: &str) -> Result<Work> {
    let v: Value = serde_json::from_str(json).map_err(|e| GlyphbindError::InvalidArgument(format!("Crossref reply: {e}")))?;
    let m = v.get("message").unwrap_or(&v);
    let year = ["published-print", "published-online", "issued", "created"]
        .iter()
        .find_map(|k| m.get(k)?.get("date-parts")?.get(0)?.get(0)?.as_i64())
        .map(|y| y as i32);
    let authors = m
        .get("author")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|p| {
                    let family = p.get("family").map(text_of).filter(|s| !s.is_empty()).unwrap_or_else(|| p.get("name").map(text_of).unwrap_or_default());
                    (clean(&family), clean(&p.get("given").map(text_of).unwrap_or_default()))
                })
                .collect()
        })
        .unwrap_or_default();
    let get = |k: &str| m.get(k).map(text_of).map(|s| clean(&s)).unwrap_or_default();
    // The subtitle has its own field; papers without page numbers have an article number.
    let (mut title, subtitle) = (get("title"), get("subtitle"));
    if !subtitle.is_empty() && !bare(&title).contains(&bare(&subtitle)) {
        title = format!("{}{} {subtitle}", title.trim_end_matches([':', ' ']), if title.ends_with(['?', '!', '.']) { "" } else { ":" });
    }
    let pages = Some(get("page")).filter(|p| !p.is_empty()).unwrap_or_else(|| get("article-number"));
    Ok(Work {
        doi: get("DOI"),
        title,
        authors,
        year,
        journal: get("container-title"),
        journal_short: get("short-container-title"),
        volume: get("volume"),
        issue: get("issue"),
        pages: pages.replace('-', "–"),
        publisher: get("publisher"),
        kind: get("type"),
    })
}

/// Latin letters without accents, for citation keys ("Bläß" → "Blass").
pub(crate) fn to_ascii(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ä' | 'á' | 'à' | 'â' | 'ã' | 'å' | 'ā' => "a".into(),
            'Ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Å' | 'Ā' => "A".into(),
            'ë' | 'é' | 'è' | 'ê' | 'ē' | 'ě' => "e".into(),
            'É' | 'È' | 'Ê' | 'Ë' => "E".into(),
            'ï' | 'í' | 'ì' | 'î' => "i".into(),
            'ö' | 'ó' | 'ò' | 'ô' | 'õ' | 'ø' | 'ő' => "o".into(),
            'Ö' | 'Ó' | 'Ò' | 'Ô' | 'Ø' => "O".into(),
            'ü' | 'ú' | 'ù' | 'û' | 'ű' => "u".into(),
            'Ü' | 'Ú' | 'Ù' | 'Û' => "U".into(),
            'ß' => "ss".into(),
            'ç' | 'č' | 'ć' => "c".into(),
            'Ç' | 'Č' | 'Ć' => "C".into(),
            'ñ' | 'ń' | 'ň' => "n".into(),
            'š' | 'ś' => "s".into(),
            'Š' | 'Ś' => "S".into(),
            'ž' | 'ź' | 'ż' => "z".into(),
            'Ž' | 'Ź' | 'Ż' => "Z".into(),
            'ł' => "l".into(),
            'Ł' => "L".into(),
            'ř' => "r".into(),
            'ý' | 'ÿ' => "y".into(),
            'ă' | 'ą' => "a".into(),
            'Ă' | 'Ą' => "A".into(),
            'ė' | 'ę' => "e".into(),
            'Ě' | 'Ē' | 'Ę' => "E".into(),
            'ğ' | 'ģ' => "g".into(),
            'Ğ' => "G".into(),
            'ī' | 'ı' | 'į' => "i".into(),
            'İ' | 'Í' | 'Î' | 'Ï' => "I".into(),
            'ō' => "o".into(),
            'Õ' | 'Ő' | 'Ō' => "O".into(),
            'ū' | 'ů' | 'ų' => "u".into(),
            'Ū' | 'Ů' | 'Ű' => "U".into(),
            'ş' | 'ș' => "s".into(),
            'Ş' | 'Ș' => "S".into(),
            'ţ' | 'ț' | 'ť' => "t".into(),
            'Ţ' | 'Ț' | 'Ť' => "T".into(),
            'ď' | 'đ' | 'ð' => "d".into(),
            'Ď' | 'Đ' | 'Ð' => "D".into(),
            'Ñ' | 'Ń' | 'Ň' => "N".into(),
            'ņ' => "n".into(),
            'Ř' => "R".into(),
            'Ý' => "Y".into(),
            'æ' => "ae".into(),
            'Æ' => "Ae".into(),
            'œ' => "oe".into(),
            'Œ' => "Oe".into(),
            'þ' => "th".into(),
            'Þ' => "Th".into(),
            c => c.to_string(),
        })
        .collect()
}

/// Letters and digits only, lower case: the same title however it is typeset.
fn bare(t: &str) -> String {
    t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// An article type, a journal's name or a date line, set as large as a title or larger.
fn not_a_title(t: &str) -> bool {
    static JOURNAL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static VOLUME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static NAMED: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let journal = JOURNAL.get_or_init(|| regex::Regex::new(r"^(the )?((american|european|international|canadian|australian) )?(journal|reviews|annals|proceedings|transactions|bulletin) (of|in) .{3,60}$|\batti dell[ao'’]|: an international journal|^supplementa(ry|l) (material|information)|^geochemistry,? geophysics").unwrap());
    let low = t.trim().to_lowercase();
    matches!(low.as_str(), "research letter" | "research article" | "research articles" | "article" | "articles" | "letter" | "letters" | "letters to nature" | "open" | "sciencedirect" | "advance publication article" | "accepted article" | "review" | "reviews" | "review article" | "report" | "reports" | "original paper" | "original article" | "publications" | "article in press" | "g model article in press" | "minerals" | "lithos" | "icarus" | "geology" | "abstract" | "contents" | "introduction" | "science china" | "astronomy astrophysics" | "astronomy & astrophysics" | "chemie der erde" | "computer programs" | "invited review")
        || find_doi(t).is_some()
        || low.starts_with("received")
        // Keywords; a page that another program put in front, or its name as the title.
        || ["keywords", "key words", "key-words", "palavras-chave", "palabras clave", "mots-clés", "ключевые слова", "ключові слова", "schlüsselwörter", "kata kunci", "anahtar kelimeler", "pdflib plop", "page inserted by", "faststone image", "https", "http:"].iter().any(|w| low.starts_with(w))
        || low.strip_prefix("revision ").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
        || low.contains("www.") || low.contains("publishing") || low.contains('©') || low.contains("all rights reserved")
        // "Chemical Geology, 20 (1977) 325-343"
        || VOLUME.get_or_init(|| regex::Regex::new(r"\d\s*\((19|20)\d\d\)\s*\d").unwrap()).is_match(&low)
        // "Revue Géographique de l'Est, vol. 42", "ISSN 2580-1112"; "Jurnal Kesehatan Gigi dan Mulut".
        || NAMED.get_or_init(|| regex::Regex::new(r"\b(vol|volume|том|cilt|volumen|jilid|bd)\b\.? ?\d|\b(19|20)\d\d[;,] ?\d+ ?\(\d|\bissn\b|№ ?\d|^name of journal").unwrap()).is_match(&low)
        || low.split_whitespace().count() <= 8 && low.split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "journal" | "jurnal" | "dergisi" | "revista" | "revue" | "rivista" | "zeitschrift" | "časopis" | "журнал" | "вестник" | "вісник" | "gazette" | "magazine"))
        // A conference abstract's running head: "45th Lunar and Planetary Science Conference (2014)".
        || low.contains("lunar and planetary science conference")
        || low.contains("meteoritical society meeting")
        || low.contains("lpi contrib")
        || low.split_whitespace().count() <= 10 && journal.is_match(&low)
}

/// "Jörg FRITZ1,*, Ansgar GRESHAKE2 and Vera A. FERNANDES2": names only, with an initial, a
/// raised mark or an "and" between them.
fn authors_only(t: &str) -> bool {
    let words: Vec<&str> = t.split_whitespace().collect();
    let name = |w: &&str| w.chars().find(|c| c.is_alphabetic()).is_none_or(|c| c.is_uppercase()) || matches!(*w, "and" | "de" | "von" | "van" | "der" | "den" | "di" | "la");
    let mark = |w: &&str| {
        let w = w.trim_end_matches([',', ';']);
        let initial = w.ends_with('.') && w.chars().filter(|c| c.is_alphabetic()).count() <= 2;
        initial || w.chars().next().is_some_and(char::is_alphabetic) && w.ends_with(['*', '†', '‡', '‹', '1', '2', '3']) && !w.contains(['(', '-'])
            // Not a formula ("MgSiO3").
            && !w.chars().zip(w.chars().skip(1)).any(|(a, b)| a.is_lowercase() && b.is_uppercase())
    };
    let pair = words.len() == 5 && words[2] == "and";
    // (One such word in a long line is an abbreviation: "… Kreator PT. Uplus Technology".)
    words.len() >= 2 && words.iter().all(|w| name(w)) && (pair || words.iter().filter(|w| mark(w)).count() * 8 >= words.len())
}

/// The title: the one in the file's properties when page 1 shows it too, else the largest text
/// near the top of page 1 that is not the journal's name.
pub fn guess_title(doc: &Document) -> Option<String> {
    let glyphs = crate::text::page_glyphs(doc, 1).ok()?;
    let meta = crate::inspect::extract_metadata(doc).title;
    let meta = meta.split_whitespace().collect::<Vec<_>>().join(" ");
    let page = bare(&glyphs.iter().map(|g| g.text.as_str()).collect::<String>());
    // Or all its words, where a scan's text is read badly or the lines are out of order.
    let words: Vec<String> = meta.split(' ').map(bare).filter(|w| w.chars().count() >= 4).collect();
    let shown = page.contains(&bare(&meta)) || words.len() >= 4 && words.iter().all(|w| page.contains(w.as_str()));
    // (A dash that became some other sign: "olivine⠍ringwoodite".)
    let garbled = meta.chars().any(|c| !c.is_alphanumeric() && c > '\u{27ff}' && !glyphs.iter().any(|g| g.text.contains(c)));
    if meta.split(' ').count() >= 3 && !meta.contains("...") && !not_a_title(&meta) && shown && !garbled {
        return Some(meta);
    }
    // A line is as large as most of its letters (not as the big first letter of an article).
    struct Line<'a> {
        glyphs: Vec<&'a crate::text::Glyph>,
        size: f64,
        bbox: [f64; 4],
        text: String,
    }
    let letters = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count();
    let numbered = !crate::peerreview::line_numbers(doc, 1).is_empty();
    let lines: Vec<Line> = crate::text::reading_glyph_lines(&glyphs)
        .into_iter()
        .filter_map(|mut l| {
            // A manuscript's line number in the margin.
            let n = l.iter().take_while(|g| g.text.trim().chars().all(|c| c.is_ascii_digit())).count();
            if numbered && n > 0 && l.get(n).is_some_and(|g| g.bbox[0] - l[n - 1].bbox[2] > g.size) {
                l.drain(..n);
            }
            let middle = |l: &[&crate::text::Glyph], share: f64| {
                let mut sizes: Vec<f64> = l.iter().map(|g| g.size).collect();
                sizes.sort_by(f64::total_cmp);
                sizes.get((sizes.len() as f64 * share) as usize).copied()
            };
            // Small print beside it, apart: "Dynamics of Work from Home in The Time of   12 Jan 2021".
            let size = middle(&l, 0.5)?;
            if let Some(k) = (1..l.len()).find(|k| l[*k].bbox[0] - l[*k - 1].bbox[2] > size && l[*k..].iter().all(|g| g.size < size * 0.8)) {
                l.truncate(k);
            }
            if let Some(k) = (1..l.len()).rev().find(|k| l[*k].bbox[0] - l[*k - 1].bbox[2] > size && l[..*k].iter().all(|g| g.size < size * 0.8)) {
                l.drain(..k);
            }
            // (Small capitals are as large as the capitals among them.)
            let capitals = !l.iter().any(|g| g.text.contains(char::is_lowercase));
            let size = if capitals { middle(&l, 0.9)? } else { size };
            Some(Line { size, bbox: crate::citations::union(&l), text: crate::citations::line_string(&l).0, glyphs: l })
        })
        .collect();
    // A journal's name, or that of a section, stands over the volume, the ISSN, the web address of the journal or the UDC number.
    static UNDER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let under = UNDER.get_or_init(|| regex::Regex::new(r"(?i)\b(vol|volume|том|cilt)\b\.? ?\d|\b(v|т)\. ?\d|\bissn\b|№ ?\d|(19|20)\d\d[;,] ?\d+ ?\(\d|journal homepage|e-?journal|index\.php|^(удк|udc|udk)\b").unwrap());
    let over_volume: Vec<bool> = (0..lines.len()).map(|i| lines[i].text.split_whitespace().count() <= 8 && lines.get(i + 1).is_some_and(|n| n.text.chars().count() < 110 && under.is_match(&n.text) && find_doi(&n.text).is_none())).collect();
    let named: Vec<String> = lines.iter().zip(&over_volume).filter(|(_, o)| **o).map(|(l, _)| l.text.trim().to_string()).collect();
    let lines: Vec<Line> = lines.into_iter().filter(|l| letters(&l.text) >= 3 && !not_a_title(&l.text)).collect();
    let mut sizes: Vec<f64> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).map(|g| g.size).collect();
    sizes.sort_by(f64::total_cmp);
    let body = sizes.get(sizes.len() / 2).copied().unwrap_or(0.0);
    let mut blocks: Vec<Vec<Line>> = Vec::new();
    for l in lines {
        // (Or one before it, where small print stands beside the title: "Received: 12 Jan 2021".)
        let last = blocks.len().saturating_sub(1);
        let goes_on = |i: usize, b: &[Line]| {
            let o = &b[b.len() - 1];
            (b[0].size / l.size - 1.0).abs() < 0.07 && (o.bbox[1] - l.bbox[3]).abs() < 1.3 * l.size && (i == last || l.size > body * 1.2 && o.bbox[1] > l.bbox[1] && o.bbox[0] < l.bbox[2] && o.bbox[2] > l.bbox[0])
        };
        match (last.saturating_sub(2)..blocks.len()).rev().find(|i| goes_on(*i, &blocks[*i])) {
            Some(i) => blocks[i].push(l),
            _ => blocks.push(vec![l]),
        }
    }
    let joined = |b: &[Line]| b.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
    // A journal's name is followed by the volume somewhere: "Lithos 288–289 (2017) 1–12".
    let heads: String = (1..=doc.get_pages().len().min(3) as u32).map(|p| crate::text::page_text(doc, p).to_lowercase() + "\n").collect();
    let banner = |t: &str| {
        let t = t.to_lowercase();
        t.split_whitespace().count() <= 8 && heads.match_indices(&t).map(|(i, _)| heads[i + t.len()..].trim_start_matches([' ', ',', '.', ':']).trim_start_matches("vol. ")).any(|t| {
            // (A title in a running head is followed by the page number alone.)
            let rest = t.trim_start_matches(|c: char| c.is_ascii_digit());
            rest.len() < t.len() && rest.trim_start_matches(' ').starts_with(['(', ',', ':', '–', '-'])
        })
    };
    blocks.retain(|b| {
        let t = joined(b);
        letters(&t) >= 8 && !not_a_title(&t) && !banner(&t)
    });
    // (Unless nothing else is left.)
    let journal = |b: &[Line]| b.len() <= 3 && named.iter().any(|n| n == b[b.len() - 1].text.trim());
    if blocks.iter().any(|b| !journal(b)) {
        blocks.retain(|b| !journal(b));
    }
    let max = blocks.iter().map(|b| b[0].size).fold(0.0, f64::max);
    // Some journals set the authors as large as the title, or a little larger.
    let title_at = blocks.iter().position(|b| b[0].size >= max * 0.95)?;
    // The largest of the texts that are larger than the running text, and no list of names.
    let words = |t: &str| t.split_whitespace().count() + t.chars().filter(|c| matches!(c, '\u{3040}'..='\u{9fff}')).count() / 3;
    let names = |t: &str| authors_only(t) || t.contains(',') && t.split_whitespace().all(|w| w.chars().find(|c| c.is_alphabetic()).is_none_or(char::is_uppercase));
    let larger = || {
        // (Over the running text after the largest line: under it stand the headings.)
        let end = blocks.iter().enumerate().position(|(i, b)| i > title_at && b.len() >= 10 && b[0].size < body * 1.06).unwrap_or(blocks.len());
        let fits = |b: &&Vec<Line>| b[0].size > body * 1.06 && b[0].size >= (max * 0.5).min(body * 1.4) && words(&joined(b)) >= 4 && !names(&joined(b));
        let most = blocks[..end].iter().filter(fits).map(|b| b[0].size).fold(0.0, f64::max);
        blocks[..end].iter().position(|b| fits(&b) && b[0].size >= most * 0.95)
    };
    let text = joined(&blocks[title_at]);
    let title_at = if authors_only(&text) {
        blocks[..title_at].iter().rposition(|b| b[0].size >= max * 0.75 && !authors_only(&joined(b))).or_else(|| larger().filter(|_| !text.contains(" and "))).unwrap_or(title_at)
    } else if words(&text) <= 3 {
        // "Original papers", "HEAD TO HEAD", a journal's name: a label over the title, which may be
        // no larger than the text but in capitals.
        let capitals = |b: &Vec<Line>| { let t = joined(b); words(&t) >= 4 && letters(&t) >= 20 && !t.contains(char::is_lowercase) && !names(&t) };
        larger().or_else(|| blocks.iter().position(capitals).filter(|i| *i > title_at)).unwrap_or(title_at)
    } else {
        title_at
    };
    let mut best = blocks.swap_remove(title_at);
    // Authors in the type of the title end it.
    if let Some(k) = (1..best.len()).find(|k| authors_only(&best[*k].text) && (best[*k].text.contains(',') || best[*k].text.contains(" and "))) {
        best.truncate(k);
    }
    let title: Vec<String> = best
        .iter()
        .map(|l| {
            // The digits of formulas ("MgSiO3") are small and lie off the line.
            let mut gs = l.glyphs.clone();
            for g in &glyphs {
                let digit = g.size < l.size * 0.85 && !g.text.is_empty() && g.text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | '–'));
                let mid = (g.bbox[1] + g.bbox[3]) / 2.0;
                // (Not the raised ones of the line below.)
                let other = || best.iter().any(|o| !std::ptr::eq(o, l) && o.glyphs.iter().any(|o| std::ptr::eq(*o, g)));
                if digit && !other() && mid > l.bbox[1] - 0.35 * l.size && mid < (l.bbox[1] + l.bbox[3]) / 2.0 && g.bbox[0] > l.bbox[0] && g.bbox[0] < l.bbox[2] + 0.3 * l.size && !gs.iter().any(|o| std::ptr::eq(*o, g)) {
                    gs.push(g);
                }
            }
            gs.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
            let t = crate::citations::line_string(&gs).0;
            ["RESEARCH LETTER", "RESEARCH ARTICLE", "OPEN ", "Research Paper ", "Research Article ", "Original Article "].iter().fold(t.trim(), |t, p| t.trim_start_matches(p)).trim().to_string()
        })
        .collect();
    let mut t = String::new();
    for l in &title {
        crate::text::join_line(&mut t, l);
    }
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = without_authors(&t).to_string();
    // (Fonts that cannot be read give signs, not words.)
    (t.len() >= 10 && letters(&t) * 2 > t.chars().filter(|c| !c.is_whitespace()).count()).then_some(t)
}

/// A conference abstract's title in capitals runs straight into its authors, "… PHASE
/// TRANSITIONS G. S. Collins1, H. J. Melosh2": only the title.
fn without_authors(t: &str) -> &str {
    let initial = |w: &str| { let mut c = w.chars(); c.next().is_some_and(char::is_uppercase) && c.next() == Some('.') };
    let surname = |w: &str| w.chars().next().is_some_and(char::is_uppercase) && w.chars().skip(1).take_while(|c| c.is_lowercase()).count() >= 1;
    let (mut at, mut start) = (0, None);
    for (i, w) in t.split(' ').enumerate() {
        if initial(w) {
            start = start.or(Some((i, at)));
        } else if let (Some((words, cut)), true) = (start, surname(w)) {
            return if words >= 4 { t[..cut].trim_end_matches([' ', '.', ':', ',']) } else { t };
        } else {
            start = None;
            // Lower case before any author: not a title in capitals.
            if w.chars().filter(|c| c.is_lowercase()).count() >= 3 {
                return t;
            }
        }
        at += w.len() + 1;
    }
    t
}

#[test]
fn dois_with_commas_and_gaps() {
    assert_eq!(find_doi("doi:10.1029/2007JB005,010.").as_deref(), Some("10.1029/2007JB005010"));
    assert_eq!(find_doi("doi:10.1130/0091-7613(2002)030<0231:FWS>2.0.CO;2.").as_deref(), Some("10.1130/0091-7613(2002)030<0231:FWS>2.0.CO;2"));
    assert_eq!(find_doi("https://doi.org/10.1111/maps.13716(2021).").as_deref(), Some("10.1111/maps.13716"));
    assert_eq!(find_doi("https://doi.org/10.1002/jcc.21259,2009.").as_deref(), Some("10.1002/jcc.21259"));
    assert_eq!(find_doi("https://doi.org/10.1016/S0012\u{2010}821X(00)00244\u{2010}2").as_deref(), Some("10.1016/S0012-821X(00)00244-2"));
    assert_eq!(find_doi("<https://doi.org/10.1029/2007JB005010>").as_deref(), Some("10.1029/2007JB005010"));
    assert_eq!(find_doi("10.1029/GM074p0073,doi:10.1029/GM074p0073,Earth").as_deref(), Some("10.1029/GM074p0073"));
    assert_eq!(reference_doi("http://dx.doi.org/10.1016/j. chemgeo.2004.08.038.").as_deref(), Some("10.1016/j.chemgeo.2004.08.038"));
    assert_eq!(reference_doi("https://doi.org/10.1016/j.epsl.2004. 08.018.").as_deref(), Some("10.1016/j.epsl.2004.08.018"));
    assert_eq!(reference_doi("doi:10.1038/nature02413. 12 pp.").as_deref(), Some("10.1038/nature02413"));
}

/// A manuscript with line numbers and the authors in the type of the title; raised digits in a
/// title's second line; a word parted at a line's end.
#[test]
fn titles_of_manuscripts_and_with_raised_digits() {
    let paper = |parts: &[(f64, f64, f64, &str)]| {
        let mut d = crate::pages::blank_document(600.0, 800.0);
        for (x, y, size, t) in parts {
            crate::stamp::add_text_at(&mut d, 1, x / 600.0, y / 800.0, t, &crate::stamp::TextStyle { size: *size, ..Default::default() }).unwrap();
        }
        guess_title(&d).unwrap_or_default()
    };
    let mut m = vec![(280.0, 50.0, 12.0, "Revision 1"), (150.0, 70.0, 12.0, "Making Tissintite: Mimicking Meteorites in the Multi-Anvil"), (150.0, 90.0, 12.0, "Melinda J. Rucks1, Matthew L. Whitaker1,2, Timothy D. Glotch1")];
    let n: Vec<String> = (1..12).map(|n| n.to_string()).collect();
    m.extend(n.iter().enumerate().map(|(i, n)| (40.0, 50.0 + 20.0 * i as f64, 11.0, n.as_str())));
    m.extend((0..8).map(|i| (90.0, 110.0 + 20.0 * i as f64, 12.0, "of the shocked meteorites, which is why it was made in the press")));
    assert_eq!(paper(&m), "Making Tissintite: Mimicking Meteorites in the Multi-Anvil");
    let raised = [(60.0, 100.0, 16.0, "Plume-ridge interaction at the conductive cool-"), (60.0, 121.0, 16.0, "ing center: Evidence from"), (262.0, 117.0, 10.0, "226"), (280.0, 121.0, 16.0, "Ra disequilibria"), (60.0, 300.0, 10.0, "Body text of the paper in small type")];
    let t = paper(&raised);
    assert!(t.starts_with("Plume-ridge interaction at the conductive cooling center: Evidence from") && t.ends_with("226Ra disequilibria"), "{t}");
}

/// A label or a journal's name is set larger than the title; a short title stays.
#[test]
fn a_label_over_the_title_is_not_the_title() {
    let paper = |parts: &[(f64, f64, &str)]| {
        let mut d = crate::pages::blank_document(600.0, 800.0);
        let body = (0..9).map(|i| (300.0 + 14.0 * i as f64, 10.0, "Serum samples of patients collected through vascular access devices"));
        for (y, size, t) in parts.iter().copied().chain(body) {
            crate::stamp::add_text_at(&mut d, 1, 0.1, y / 800.0, t, &crate::stamp::TextStyle { size, ..Default::default() }).unwrap();
        }
        guess_title(&d).unwrap_or_default()
    };
    let title = "Simple method for eliminating fibrinogen";
    for label in ["Original papers", "HEAD TO HEAD", "Jurnal Kesehatan Gigi dan Mulut", "Revue de l'Est, vol. 42, 2002", "Dorota Pankowska"] {
        assert_eq!(paper(&[(60.0, 20.0, label), (110.0, 14.0, title), (150.0, 11.5, "Anamarija Rade, Irena Kocijan, Ana Turcic")]), title, "{label}");
    }
    assert_eq!(paper(&[(60.0, 20.0, "Shocked quartz"), (110.0, 12.0, "Anamarija Rade, Irena Kocijan, Ana Turcic")]), "Shocked quartz");
}

#[test]
fn authors_are_not_a_title() {
    for a in ["Jo€rg FRITZ1,*, Ansgar GRESHAKE2, and Vera A. FERNANDES2", "Takashi Mouri and Masaki Enami", "William F. Bottke"] {
        assert!(authors_only(a), "{a}");
    }
    for t in ["Strategi Digital Marketing Dalam Pengembangan Akun Kreator PT. Uplus Technology", "Shock Wave Data for Rocks", "Vapor Growth and Melting", "PHASES IN MgSiO3", "Lonar Crater, India"] {
        assert!(!authors_only(t), "{t}");
    }
    assert!(not_a_title("Journal of Geophysical Research: Solid Earth") && not_a_title("doi:10.1016/j.epsl.2004.08.018"));
    assert!(not_a_title("Chemical Geology, 20 (1977) 325-343") && not_a_title("© 1969 Nature Publishing Group"));
    assert!(!not_a_title("Reviews of the shock stages in meteorites as seen by many authors over several decades of work"));
}

#[test]
fn a_title_in_capitals_ends_before_its_authors() {
    assert_eq!(without_authors("IMPROVEMENTS TO ANEOS FOR MULTIPLE PHASE TRANSITIONS G. S. Collins1, H. J. Melosh2 1Impacts"), "IMPROVEMENTS TO ANEOS FOR MULTIPLE PHASE TRANSITIONS");
    assert_eq!(without_authors("SHOCK VEINS IN TENHAM. T. G. Sharp, Z. Xie"), "SHOCK VEINS IN TENHAM");
    for whole in ["HIGH-PRESSURE (Mg,Fe)SiO3 IN SHOCKED CHONDRITES", "The structure of olivine after H. Strunz", "PHASES IN THE SYSTEM MgO-SiO2 AT 20 GPa"] {
        assert_eq!(without_authors(whole), whole);
    }
}

pub(crate) fn crossref_get(url: &str) -> Result<String> {
    crate::net::allowed("looking up the reference on Crossref")?;
    ureq::get(url)
        .header("User-Agent", "Glyphbind/0.1 (desktop PDF editor)")
        .call()
        .map_err(|e| GlyphbindError::InvalidArgument(match e {
            ureq::Error::StatusCode(404) => "Crossref has no record of it".to_string(),
            e => format!("Could not reach Crossref: {e}"),
        }))?
        .body_mut()
        .read_to_string()
        .map_err(|e| GlyphbindError::InvalidArgument(format!("Crossref reply: {e}")))
}

/// Up to `rows` works that best match a title or citation text (needs internet).
pub fn search(query: &str, rows: usize) -> Result<Vec<Work>> {
    let q: String = query.chars().map(|c| if c.is_alphanumeric() { c.to_string() } else { " ".into() }).collect::<String>().split_whitespace().collect::<Vec<_>>().join("+");
    if q.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Type a title to search for".into()));
    }
    let body = crossref_get(&format!("https://api.crossref.org/works?rows={rows}&query.bibliographic={q}"))?;
    let v: Value = serde_json::from_str(&body).map_err(|e| GlyphbindError::InvalidArgument(format!("Crossref reply: {e}")))?;
    let items = v.get("message").and_then(|m| m.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
    items.iter().map(|i| parse_crossref(&serde_json::json!({ "message": i }).to_string())).collect()
}

/// Looks the DOI up on Crossref (needs internet). Only the DOI is sent.
pub fn lookup(doi: &str) -> Result<Work> {
    let body = crossref_get(&format!("https://api.crossref.org/works/{}", doi_in_url(doi.trim()))).map_err(|e| match e {
        GlyphbindError::InvalidArgument(m) if m.contains("no record") => GlyphbindError::InvalidArgument(format!("Crossref does not know the DOI {doi}")),
        e => e,
    })?;
    parse_crossref(&body)
}

impl Work {
    pub fn year_text(&self) -> String {
        self.year.map(|y| y.to_string()).unwrap_or_else(|| "n.d.".into())
    }

    /// e.g. "Ballaran T.B., Kurnosov A., … (2012) Title. Journal 333–334, 181–190. https://doi.org/…"
    pub fn citation(&self) -> String {
        let names: Vec<String> = self.authors.iter().map(|(f, g)| {
            let initials: String = g.split(|c: char| c.is_whitespace() || c == '-').filter(|w| !w.is_empty()).map(|w| format!("{}.", w.chars().next().unwrap())).collect();
            if initials.is_empty() { f.clone() } else { format!("{f} {initials}") }
        }).collect();
        let authors = match names.len() {
            0 => String::new(),
            1..=6 => names.join(", "),
            _ => format!("{}, et al.", names[..6].join(", ")),
        };
        let mut s = format!("{authors} ({}) {}.", self.year_text(), self.title.trim_end_matches('.'));
        if !self.journal.is_empty() {
            s.push_str(&format!(" {}", self.journal));
            if !self.volume.is_empty() {
                s.push_str(&format!(" {}", self.volume));
                if !self.issue.is_empty() {
                    s.push_str(&format!("({})", self.issue));
                }
            }
            if !self.pages.is_empty() {
                s.push_str(&format!(", {}", self.pages));
            }
            s.push('.');
        }
        if !self.doi.is_empty() {
            s.push_str(&format!(" https://doi.org/{}", self.doi));
        }
        s.trim().to_string()
    }

    /// The reference in a journal style. `style` is one of [`STYLES`]; anything else gives
    /// Glyphbind's own (`citation`).
    pub fn cite(&self, style: &str) -> String {
        // "Kishan Kumar" → "K. K."; "Jean-Pierre" → "J.-P."
        let initials = |given: &str, dot: bool| -> Vec<String> {
            given
                .split_whitespace()
                .map(|w| w.split('-').filter_map(|p| p.chars().next()).map(|c| if dot { format!("{c}.") } else { c.to_string() }).collect::<Vec<_>>().join(if dot { "-" } else { "" }))
                .collect()
        };
        let year = self.year_text();
        let title = self.title.trim_end_matches('.');
        let doi = if self.doi.is_empty() { String::new() } else { format!("https://doi.org/{}", self.doi) };
        let short = if self.journal_short.is_empty() { &self.journal } else { &self.journal_short };
        let join_and = |names: Vec<String>, amp: &str, comma_before: bool| -> String {
            match names.len() {
                0 => String::new(),
                1 => names[0].clone(),
                n => format!("{}{} {amp} {}", names[..n - 1].join(", "), if comma_before { "," } else { "" }, names[n - 1]),
            }
        };
        match style {
            "APA" => {
                let names: Vec<String> = self.authors.iter().map(|(f, g)| if g.is_empty() { f.clone() } else { format!("{f}, {}", initials(g, true).join(" ")) }).collect();
                // Up to 20 authors; of more, the first 19 and the last.
                let who = if names.len() > 20 { format!("{}, … {}", names[..19].join(", "), names[names.len() - 1]) } else { join_and(names, "&", true) };
                let mut s = format!("{who} ({year}). {title}.");
                if !self.journal.is_empty() {
                    s.push_str(&format!(" {}", self.journal));
                    if !self.volume.is_empty() {
                        s.push_str(&format!(", {}", self.volume));
                        if !self.issue.is_empty() {
                            s.push_str(&format!("({})", self.issue));
                        }
                    }
                    if !self.pages.is_empty() {
                        s.push_str(&format!(", {}", self.pages));
                    }
                    s.push('.');
                }
                if !doi.is_empty() {
                    s.push_str(&format!(" {doi}"));
                }
                s
            }
            "Nature" => {
                let names: Vec<String> = self.authors.iter().map(|(f, g)| if g.is_empty() { f.clone() } else { format!("{f}, {}", initials(g, true).join(" ")) }).collect();
                let who = if names.len() > 5 { format!("{} et al.", names[0]) } else { join_and(names, "&", false) };
                let mut s = format!("{who} {title}. {short}");
                if !self.volume.is_empty() {
                    s.push_str(&format!(" {}", self.volume));
                }
                if !self.pages.is_empty() {
                    s.push_str(&format!(", {}", self.pages));
                }
                s.push_str(&format!(" ({year})."));
                s
            }
            "Elsevier" => {
                let names: Vec<String> = self.authors.iter().map(|(f, g)| if g.is_empty() { f.clone() } else { format!("{f}, {}", initials(g, true).join("")) }).collect();
                let mut s = format!("{}, {year}. {title}. {}", names.join(", "), self.journal);
                if !self.volume.is_empty() {
                    s.push_str(&format!(" {}", self.volume));
                }
                if !self.pages.is_empty() {
                    s.push_str(&format!(", {}", self.pages));
                }
                s.push('.');
                if !doi.is_empty() {
                    s.push_str(&format!(" {doi}"));
                }
                s
            }
            "Vancouver" => {
                let names: Vec<String> = self.authors.iter().take(6).map(|(f, g)| format!("{f} {}", initials(g, false).join("")).trim_end().to_string()).collect();
                let more = if self.authors.len() > 6 { ", et al" } else { "" };
                // NLM abbreviations have no full stops: "Earth Planet Sci Lett".
                let mut s = format!("{}{more}. {title}. {}. {year}", names.join(", "), short.replace('.', ""));
                if !self.volume.is_empty() {
                    s.push_str(&format!(";{}", self.volume));
                    if !self.issue.is_empty() {
                        s.push_str(&format!("({})", self.issue));
                    }
                }
                if !self.pages.is_empty() {
                    s.push_str(&format!(":{}", self.pages));
                }
                s.push('.');
                if !self.doi.is_empty() {
                    s.push_str(&format!(" doi:{}", self.doi));
                }
                s
            }
            _ => self.citation(),
        }
    }

    /// Citation key like "Ballaran2012Effect".
    pub fn key(&self) -> String {
        let first = self.authors.first().map(|a| a.0.as_str()).unwrap_or("Anon");
        let word = self.title.split_whitespace().find(|w| w.len() > 3 && !matches!(w.to_lowercase().as_str(), "the" | "from" | "with" | "into")).unwrap_or("");
        let ascii = |s: &str| to_ascii(s).chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
        format!("{}{}{}", ascii(first), self.year.map(|y| y.to_string()).unwrap_or_default(), ascii(word))
    }

    pub fn bibtex(&self) -> String {
        let kind = match self.kind.as_str() {
            "book" | "monograph" => "book",
            "book-chapter" | "book-section" => "incollection",
            "proceedings-article" => "inproceedings",
            _ => "article",
        };
        let esc = |s: &str| s.replace('&', "\\&").replace('%', "\\%").replace('#', "\\#").replace('_', "\\_");
        let mut fields = vec![
            ("author", self.authors.iter().map(|(f, g)| if g.is_empty() { if f.contains(' ') { format!("{{{f}}}") } else { f.clone() } } else { format!("{f}, {g}") }).collect::<Vec<_>>().join(" and ")),
            ("title", format!("{{{}}}", esc(&self.title))),
            (if matches!(kind, "incollection" | "inproceedings") { "booktitle" } else { "journal" }, esc(&self.journal)),
            ("year", self.year.map(|y| y.to_string()).unwrap_or_default()),
            ("volume", self.volume.clone()),
            ("number", self.issue.clone()),
            ("pages", self.pages.replace('–', "--")),
            ("publisher", esc(&self.publisher)),
            ("doi", self.doi.clone()),
        ];
        fields.retain(|(_, v)| !v.is_empty());
        let body: Vec<String> = fields.iter().map(|(k, v)| format!("  {k} = {{{v}}}")).collect();
        format!("@{kind}{{{},\n{}\n}}\n", self.key(), body.join(",\n"))
    }

    pub fn ris(&self) -> String {
        let ty = match self.kind.as_str() {
            "book" | "monograph" => "BOOK",
            "book-chapter" | "book-section" => "CHAP",
            "proceedings-article" => "CPAPER",
            _ => "JOUR",
        };
        let mut out = vec![format!("TY  - {ty}")];
        for (f, g) in &self.authors {
            out.push(format!("AU  - {f}{}", if g.is_empty() { String::new() } else { format!(", {g}") }));
        }
        let (sp, ep) = self.pages.split_once('–').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((self.pages.clone(), String::new()));
        for (tag, v) in [("TI", self.title.clone()), ("JO", self.journal.clone()), ("PY", self.year.map(|y| y.to_string()).unwrap_or_default()), ("VL", self.volume.clone()), ("IS", self.issue.clone()), ("SP", sp), ("EP", ep), ("PB", self.publisher.clone()), ("DO", self.doi.clone())] {
            if !v.is_empty() {
                out.push(format!("{tag}  - {v}"));
            }
        }
        out.push("ER  - ".into());
        out.join("\r\n") + "\r\n"
    }

    /// Journal abbreviation for file names: initials of a multi-word name
    /// ("Earth and Planetary Science Letters" → "EPSL"), else the single word ("Icarus").
    pub fn journal_abbrev(&self) -> String {
        let name = if self.journal.is_empty() { &self.journal_short } else { &self.journal };
        let words: Vec<&str> = name.split(|c: char| c.is_whitespace() || c == '-' || c == ':').filter(|w| !w.is_empty()).collect();
        let skip = |w: &str| matches!(w.to_lowercase().as_str(), "and" | "of" | "the" | "for" | "in" | "et" | "&" | "de" | "der" | "und" | "on");
        let initials: String = words.iter().filter(|w| !skip(w)).filter_map(|w| w.chars().next()).filter(|c| c.is_alphabetic()).flat_map(char::to_uppercase).collect();
        match initials.len() {
            0 => String::new(),
            1 => words.first().map(|w| w.to_string()).unwrap_or_default(),
            _ => initials,
        }
    }

    /// "Family_Year_Journal_Title.pdf", safe for Windows, at most ~150 characters.
    pub fn file_name(&self) -> String {
        let mut parts = vec![self.authors.first().map(|a| a.0.clone()).unwrap_or_else(|| "Unknown".into()), self.year_text()];
        let j = self.journal_abbrev();
        if !j.is_empty() {
            parts.push(j);
        }
        parts.push(self.title.clone());
        let raw = parts.join("_");
        let safe: String = raw.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { ' ' } else { c }).collect();
        let mut name = safe.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.chars().count() > 150 {
            name = name.chars().take(150).collect::<String>().trim_end().to_string();
        }
        format!("{}.pdf", name.trim_end_matches(['.', ' ']))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossref_codes_article_numbers_and_subtitles_are_read() {
        let w = parse_crossref(r#"{"message":{"DOI":"10.1111/maps.1","type":"journal-article","title":["High\u2010pressure SiO\n   <sub>2</sub>\n   at P &lt; 20 GPa"],"subtitle":["A review"],"container-title":["Meteoritics &amp; Planetary Science"],"article-number":"1737","volume":"4","issued":{"date-parts":[[2013]]},"author":[{"name":"The Impact Team"},{"family":"\u015eeng\u00f6r","given":"Jean-Pierre"}]}}"#).unwrap();
        assert_eq!(w.title, "High-pressure SiO2 at P < 20 GPa: A review");
        assert_eq!((w.journal.as_str(), w.pages.as_str()), ("Meteoritics & Planetary Science", "1737"));
        assert!(w.bibtex().contains("journal = {Meteoritics \\& Planetary Science}") && w.bibtex().contains("{{The Impact Team} and Şengör, Jean-Pierre}"), "{}", w.bibtex());
        assert_eq!(w.cite("APA"), "The Impact Team, & Şengör, J.-P. (2013). High-pressure SiO2 at P < 20 GPa: A review. Meteoritics & Planetary Science, 4, 1737. https://doi.org/10.1111/maps.1");
        assert_eq!(to_ascii("Şengör"), "Sengor");
        let many = Work { authors: (0..25).map(|i| (format!("A{i}"), "B".into())).collect(), ..w };
        let apa = many.cite("APA");
        assert!(apa.contains("A18, B., … A24, B. (2013)") && !apa.contains("A19"), "{apa}");
    }

    const REPLY: &str = r#"{"status":"ok","message":{"DOI":"10.1016/j.epsl.2012.03.029","type":"journal-article",
        "title":["Effect of chemistry on the compressibility of silicate perovskite in the lower mantle"],
        "author":[{"given":"Tiziana","family":"Boffa Ballaran"},{"given":"Alexander","family":"Kurnosov"},{"given":"Daniel J.","family":"Frost"}],
        "container-title":["Earth and Planetary Science Letters"],"short-container-title":["Earth and Planetary Science Letters"],
        "volume":"333-334","page":"181-190","publisher":"Elsevier BV","issued":{"date-parts":[[2012,6]]}}}"#;

    #[test]
    fn doi_detection() {
        assert_eq!(find_doi("Phys Chem Minerals (2013) 40:425–437\nDOI 10.1007/s00269-013-0580-x\n").as_deref(), Some("10.1007/s00269-013-0580-x"));
        assert_eq!(find_doi("see https://doi.org/10.1126/science.288.5472.1632).").as_deref(), Some("10.1126/science.288.5472.1632"));
        assert_eq!(find_doi("doi:10.1016/j.epsl.2012.03.029, accepted").as_deref(), Some("10.1016/j.epsl.2012.03.029"));
        assert_eq!(find_doi("pressure of 10.5 GPa and 210.1/2"), None);
        assert_eq!(find_doi("(doi:10.1130/2007.2421(05)).").as_deref(), Some("10.1130/2007.2421(05)"));
        assert_eq!(find_doi("www.pnas.org/lookup/suppl/doi:10.1073/pnas.2108736118/-/DCSupplemental").as_deref(), Some("10.1073/pnas.2108736118"));
        assert_eq!(find_doi("no identifier here"), None);
    }

    #[test]
    fn a_list_without_a_heading_is_found() {
        let t = "Ringwoodite grows in veins [1] and [2]. Olivine [1,2] melts. References: [1] Chen M. (2004) PNAS, doi:10.1073/pnas.0405048101. [2] Xie Z. (2006) GCA.";
        assert_eq!(numbered_list(t), t.find("[1] Chen"));
        assert_eq!(numbered_list("As shown in [1] Raman bands shift; see also [2] for the rest."), None);
    }

    #[test]
    fn dois_of_other_papers_are_told_apart() {
        assert!(several_references("a) Melosh (2007) MaPS 42, 2079. e) Luo (2002) GRL 29, doi:10.1029/2002GL015627, 2002."));
        assert!(!several_references("Citation: Shaw C. S. J. (2013) MaPS, doi:10.1111/maps.12100 (2013)"));
        let t = "end of a report\n10.1126/science.1254787\nDiscovery of bridgmanite\nThe Advanced 10.1126/science.1259369\nsee doi:10.1126/science.288.5472";
        assert_eq!(bare_science_doi(t).as_deref(), Some("10.1126/science.1259369"));
        assert_eq!(nature_doi("rise.\nReceived 15 July; accepted 22 December 2003; doi:10.1038/nature02309.\n1. Douglas").as_deref(), Some("10.1038/nature02309"));
        assert_eq!(nature_doi("see doi:10.1038/nature02309"), None);
        assert_eq!(bare_science_doi("https://www.science.org/doi/10.1126/science.abc1234"), None);
    }

    #[test]
    fn crossref_to_citation_bibtex_ris_and_file_name() {
        let w = parse_crossref(REPLY).unwrap();
        assert_eq!((w.year, w.authors.len(), w.pages.as_str()), (Some(2012), 3, "181–190"));
        assert_eq!(w.journal_abbrev(), "EPSL");
        assert_eq!(w.file_name(), "Boffa Ballaran_2012_EPSL_Effect of chemistry on the compressibility of silicate perovskite in the lower mantle.pdf");
        let c = w.citation();
        assert!(c.starts_with("Boffa Ballaran T., Kurnosov A., Frost D.J. (2012) Effect of chemistry"), "{c}");
        assert!(c.ends_with("Earth and Planetary Science Letters 333-334, 181–190. https://doi.org/10.1016/j.epsl.2012.03.029"), "{c}");
        let b = w.bibtex();
        assert!(b.starts_with("@article{BoffaBallaran2012Effect,\n"), "{b}");
        assert!(b.contains("author = {Boffa Ballaran, Tiziana and Kurnosov, Alexander and Frost, Daniel J.}") && b.contains("pages = {181--190}"), "{b}");
        let r = w.ris();
        assert!(r.starts_with("TY  - JOUR\r\nAU  - Boffa Ballaran, Tiziana") && r.contains("SP  - 181\r\nEP  - 190") && r.ends_with("ER  - \r\n"), "{r}");
        // Other journal names.
        let abbrev = |j: &str| Work { journal: j.into(), ..Default::default() }.journal_abbrev();
        assert_eq!(abbrev("American Mineralogist"), "AM");
        assert_eq!(abbrev("Icarus"), "Icarus");
        assert_eq!(abbrev("Geochimica et Cosmochimica Acta"), "GCA");
        assert_eq!(abbrev("Meteoritics & Planetary Science"), "MPS");
        // Titles with markup and unsafe characters.
        let w2 = parse_crossref(r#"{"message":{"title":["Shock in MgSiO<sub>3</sub>: a <i>review</i>?"],"author":[{"family":"Tiwari"}],"issued":{"date-parts":[[2024]]}}}"#).unwrap();
        assert_eq!(w2.title, "Shock in MgSiO3: a review?");
        assert_eq!(w2.file_name(), "Tiwari_2024_Shock in MgSiO3 a review.pdf");
        let w3 = Work { authors: vec![("Bläß".into(), "Ulrich W.".into())], year: Some(2013), title: "Shock-induced formation".into(), ..Default::default() };
        assert_eq!(w3.key(), "Blass2013Shockinduced");
    }

    #[test]
    fn citation_styles() {
        let w = Work { doi: "10.1016/j.epsl.2020.1".into(), title: "Ringwoodite in shocked chondrites".into(), authors: vec![("Tiwari".into(), "Kishan Kumar".into()), ("Gillet".into(), "Jean-Pierre".into())], year: Some(2020), journal: "Earth and Planetary Science Letters".into(), journal_short: "Earth Planet. Sci. Lett.".into(), volume: "540".into(), issue: "2".into(), pages: "116–120".into(), ..Default::default() };
        assert_eq!(w.cite("APA"), "Tiwari, K. K., & Gillet, J.-P. (2020). Ringwoodite in shocked chondrites. Earth and Planetary Science Letters, 540(2), 116–120. https://doi.org/10.1016/j.epsl.2020.1");
        assert_eq!(w.cite("Nature"), "Tiwari, K. K. & Gillet, J.-P. Ringwoodite in shocked chondrites. Earth Planet. Sci. Lett. 540, 116–120 (2020).");
        assert_eq!(w.cite("Elsevier"), "Tiwari, K.K., Gillet, J.-P., 2020. Ringwoodite in shocked chondrites. Earth and Planetary Science Letters 540, 116–120. https://doi.org/10.1016/j.epsl.2020.1");
        assert_eq!(w.cite("Vancouver"), "Tiwari KK, Gillet JP. Ringwoodite in shocked chondrites. Earth Planet Sci Lett. 2020;540(2):116–120. doi:10.1016/j.epsl.2020.1");
        assert_eq!(w.cite("Glyphbind"), w.citation());
    }
}
