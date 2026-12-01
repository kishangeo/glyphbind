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
}

/// Letters and digits only, lower case: the same page from two files compares equal
/// even when spacing or line breaks differ.
fn normalise(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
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
    let mut e = Entry { path: path.to_path_buf(), size, modified, ..Default::default() };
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
            e.lower = e.text.to_ascii_lowercase();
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
                Some(e) if (e.size, e.modified) == stamp(&f) => reused.push(e),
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
            e.lower = e.text.to_ascii_lowercase();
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
    /// Words in quotes are matched as a phrase.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let terms = terms(query);
        if terms.is_empty() {
            return vec![];
        }
        let mut hits: Vec<Hit> = self
            .entries
            .iter()
            .filter(|e| !e.failed)
            .filter_map(|e| {
                let name = e.path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                let mut count = 0;
                let mut first = None;
                for t in &terms {
                    let in_text = e.lower.match_indices(t.as_str()).count();
                    if in_text == 0 && !name.contains(t.as_str()) {
                        return None;
                    }
                    count += in_text;
                    if first.is_none() {
                        first = e.lower.find(t.as_str());
                    }
                }
                let at = first.unwrap_or(0);
                let page = e.page_starts.partition_point(|s| *s as usize <= at).max(1) as u32;
                Some(Hit { path: e.path.clone(), page, count, snippet: snippet(&e.text, at, terms[0].len()) })
            })
            .collect();
        hits.sort_by(|a, b| b.count.cmp(&a.count).then(a.path.cmp(&b.path)));
        hits.truncate(limit);
        hits
    }
}

fn terms(query: &str) -> Vec<String> {
    let q = query.to_ascii_lowercase();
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
}
