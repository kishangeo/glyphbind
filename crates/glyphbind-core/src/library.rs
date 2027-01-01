//! A saved full-text index of a folder of PDFs: instant search across thousands of
//! papers, and duplicates (same file, same paper, or a paper contained in a binder).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{GlyphbindError, Result};

/// One indexed PDF.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Entry {
    pub path: PathBuf,
    pub size: u64,
    pub modified: u64,
    pub pages: u32,
    pub doi: String,
    /// All text, pages separated by form feeds.
    pub text: String,
    /// Byte offset of each page's start in `text`.
    pub page_starts: Vec<u32>,
    /// Hash of each page's normalised text (0 = no text on that page).
    pub page_hashes: Vec<u64>,
    /// SHA-256 of the file (hex), for exact duplicates.
    pub sha256: String,
    /// Could not be read (damaged or password-protected).
    pub failed: bool,
    /// Too large to read into memory: indexed by name and checksum only.
    #[serde(default)]
    pub large: bool,
    /// The [`READER`] that read the text.
    #[serde(default)]
    pub reader: u32,
    #[serde(skip)]
    lower: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Library {
    pub root: PathBuf,
    pub entries: Vec<Entry>,
}

/// Progress of an indexing run, shared with the user interface.
#[derive(Debug, Default)]
pub struct Progress {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
    /// Pages of which most could not be read: they are in a script the reader does not know.
    pub unread: AtomicUsize,
}

/// Goes up when papers are read better, so that a saved index is read anew.
const READER: u32 = 2;

/// Letters and digits only, lower case: the same page from two files compares equal
/// even when spacing or line breaks differ.
fn normalise(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Lower case, with characters that look alike as one ([`crate::text::alike`]). Every character
/// stays one character, so [`Entry::text_at`] finds a place in the text itself.
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut low = c.to_lowercase();
            match (low.next(), low.next()) {
                (Some(l), None) => crate::text::alike(l),
                _ => c,
            }
        })
        .collect()
}

fn page_hash(text: &str) -> u64 {
    let n = normalise(text);
    if n.len() < 200 {
        return 0; // too little text (figure pages, blank or scanned pages) to compare
    }
    ((crc32fast::hash(n.as_bytes()) as u64) << 32) | (n.len() as u64 & 0xFFFF_FFFF)
}

fn pdf_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    items.sort();
    for p in items {
        if p.is_dir() {
            pdf_files(&p, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            out.push(p);
        }
    }
}

fn stamp(p: &Path) -> (u64, u64) {
    let m = std::fs::metadata(p).ok();
    let size = m.as_ref().map_or(0, |m| m.len());
    let modified = m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    (size, modified)
}

/// Drops image pixels while loading (text extraction never needs them), so scanned
/// binders of hundreds of MB fit in memory. The image dictionary is kept.
// lopdf keeps `obj` itself for top-level objects and uses the returned copy only for
// objects inside object streams, so the image data is cleared in place.
fn skip_image_data(id: (u32, u16), obj: &mut lopdf::Object) -> Option<((u32, u16), lopdf::Object)> {
    if let lopdf::Object::Stream(s) = obj {
        if s.dict.get(b"Subtype").and_then(lopdf::Object::as_name).ok() == Some(b"Image".as_slice()) {
            s.content = Vec::new();
        }
    }
    Some((id, obj.clone()))
}

/// Files above this size are indexed by name and checksum only (their text would
/// need more memory than a typical PC has free; e.g. 1 GB binders of scanned papers).
pub const MAX_TEXT_FILE: u64 = 250 << 20;

fn read_entry(path: &Path) -> Entry {
    use sha2::Digest;
    let (size, modified) = stamp(path);
    let mut e = Entry { path: path.to_path_buf(), size, modified, reader: READER, ..Default::default() };
    if size > MAX_TEXT_FILE {
        // Checksum in 4 MB chunks, so even huge files need little memory.
        let mut h = sha2::Sha256::new();
        let ok = std::fs::File::open(path).and_then(|mut f| {
            let mut buf = vec![0u8; 4 << 20];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break Ok(());
                }
                h.update(&buf[..n]);
            }
        });
        e.sha256 = if ok.is_ok() { h.finalize().iter().map(|b| format!("{b:02x}")).collect() } else { String::new() };
        e.large = true;
        e.failed = ok.is_err();
        return e;
    }
    let Ok(bytes) = std::fs::read(path) else {
        e.failed = true;
        return e;
    };
    e.sha256 = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    // A damaged file must not stop the whole run.
    let parsed = std::panic::catch_unwind(move || {
        let doc = lopdf::Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_filter(skip_image_data)).ok().filter(|d| !d.is_encrypted())?;
        drop(bytes); // the parsed document is all that is needed from here
        let n = doc.get_pages().len() as u32;
        let mut text = String::new();
        let (mut starts, mut hashes) = (Vec::new(), Vec::new());
        for p in 1..=n {
            let t = crate::text::page_text(&doc, p);
            starts.push(text.len() as u32);
            hashes.push(page_hash(&t));
            text.push_str(&t);
            text.push('\u{c}');
        }
        let doi = crate::reference::document_doi(&doc).unwrap_or_default();
        Some((n, text, starts, hashes, doi))
    });
    match parsed {
        Ok(Some((n, text, starts, hashes, doi))) => {
            e.pages = n;
            e.text = text;
            e.page_starts = starts;
            e.page_hashes = hashes;
            e.doi = doi.to_lowercase();
        }
        _ => e.failed = true,
    }
    e
}

impl Library {
    /// Loads a saved index (compressed JSON); a missing or damaged file gives `None`.
    pub fn load(file: &Path) -> Option<Library> {
        let raw = std::fs::read(file).ok()?;
        let mut json = Vec::new();
        flate2::read::DeflateDecoder::new(&raw[..]).read_to_end(&mut json).ok()?;
        let mut lib: Library = serde_json::from_slice(&json).ok()?;
        for e in &mut lib.entries {
            e.lower = fold(&e.text);
        }
        Some(lib)
    }

    pub fn save(&self, file: &Path) -> Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec(self).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?;
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&json)?;
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, z.finish()?)?;
        std::fs::rename(tmp, file)?;
        Ok(())
    }

    /// Indexes every PDF under `root` (all subfolders). Files unchanged since `previous`
    /// was built are reused, removed files are dropped. Uses all processor cores.
    pub fn build(root: &Path, previous: Option<Library>, progress: &Progress) -> Library {
        let mut files = Vec::new();
        pdf_files(root, &mut files);
        let mut old: HashMap<PathBuf, Entry> = previous.filter(|l| l.root == root).map(|l| l.entries.into_iter().map(|e| (e.path.clone(), e)).collect()).unwrap_or_default();
        let mut reused = Vec::new();
        let mut todo = Vec::new();
        for f in files {
            match old.remove(&f) {
                Some(e) if e.reader == READER && (e.size, e.modified) == stamp(&f) => reused.push(e),
                _ => todo.push(f),
            }
        }
        progress.total.store(reused.len() + todo.len(), Ordering::Relaxed);
        progress.done.store(reused.len(), Ordering::Relaxed);
        let next = AtomicUsize::new(0);
        let fresh = Mutex::new(Vec::with_capacity(todo.len()));
        // Memory budget: files being read at the same time may total at most BUDGET bytes;
        // a bigger file (e.g. a 1 GB binder) waits until it can be read alone.
        const BUDGET: u64 = 300 << 20;
        let in_use = (Mutex::new(0u64), std::sync::Condvar::new());
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 6);
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(f) = todo.get(i) else { break };
                    let size = stamp(f).0;
                    // Parsing needs about twice the file size; huge files are only checksummed.
                    let need = if size > MAX_TEXT_FILE { 1 } else { (size * 2).clamp(1, BUDGET) };
                    {
                        let mut used = in_use.0.lock().unwrap();
                        while *used + need > BUDGET && *used > 0 {
                            used = in_use.1.wait(used).unwrap();
                        }
                        *used += need;
                    }
                    let e = read_entry(f);
                    *in_use.0.lock().unwrap() -= need;
                    in_use.1.notify_all();
                    fresh.lock().unwrap().push(e);
                    progress.done.fetch_add(1, Ordering::Relaxed);
                });
            }
        });
        let mut entries = reused;
        entries.extend(fresh.into_inner().unwrap());
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        for e in &mut entries {
            e.lower = fold(&e.text);
        }
        Library { root: root.to_path_buf(), entries }
    }

    pub fn pages(&self) -> usize {
        self.entries.iter().map(|e| e.pages as usize).sum()
    }
}

/// A search result.
#[derive(Debug, Clone)]
pub struct Hit {
    pub path: PathBuf,
    /// Page of the first match.
    pub page: u32,
    /// Matches in the file (all words counted).
    pub count: usize,
    pub snippet: String,
}

impl Library {
    /// Files containing every word of `query` (case-insensitive), most matches first.
    /// Words in quotes are matched as a phrase. A range with a unit ("20-25 GPa", "5 to 10 µm")
    /// keeps files that write a value in that range; "year:2010-2020" (or "year:2015") keeps
    /// papers from those years; "author:gillet" and "journal:epsl" keep papers with that name
    /// in the file name or on page 1 (authors near its top).
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let (rest, range) = value_range(query);
        let (rest, years) = year_filter(&rest);
        let (rest, fields) = field_filters(&rest);
        let terms = terms(&rest);
        if terms.is_empty() && range.is_none() && years.is_none() && fields.is_empty() {
            return vec![];
        }
        let values = range.as_ref().map(|(lo, hi, unit)| (*lo, *hi, value_regex(unit)));
        let mut hits: Vec<Hit> = self
            .entries
            .iter()
            .filter(|e| !e.failed)
            .filter(|e| years.is_none_or(|(a, b)| e.year().is_some_and(|y| (a..=b).contains(&y))))
            .filter(|e| {
                let name = e.path.file_name().map(|n| fold(&n.to_string_lossy())).unwrap_or_default();
                let page1 = fold(e.first_page());
                fields.iter().all(|(f, v)| {
                    let top: String = page1.chars().take(if f == "author" { 1500 } else { usize::MAX }).collect();
                    name.contains(v.as_str()) || top.contains(v.as_str())
                })
            })
            .filter_map(|e| {
                let name = e.path.file_name().map(|n| fold(&n.to_string_lossy())).unwrap_or_default();
                let mut count = 0;
                let mut first = None;
                let mut len = 0;
                for t in &terms {
                    let in_text = e.lower.match_indices(t.as_str()).count();
                    if in_text == 0 && !name.contains(t.as_str()) {
                        return None;
                    }
                    count += in_text;
                    if first.is_none() {
                        first = e.lower.find(t.as_str()).map(|at| e.text_at(at));
                        len = t.len();
                    }
                }
                if let Some((lo, hi, re)) = &values {
                    let found: Vec<std::ops::Range<usize>> = re
                        .captures_iter(&e.text)
                        .filter(|c| values_of(&c[1]).iter().any(|(a, b)| a <= hi && b >= lo))
                        .map(|c| c.get(1).unwrap().start()..c.get(0).unwrap().end())
                        .collect();
                    let m = found.first()?;
                    count += found.len();
                    first = Some(m.start);
                    len = m.len();
                }
                let at = first.unwrap_or(0);
                let page = e.page_starts.partition_point(|s| *s as usize <= at).max(1) as u32;
                Some(Hit { path: e.path.clone(), page, count, snippet: snippet(&e.text, at, len) })
            })
            .collect();
        hits.sort_by(|a, b| b.count.cmp(&a.count).then(a.path.cmp(&b.path)));
        hits.truncate(limit);
        hits
    }
}

/// The plain words of a search, without its value range and year/author/journal filters:
/// what to look for inside a paper the search found ("ringwoodite 20-25 GPa" → "ringwoodite").
pub fn query_words(query: &str) -> String {
    let (rest, _) = value_range(query);
    let (rest, _) = year_filter(&rest);
    let (rest, _) = field_filters(&rest);
    rest.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "20-25 GPa", "20 – 25 GPa", "5 to 10 µm", "1200..1500 K" in a query: (from, to, unit) and
/// the query without it.
fn value_range(query: &str) -> (String, Option<(f64, f64, String)>) {
    let re = regex::Regex::new(r"(-?\d+(?:,\d{3})*(?:\.\d+)?)\s*(?:-|–|—|to|\.\.)\s*(-?\d+(?:,\d{3})*(?:\.\d+)?)\s*([^\s\d\-–—.,;:]+)").unwrap();
    let Some(c) = re.captures(query) else { return (query.to_string(), None) };
    let (a, b): (f64, f64) = (c[1].replace(',', "").parse().unwrap_or(0.0), c[2].replace(',', "").parse().unwrap_or(0.0));
    let m = c.get(0).unwrap();
    let rest = format!("{} {}", &query[..m.start()], &query[m.end()..]);
    (rest, Some((a.min(b), a.max(b), c[3].to_string())))
}

/// "author:name" and "journal:name" in a query (lower case; quotes allow spaces:
/// journal:"earth and planetary").
fn field_filters(query: &str) -> (String, Vec<(String, String)>) {
    let re = regex::Regex::new(r#"(?i)\b(author|journal):(?:"([^"]+)"|(\S+))"#).unwrap();
    let found = re.captures_iter(query).map(|c| (c[1].to_lowercase(), c.get(2).or(c.get(3)).map_or(String::new(), |m| fold(m.as_str())))).collect();
    (re.replace_all(query, " ").into_owned(), found)
}

/// "year:2010-2020" or "year:2015" in a query.
fn year_filter(query: &str) -> (String, Option<(u32, u32)>) {
    let re = regex::Regex::new(r"(?i)\byear:(\d{4})(?:\s*-\s*(\d{4}))?").unwrap();
    let Some(c) = re.captures(query) else { return (query.to_string(), None) };
    let a: u32 = c[1].parse().unwrap_or(0);
    let b: u32 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(a);
    let m = c.get(0).unwrap();
    let rest = format!("{} {}", &query[..m.start()], &query[m.end()..]);
    (rest, Some((a.min(b), a.max(b))))
}

/// Values written with `unit`: "22 GPa", "1,200 K", "22 ± 2 GPa", "20–25 GPa", "18, 20 and
/// 22 GPa", "between 20 and 25 GPa".
fn value_regex(unit: &str) -> regex::Regex {
    let unit = match unit.to_lowercase().as_str() {
        "um" | "µm" | "μm" | "micron" | "microns" => r"(?:[µμu]m|microns?)".to_string(),
        "°c" | "ºc" | "degc" => r"[°º˚◦]\s*C".to_string(),
        _ => regex::escape(unit),
    };
    const N: &str = r"[-−]?(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d+)?";
    // (A digit right behind a capital belongs to a formula: "MgSiO3".)
    regex::Regex::new(&format!(r"(?i)(?:^|(?-i:[^\d.,\p{{Lu}}])|[^\d][.,])((?:between\s+)?{N}(?:(?:\s*,\s*{N})*\s*,?\s*(?:and|or|&)\s*{N}|\s*(?:-|–|—|−|to|±|\+/-)\s*{N}(?:\s*±\s*{N})?)?)\s*{unit}(?:$|[^\p{{L}}])")).unwrap()
}

/// The values of one match of [`value_regex`], each as (from, to).
fn values_of(found: &str) -> Vec<(f64, f64)> {
    let re = regex::Regex::new(r"(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d+)?").unwrap();
    let between = found.to_lowercase().starts_with("between");
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut end = 0;
    for m in re.find_iter(found) {
        let gap = found[end..m.start()].to_lowercase();
        let gap = gap.trim();
        end = m.end();
        let v: f64 = m.as_str().replace(',', "").parse().unwrap_or(f64::NAN);
        // The dash is a minus at the start, after "and" or a comma, and when two stand together.
        let minus = |g: &str| g.ends_with(['-', '−']) && (out.is_empty() || g.chars().filter(|c| "-−–—".contains(*c)).count() > 1 || g.starts_with(|c: char| c.is_alphabetic() || c == ',' || c == '&'));
        let v = if minus(gap) { -v } else { v };
        match out.last_mut() {
            Some(_) if gap.starts_with('±') || gap.starts_with("+/") => {}
            Some(l) if between || gap.starts_with(['-', '–', '—', '−']) || gap.starts_with("to") => *l = (l.0.min(v), l.1.max(v)),
            _ => out.push((v, v)),
        }
    }
    out
}

impl Entry {
    /// The publication year: from the file name (Author_Year_…), else the first year on page 1.
    pub fn year(&self) -> Option<u32> {
        let re = regex::Regex::new(r"(?:^|\D)(19[5-9]\d|20[0-4]\d)(?:\D|$)").unwrap();
        let name = self.path.file_stem()?.to_string_lossy().into_owned();
        re.captures(&name).or_else(|| re.captures(self.first_page())).and_then(|c| c[1].parse().ok())
    }

    /// The place in `text` of a place in `lower`.
    fn text_at(&self, at: usize) -> usize {
        let n = self.lower.get(..at).map_or(0, |s| s.chars().count());
        self.text.char_indices().nth(n).map_or(self.text.len(), |c| c.0)
    }

    fn first_page(&self) -> &str {
        let end = self.page_starts.get(1).map_or(self.text.len(), |s| *s as usize).min(self.text.len());
        self.text.get(..end).unwrap_or("")
    }
}

/// A page of a library PDF that answers part of a question.
#[derive(Debug, Clone)]
pub struct Passage {
    pub path: PathBuf,
    pub page: u32,
    /// About 900 characters of the page around the question's words.
    pub text: String,
}

const STOP: &[&str] = &["what", "which", "when", "where", "does", "that", "this", "with", "from", "have", "were", "they", "their", "there", "about", "into", "than", "then", "them", "these", "those", "been", "being", "also", "such", "only", "more", "most", "some", "many", "much", "very", "show", "shows", "paper", "papers", "report", "reported", "give", "given"];

impl Library {
    /// The pages that best answer `question`: those with the most of its words (and the most
    /// matches), at most two per file, best first. Words need not all appear.
    pub fn passages(&self, question: &str, n: usize) -> Vec<Passage> {
        let mut words: Vec<String> = question.split(|c: char| !c.is_alphanumeric()).map(fold).filter(|w| w.chars().count() > 3 && !STOP.contains(&w.as_str())).collect();
        words.dedup();
        if words.is_empty() {
            return vec![];
        }
        let mut scored: Vec<(usize, usize, usize, usize)> = Vec::new(); // (score, entry, page index, at)
        for (ei, e) in self.entries.iter().enumerate().filter(|(_, e)| !e.failed) {
            let mut pages: Vec<(usize, usize, usize)> = Vec::new();
            // Pages end with a form feed.
            let mut next = 0;
            for (pi, page) in e.lower.split_inclusive('\u{c}').enumerate() {
                let a = next;
                next += page.len();
                let (mut distinct, mut hits, mut at) = (0, 0, usize::MAX);
                for w in &words {
                    let c = page.matches(w.as_str()).count();
                    if c > 0 {
                        distinct += 1;
                        hits += c.min(5);
                        at = at.min(a + page.find(w.as_str()).unwrap_or(0));
                    }
                }
                if distinct > 0 {
                    pages.push((distinct * 10 + hits, pi, at));
                }
            }
            pages.sort_by(|x, y| y.0.cmp(&x.0));
            scored.extend(pages.into_iter().take(2).map(|(s, pi, at)| (s, ei, pi, at)));
        }
        scored.sort_by(|x, y| y.0.cmp(&x.0));
        scored
            .into_iter()
            .take(n)
            .map(|(_, ei, pi, at)| {
                let e = &self.entries[ei];
                let at = e.text_at(at);
                let s = snippet(&e.text, at, 1);
                // A longer window than a search snippet: the model needs whole sentences.
                let mut a = at.saturating_sub(300);
                while !e.text.is_char_boundary(a) {
                    a -= 1;
                }
                let mut b = (at + 600).min(e.text.len());
                while !e.text.is_char_boundary(b) {
                    b += 1;
                }
                let text = e.text[a..b].split_whitespace().collect::<Vec<_>>().join(" ");
                Passage { path: e.path.clone(), page: pi as u32 + 1, text: if text.is_empty() { s } else { text } }
            })
            .collect()
    }
}

/// DOIs written in a text (reference lists, footers), lower case, without trailing punctuation.
pub fn dois_in(text: &str) -> Vec<String> {
    let re = regex::Regex::new(r#"(?i)\b10\.\d{4,9}/(?:[^\s"<>]|<\d|>\d)+"#).unwrap();
    let mut out: Vec<String> = Vec::new();
    for m in re.find_iter(text) {
        let d = m.as_str().trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '\'']).to_lowercase();
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// Who cites whom inside a library, from the DOIs in each paper's reference list.
#[derive(Debug, Clone, Default)]
pub struct LitMap {
    /// Papers in the library that others in it cite, with the citing papers; most cited first.
    pub cited: Vec<(PathBuf, Vec<PathBuf>)>,
    /// DOIs that papers in the library cite but that are not in it, with the citing papers;
    /// most cited first (the papers you may be missing).
    pub missing: Vec<(String, Vec<PathBuf>)>,
    /// Every citation found: citing paper, cited DOI.
    pub links: Vec<(PathBuf, String)>,
}

impl LitMap {
    /// The citations as CSV (citing file, cited DOI, cited file if it is in the library), for
    /// a spreadsheet or a network program such as Gephi.
    pub fn csv(&self, lib: &Library) -> String {
        let by_doi: HashMap<&str, &Path> = lib.entries.iter().filter(|e| !e.doi.is_empty()).map(|e| (e.doi.as_str(), e.path.as_path())).collect();
        let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let mut out = String::from("citing,cited_doi,cited_file\n");
        for (from, doi) in &self.links {
            let to = by_doi.get(doi.as_str()).map(|p| p.display().to_string()).unwrap_or_default();
            out.push_str(&format!("{},{},{}\n", q(&from.display().to_string()), q(doi), q(&to)));
        }
        out
    }
}

impl Library {
    /// The literature map: which papers here cite which others, and what they cite that is
    /// missing. Only references with a DOI written in the PDF count; a paper's own DOI (on
    /// its first page) is not a citation.
    pub fn literature_map(&self) -> LitMap {
        let by_doi: HashMap<&str, &Path> = self.entries.iter().filter(|e| !e.doi.is_empty()).map(|e| (e.doi.as_str(), e.path.as_path())).collect();
        let mut cited: HashMap<&Path, Vec<PathBuf>> = HashMap::new();
        let mut missing: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut links = Vec::new();
        for e in self.entries.iter().filter(|e| !e.failed) {
            let own = dois_in(e.first_page());
            for d in dois_in(&e.text) {
                if d == e.doi || own.contains(&d) {
                    continue;
                }
                links.push((e.path.clone(), d.clone()));
                match by_doi.get(d.as_str()) {
                    Some(p) if *p != e.path.as_path() => cited.entry(p).or_default().push(e.path.clone()),
                    Some(_) => {}
                    None => missing.entry(d).or_default().push(e.path.clone()),
                }
            }
        }
        let mut cited: Vec<(PathBuf, Vec<PathBuf>)> = cited.into_iter().map(|(p, v)| (p.to_path_buf(), v)).collect();
        cited.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        let mut missing: Vec<(String, Vec<PathBuf>)> = missing.into_iter().collect();
        missing.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        LitMap { cited, missing, links }
    }
}

fn terms(query: &str) -> Vec<String> {
    let q = fold(query);
    let mut out = Vec::new();
    for (i, part) in q.split('"').enumerate() {
        if i % 2 == 1 {
            if !part.trim().is_empty() {
                out.push(part.trim().to_string());
            }
        } else {
            out.extend(part.split_whitespace().map(str::to_string));
        }
    }
    out
}

/// About 80 characters around a match, on one line.
fn snippet(text: &str, at: usize, len: usize) -> String {
    let mut a = at.saturating_sub(60);
    while !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = (at + len + 80).min(text.len());
    while !text.is_char_boundary(b) {
        b += 1;
    }
    let s: String = text[a..b].chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}{s}{}", if a > 0 { "…" } else { "" }, if b < text.len() { "…" } else { "" })
}

/// A set of files that are (or contain) the same paper.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicateGroup {
    pub reason: String,
    pub files: Vec<PathBuf>,
}

impl Library {
    /// Exact copies, the same DOI or the same text, and papers whose every page
    /// appears inside another, larger PDF (e.g. a binder of combined papers).
    pub fn duplicates(&self) -> Vec<DuplicateGroup> {
        let mut out = Vec::new();
        let mut grouped: std::collections::HashSet<usize> = Default::default();
        let mut by = |key: &dyn Fn(&Entry) -> Option<String>, reason: &str, out: &mut Vec<DuplicateGroup>| {
            let mut map: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, e) in self.entries.iter().enumerate().filter(|(_, e)| !e.failed) {
                if let Some(k) = key(e) {
                    map.entry(k).or_default().push(i);
                }
            }
            let mut groups: Vec<Vec<usize>> = map.into_values().filter(|v| v.len() > 1).collect();
            groups.sort();
            for g in groups {
                // Skip groups already reported by a stronger reason.
                if g.iter().all(|i| grouped.contains(i)) {
                    continue;
                }
                grouped.extend(g.iter().copied());
                out.push(DuplicateGroup { reason: reason.into(), files: g.iter().map(|i| self.entries[*i].path.clone()).collect() });
            }
        };
        by(&|e| (!e.sha256.is_empty()).then(|| e.sha256.clone()), "Identical files", &mut out);
        by(&|e| (!e.doi.is_empty()).then(|| e.doi.clone()), "Same DOI", &mut out);
        by(&|e| {
            let h: Vec<String> = e.page_hashes.iter().filter(|h| **h != 0).map(|h| h.to_string()).collect();
            (h.len() >= 2).then(|| h.join(","))
        }, "Same text", &mut out);

        // Contained: every text page of a paper appears in one larger file.
        let mut page_owner: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, e) in self.entries.iter().enumerate() {
            for h in e.page_hashes.iter().filter(|h| **h != 0) {
                page_owner.entry(*h).or_default().push(i);
            }
        }
        let mut contained: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, e) in self.entries.iter().enumerate() {
            let pages: Vec<u64> = e.page_hashes.iter().copied().filter(|h| *h != 0).collect();
            if pages.len() < 2 {
                continue;
            }
            let mut candidates: Option<Vec<usize>> = None;
            for h in &pages {
                let owners: Vec<usize> = page_owner[h].iter().copied().filter(|j| *j != i && self.entries[*j].pages > e.pages).collect();
                candidates = Some(match candidates {
                    None => owners,
                    Some(c) => c.into_iter().filter(|j| owners.contains(j)).collect(),
                });
            }
            for j in candidates.unwrap_or_default() {
                contained.entry(j).or_default().push(i);
            }
        }
        let mut binders: Vec<(usize, Vec<usize>)> = contained.into_iter().collect();
        binders.sort();
        for (j, mut papers) in binders {
            papers.sort();
            papers.dedup();
            let mut files = vec![self.entries[j].path.clone()];
            files.extend(papers.iter().map(|i| self.entries[*i].path.clone()));
            out.push(DuplicateGroup { reason: format!("Contains {} other paper(s) in full", papers.len()), files });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accented_names_match_in_any_case() {
        let t = "Åkermanite, ÉTUDE, İ and Ørsted";
        assert_eq!(fold(t).chars().count(), t.chars().count());
        assert_eq!(fold(t), "akermanite, etude, I and ørsted".replace('I', &fold("İ")));
        assert_eq!(terms("ÅKERMANITE \"Étude\""), vec!["akermanite", "etude"]);
        // Places are those of the text itself, whose letters take more bytes.
        let e = Entry { text: t.into(), lower: fold(t), ..Default::default() };
        assert!(t[e.text_at(e.lower.find("ørsted").unwrap())..].starts_with("Ørsted"));
    }

    #[test]
    fn values_are_read_however_they_are_written() {
        let read = |t: &str, unit: &str| -> Vec<(f64, f64)> { value_regex(unit).captures_iter(t).flat_map(|c| values_of(&c[1])).collect() };
        for (t, unit, want) in [
            ("held at 22 GPa for", "GPa", vec![(22.0, 22.0)]),
            ("22.5GPa", "gpa", vec![(22.5, 22.5)]),
            ("at 1,200 K.", "K", vec![(1200.0, 1200.0)]),
            ("22 ± 2 GPa", "GPa", vec![(22.0, 22.0)]),
            ("20–25 GPa", "GPa", vec![(20.0, 25.0)]),
            ("20 to 25 ± 1 GPa", "GPa", vec![(20.0, 25.0)]),
            ("runs at 18, 20 and 22 GPa", "GPa", vec![(18.0, 18.0), (20.0, 20.0), (22.0, 22.0)]),
            ("between 20 and 25 GPa", "GPa", vec![(20.0, 25.0)]),
            ("MgSiO3-20 GPa", "GPa", vec![(20.0, 20.0)]),
            ("from −20 to −5 °C", "°C", vec![(-20.0, -5.0)]),
            ("grains of 5 µm and 7 μm", "um", vec![(5.0, 5.0), (7.0, 7.0)]),
            ("20 GPascal", "GPa", vec![]),
        ] {
            assert_eq!(read(t, unit), want, "{t}");
        }
    }

    #[test]
    fn query_words_drop_ranges_and_filters() {
        assert_eq!(query_words("ringwoodite 20-25 GPa year:2010-2024"), "ringwoodite");
        assert_eq!(query_words("author:gillet shock vein"), "shock vein");
        assert_eq!(query_words("5 to 10 µm"), "");
    }

    fn paper(dir: &Path, name: &str, lines: &[&str]) -> PathBuf {
        let mut doc = crate::pages::blank_document(600.0, 800.0);
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                crate::pages::insert_blank_page(&mut doc, i as u32, 600.0, 800.0).unwrap();
            }
            crate::stamp::add_text_block(&mut doc, i as u32 + 1, 0.05, 0.05, &vec![l.to_string(); 6], &crate::stamp::TextStyle { size: 9.0, ..Default::default() }, 12.0).unwrap();
        }
        let p = dir.join(name);
        doc.save(&p).unwrap();
        p
    }

    #[test]
    fn index_search_duplicates_and_binders() {
        let dir = std::env::temp_dir().join(format!("glyphbind-lib-{}", std::process::id()));
        let sub = dir.join("deep").join("deeper").join("deepest");
        std::fs::create_dir_all(&sub).unwrap();
        let a1 = "Seifertite forms from cristobalite in shocked shergottites during decompression";
        let a2 = "Stishovite and maskelynite occur together in melt veins of the Zagami meteorite";
        let b1 = "Bridgmanite inclusions in diamond record lower mantle conditions at depth";
        let b2 = "The compressibility of silicate perovskite depends on iron and aluminium";
        let pa = paper(&dir, "A.pdf", &[a1, a2]);
        let pb = paper(&sub, "B.pdf", &[b1, b2]);
        std::fs::copy(&pa, dir.join("A copy.pdf")).unwrap();
        let binder = paper(&dir, "Combined.pdf", &[b1, a1, a2, b2]);
        let progress = Progress::default();
        let lib = Library::build(&dir, None, &progress);
        assert_eq!(lib.entries.len(), 4);
        assert_eq!(progress.done.load(Ordering::Relaxed), 4);
        // Search reaches the deepest folder, needs every word, and quotes make a phrase.
        let h = lib.search("bridgmanite DIAMOND", 10);
        let mut names: Vec<String> = h.iter().map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["B.pdf", "Combined.pdf"]);
        assert!(h.iter().all(|h| h.snippet.contains("Bridgmanite inclusions")), "{h:?}");
        let z = lib.search("\"melt veins of the zagami\"", 10);
        assert_eq!(z.len(), 3);
        assert_eq!(z[0].page, 2, "the phrase is on page 2 of A.pdf");
        assert!(lib.search("zagami bridgmanite", 10).iter().all(|h| h.path == binder));
        // Duplicates: the exact copy, and both papers inside the binder.
        let d = lib.duplicates();
        assert!(d.iter().any(|g| g.reason == "Identical files" && g.files.len() == 2), "{d:?}");
        let b = d.iter().find(|g| g.reason.starts_with("Contains")).expect("binder not found");
        assert_eq!(b.files[0], binder);
        assert!(b.files.contains(&pb) && b.files.contains(&pa));
        // Saved, reloaded and rebuilt: unchanged files are reused, a deleted one is dropped.
        let file = dir.join("index.bin");
        lib.save(&file).unwrap();
        let back = Library::load(&file).unwrap();
        assert_eq!(back.search("bridgmanite diamond", 10).len(), 2);
        std::fs::remove_file(dir.join("A copy.pdf")).unwrap();
        let again = Library::build(&dir, Some(back), &Progress::default());
        assert_eq!(again.entries.len(), 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn values_years_and_citation_map() {
        let dir = std::env::temp_dir().join(format!("glyphbind-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        paper(&dir, "Smith_2015_EPSL_Ringwoodite.pdf", &["doi 10.1016/j.epsl.2015.01.001 ringwoodite formed at 22 GPa in the vein", "References Jones 10.1016/j.gca.2010.02.002 and Lee 10.1038/ngeo999."]);
        paper(&dir, "Jones_2010_GCA_Wadsleyite.pdf", &["doi 10.1016/j.gca.2010.02.002 wadsleyite needs 14-16 GPa in our runs", "References 10.1038/ngeo999 again."]);
        let lib = Library::build(&dir, None, &Progress::default());
        assert_eq!(lib.entries.iter().map(|e| e.year()).collect::<Vec<_>>(), vec![Some(2010), Some(2015)]);
        let hits = |q: &str| lib.search(q, 10).iter().map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(hits("20-25 GPa"), vec!["Smith_2015_EPSL_Ringwoodite.pdf"]);
        assert_eq!(hits("wadsleyite 15 to 18 GPa"), vec!["Jones_2010_GCA_Wadsleyite.pdf"]);
        assert!(hits("ringwoodite 30-40 GPa").is_empty());
        assert_eq!(hits("GPa year:2011-2020"), vec!["Smith_2015_EPSL_Ringwoodite.pdf"]);
        assert_eq!(hits("journal:gca"), vec!["Jones_2010_GCA_Wadsleyite.pdf"]);
        assert_eq!(hits("GPa author:smith"), vec!["Smith_2015_EPSL_Ringwoodite.pdf"]);
        assert!(hits("author:nobody").is_empty());
        let map = lib.literature_map();
        let lib_dois: Vec<&str> = lib.entries.iter().map(|e| e.doi.as_str()).collect();
        if lib_dois.contains(&"10.1016/j.gca.2010.02.002") {
            assert_eq!(map.cited.len(), 1, "{map:?}");
            assert!(map.cited[0].0.ends_with("Jones_2010_GCA_Wadsleyite.pdf"));
        }
        assert_eq!(map.missing[0].0, "10.1038/ngeo999");
        assert_eq!(map.missing[0].1.len(), 2);
        assert!(map.csv(&lib).lines().count() >= 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn passages_rank_pages_by_question_words() {
        let dir = std::env::temp_dir().join(format!("glyphbind-ask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        paper(&dir, "A.pdf", &["Introduction about meteorites in general", "Ringwoodite in the Tenham chondrite records a shock pressure of 20 GPa"]);
        paper(&dir, "B.pdf", &["Tenham is an L6 chondrite fall from Australia"]);
        let lib = Library::build(&dir, None, &Progress::default());
        let p = lib.passages("What shock pressure does ringwoodite in Tenham record?", 5);
        assert!(p[0].path.ends_with("A.pdf") && p[0].page == 2, "{p:?}");
        assert!(p.iter().any(|x| x.path.ends_with("B.pdf")));
        assert!(p[0].text.contains("20 GPa"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
