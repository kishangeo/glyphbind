//! Compare papers: a table with one row per paper and one column per question you choose
//! (sample, method, pressure, phases found, …), filled in by the local AI from each paper's
//! own pages. Every cell names the page it came from, and is checked against that page: its
//! numbers must be printed there. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use crate::ai::LocalAi;
use crate::error::Result;

/// Columns offered until the user chooses their own.
pub const DEFAULT_COLUMNS: &str = "Sample; Method; Pressure (GPa); Temperature; Phases found; Main result";

/// Text sent to the model per paper (the first page and the pages that best match the columns).
const MAX_CHARS: usize = 12_000;

/// What the model is told a missing value looks like.
const NOT_STATED: &str = "not stated";

/// A paper's text, page by page.
#[derive(Debug, Clone)]
pub struct Paper {
    pub path: PathBuf,
    pub pages: Vec<String>,
}

impl Paper {
    /// From the Library's index (no need to read the PDF again).
    pub fn from_entry(e: &crate::library::Entry) -> Paper {
        let ends = e.page_starts.iter().skip(1).map(|s| *s as usize).chain([e.text.len()]);
        let pages = e.page_starts.iter().zip(ends).map(|(a, b)| e.text.get(*a as usize..b.min(e.text.len())).unwrap_or("").trim_end_matches('\u{c}').to_string()).collect();
        Paper { path: e.path.clone(), pages }
    }

    pub fn from_file(path: &Path) -> Result<Paper> {
        let doc = lopdf::Document::load(path)?;
        let n = doc.get_pages().len() as u32;
        Ok(Paper { path: path.to_path_buf(), pages: (1..=n).map(|p| crate::text::page_text(&doc, p)).collect() })
    }
}

/// One cell of the table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    /// The value, or empty when the paper does not state it.
    pub value: String,
    /// The page the value is from.
    pub page: Option<u32>,
    /// The value was found on that page (all its numbers are printed there, or most of its
    /// words). Unchecked cells need a look before use.
    pub checked: bool,
}

/// One paper's row: a cell per column, or why it could not be filled.
#[derive(Debug, Clone)]
pub struct Row {
    pub path: PathBuf,
    pub cells: Vec<Cell>,
    pub error: Option<String>,
}

/// The columns typed as "A; B; C" (or one per line).
pub fn parse_columns(text: &str) -> Vec<String> {
    text.split([';', '\n']).map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3).map(str::to_lowercase).collect()
}

/// The pages sent for a paper: the first (title and abstract), then for each column the page
/// that has the most of its words, then the next best pages, up to [`MAX_CHARS`].
pub fn pages_for(paper: &Paper, columns: &[String]) -> Vec<u32> {
    let lower: Vec<String> = paper.pages.iter().map(|p| p.to_lowercase()).collect();
    let score = |page: usize, ws: &[String]| ws.iter().map(|w| lower[page].matches(w.as_str()).count().min(5)).sum::<usize>();
    let mut chosen: Vec<usize> = Vec::new();
    if !paper.pages.is_empty() {
        chosen.push(0);
    }
    for c in columns {
        let ws = words(c);
        if let Some(best) = (0..paper.pages.len()).filter(|p| score(*p, &ws) > 0).max_by_key(|p| (score(*p, &ws), std::cmp::Reverse(*p))) {
            if !chosen.contains(&best) {
                chosen.push(best);
            }
        }
    }
    // Then the pages that match all the columns best (results and discussion).
    let all: Vec<String> = columns.iter().flat_map(|c| words(c)).collect();
    let mut rest: Vec<usize> = (0..paper.pages.len()).filter(|p| !chosen.contains(p)).collect();
    rest.sort_by_key(|p| std::cmp::Reverse(score(*p, &all)));
    chosen.extend(rest);
    let mut total = 0;
    let mut out: Vec<u32> = Vec::new();
    for p in chosen {
        let len = paper.pages[p].len();
        if total + len > MAX_CHARS && !out.is_empty() {
            continue;
        }
        total += len;
        out.push(p as u32 + 1);
    }
    out.sort();
    out
}

/// What the model is asked for one paper.
pub fn prompt(paper: &Paper, columns: &[String]) -> String {
    let pages: String = pages_for(paper, columns)
        .iter()
        .map(|p| {
            let t: String = paper.pages[*p as usize - 1].split_whitespace().collect::<Vec<_>>().join(" ");
            let t: String = t.chars().take(MAX_CHARS).collect();
            format!("[page {p}] {t}\n\n")
        })
        .collect();
    let fields = columns.iter().map(|c| format!("\"{}\"", c.replace('"', "'"))).collect::<Vec<_>>().join(", ");
    format!(
        "Below are pages of one scientific paper. For each of these fields: {fields}, give the paper's own answer in a few words. Use only what the pages say and copy numbers and units exactly as printed. If the paper does not say, write \"{NOT_STATED}\".\n\
         Answer with JSON only: an object with one key per field, each {{\"value\": \"…\", \"page\": N}} where N is the page number the value is taken from.\n\n{pages}"
    )
}

/// Numbers in a text, written the same way ("1,5" → "1.5").
fn numbers(s: &str) -> Vec<String> {
    let re = regex::Regex::new(r"\d+(?:[.,]\d+)?").unwrap();
    re.find_iter(s).map(|m| m.as_str().replace(',', ".")).collect()
}

/// A value is found on its page when every number in it is printed there (as a whole number,
/// not part of a longer one) or, for a value without numbers, when at least half of its words are.
pub fn found_on_page(value: &str, page: &str) -> bool {
    let nums = numbers(value);
    if !nums.is_empty() {
        let on_page = numbers(page);
        return nums.iter().all(|n| on_page.contains(n));
    }
    // Words of three letters and more: acronyms such as TEM or XRD count.
    let ws: Vec<String> = value.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).map(str::to_lowercase).collect();
    if ws.is_empty() {
        return false;
    }
    let lower = page.to_lowercase();
    ws.iter().filter(|w| lower.contains(w.as_str())).count() * 2 >= ws.len()
}

/// Reads the model's answer: the JSON object (even with text around it), one cell per column.
pub fn parse_answer(answer: &str, paper: &Paper, columns: &[String]) -> Vec<Cell> {
    let json = answer.find('{').and_then(|a| answer.rfind('}').filter(|b| *b > a).map(|b| &answer[a..=b]));
    let v: serde_json::Value = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    columns
        .iter()
        .map(|c| {
            // The key as given, or the same ignoring case and spacing.
            let key = |k: &str| k.trim().to_lowercase() == c.trim().to_lowercase();
            let item = v.get(c).or_else(|| v.as_object().and_then(|o| o.iter().find(|(k, _)| key(k)).map(|(_, x)| x)));
            let (value, page) = match item {
                Some(serde_json::Value::Object(o)) => (
                    o.get("value").map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default(),
                    o.get("page").and_then(|p| p.as_u64().or_else(|| p.as_str().and_then(|s| s.trim().trim_start_matches("p.").trim().parse().ok()))),
                ),
                Some(serde_json::Value::String(s)) => (s.clone(), None),
                Some(x) if !x.is_null() => (x.to_string(), None),
                _ => (String::new(), None),
            };
            let value = value.trim().to_string();
            if value.is_empty() || value.eq_ignore_ascii_case(NOT_STATED) || value.eq_ignore_ascii_case("n/a") {
                return Cell::default();
            }
            let page = page.map(|p| p as u32).filter(|p| *p >= 1 && (*p as usize) <= paper.pages.len());
            // A page the model did not name (or named wrongly): the first page that has the value.
            let page = page.filter(|p| found_on_page(&value, &paper.pages[*p as usize - 1])).or_else(|| (1..=paper.pages.len() as u32).find(|p| found_on_page(&value, &paper.pages[*p as usize - 1]))).or(page);
            let checked = page.is_some_and(|p| found_on_page(&value, &paper.pages[p as usize - 1]));
            Cell { value, page, checked }
        })
        .collect()
}

/// Fills one paper's row with the local model.
pub fn compare_paper(ai: &LocalAi, paper: &Paper, columns: &[String]) -> Row {
    if paper.pages.iter().all(|p| p.trim().is_empty()) {
        return Row { path: paper.path.clone(), cells: vec![Cell::default(); columns.len()], error: Some("no text (run OCR first)".into()) };
    }
    match ai.generate_json(&prompt(paper, columns)) {
        Ok(a) => Row { path: paper.path.clone(), cells: parse_answer(&a, paper, columns), error: None },
        Err(e) => Row { path: paper.path.clone(), cells: vec![Cell::default(); columns.len()], error: Some(e.to_string()) },
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// The table as CSV: the file, then value and page for each column ("?" after a page that
/// did not check out).
pub fn table_csv(rows: &[Row], columns: &[String]) -> String {
    let mut out = String::from("file");
    for c in columns {
        out.push_str(&format!(",{},{} page", csv_field(c), csv_field(c)));
    }
    out.push('\n');
    for r in rows {
        out.push_str(&csv_field(&file_name(&r.path)));
        for c in &r.cells {
            let page = c.page.map(|p| format!("{p}{}", if c.checked { "" } else { "?" })).unwrap_or_default();
            out.push_str(&format!(",{},{page}", csv_field(&c.value)));
        }
        out.push('\n');
    }
    out
}

/// The table in Markdown, each value linked to its page (glyphbind:// links open the PDF there,
/// e.g. from Obsidian); ⚠ marks a value not found on its page.
pub fn table_markdown(rows: &[Row], columns: &[String]) -> String {
    let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
    let mut out = format!("| Paper | {} |\n|---|{}\n", columns.iter().map(|c| cell(c)).collect::<Vec<_>>().join(" | "), "---|".repeat(columns.len()));
    for r in rows {
        out.push_str(&format!("| [{}]({}) |", cell(&file_name(&r.path)), crate::review::deep_link(&r.path, 1)));
        for c in &r.cells {
            let v = match c.page {
                _ if c.value.is_empty() => "—".to_string(),
                Some(p) => format!("{} ([p. {p}]({})){}", cell(&c.value), crate::review::deep_link(&r.path, p), if c.checked { "" } else { " ⚠" }),
                None => format!("{} ⚠", cell(&c.value)),
            };
            out.push_str(&format!(" {v} |"));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper() -> Paper {
        Paper {
            path: PathBuf::from("Smith 2020.pdf"),
            pages: vec![
                "Shock veins in the Tenham L6 chondrite. Abstract: we studied ringwoodite.".into(),
                "Methods. Raman spectroscopy and TEM were used on polished sections.".into(),
                "Results. Ringwoodite and majorite crystallised at 18-23 GPa and about 2000 °C.".into(),
            ],
        }
    }

    #[test]
    fn answers_are_read_and_checked_against_their_page() {
        let cols = parse_columns("Sample; Method;\nPressure (GPa); Phases found; Age");
        assert_eq!(cols.len(), 5);
        let answer = r#"Sure! {"Sample": {"value": "Tenham L6 chondrite", "page": 1},
            "method": {"value": "Raman spectroscopy, TEM", "page": "2"},
            "Pressure (GPa)": {"value": "18-23 GPa", "page": 1},
            "Phases found": {"value": "ringwoodite, majorite, wadsleyite at 25 GPa", "page": 3},
            "Age": {"value": "not stated", "page": null}}"#;
        let cells = parse_answer(answer, &paper(), &cols);
        assert_eq!(cells[0], Cell { value: "Tenham L6 chondrite".into(), page: Some(1), checked: true });
        // Keys match ignoring case; the page may come as text.
        assert_eq!((cells[1].page, cells[1].checked), (Some(2), true));
        // The wrong page is corrected to the page that has the numbers.
        assert_eq!((cells[2].page, cells[2].checked), (Some(3), true));
        // "25" is not on any page: kept, but not checked.
        assert_eq!((cells[3].page, cells[3].checked), (Some(3), false));
        assert_eq!(cells[4], Cell::default());
        // Not JSON at all: empty cells, no panic.
        assert!(parse_answer("I cannot help with that.", &paper(), &cols).iter().all(|c| c.value.is_empty()));
    }

    #[test]
    fn numbers_must_match_whole() {
        assert!(found_on_page("2000 °C", "at about 2000 °C"));
        assert!(!found_on_page("200 °C", "at about 2000 °C"));
        assert!(found_on_page("1,5 GPa", "1.5 GPa"));
        assert!(!found_on_page("", "anything"));
    }

    #[test]
    fn pages_tables_and_prompt() {
        let p = paper();
        let cols = parse_columns(DEFAULT_COLUMNS);
        assert_eq!(pages_for(&p, &cols), vec![1, 2, 3]);
        let prompt = prompt(&p, &cols);
        assert!(prompt.contains("\"Pressure (GPa)\"") && prompt.contains("[page 3] Results."));
        let rows = vec![Row { path: p.path.clone(), cells: vec![Cell { value: "TEM, Raman".into(), page: Some(2), checked: true }, Cell { value: "20 GPa".into(), page: Some(3), checked: false }], error: None }];
        let cols = vec!["Method".to_string(), "Pressure".to_string()];
        assert_eq!(table_csv(&rows, &cols), "file,Method,Method page,Pressure,Pressure page\nSmith 2020.pdf,\"TEM, Raman\",2,20 GPa,3?\n");
        let md = table_markdown(&rows, &cols);
        assert!(md.starts_with("| Paper | Method | Pressure |\n|---|---|---|\n| [Smith 2020.pdf](glyphbind://open?file="));
        assert!(md.contains("TEM, Raman ([p. 2](glyphbind://") && md.contains("20 GPa ([p. 3](") && md.contains(") ⚠ |"));
    }

    #[test]
    fn a_row_from_the_local_model() {
        let (endpoint, server) = crate::ai::tests::fake_server(r#"{"Method": {"value": "TEM", "page": 2}}"#);
        let ai = LocalAi { endpoint, model: "m".into() };
        let row = compare_paper(&ai, &paper(), &["Method".to_string()]);
        assert_eq!((row.error, row.cells[0].page, row.cells[0].checked), (None, Some(2), true));
        let req = server.join().unwrap();
        assert!(req.contains("\"format\":\"json\"") && req.contains("[page 2] Methods."), "{req}");
    }

    #[test]
    fn pages_come_from_the_library_index() {
        let mut e = crate::library::Entry::default();
        (e.path, e.text, e.page_starts) = ("a.pdf".into(), "one\u{c}two\u{c}".into(), vec![0, 4]);
        assert_eq!(Paper::from_entry(&e).pages, vec!["one", "two"]);
    }
}
