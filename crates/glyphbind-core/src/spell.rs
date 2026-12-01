//! Spelling check with the spell checker built into Windows (the one Word, Edge and
//! Windows' own text boxes use, with the user's added words), or Hunspell on macOS and
//! Linux: comments, form fields and, on request, the page text.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;

use lopdf::Document;

use crate::error::{GlyphbindError, Result};

/// Where a misspelling is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// A comment: page and position in the page's /Annots.
    Comment { page: u32, index: usize },
    /// A text form field, by its full name.
    Field { name: String },
    /// The page text (cannot be corrected in place; shown on the page).
    Page { page: u32 },
}

#[derive(Debug, Clone)]
pub struct Misspelling {
    pub place: Place,
    pub word: String,
    pub suggestions: Vec<String>,
    /// Boxes of the word on the page (page text only).
    pub rects: Vec<[f64; 4]>,
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    use windows_sys::core::GUID;
    use windows_sys::Win32::Globalization::SpellCheckerFactory;
    use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

    use super::{GlyphbindError, Result};

    const IID_FACTORY: GUID = GUID::from_u128(0x8e018a9d_2415_4677_bf08_794ea61f94bb);

    type Raw = *mut c_void;

    /// Method `i` of a COM object's vtable.
    unsafe fn method(p: Raw, i: usize) -> usize {
        unsafe { *(*(p as *const *const usize)).add(i) }
    }

    unsafe fn release(p: Raw) {
        if !p.is_null() {
            unsafe {
                let f: extern "system" fn(Raw) -> u32 = std::mem::transmute(method(p, 2));
                f(p);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Takes a CoTaskMem string.
    unsafe fn take_string(p: *mut u16) -> String {
        if p.is_null() {
            return String::new();
        }
        unsafe {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            CoTaskMemFree(p as *const c_void);
            s
        }
    }

    /// Every string of an IEnumString (released afterwards).
    unsafe fn strings(e: Raw) -> Vec<String> {
        let mut out = Vec::new();
        if e.is_null() {
            return out;
        }
        unsafe {
            let next: extern "system" fn(Raw, u32, *mut *mut u16, *mut u32) -> i32 = std::mem::transmute(method(e, 3));
            loop {
                let (mut s, mut got) = (std::ptr::null_mut(), 0u32);
                if next(e, 1, &mut s, &mut got) != 0 || got == 0 {
                    break;
                }
                out.push(take_string(s));
            }
            release(e);
        }
        out
    }

    fn init() {
        // Already initialised (e.g. as a single-threaded apartment) is fine too.
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
    }

    fn factory() -> Result<Raw> {
        init();
        let mut f: Raw = std::ptr::null_mut();
        let hr = unsafe { CoCreateInstance(&SpellCheckerFactory, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_FACTORY, &mut f) };
        if hr < 0 || f.is_null() {
            return Err(GlyphbindError::InvalidArgument(format!("The Windows spell checker is not available (0x{hr:08x})")));
        }
        Ok(f)
    }

    pub fn languages() -> Vec<String> {
        let Ok(f) = factory() else { return vec![] };
        unsafe {
            let get: extern "system" fn(Raw, *mut Raw) -> i32 = std::mem::transmute(method(f, 3));
            let mut e = std::ptr::null_mut();
            let out = if get(f, &mut e) >= 0 { strings(e) } else { vec![] };
            release(f);
            out
        }
    }

    pub struct Checker(Raw);

    impl Drop for Checker {
        fn drop(&mut self) {
            unsafe { release(self.0) }
        }
    }

    impl Checker {
        pub fn new(lang: &str) -> Result<Checker> {
            let f = factory()?;
            let tag = wide(lang);
            unsafe {
                let supported: extern "system" fn(Raw, *const u16, *mut i32) -> i32 = std::mem::transmute(method(f, 4));
                let mut ok = 0;
                if supported(f, tag.as_ptr(), &mut ok) < 0 || ok == 0 {
                    release(f);
                    return Err(GlyphbindError::InvalidArgument(format!("No Windows spelling dictionary for {lang}: add the language in Windows Settings → Time & language")));
                }
                let create: extern "system" fn(Raw, *const u16, *mut Raw) -> i32 = std::mem::transmute(method(f, 5));
                let mut c = std::ptr::null_mut();
                let hr = create(f, tag.as_ptr(), &mut c);
                release(f);
                if hr < 0 || c.is_null() {
                    return Err(GlyphbindError::InvalidArgument(format!("Could not start the spell checker for {lang}")));
                }
                Ok(Checker(c))
            }
        }

        /// Misspelled ranges of `text` as UTF-16 (start, length).
        pub fn check(&self, text: &str) -> Vec<(usize, usize)> {
            let w = wide(text);
            let mut out = Vec::new();
            unsafe {
                let check: extern "system" fn(Raw, *const u16, *mut Raw) -> i32 = std::mem::transmute(method(self.0, 4));
                let mut e = std::ptr::null_mut();
                if check(self.0, w.as_ptr(), &mut e) < 0 || e.is_null() {
                    return out;
                }
                let next: extern "system" fn(Raw, *mut Raw) -> i32 = std::mem::transmute(method(e, 3));
                loop {
                    let mut err = std::ptr::null_mut();
                    if next(e, &mut err) != 0 || err.is_null() {
                        break;
                    }
                    let start: extern "system" fn(Raw, *mut u32) -> i32 = std::mem::transmute(method(err, 3));
                    let len: extern "system" fn(Raw, *mut u32) -> i32 = std::mem::transmute(method(err, 4));
                    let (mut s, mut l) = (0u32, 0u32);
                    start(err, &mut s);
                    len(err, &mut l);
                    out.push((s as usize, l as usize));
                    release(err);
                }
                release(e);
            }
            out
        }

        pub fn suggest(&self, word: &str) -> Vec<String> {
            let w = wide(word);
            unsafe {
                let suggest: extern "system" fn(Raw, *const u16, *mut Raw) -> i32 = std::mem::transmute(method(self.0, 5));
                let mut e = std::ptr::null_mut();
                if suggest(self.0, w.as_ptr(), &mut e) < 0 {
                    return vec![];
                }
                strings(e)
            }
        }

        /// Adds a word to the user's Windows dictionary (shared with Word, Edge…).
        pub fn add(&self, word: &str) -> bool {
            let w = wide(word);
            unsafe {
                let add: extern "system" fn(Raw, *const u16) -> i32 = std::mem::transmute(method(self.0, 6));
                add(self.0, w.as_ptr()) >= 0
            }
        }
    }
}

/// macOS and Linux: the `hunspell` program (installed with most Linux desktops; on macOS
/// `brew install hunspell` plus dictionaries). Same calls as the Windows checker.
#[cfg_attr(windows, allow(dead_code))]
mod hun {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::io::Write;
    use std::process::{Command, Stdio};

    use super::{GlyphbindError, Result};

    /// Parses Hunspell's `-a` (ispell pipe) output: each rejected word with its suggestions.
    pub fn parse_pipe(out: &str) -> Vec<(String, Vec<String>)> {
        out.lines()
            .filter_map(|l| {
                if let Some(rest) = l.strip_prefix("& ") {
                    let (head, sugg) = rest.split_once(": ")?;
                    let word = head.split(' ').next()?.to_string();
                    Some((word, sugg.split(", ").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()))
                } else {
                    l.strip_prefix("# ").and_then(|r| r.split(' ').next()).map(|w| (w.to_string(), Vec::new()))
                }
            })
            .collect()
    }

    fn run(dict: Option<&str>, args: &[&str], input: &str) -> Option<String> {
        let mut cmd = Command::new("hunspell");
        if let Some(d) = dict {
            cmd.args(["-d", d]);
        }
        let mut child = cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
        let mut stdin = child.stdin.take()?;
        let text = input.to_string();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
        let out = child.wait_with_output().ok()?;
        let _ = writer.join();
        Some(String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
    }

    /// Installed dictionaries, as "en-US" style names.
    pub fn languages() -> Vec<String> {
        let Some(out) = run(None, &["-D"], "") else { return Vec::new() };
        let mut v: Vec<String> = out
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with('/') || l.contains(":\\"))
            .filter_map(|l| std::path::Path::new(l).file_name().map(|f| f.to_string_lossy().replace('_', "-")))
            .filter(|n| n.len() >= 2 && n.len() <= 12 && !n.contains("hyph"))
            .collect();
        v.sort();
        v.dedup();
        v
    }

    pub struct Checker {
        dict: String,
        known: RefCell<HashMap<String, Option<Vec<String>>>>,
    }

    impl Checker {
        pub fn new(lang: &str) -> Result<Checker> {
            if run(None, &["-v"], "").is_none() {
                return Err(GlyphbindError::InvalidArgument("Spelling check needs Hunspell: install the hunspell package (Linux) or `brew install hunspell` with a dictionary (macOS)".into()));
            }
            Ok(Checker { dict: lang.replace('-', "_"), known: RefCell::new(HashMap::new()) })
        }

        /// Checks many words in one run of Hunspell and remembers the verdicts.
        pub fn prefetch(&self, words: &[String]) {
            let todo: Vec<&String> = words.iter().filter(|w| !self.known.borrow().contains_key(*w)).collect();
            if todo.is_empty() {
                return;
            }
            let input: String = todo.iter().map(|w| format!("^{w}\n")).collect();
            let bad: HashMap<String, Vec<String>> = run(Some(&self.dict), &["-a"], &input).map(|o| parse_pipe(&o).into_iter().collect()).unwrap_or_default();
            let mut k = self.known.borrow_mut();
            for w in todo {
                k.insert(w.clone(), bad.get(w).cloned());
            }
        }

        /// Rejected words of `text` as (start, length) in UTF-16 units, like Windows'.
        pub fn check(&self, text: &str) -> Vec<(usize, usize)> {
            let re = regex::Regex::new(r"\p{L}+(?:['’]\p{L}+)*").expect("word pattern");
            let words: Vec<(usize, &str)> = re.find_iter(text).map(|m| (m.start(), m.as_str())).collect();
            self.prefetch(&words.iter().map(|(_, w)| w.to_string()).collect::<Vec<_>>());
            let k = self.known.borrow();
            words
                .into_iter()
                .filter(|(_, w)| matches!(k.get(*w), Some(Some(_))))
                .map(|(s, w)| (text[..s].encode_utf16().count(), w.encode_utf16().count()))
                .collect()
        }

        pub fn suggest(&self, word: &str) -> Vec<String> {
            self.prefetch(&[word.to_string()]);
            self.known.borrow().get(word).cloned().flatten().unwrap_or_default()
        }

        /// Adds the word to Hunspell's personal dictionary for this language.
        pub fn add(&self, word: &str) -> bool {
            let Some(home) = std::env::var_os("HOME") else { return false };
            let path = std::path::PathBuf::from(home).join(format!(".hunspell_{}", self.dict));
            let ok = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| writeln!(f, "{word}")).is_ok();
            if ok {
                self.known.borrow_mut().insert(word.to_string(), None);
            }
            ok
        }
    }
}

#[cfg(windows)]
use win as sys;
#[cfg(not(windows))]
use hun as sys;

/// Spelling languages installed (e.g. "en-US", "en-GB", "de-DE").
pub fn languages() -> Vec<String> {
    sys::languages()
}

/// Adds `word` to the user's Windows dictionary.
pub fn add_to_dictionary(lang: &str, word: &str) -> Result<()> {
    if sys::Checker::new(lang)?.add(word) {
        return Ok(());
    }
    Err(GlyphbindError::InvalidArgument("Could not add the word to the dictionary".into()))
}

/// Words of `text` (UTF-8 byte ranges) the checker rejects.
fn bad_words(c: &sys::Checker, text: &str) -> Vec<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    c.check(text).into_iter().filter_map(|(s, l)| units.get(s..s + l).map(String::from_utf16_lossy)).collect()
}

/// What to check besides comments and form fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageCheck {
    /// Check the page text too.
    pub page_text: bool,
    /// Also check capitalised words in the page text (mostly names, places and journal
    /// abbreviations in a paper).
    pub capitalised: bool,
}

/// Page-text words worth checking: 3–24 letters, not ACRONYMS or CamelCase /
/// formula-like (MgSiO3, LaTeX); longer runs are words printed without spaces.
fn checkable(w: &str, capitalised: bool) -> bool {
    let n = w.chars().count();
    (3..=24).contains(&n) && !w.chars().skip(1).any(char::is_uppercase) && (capitalised || !w.starts_with(char::is_uppercase))
}

/// A glyph whose character the font does not say (often a ligature such as "fi"):
/// words touching one are incomplete and not checked.
fn unknown_glyph(g: &crate::text::Glyph) -> bool {
    g.bbox[2] - g.bbox[0] > 0.05 * g.size && (g.text.is_empty() || g.text.chars().all(|c| c.is_control() || c == '\u{fffd}' || ('\u{e000}'..='\u{f8ff}').contains(&c)))
}

/// The page's words to check: (word, boxes), with words hyphenated over a line break
/// joined, and parts of web addresses, DOIs and e-mail addresses left out.
/// The third item is where a line-end hyphen was taken out (to try "high-pressure"
/// when "highpressure" is not a word).
fn page_words(glyphs: &[crate::text::Glyph], capitalised: bool) -> Vec<(String, Vec<[f64; 4]>, Option<usize>)> {
    let re = regex::Regex::new(r"\p{L}+(?:['’]\p{L}+)*").expect("word pattern");
    let unknown: Vec<[f64; 4]> = glyphs.iter().filter(|g| unknown_glyph(g)).map(|g| g.bbox).collect();
    let touches_unknown = |rects: &[[f64; 4]]| rects.iter().any(|r| unknown.iter().any(|u| u[0] <= r[2] + 1.0 && u[2] >= r[0] - 1.0 && u[1] < r[3] && u[3] > r[1]));
    // Lines cut at wide gaps (column gutters), so each piece starts at its column's edge.
    let lines: Vec<crate::patterns::LineText> = crate::patterns::page_lines(glyphs)
        .into_iter()
        .flat_map(|l| {
            let mut parts: Vec<Vec<&crate::text::Glyph>> = vec![vec![]];
            for (i, g) in l.glyphs.iter().enumerate() {
                if i > 0 && g.bbox[0] - l.glyphs[i - 1].bbox[2] > 0.9 * g.size.max(4.0) {
                    parts.push(vec![]);
                }
                parts.last_mut().expect("one part").push(*g);
            }
            parts.into_iter().filter(|p| !p.is_empty()).map(crate::patterns::LineText::new).collect::<Vec<_>>()
        })
        .collect();
    // The line below `n` in the same column: the nearest one starting at its left edge.
    let below = |n: usize| -> Option<usize> {
        let first = |i: usize| lines[i].glyphs.first().map(|g| g.bbox);
        let cur = first(n)?;
        (0..lines.len()).filter(|&i| i != n).filter_map(|i| first(i).map(|b| (i, b))).filter(|(_, b)| b[0] > cur[0] - 12.0 && b[0] < cur[0] + 25.0 && b[1] < cur[1] - 1.0 && cur[1] - b[1] < 3.0 * (cur[3] - cur[1]).max(4.0)).max_by(|a, b| a.1[1].total_cmp(&b.1[1])).map(|(i, _)| i).or_else(|| {
            // The last line of a column goes on at the top of the next column: the
            // topmost line starting at that column's usual left edge.
            let right: Vec<(usize, [f64; 4])> = (0..lines.len()).filter_map(|i| first(i).map(|b| (i, b))).filter(|(_, b)| b[0] > cur[0] + 100.0 && b[0] < cur[0] + 400.0).collect();
            let mut counts: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
            for (_, b) in &right {
                *counts.entry(b[0].round() as i64).or_default() += 1;
            }
            let edge = counts.into_iter().max_by_key(|(x, n)| (*n, -*x))?.0 as f64;
            right.into_iter().filter(|(_, b)| (b[0] - edge).abs() < 3.0).max_by(|a, b| a.1[1].total_cmp(&b.1[1])).map(|(i, _)| i)
        })
    };
    let mut out = Vec::new();
    let mut taken: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for (n, line) in lines.iter().enumerate() {
        let t = &line.text;
        let words: Vec<regex::Match> = re.find_iter(t).collect();
        for (k, m) in words.iter().enumerate() {
            let before = t[..m.start()].chars().last();
            let after = t[m.end()..].chars().next();
            let after2 = t[m.end()..].chars().nth(1);
            // Part of an address: doi.org, someone@lab.org, /path/name.
            if before.is_some_and(|c| "/.@_\\:".contains(c)) || after.is_some_and(|c| "/@_".contains(c)) || (after == Some('.') && after2.is_some_and(char::is_alphanumeric)) {
                continue;
            }
            let mut word = m.as_str().to_string();
            let mut rects = line.boxes(m.start(), m.end());
            let mut split = None;
            // "transforma-" at the end of a line + "tion" on the next.
            let rest = t[m.end()..].trim();
            if k + 1 == words.len() && !rest.is_empty() && rest.chars().all(|c| matches!(c, '-' | '\u{ad}' | '\u{2010}' | '\u{2011}')) {
                if let Some(j) = below(n) {
                    let next = &lines[j];
                    if let Some(first) = re.find(&next.text).filter(|f| f.start() == 0 && f.as_str().starts_with(char::is_lowercase)) {
                        split = Some(word.len());
                        word.push_str(first.as_str());
                        rects.extend(next.boxes(0, first.end()));
                        taken.insert(j);
                    }
                }
            }
            if checkable(&word, capitalised) && !touches_unknown(&rects) {
                out.push((n, k, word, rects, split));
            }
        }
    }
    // The first word of a line that continued a hyphenated word is not a word itself.
    out.into_iter().filter(|(n, k, ..)| !(*k == 0 && taken.contains(n))).map(|(_, _, w, r, s)| (w, r, s)).collect()
}

/// The Windows display language's spelling dictionary if installed (e.g. en-IN),
/// else en-GB / en-US, else the first one installed.
pub fn default_language() -> String {
    let langs = languages();
    #[cfg(windows)]
    {
        let mut buf = [0u16; 85];
        let n = unsafe { windows_sys::Win32::Globalization::GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if n > 1 {
            let mine = String::from_utf16_lossy(&buf[..n as usize - 1]);
            if langs.contains(&mine) {
                return mine;
            }
        }
    }
    #[cfg(not(windows))]
    if let Some(mine) = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()) {
        let mine = mine.split('.').next().unwrap_or("").replace('_', "-");
        if langs.contains(&mine) {
            return mine;
        }
    }
    ["en-GB", "en-US"].iter().map(|s| s.to_string()).find(|l| langs.contains(l)).or_else(|| langs.first().cloned()).unwrap_or_else(|| "en-US".into())
}

/// Checks comments and text form fields, and the page text as `pages` says.
pub fn check_document(doc: &Document, lang: &str, pages: PageCheck) -> Result<Vec<Misspelling>> {
    {
        let c = sys::Checker::new(lang)?;
        let mut suggestions: HashMap<String, Vec<String>> = HashMap::new();
        let mut suggest = |w: &str| suggestions.entry(w.to_string()).or_insert_with(|| c.suggest(w).into_iter().take(5).collect()).clone();
        let mut out = Vec::new();
        for a in crate::annotations::list_annotations(doc) {
            for word in bad_words(&c, &a.contents) {
                out.push(Misspelling { place: Place::Comment { page: a.page, index: a.index }, suggestions: suggest(&word), word, rects: vec![] });
            }
        }
        for f in crate::forms::list_fields(doc) {
            if f.kind != crate::forms::FieldKind::Text {
                continue;
            }
            for word in bad_words(&c, &f.value) {
                out.push(Misspelling { place: Place::Field { name: f.name.clone() }, suggestions: suggest(&word), word, rects: vec![] });
            }
        }
        if pages.page_text {
            let mut verdict: HashMap<String, bool> = HashMap::new();
            for page in 1..=doc.get_pages().len() as u32 {
                let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { continue };
                let words = page_words(&glyphs, pages.capitalised);
                #[cfg(not(windows))]
                c.prefetch(&words.iter().flat_map(|(w, _, s)| [Some(w.clone()), s.map(|i| format!("{}-{}", &w[..i], &w[i..]))]).flatten().collect::<Vec<_>>());
                for (word, rects, split) in words {
                    let wrong = |w: &str| !c.check(w).is_empty();
                    let bad = *verdict.entry(word.clone()).or_insert_with(|| wrong(&word) && split.is_none_or(|i| wrong(&format!("{}-{}", &word[..i], &word[i..]))));
                    if bad {
                        out.push(Misspelling { place: Place::Page { page }, suggestions: suggest(&word), word, rects });
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Replaces `word` with `with` (whole words) in a comment or form field.
pub fn correct(doc: &mut Document, place: &Place, word: &str, with: &str) -> Result<()> {
    let re = regex::Regex::new(&format!(r"\b{}\b", regex::escape(word))).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?;
    match place {
        Place::Comment { page, index } => {
            let a = crate::annotations::list_annotations(doc).into_iter().find(|a| a.page == *page && a.index == *index).ok_or_else(|| GlyphbindError::InvalidArgument("The comment is gone".into()))?;
            let text = re.replacen(&a.contents, 1, with).into_owned();
            crate::annotations::set_contents(doc, *page, *index, &text)
        }
        Place::Field { name } => {
            let f = crate::forms::list_fields(doc).into_iter().find(|f| &f.name == name).ok_or_else(|| GlyphbindError::InvalidArgument("The field is gone".into()))?;
            let text = re.replacen(&f.value, 1, with).into_owned();
            crate::forms::set_field_value(doc, &f, &text)
        }
        Place::Page { .. } => Err(GlyphbindError::InvalidArgument("Page text is corrected with Edit → Replace text".into())),
    }
}

#[cfg(test)]
mod hunspell_tests {
    #[test]
    fn pipe_output_is_parsed() {
        let out = "@(#) International Ispell Version 3.2.06 (but really Hunspell 1.7.2)\n*\n& ringwodite 2 0: ringwoodite, ringworm\n\n# Xqzt 0\n+ shock\n";
        let v = super::hun::parse_pipe(out);
        assert_eq!(v, vec![("ringwodite".to_string(), vec!["ringwoodite".to_string(), "ringworm".to_string()]), ("Xqzt".to_string(), vec![])]);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn misspellings_in_comments_fields_and_page_text() {
        let langs = languages();
        let Some(lang) = langs.iter().find(|l| l.starts_with("en")).cloned() else {
            eprintln!("no English spelling dictionary installed; skipped");
            return;
        };
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        let style = crate::stamp::TextStyle::default();
        crate::stamp::stamp_pages(&mut doc, &[], crate::stamp::Anchor::Center, &style, |_, _| "Shocked olivine transfromed to ringwoodite in MgSiO3".into()).unwrap();
        let block = vec!["see doi.org and the transforma-".to_string(), "tion of Wadsleyite.".to_string()];
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.8, &block, &style, 14.0).unwrap();
        crate::annotations::add_note(&mut doc, 1, 0.2, 0.2, "Pleese check this", "me").unwrap();
        crate::forms::add_field(&mut doc, 1, (0.1, 0.1), (0.5, 0.2), crate::forms::NewField::Text, "Remark").unwrap();
        let f = crate::forms::list_fields(&doc).into_iter().find(|f| f.name == "Remark").unwrap();
        crate::forms::set_field_value(&mut doc, &f, "recieved").unwrap();

        let found = check_document(&doc, &lang, PageCheck { page_text: true, capitalised: false }).unwrap();
        let words: Vec<&str> = found.iter().map(|m| m.word.as_str()).collect();
        assert!(words.contains(&"Pleese") && words.contains(&"recieved") && words.contains(&"transfromed"), "{words:?}");
        assert!(!words.contains(&"MgSiO3"), "formula-like words are skipped: {words:?}");
        assert!(!words.iter().any(|w| w.starts_with("transforma") || *w == "tion" || *w == "doi"), "hyphenation joined, address parts skipped: {words:?}");
        let page = found.iter().find(|m| m.word == "transfromed").unwrap();
        assert_eq!(page.place, Place::Page { page: 1 });
        assert!(!page.rects.is_empty());
        assert!(page.suggestions.iter().any(|s| s == "transformed"), "{:?}", page.suggestions);

        let note = found.iter().find(|m| m.word == "Pleese").unwrap().clone();
        correct(&mut doc, &note.place, "Pleese", "Please").unwrap();
        let field = found.iter().find(|m| m.word == "recieved").unwrap().clone();
        correct(&mut doc, &field.place, "recieved", "received").unwrap();
        let again: Vec<String> = check_document(&doc, &lang, PageCheck { page_text: false, capitalised: false }).unwrap().into_iter().map(|m| m.word).collect();
        assert!(again.is_empty(), "{again:?}");
    }
}

#[cfg(all(test, windows))]
mod real_paper {
    /// `GB_PAPER=file.pdf cargo test real_paper -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn print_real_paper() {
        let p = std::env::var("GB_PAPER").unwrap();
        let doc = lopdf::Document::load(p).unwrap();
        let t = std::time::Instant::now();
        let found = super::check_document(&doc, &super::default_language(), super::PageCheck { page_text: true, capitalised: false }).unwrap();
        let mut words: Vec<String> = found.iter().map(|m| m.word.clone()).collect();
        words.sort();
        words.dedup();
        println!("{} hits, {} unique in {:?}: {:?}", found.len(), words.len(), t.elapsed(), words);
        println!("{:?} default {}", super::languages(), super::default_language());
    }
}
