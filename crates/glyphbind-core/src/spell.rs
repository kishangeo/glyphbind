//! Spelling check with the spell checker built into Windows (the one Word, Edge and
//! Windows' own text boxes use, with the user's added words), and elsewhere with Glyphbind's
//! own checker and dictionaries: comments, form fields and, on request, the page text.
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

/// macOS, Linux and Android: a checker written in Rust (the `spellbook` crate) that reads Hunspell
/// dictionaries. English comes with Glyphbind; dictionaries installed on the system are used too.
/// Same calls as the Windows checker.
#[cfg_attr(windows, allow(dead_code))]
mod own {
    use std::io::Write;
    use std::path::PathBuf;

    use super::{GlyphbindError, Result};

    const ENGLISH: &[(&str, &str, &str)] = &[
        ("en-GB", include_str!("../assets/spell/en_GB.aff"), include_str!("../assets/spell/en_GB.dic")),
        ("en-US", include_str!("../assets/spell/en_US.aff"), include_str!("../assets/spell/en_US.dic")),
    ];

    /// Where Linux packages, Homebrew and macOS keep dictionaries.
    fn folders() -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = ["/usr/share/hunspell", "/usr/share/myspell", "/usr/share/myspell/dicts", "/usr/local/share/hunspell", "/opt/homebrew/share/hunspell", "/Library/Spelling"].iter().map(PathBuf::from).collect();
        v.extend(std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Spelling")));
        v
    }

    /// Languages, as "en-US" style names.
    pub fn languages() -> Vec<String> {
        let mut v: Vec<String> = ENGLISH.iter().map(|e| e.0.to_string()).collect();
        for e in folders().iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
            let f = e.path();
            if f.extension().is_some_and(|x| x == "dic") && f.with_extension("aff").is_file() {
                v.extend(f.file_stem().map(|s| s.to_string_lossy().replace('_', "-")));
            }
        }
        v.sort();
        v.dedup();
        v
    }

    /// A dictionary file as text: UTF-8, or Western European as its .aff says.
    fn text(bytes: Vec<u8>, aff: &[u8]) -> Option<String> {
        String::from_utf8(bytes).or_else(|e| {
            let latin = String::from_utf8_lossy(aff).lines().any(|l| l.starts_with("SET") && (l.trim_end().ends_with("8859-1") || l.trim_end().ends_with("8859-15")));
            latin.then(|| e.into_bytes().iter().map(|b| *b as char).collect()).ok_or(())
        }).ok()
    }

    /// The user's own words, one a line. (The first is where the hunspell program kept them.)
    fn word_files(lang: &str) -> [Option<PathBuf>; 2] {
        let name = lang.replace('-', "_");
        [std::env::var_os("HOME").map(|h| PathBuf::from(h).join(format!(".hunspell_{name}"))), Some(crate::data_dir().join(format!("words_{name}.txt")))]
    }

    pub struct Checker {
        dict: spellbook::Dictionary,
        lang: String,
    }

    impl Checker {
        pub fn new(lang: &str) -> Result<Checker> {
            let bad = |e: String| GlyphbindError::InvalidArgument(format!("The spelling dictionary for {lang} cannot be used{e}"));
            let mut dict = if let Some((_, aff, dic)) = ENGLISH.iter().find(|e| e.0 == lang) {
                spellbook::Dictionary::new(aff, dic)
            } else {
                let name = lang.replace('-', "_");
                let read = |d: PathBuf| {
                    let raw = std::fs::read(d.join(format!("{name}.aff"))).ok()?;
                    Some((text(raw.clone(), &raw)?, text(std::fs::read(d.join(format!("{name}.dic"))).ok()?, &raw)?))
                };
                let (aff, dic) = folders().into_iter().find_map(read).ok_or_else(|| bad(String::new()))?;
                spellbook::Dictionary::new(&aff, &dic)
            }
            .map_err(|e| bad(format!(": {e}")))?;
            for w in word_files(lang).into_iter().flatten().filter_map(|f| std::fs::read_to_string(f).ok()) {
                w.lines().map(str::trim).filter(|w| !w.is_empty()).for_each(|w| drop(dict.add(w)));
            }
            Ok(Checker { dict, lang: lang.to_string() })
        }

        /// Rejected words of `text` as (start, length) in UTF-16 units, like Windows'.
        pub fn check(&self, text: &str) -> Vec<(usize, usize)> {
            let re = regex::Regex::new(r"\p{L}+(?:['’-]\p{L}+)*").expect("word pattern");
            re.find_iter(text)
                // Not symbols (µ, α) or units and formulas (GPa, MgSiO).
                .filter(|m| m.as_str().chars().count() > 1 && !m.as_str().chars().skip(1).any(char::is_uppercase))
                .filter(|m| !self.dict.check(&m.as_str().replace('’', "'")))
                .map(|m| (text[..m.start()].encode_utf16().count(), m.as_str().encode_utf16().count()))
                .collect()
        }

        pub fn suggest(&self, word: &str) -> Vec<String> {
            let mut v = Vec::new();
            self.dict.suggest(word, &mut v);
            v
        }

        /// Adds the word to the user's own words for this language.
        pub fn add(&self, word: &str) -> bool {
            let Some(path) = word_files(&self.lang).into_iter().flatten().last() else { return false };
            let _ = std::fs::create_dir_all(crate::data_dir());
            std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| writeln!(f, "{word}")).is_ok()
        }
    }
}

#[cfg(windows)]
use win as sys;
#[cfg(not(windows))]
use own as sys;

/// Spelling languages there are (e.g. "en-US", "en-GB", "de-DE").
pub fn languages() -> Vec<String> {
    sys::languages()
}

/// Adds `word` to the user's dictionary (on Windows the one shared with Word, Edge…).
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

/// Technical terms the dictionaries do not know: minerals, rocks, meteorites, methods.
fn terms() -> &'static std::collections::HashSet<&'static str> {
    static TERMS: std::sync::OnceLock<std::collections::HashSet<&str>> = std::sync::OnceLock::new();
    TERMS.get_or_init(|| include_str!("../assets/spell/science.txt").lines().filter(|l| !l.starts_with('#')).flat_map(str::split_whitespace).collect())
}

pub(crate) fn term(w: &str) -> bool {
    terms().contains(w) || w.strip_suffix('s').is_some_and(|w| terms().contains(w))
}

/// Terms that differ from `w` in one or two letters ("wadslyite": wadsleyite), the nearest first.
fn near_terms(w: &str) -> Vec<String> {
    let w: Vec<char> = w.to_lowercase().chars().collect();
    if w.len() < 6 {
        return vec![];
    }
    let mut out: Vec<(usize, &str)> = terms()
        .iter()
        .filter(|t| t.len().abs_diff(w.len()) <= 3)
        .map(|t| {
            let mut row: Vec<usize> = (0..=w.len()).collect();
            for (i, c) in t.chars().enumerate() {
                let mut corner = std::mem::replace(&mut row[0], i + 1);
                for j in 0..w.len() {
                    let cost = (corner + usize::from(w[j] != c)).min(row[j] + 1).min(row[j + 1] + 1);
                    corner = std::mem::replace(&mut row[j + 1], cost);
                }
            }
            (row[w.len()], *t)
        })
        .filter(|(d, _)| *d <= 2)
        .collect();
    out.sort();
    out.into_iter().take(3).map(|(_, t)| t.to_string()).collect()
}

/// Parts such terms are put together with ("subsolidus", "unbrecciated", "microtexture").
const PREFIXES: [&str; 48] = [
    "un", "re", "co", "de", "bi", "non", "sub", "pre", "iso", "tri", "geo", "over", "post", "meta", "para", "poly", "mono", "semi", "anti", "nano", "hypo", "hemi", "cryo", "inter", "intra", "micro",
    "macro", "multi", "super", "supra", "ultra", "under", "hyper", "ortho", "clino", "litho", "petro", "photo", "hydro", "paleo", "extra", "trans", "pseudo", "crypto", "thermo", "palaeo", "electro", "magneto",
];

/// Is `w` a word for the checker, a technical term, or one of them behind such a part?
fn right(c: &sys::Checker, w: &str) -> bool {
    let ok = |w: &str| c.check(w).is_empty() || term(&w.to_lowercase());
    // (Six letters and more behind a short one: "substain" is no word.)
    ok(w) || PREFIXES.iter().any(|p| w.strip_prefix(p).is_some_and(|r| r.len() >= if p.len() < 4 { 6 } else { 5 } && ok(r)))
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
/// when "highpressure" is not a word), the fourth whether the word begins a line. Then what
/// stands before the hyphens at the ends of lines.
type PageWord = (String, Vec<[f64; 4]>, Option<usize>, bool);
fn page_words(glyphs: &[crate::text::Glyph], capitalised: bool) -> (Vec<PageWord>, Vec<String>) {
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
    let hyphen = |t: &str| t.ends_with(['-', '\u{ad}', '\u{2010}', '\u{2011}']);
    let small = |t: &str| t.starts_with(char::is_lowercase);
    // The next line in reading order, if it goes on there (and is not the rest of the same row).
    let next = |n: usize| {
        let (a, b) = (lines[n].glyphs.first()?, lines.get(n + 1)?.glyphs.first()?);
        ((a.bbox[1] - b.bbox[1]).abs() > 0.5 * a.size && small(&lines[n + 1].text)).then_some(n + 1)
    };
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
    let mut stems = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let t = &line.text;
        let words: Vec<regex::Match> = re.find_iter(t).collect();
        for (k, m) in words.iter().enumerate() {
            let (from, to) = line.without_marks(m.start(), m.end());
            let before = t[..m.start()].chars().last();
            let after = t[m.end()..].chars().next();
            let after2 = t[m.end()..].chars().nth(1);
            // Part of an address: doi.org, someone@lab.org, /path/name.
            if before.is_some_and(|c| "/.@_\\:".contains(c)) || after.is_some_and(|c| "/@_".contains(c)) || (after == Some('.') && after2.is_some_and(char::is_alphanumeric)) {
                continue;
            }
            // Of a name ("Ken-ichi"), or the rest of what the line before ends with.
            let name = before == Some('-') && k > 0 && words[k - 1].end() + 1 == m.start() && words[k - 1].as_str().starts_with(char::is_uppercase);
            let rest_of_word = k == 0 && m.start() == 0 && small(t) && n > 0 && hyphen(&lines[n - 1].text);
            if !capitalised && name || rest_of_word {
                continue;
            }
            let mut word = t[from..to].to_string();
            let mut rects = line.boxes(from, to);
            let mut split = None;
            // "transforma-" at the end of a line + "tion" on the next.
            let rest = t[m.end()..].trim();
            if k + 1 == words.len() && !rest.is_empty() && rest.chars().all(|c| matches!(c, '-' | '\u{ad}' | '\u{2010}' | '\u{2011}')) {
                stems.push(word.clone());
                let j = next(n).or_else(|| below(n));
                let Some((j, first)) = j.and_then(|j| Some((j, re.find(&lines[j].text).filter(|f| f.start() == 0 && f.as_str().starts_with(char::is_lowercase))?))) else { continue };
                split = Some(word.len());
                word.push_str(first.as_str());
                rects.extend(lines[j].boxes(0, first.end()));
                taken.insert(j);
            }
            if checkable(&word, capitalised) && !touches_unknown(&rects) {
                out.push((n, k, word, rects, split));
            }
        }
    }
    // The first word of a line that continued a hyphenated word is not a word itself.
    (out.into_iter().filter(|(n, k, ..)| !(*k == 0 && taken.contains(n))).map(|(_, k, w, r, s)| (w, r, s, k == 0)).collect(), stems)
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

/// Which words stand in a passage of another language (a French abstract, the title of a German
/// paper in the references): nearly half of eleven words in a row or more are unknown.
fn foreign(bad: &[bool]) -> Vec<bool> {
    let mut out = vec![false; bad.len()];
    for i in 0..bad.len() {
        let (from, to) = (i.saturating_sub(5), (i + 6).min(bad.len()));
        if to - from >= 6 && bad[from..to].iter().filter(|b| **b).count() * 20 >= (to - from) * 9 {
            out[from..to].fill(true);
        }
    }
    out
}

/// Checks comments and text form fields, and the page text as `pages` says. The second item is the
/// number of words left out of the page text because they are in another language.
pub fn check_document(doc: &Document, lang: &str, pages: PageCheck) -> Result<(Vec<Misspelling>, usize)> {
    {
        let c = sys::Checker::new(lang)?;
        let mut suggestions: HashMap<String, Vec<String>> = HashMap::new();
        let mut suggest = |w: &str| suggestions.entry(w.to_string()).or_insert_with(|| {
            let mut s = near_terms(w);
            s.extend(c.suggest(w).into_iter().filter(|x| !s.contains(x)).collect::<Vec<_>>());
            s.truncate(5);
            s
        }).clone();
        let mut out = Vec::new();
        let mut other_words = 0;
        for a in crate::annotations::list_annotations(doc) {
            for word in bad_words(&c, &a.contents).into_iter().filter(|w| !right(&c, w)) {
                out.push(Misspelling { place: Place::Comment { page: a.page, index: a.index }, suggestions: suggest(&word), word, rects: vec![] });
            }
        }
        for f in crate::forms::list_fields(doc) {
            if f.kind != crate::forms::FieldKind::Text {
                continue;
            }
            for word in bad_words(&c, &f.value).into_iter().filter(|w| !right(&c, w)) {
                out.push(Misspelling { place: Place::Field { name: f.name.clone() }, suggestions: suggest(&word), word, rects: vec![] });
            }
        }
        if pages.page_text {
            // The other English, for a paper written in it ("behavior"), unless a language was chosen.
            let other = Some(if lang == "en-US" { "en-GB" } else { "en-US" }).filter(|_| lang.starts_with("en") && lang == default_language()).and_then(|l| sys::Checker::new(l).ok());
            // Words right only in the one ("colour", "analyse") and only in the other.
            let british = regex::Regex::new("our|is[ei]|ys[ei]|tre|ll|ae|oe|ogue|phur").expect("built-in pattern");
            let (mut here, mut there) = (0, std::collections::HashSet::new());
            let (first, mut before) = (out.len(), Vec::new());
            let mut verdict: HashMap<String, bool> = HashMap::new();
            for page in 1..=doc.get_pages().len() as u32 {
                let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { continue };
                let (words, stems) = page_words(&glyphs, pages.capitalised);
                before.extend_from_slice(&stems);
                let mut wrong = Vec::with_capacity(words.len());
                for (word, _, split, _) in &words {
                    let bad = *verdict.entry(word.clone()).or_insert_with(|| {
                        let bad = !right(&c, word) && split.is_none_or(|i| !right(&c, &format!("{}-{}", &word[..i], &word[i..])));
                        if let Some(o) = &other {
                            let bad_there = !right(o, word);
                            here += (!bad && bad_there && (lang == "en-US" || british.is_match(word))) as usize;
                            if bad && !bad_there {
                                there.insert(word.clone());
                            }
                        }
                        bad
                    });
                    wrong.push(bad);
                }
                for (((word, rects, _, begins), bad), foreign) in words.into_iter().zip(&wrong).zip(foreign(&wrong)) {
                    if foreign {
                        other_words += 1;
                        continue;
                    }
                    // (Not the rest of a word of the page before, or beyond a figure or a column: "tion".)
                    if *bad && !(begins && before.iter().any(|s| right(&c, &format!("{s}{word}")))) {
                        out.push(Misspelling { place: Place::Page { page }, suggestions: suggest(&word), word, rects });
                    }
                }
                before = stems;
            }
            if there.len() > here {
                let found = out.split_off(first);
                out.extend(found.into_iter().filter(|m| !there.contains(&m.word)));
            }
        }
        Ok((out, other_words))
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
mod own_tests {
    /// The checker used where the system has none, with the dictionaries that come with Glyphbind.
    #[test]
    fn own_checker_knows_english() {
        assert!(super::own::languages().contains(&"en-GB".to_string()));
        for (lang, good, bad) in [("en-GB", "The colour of shock-induced veins, the author’s crystals", "color"), ("en-US", "The color of shock-induced veins", "colour")] {
            let c = super::own::Checker::new(lang).unwrap();
            assert_eq!(c.check(good), vec![], "{lang}");
            assert_eq!(c.check(&format!("µ é {bad} transfromed")), vec![(4, bad.len()), (5 + bad.len(), 11)], "{lang}");
            assert!(c.suggest("transfromed").contains(&"transformed".to_string()), "{:?}", c.suggest("transfromed"));
        }
        assert!(super::own::Checker::new("xx-XX").is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn technical_terms_are_known_and_suggested() {
        assert!(super::term("ringwoodite") && super::term("shergottites") && !super::term("wadslyite"));
        assert_eq!(super::near_terms("wadslyite"), ["wadsleyite"]);
        assert_eq!(super::near_terms("Magnesiowustit").first().map(String::as_str), Some("magnesiowustite"));
        assert!(super::near_terms("the").is_empty());
        let Some(lang) = languages().into_iter().find(|l| l.starts_with("en")) else { return };
        let c = super::sys::Checker::new(&lang).unwrap();
        for (w, right) in [("subsolidus", true), ("unbrecciated", true), ("microtexture", true), ("substain", false), ("transfromed", false)] {
            assert_eq!(super::right(&c, w), right, "{w}");
        }
    }

    #[test]
    fn pieces_and_marks_are_no_words() {
        // "rock" with a raised a, a word over the line end, a name, and the rest of the page before.
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        let style = crate::stamp::TextStyle::default();
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.2, &["tion of Syun-iti the transforma-".into(), "tion and dis-".into()], &style, 14.0).unwrap();
        let glyphs = crate::text::page_glyphs(&doc, 1).unwrap();
        let (words, stems) = super::page_words(&glyphs, false);
        assert_eq!(words.iter().map(|w| (w.0.as_str(), w.3)).collect::<Vec<_>>(), [("tion", true), ("the", false), ("transformation", false), ("and", false)]);
        assert_eq!(stems, ["transforma", "dis"]);
        let mut line: Vec<crate::text::Glyph> = glyphs.iter().filter(|g| g.text != " ").take(4).cloned().collect();
        line[3].size *= 0.6;
        let line = crate::patterns::LineText::new(line.iter().collect());
        assert_eq!(line.without_marks(0, 4), (0, 3));
    }

    #[test]
    fn passages_in_another_language_are_left_out() {
        let Some(lang) = languages().into_iter().find(|l| l.starts_with("en")) else { return };
        let mut doc = crate::pages::blank_document(500.0, 400.0);
        let lines = ["We studied the shocked olivine in this meteorite and transfromed it.", "The pressure was high and the melt veins are thin in all sections.", "Se estudiaron las muestras durante el proceso de fusi\u{f3}n para determinar los", "valores de la presi\u{f3}n mediante diferentes m\u{e9}todos que fueron utilizados."].map(String::from);
        crate::stamp::add_text_block(&mut doc, 1, 0.05, 0.8, &lines, &crate::stamp::TextStyle::default(), 14.0).unwrap();
        let (found, left_out) = check_document(&doc, &lang, PageCheck { page_text: true, capitalised: false }).unwrap();
        assert_eq!(found.iter().map(|m| m.word.as_str()).collect::<Vec<_>>(), ["transfromed"]);
        assert!(left_out > 12, "{left_out}");
    }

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

        let found = check_document(&doc, &lang, PageCheck { page_text: true, capitalised: false }).unwrap().0;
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
        let again: Vec<String> = check_document(&doc, &lang, PageCheck { page_text: false, capitalised: false }).unwrap().0.into_iter().map(|m| m.word).collect();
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
        let found = super::check_document(&doc, &super::default_language(), super::PageCheck { page_text: true, capitalised: false }).unwrap().0;
        let mut words: Vec<String> = found.iter().map(|m| m.word.clone()).collect();
        words.sort();
        words.dedup();
        println!("{} hits, {} unique in {:?}: {:?}", found.len(), words.len(), t.elapsed(), words);
        println!("{:?} default {}", super::languages(), super::default_language());
    }
}
