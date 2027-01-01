//! OCR: scanned pages get an invisible, searchable text layer on top of the original image (the
//! page itself is not changed). Glyphbind reads the text itself (reader.rs); scripts its reader does
//! not know are read by the Tesseract that comes with it (packaging/tesseract).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};
use std::process::Command;

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inherited_attr};

/// Resolution pages are rendered at for recognition.
pub const OCR_DPI: f32 = 300.0;

/// Stands for the built-in reader wherever a Tesseract program can be given.
const BUILT_IN: &str = "built-in reader";

/// The built-in reader, to pass to the functions below.
pub fn built_in() -> PathBuf {
    PathBuf::from(BUILT_IN)
}

pub fn is_built_in(engine: &Path) -> bool {
    engine.as_os_str() == BUILT_IN
}

/// What reads the labels in pictures (scale bars): the built-in reader. (On 18 figure pages it
/// found 42 bars, Tesseract 26, in half the time.)
pub fn label_reader() -> PathBuf {
    built_in()
}

/// Languages the built-in reader knows (it needs no choice among them).
pub const BUILT_IN_LANGUAGES: &[&str] = &["eng", "deu", "fra", "spa", "ita", "por", "nld", "pol", "ces", "swe", "tur", "lat", "chi_sim", "chi_tra", "jpn"];

/// What reads `lang` ("deu+eng"): the built-in reader, or Tesseract when a language needs it.
pub fn engine_for(lang: &str) -> Result<PathBuf> {
    match lang.split('+').find(|l| !l.is_empty() && !BUILT_IN_LANGUAGES.contains(l)) {
        None => Ok(built_in()),
        Some(l) => find_tesseract().ok_or_else(|| GlyphbindError::InvalidArgument(format!("{} is read by Tesseract, which is missing from this copy of Glyphbind: install Glyphbind again", language_name(l)))),
    }
}

/// The reader's words as a one-page PDF of invisible text, as Tesseract writes one. The font has
/// no visible glyphs; codes are UTF-16, so every script can be searched and copied.
pub(crate) fn words_pdf(words: &[crate::reader::Word], w: usize, h: usize) -> Result<Vec<u8>> {
    use lopdf::content::Operation;
    use lopdf::dictionary;
    let k = 72.0 / OCR_DPI;
    let mut doc = Document::with_version("1.5");
    let file = include_bytes!("../assets/ocr/glyphless.ttf").to_vec();
    let file = doc.add_object(Stream::new(dictionary! { "Length1" => file.len() as i64 }, file));
    let name = || Object::Name(b"GlyphLessFont".to_vec());
    let about = doc.add_object(dictionary! {
        "Type" => "FontDescriptor", "FontName" => name(), "Flags" => 5, "ItalicAngle" => 0, "Ascent" => 1000, "Descent" => -1,
        "CapHeight" => 1000, "StemV" => 80, "FontBBox" => vec![0.into(), 0.into(), 500.into(), 1000.into()], "FontFile2" => file,
    });
    let mut gids = Stream::new(Dictionary::new(), [0u8, 1].repeat(65536)); // one blank glyph for all
    let _ = gids.compress();
    let gids = doc.add_object(gids);
    let cid = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => name(), "FontDescriptor" => about, "DW" => 500, "CIDToGIDMap" => gids,
        "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
    });
    let mut cmap = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    for block in (0..256u32).collect::<Vec<_>>().chunks(100) {
        cmap.push_str(&format!("{} beginbfrange\n", block.len()));
        for b in block {
            cmap.push_str(&format!("<{b:02X}00> <{b:02X}FF> <{b:02X}00>\n"));
        }
        cmap.push_str("endbfrange\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let mut cmap = Stream::new(Dictionary::new(), cmap.into_bytes());
    let _ = cmap.compress();
    let cmap = doc.add_object(cmap);
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type0", "BaseFont" => name(), "Encoding" => "Identity-H", "DescendantFonts" => vec![cid.into()], "ToUnicode" => cmap });
    let mut ops = vec![Operation::new("BT", vec![]), Operation::new("Tr", vec![3.into()])];
    for (i, word) in words.iter().enumerate() {
        let [x0, y0, x1, y1] = word.bbox.map(|v| v * k);
        let (y0, y1) = (h as f32 * k - y1, h as f32 * k - y0); // PDF counts from the bottom
        let (long, size) = if word.turn == 0 { (x1 - x0, y1 - y0) } else { (y1 - y0, x1 - x0) };
        let size = size.max(1.0);
        let codes: Vec<u16> = word.text.encode_utf16().collect();
        let stretch = long / (codes.len() as f32 * 0.5 * size) * 100.0;
        // The box is a little taller than the letters: their feet are a fifth up.
        let at = match word.turn {
            90 => [0.0, 1.0, -1.0, 0.0, x1 - size * 0.2, y0],
            270 => [0.0, -1.0, 1.0, 0.0, x0 + size * 0.2, y1],
            _ => [1.0, 0.0, 0.0, 1.0, x0, y0 + size * 0.2],
        };
        let mut bytes: Vec<u8> = codes.iter().flat_map(|c| c.to_be_bytes()).collect();
        if words.get(i + 1).is_some_and(|n| n.line == word.line) {
            bytes.extend([0, b' ']);
        }
        ops.push(Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), Object::Real(size * 0.8)]));
        ops.push(Operation::new("Tz", vec![Object::Real(stretch / 0.8)]));
        ops.push(Operation::new("Tm", at.iter().map(|v| Object::Real(*v)).collect()));
        ops.push(Operation::new("Tj", vec![Object::String(bytes, lopdf::StringFormat::Hexadecimal)]));
    }
    ops.push(Operation::new("ET", vec![]));
    let content = doc.add_object(Stream::new(Dictionary::new(), Content { operations: ops }.encode()?));
    let pages = doc.new_object_id();
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), Object::Real(w as f32 * k), Object::Real(h as f32 * k)],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    });
    doc.objects.insert(pages, dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into());
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", root);
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// The reader's words as Tesseract's word table.
fn words_tsv(words: &[crate::reader::Word]) -> String {
    let mut out = String::from("level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n");
    for (i, w) in words.iter().enumerate() {
        let [x0, y0, x1, y1] = w.bbox;
        out.push_str(&format!("5\t1\t1\t1\t{}\t{i}\t{x0:.0}\t{y0:.0}\t{:.0}\t{:.0}\t{:.1}\t{}\n", w.line, x1 - x0, y1 - y0, w.confidence, w.text));
    }
    out
}

/// The Tesseract that came with Glyphbind.
fn bundled_tesseract() -> Option<PathBuf> {
    // The tests are told its folder where it must be tested.
    #[cfg(test)]
    if let Some(d) = std::env::var_os("GLYPHBIND_NEED_TESSERACT") {
        return Some(Path::new(&d).join(if cfg!(windows) { "tesseract.exe" } else { "tesseract" }));
    }
    if cfg!(target_os = "android") {
        // Programs run only from the folder of the app's libraries, under a library's name.
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        let own = maps.lines().filter_map(|l| l.find('/').map(|i| Path::new(&l[i..]))).find(|p| p.ends_with("libglyphbind.so"));
        if let Some(p) = own.map(|p| p.with_file_name("libtesseract.so")).filter(|p| p.is_file()) {
            return Some(p);
        }
    }
    let exe = std::env::current_exe().ok()?;
    // Through links on Linux and macOS. (Windows would give a \\?\ path, which Tesseract cannot open.)
    let exe = if cfg!(windows) { exe } else { std::fs::canonicalize(&exe).unwrap_or(exe) };
    let dir = exe.parent()?;
    let name = if cfg!(windows) { "tesseract.exe" } else { "tesseract" };
    // Beside the program (Windows); usr/lib (Linux); Contents/Helpers, seen from the app and from
    // the command line in Resources/bin (macOS).
    ["tesseract", "../lib/glyphbind/tesseract", "../Helpers", "../../Helpers"].iter().map(|d| dir.join(d).join(name)).find(|p| p.is_file())
}

/// The Tesseract that came with Glyphbind, else one on PATH or in its usual Windows folders.
pub fn find_tesseract() -> Option<PathBuf> {
    if let Some(p) = bundled_tesseract() {
        return Some(p);
    }
    let exe = if cfg!(windows) { "tesseract.exe" } else { "tesseract" };
    let mut candidates: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join(exe)).collect())
        .unwrap_or_default();
    for base in ["C:\\Program Files\\Tesseract-OCR", "C:\\Program Files (x86)\\Tesseract-OCR"] {
        candidates.push(Path::new(base).join(exe));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(Path::new(&local).join("Programs").join("Tesseract-OCR").join(exe));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Tesseract codes and names. Those the built-in reader does not know come with Glyphbind.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("eng", "English"), ("deu", "German"), ("fra", "French"), ("rus", "Russian"), ("spa", "Spanish"),
    ("ita", "Italian"), ("por", "Portuguese"), ("nld", "Dutch"), ("pol", "Polish"), ("ces", "Czech"),
    ("swe", "Swedish"), ("ukr", "Ukrainian"), ("tur", "Turkish"), ("ell", "Greek"), ("lat", "Latin"),
    ("chi_sim", "Chinese (simplified)"), ("chi_tra", "Chinese (traditional)"), ("jpn", "Japanese"),
    ("kor", "Korean"), ("hin", "Hindi"), ("ben", "Bengali"), ("ara", "Arabic"), ("fas", "Persian"),
];

/// The language's name, e.g. "deu" → "German".
pub fn language_name(code: &str) -> String {
    LANGUAGES.iter().find(|(c, _)| *c == code).map(|(_, n)| n.to_string()).unwrap_or_else(|| code.to_string())
}

/// Glyphbind's own language folder (%APPDATA%\Glyphbind\tessdata): Tesseract's
/// folder in Program Files cannot be written without administrator rights.
pub fn user_tessdata() -> PathBuf {
    crate::data_dir().join("tessdata")
}

/// The languages that came with this Tesseract. (On Android the app unpacks them at its start and
/// says where; on macOS they are among the app's resources.)
fn own_tessdata(tesseract: &Path) -> Option<PathBuf> {
    let beside = tesseract.parent()?;
    std::env::var_os("GLYPHBIND_TESSDATA").map(PathBuf::from).into_iter().chain([beside.join("tessdata"), beside.join("../Resources/tessdata")]).find(|d| d.is_dir())
}

/// Tells Tesseract to read `lang`, and where its languages are: its own folder, or Glyphbind's when only that one has
/// all of `lang` ("mar+eng").
fn tell_tesseract(cmd: &mut Command, tesseract: &Path, lang: &str) {
    let own = own_tessdata(tesseract);
    let has_all = |d: &PathBuf| lang.split('+').all(|l| d.join(format!("{l}.traineddata")).is_file());
    if let Some(d) = own.iter().cloned().chain([user_tessdata()]).find(has_all).or(own) {
        cmd.arg("--tessdata-dir").arg(d);
    }
    cmd.args(["-l", lang]);
    // The Hindi file forbids the digit 1 ("1911" became "9"), and Korean pages were taken for
    // vertical writing.
    cmd.args(["-c", "tessedit_char_blacklist=", "-c", "textord_tabfind_vertical_text=0"]);
}

/// How Tesseract takes a page apart: by itself, but Korean as one column of text. (Left to itself
/// it read nothing on one clean page of six, and single letters on others.)
fn page_mode(lang: &str) -> &'static str {
    if lang.split('+').any(|l| l == "kor") { "4" } else { "3" }
}

/// The languages in a folder.
fn languages_in(dir: &Path) -> Vec<String> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    files.filter_map(|e| e.file_name().to_str()?.strip_suffix(".traineddata").map(str::to_string)).collect()
}

/// Sets up Glyphbind's language folder from Tesseract's own languages and output settings, once:
/// Tesseract reads one folder only, and a page can need languages of both.
fn prepare_user_tessdata(tesseract: &Path) -> Result<PathBuf> {
    let dir = user_tessdata();
    std::fs::create_dir_all(dir.join("configs"))?;
    let installed = own_tessdata(tesseract).ok_or_else(|| GlyphbindError::InvalidArgument("Tesseract folder not found".into()))?;
    let mut files: Vec<String> = languages_in(&installed).into_iter().map(|l| format!("{l}.traineddata")).collect();
    files.push("pdf.ttf".into());
    files.extend(std::fs::read_dir(installed.join("configs")).into_iter().flatten().flatten().map(|e| format!("configs/{}", e.file_name().to_string_lossy())));
    for f in files {
        if !dir.join(&f).is_file() && installed.join(&f).is_file() {
            std::fs::copy(installed.join(&f), dir.join(&f))?;
        }
    }
    Ok(dir)
}

/// Downloads a language (Tesseract's compact "fast" models, 1–5 MB each) from the
/// tesseract-ocr project on GitHub into Glyphbind's language folder.
pub fn download_language(tesseract: &Path, code: &str) -> Result<()> {
    if !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || code.is_empty() {
        return Err(GlyphbindError::InvalidArgument(format!("Not a language code: {code}")));
    }
    crate::net::allowed("downloading an OCR language")?;
    let dir = prepare_user_tessdata(tesseract)?;
    let url = format!("https://github.com/tesseract-ocr/tessdata_fast/raw/main/{code}.traineddata");
    let mut resp = ureq::get(&url).header("User-Agent", "Glyphbind/0.1 (desktop PDF editor)").call().map_err(|e| GlyphbindError::InvalidArgument(match e {
        ureq::Error::StatusCode(404) => format!("No Tesseract language called {code}"),
        e => format!("Download failed: {e}"),
    }))?;
    let data = resp.body_mut().with_config().limit(200 << 20).read_to_vec().map_err(|e| GlyphbindError::InvalidArgument(format!("Download failed: {e}")))?;
    if data.len() < 100_000 {
        return Err(GlyphbindError::InvalidArgument(format!("The download of {code} looks incomplete ({} bytes)", data.len())));
    }
    let tmp = dir.join(format!("{code}.traineddata.part"));
    std::fs::write(&tmp, data)?;
    std::fs::rename(tmp, dir.join(format!("{code}.traineddata")))?;
    Ok(())
}

/// Removes a downloaded language (English stays).
pub fn remove_language(code: &str) -> Result<()> {
    if code == "eng" || code == "osd" {
        return Err(GlyphbindError::InvalidArgument("English is always kept".into()));
    }
    let f = user_tessdata().join(format!("{code}.traineddata"));
    if f.is_file() {
        std::fs::remove_file(f)?;
    }
    Ok(())
}

/// Languages Tesseract can use (e.g. "rus", "hin"), including downloaded ones.
pub fn tesseract_languages(tesseract: &Path) -> Vec<String> {
    let mut v = match own_tessdata(tesseract) {
        Some(d) => languages_in(&d),
        None => {
            let mut cmd = Command::new(tesseract);
            cmd.arg("--list-langs");
            hide_window(&mut cmd);
            let out = cmd.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            out.lines().skip(1).map(|l| l.trim().to_string()).collect()
        }
    };
    v.extend(languages_in(&user_tessdata()));
    v.retain(|l| !l.is_empty() && l != "osd");
    v.sort();
    v.dedup();
    v
}

pub(crate) fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Runs Tesseract on a PNG in sparse-text mode (labels scattered over a figure) and
/// returns its TSV report: one line per word with its box, in pixels of the PNG.
pub fn recognize_tsv(tesseract: &Path, png: &[u8]) -> Result<String> {
    recognize_tsv_with(tesseract, png, "eng", "11")
}

/// Tesseract's word table (TSV) for a PNG, in `lang` with page segmentation `psm`.
pub fn recognize_tsv_with(tesseract: &Path, png: &[u8], lang: &str, psm: &str) -> Result<String> {
    if is_built_in(tesseract) {
        let pic = crate::reader::Picture::from_png(png)?;
        // Mode 11 (scattered text) is how labels in figures are asked for.
        let mut words = if psm == "11" { crate::reader::read_labels(&pic) } else { crate::reader::read(&pic) }?;
        words.iter_mut().filter(|w| w.turn == 0).for_each(|w| w.bbox = crate::reader::to_the_ink(&pic, w.bbox));
        return Ok(words_tsv(&words));
    }
    static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let img = std::env::temp_dir().join(format!("glyphbind-labels-{}-{n}.png", std::process::id()));
    std::fs::write(&img, png)?;
    let mut cmd = Command::new(tesseract);
    cmd.arg(&img).arg("stdout");
    tell_tesseract(&mut cmd, tesseract, lang);
    cmd.args(["--psm", psm, "tsv"]);
    cmd.env("OMP_THREAD_LIMIT", "1");
    hide_window(&mut cmd);
    let res = cmd.output();
    let _ = std::fs::remove_file(&img);
    let res = res?;
    if !res.status.success() {
        return Err(GlyphbindError::InvalidArgument(format!("Tesseract failed: {}", String::from_utf8_lossy(&res.stderr).trim())));
    }
    Ok(String::from_utf8_lossy(&res.stdout).into_owned())
}

/// A word OCR was unsure of (Acrobat's "Recognize Text → Correct recognized text").
#[derive(Debug, Clone, serde::Serialize)]
pub struct Suspect {
    pub page: u32,
    pub text: String,
    /// Tesseract's confidence, 0–100.
    pub confidence: f32,
    /// Where the word is (user space).
    pub rect: [f64; 4],
}

/// Words on `pages` that Tesseract reads with less than `below` % confidence. The pages
/// are read again at 300 dpi in `lang`, so this works on any scanned page, whether or
/// not it was recognised before.
pub fn ocr_suspects(doc: &lopdf::Document, snapshot: &crate::render::RenderSnapshot, tesseract: &Path, pages: &[u32], lang: &str, below: f32) -> Result<Vec<Suspect>> {
    let mut out = Vec::new();
    for &page in pages {
        let img = snapshot.render_page(page, 300.0 / 72.0)?;
        let tsv = recognize_tsv_with(tesseract, &img.to_png()?, lang, page_mode(lang))?;
        for line in tsv.lines().skip(1) {
            let c: Vec<&str> = line.split('\t').collect();
            if c.len() < 12 || c[0] != "5" {
                continue;
            }
            let (Ok(l), Ok(t), Ok(w), Ok(h), Ok(conf)) = (c[6].parse::<f64>(), c[7].parse::<f64>(), c[8].parse::<f64>(), c[9].parse::<f64>(), c[10].parse::<f32>()) else { continue };
            let text = c[11].trim();
            if conf < 0.0 || conf >= below || !text.chars().any(char::is_alphanumeric) {
                continue;
            }
            let (iw, ih) = (img.width as f64, img.height as f64);
            let rect = crate::stamp::page_frac_rect(doc, page, (l / iw, t / ih), ((l + w) / iw, (t + h) / ih))?;
            out.push(Suspect { page, text: text.to_string(), confidence: conf, rect });
        }
    }
    Ok(out)
}

/// Corrects a word in the hidden OCR text layer: the old text in `rect` goes (the scan
/// image stays) and `with` is written invisibly in its place.
pub fn correct_ocr_word(doc: &mut lopdf::Document, page: u32, rect: [f64; 4], with: &str) -> Result<()> {
    // A little inside the box, so neighbouring words are not caught.
    let inner = [rect[0] + 0.5, rect[1] + 0.5, rect[2] - 0.5, rect[3] - 0.5];
    crate::text::remove_text(doc, page, &[inner])?;
    crate::stamp::add_invisible_text(doc, page, rect, with)
}

/// The words of a Korean page. Tesseract's table and its PDF have every syllable as a word of its
/// own, so that no word could be searched; its plain text, in the same order, has the right spaces.
fn joined_words(tsv: &str, txt: &str) -> Vec<crate::reader::Word> {
    let mut out: Vec<crate::reader::Word> = Vec::new();
    let mut txt = txt.chars().peekable();
    let (mut line, mut key) = (0, String::new());
    for c in tsv.lines().skip(1).map(|l| l.split('\t').collect::<Vec<_>>()).filter(|c| c.len() > 11 && c[0] == "5" && !c[11].trim().is_empty()) {
        let v: Vec<f32> = c[6..11].iter().filter_map(|n| n.parse().ok()).collect();
        let [x, y, w, h, confidence] = v[..] else { continue };
        let k = c[1..5].join(".");
        let mut new = k != key;
        if new && !key.is_empty() {
            line += 1;
        }
        key = k;
        while txt.next_if(|t| t.is_whitespace()).is_some() {
            new = true;
        }
        for t in c[11].chars().filter(|t| !t.is_whitespace()) {
            txt.next_if(|x| *x == t);
        }
        match out.last_mut() {
            Some(l) if !new => {
                l.text.push_str(c[11].trim());
                l.bbox = [l.bbox[0].min(x), l.bbox[1].min(y), l.bbox[2].max(x + w), l.bbox[3].max(y + h)];
                l.confidence = l.confidence.min(confidence);
            }
            _ => out.push(crate::reader::Word { text: c[11].trim().to_string(), bbox: [x, y, x + w, y + h], line, confidence, turn: 0 }),
        }
    }
    out
}

/// Runs Tesseract on a PNG and returns the one-page searchable PDF it writes.
pub fn recognize_png(tesseract: &Path, png: &[u8], lang: &str) -> Result<Vec<u8>> {
    if is_built_in(tesseract) {
        let pic = crate::reader::Picture::from_png(png)?;
        return words_pdf(&crate::reader::read(&pic)?, pic.w, pic.h);
    }
    static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("glyphbind-ocr-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let img = dir.join("page.png");
    std::fs::write(&img, png)?;
    let out = dir.join("page");
    let mut cmd = Command::new(tesseract);
    cmd.arg(&img).arg(&out);
    tell_tesseract(&mut cmd, tesseract, lang);
    cmd.args(["--dpi", &format!("{OCR_DPI}"), "--psm", page_mode(lang)]);
    // Options go before "pdf": after it, Linux and macOS take them for file names.
    let korean = page_mode(lang) == "4";
    cmd.args(if korean { &["-c", "tessedit_create_txt=1", "-c", "tessedit_create_tsv=1"][..] } else { &["pdf"] });
    // Pages run in parallel; one thread per Tesseract keeps them from competing.
    cmd.env("OMP_THREAD_LIMIT", "1");
    hide_window(&mut cmd);
    let res = cmd.output()?;
    let pdf = out.with_extension("pdf");
    let bytes = if korean {
        let read = |x: &str| std::fs::read_to_string(out.with_extension(x));
        let (w, h) = image::ImageReader::open(&img)?.into_dimensions().map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?;
        read("tsv").and_then(|t| Ok(joined_words(&t, &read("txt")?))).map_err(GlyphbindError::from).and_then(|words| words_pdf(&words, w as usize, h as usize))
    } else {
        std::fs::read(&pdf).map_err(GlyphbindError::from)
    };
    let _ = std::fs::remove_dir_all(&dir);
    match bytes {
        Ok(b) if res.status.success() => Ok(b),
        _ => Err(GlyphbindError::InvalidArgument(format!("Tesseract failed: {}", String::from_utf8_lossy(&res.stderr).trim()))),
    }
}

/// Recognises `pages` (rendered from `snapshot`) on several pages at once.
/// `progress` counts finished pages, and those in a script that the built-in reader does not know.
/// Returns (page, OCR PDF) in page order.
pub fn recognize_pages(tesseract: &Path, snapshot: &crate::render::RenderSnapshot, pages: &[u32], lang: &str, progress: &crate::library::Progress) -> Result<Vec<(u32, Vec<u8>)>> {
    use std::sync::atomic::Ordering;
    // The built-in reader reads a page's lines in parallel: one page at a time.
    let built_in = is_built_in(tesseract);
    let workers = if built_in { 1 } else { std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, if cfg!(target_os = "android") { 2 } else { 6 }).min(pages.len().max(1)) };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::with_capacity(pages.len()));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(&p) = pages.get(i) else { break };
                let read = |img: crate::render::RenderedPage| {
                    let pic = crate::reader::Picture::from_page(&img);
                    drop(img); // a phone has little memory to spare
                    let (words, unread) = crate::reader::read_page(&pic)?;
                    if unread > 0.5 {
                        progress.unread.fetch_add(1, Ordering::Relaxed);
                    }
                    words_pdf(&words, pic.w, pic.h)
                };
                let r = if built_in { snapshot.render_page(p, OCR_DPI / 72.0).and_then(read) } else { snapshot.render_page(p, OCR_DPI / 72.0).and_then(|img| img.to_png()).and_then(|png| recognize_png(tesseract, &png, lang))}.map_err(|e| format!("page {p}: {e}"));
                results.lock().unwrap().push((p, r));
                progress.done.fetch_add(1, Ordering::Relaxed);
            });
        }
    });
    let mut out = Vec::new();
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    for (p, r) in results {
        out.push((p, r.map_err(GlyphbindError::InvalidArgument)?));
    }
    Ok(out)
}

/// Lays the text of a Tesseract output PDF (one page, rendered from `page` as it is
/// displayed) over `page` as an invisible layer. Images in the OCR page are dropped,
/// so the original page content is what stays visible.
pub fn apply_ocr_layer(doc: &mut Document, page: u32, ocr_pdf: &[u8]) -> Result<()> {
    let mut ocr = Document::load_mem(ocr_pdf)?;
    let ocr_page = *ocr.get_pages().get(&1).ok_or_else(|| GlyphbindError::InvalidArgument("OCR output has no page".into()))?;
    let [_, _, ow, oh] = crate::inspect::page_box(&ocr, ocr_page, b"MediaBox").unwrap_or([0.0, 0.0, 1.0, 1.0]);

    // Content without image drawing.
    let res = match inherited_attr(&ocr, ocr_page, b"Resources").map(|o| deref(&ocr, o)) {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    let images: Vec<Vec<u8>> = match res.get(b"XObject").map(|o| deref(&ocr, o)) {
        Ok(Object::Dictionary(x)) => x
            .iter()
            .filter(|(_, v)| deref(&ocr, v).as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice())))
            .map(|(k, _)| k.clone())
            .collect(),
        _ => vec![],
    };
    let ops: Vec<_> = crate::content::decode(&ocr.get_page_content(ocr_page))?
        .operations
        .into_iter()
        .filter(|op| !(op.operator == "Do" && op.operands.first().and_then(|n| n.as_name().ok()).is_some_and(|n| images.iter().any(|i| i == n))))
        .collect();
    // An earlier invisible text gives way to this one: every word would be found twice.
    let words = ops.iter().any(|o| matches!(o.operator.as_str(), "Tj" | "TJ"));
    if words && crate::text::page_glyphs(doc, page).is_ok_and(|g| g.iter().any(|g| g.invisible)) {
        crate::text::remove_hidden_text(doc, page)?;
    }
    let content = Content { operations: ops }.encode()?;

    // Bring the OCR document's objects (fonts) across, then build a form from its page.
    ocr.renumber_objects_with(doc.max_id + 1);
    let res = match inherited_attr(&ocr, ocr_page_after_renumber(&ocr)?, b"Resources").map(|o| deref(&ocr, o)) {
        Some(Object::Dictionary(d)) => {
            let mut d = d.clone();
            d.remove(b"XObject");
            d
        }
        _ => Dictionary::new(),
    };
    for (id, obj) in std::mem::take(&mut ocr.objects) {
        let skip = matches!(obj.type_name().unwrap_or(b""), b"Catalog" | b"Pages" | b"Page")
            || obj.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice()));
        if !skip {
            doc.objects.insert(id, obj);
        }
    }
    doc.max_id = doc.max_id.max(ocr.max_id);
    let mut form = Stream::new(
        Dictionary::from_iter(vec![
            ("Type", Object::Name(b"XObject".to_vec())),
            ("Subtype", Object::Name(b"Form".to_vec())),
            ("BBox", Object::Array(vec![0.into(), 0.into(), Object::Real(ow as f32), Object::Real(oh as f32)])),
            ("Resources", Object::Dictionary(res)),
        ]),
        content,
    );
    let _ = form.compress();
    let form_id = doc.add_object(form);

    let pages = doc.get_pages();
    let total = pages.len() as u32;
    let page_id = *pages.get(&page).ok_or(GlyphbindError::InvalidPage { page, total })?;
    let (_, m, w, h) = crate::stamp::page_frame(doc, page_id);
    let (sx, sy) = (w / ow.max(1e-6), h / oh.max(1e-6));
    let name = format!("GBocr{}", form_id.0);
    let ops = format!("q {} {} {} {} {} {} cm {sx:.6} 0 0 {sy:.6} 0 0 cm /{name} Do Q\n", m[0], m[1], m[2], m[3], m[4], m[5]);
    crate::media::append_raw(doc, page_id, &[(name, form_id)], ops)?;
    doc.prune_objects();
    Ok(())
}

fn ocr_page_after_renumber(ocr: &Document) -> Result<lopdf::ObjectId> {
    ocr.get_pages().get(&1).copied().ok_or_else(|| GlyphbindError::InvalidArgument("OCR output has no page".into()))
}

/// Photographed pages as a searchable PDF: each sheet is found against its background and
/// straightened (`find_sheets`), then its text is recognized. A page that cannot be read stays as a
/// picture.
pub fn scan_to_pdf(photos: &[Vec<u8>], find_sheets: bool, lang: &str) -> Result<(Document, usize)> {
    let mut doc = crate::media::photos_to_pdf(photos)?;
    let pages: Vec<u32> = (1..=photos.len() as u32).collect();
    if find_sheets {
        for p in &pages {
            // (No sheet found: the photo is the page.)
            let _ = crate::perspective::correct_page(&mut doc, *p, None, 200.0);
        }
    }
    let seen = crate::library::Progress::default();
    let read = engine_for(lang).and_then(|e| recognize_pages(&e, &crate::render::RenderSnapshot::from_document(&doc)?, &pages, lang, &seen));
    for (p, layer) in read.unwrap_or_default() {
        apply_ocr_layer(&mut doc, p, &layer)?;
    }
    Ok((doc, seen.unread.into_inner()))
}

/// The text a page has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextLayer {
    /// (Almost) none.
    None,
    /// Only invisible text over a scan: from its publisher, or recognized before.
    Hidden,
    Printed,
}

/// True when a page has (almost) no text layer, i.e. it probably needs OCR.
pub fn needs_ocr(doc: &Document, page: u32) -> bool {
    text_layer(doc, page) == TextLayer::None
}

/// What text a page has. A page that is one picture with text in its margins only (a publisher's
/// "Downloaded from …" stamp, a page number) has none.
pub fn text_layer(doc: &Document, page: u32) -> TextLayer {
    let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { return TextLayer::None };
    let shown = || glyphs.iter().filter(|g| !g.text.trim().is_empty());
    if shown().count() < 10 {
        return TextLayer::None;
    }
    let Some(b) = doc.get_pages().get(&page).map(|id| crate::stamp::page_frame(doc, *id).0) else { return TextLayer::Printed };
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    let inside = |g: &crate::text::Glyph| {
        let (x, y) = ((g.bbox[0] + g.bbox[2]) / 2.0, (g.bbox[1] + g.bbox[3]) / 2.0);
        x > b[0] + 0.08 * w && x < b[2] - 0.08 * w && y > b[1] + 0.08 * h && y < b[3] - 0.08 * h
    };
    // (Most pages end here, without their pictures being looked at.)
    if shown().filter(|g| inside(g) && !g.invisible).count() >= 10
        || !crate::text::page_images(doc, page).is_ok_and(|v| crate::text::picture_areas(&v).iter().any(|i| (i[2].min(b[2]) - i[0].max(b[0])) * (i[3].min(b[3]) - i[1].max(b[1])) > 0.5 * w * h))
    {
        return TextLayer::Printed;
    }
    if shown().filter(|g| inside(g)).count() < 10 { TextLayer::None } else { TextLayer::Hidden }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    /// What Tesseract writes: the page image plus invisible (Tr 3) text.
    fn fake_tesseract_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let img = doc.add_object(Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8 },
            vec![0],
        ));
        let c = doc.add_object(Stream::new(
            dictionary! {},
            b"q 300 0 0 400 0 0 cm /Im1 Do Q BT 3 Tr /F1 20 Tf 30 350 Td (Maskelynite) Tj ET".to_vec(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => c,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font }, "XObject" => dictionary! { "Im1" => img } },
        });
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", cat);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    /// A page photographed with the phone held upright: the camera stores it on its side with a note
    /// to turn it. It stands upright in the PDF, as big as paper, and its text can be searched.
    #[test]
    fn a_photographed_page_becomes_a_searchable_one() {
        let mut src = crate::pages::blank_document(612.0, 792.0);
        crate::stamp::add_text_at(&mut src, 1, 0.1, 0.1, "Seifertite and stishovite in shocked meteorites", &crate::stamp::TextStyle { size: 20.0, ..Default::default() }).unwrap();
        let png = crate::render::RenderSnapshot::from_document(&src).unwrap().render_page(1, 150.0 / 72.0).unwrap().to_png().unwrap();
        let mut plain = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut plain, 90).encode_image(&image::load_from_memory(&png).unwrap().to_rgb8()).unwrap();
        let mut lying = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut lying, 90).encode_image(&image::load_from_memory(&png).unwrap().rotate270().to_rgb8()).unwrap();
        // The note, right after the start of the file: "turn it by 90 degrees".
        let mut note = vec![0xFF, 0xE1, 0, 34];
        note.extend(b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0");
        lying.splice(2..2, note);
        let (doc, unread) = scan_to_pdf(&[plain, lying], true, "eng").unwrap();
        assert_eq!(unread, 0);
        for p in [1, 2] {
            let (w, h) = crate::stamp::page_display_size(&doc, p).unwrap();
            assert!((h - 842.0).abs() < 60.0 && w < h, "page {p}: {w} x {h}");
            let text = crate::text::page_text(&doc, p);
            assert!(text.contains("stishovite in shocked"), "page {p}: {text}");
        }
    }

    /// With the built-in reader, and Tesseract when installed: a page that is only a picture of text becomes searchable.
    #[test]
    fn a_scan_becomes_searchable() {
        makes_a_scan_searchable(built_in());
        if let Some(tess) = find_tesseract() {
            makes_a_scan_searchable(tess);
        }
    }

    fn makes_a_scan_searchable(tess: PathBuf) {
        let mut src = crate::pages::blank_document(612.0, 792.0);
        crate::stamp::add_text_at(&mut src, 1, 0.1, 0.1, "Seifertite and stishovite in shocked meteorites", &crate::stamp::TextStyle { size: 20.0, ..Default::default() }).unwrap();
        let png = crate::render::RenderSnapshot::from_document(&src).unwrap().render_page(1, 150.0 / 72.0).unwrap().to_png().unwrap();
        let mut scan = crate::media::images_to_pdf(&[png]).unwrap();
        assert!(needs_ocr(&scan, 1));
        // A download stamp in the margin does not make it a page with text; a line on the page does.
        let st = crate::stamp::TextStyle { size: 7.0, ..Default::default() };
        let mut stamped = scan.clone();
        crate::stamp::add_text_at(&mut stamped, 1, 0.1, 0.97, "Downloaded from https://example.org by a reader", &st).unwrap();
        assert!(needs_ocr(&stamped, 1));
        crate::stamp::add_text_at(&mut stamped, 1, 0.2, 0.5, "Ringwoodite in shock veins", &st).unwrap();
        assert!(!needs_ocr(&stamped, 1));
        // The Batch step does the same for files on disk.
        let dir = std::env::temp_dir().join(format!("glyphbind-ocr-batch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        scan.save(dir.join("scan.pdf")).unwrap();
        let r = crate::batch::run_batch(&[dir.join("scan.pdf")], &[crate::batch::Step::Ocr { lang: "eng".into() }], &dir);
        let out = lopdf::Document::load(r[0].output.as_ref().expect("batch OCR failed")).unwrap();
        assert_eq!(crate::inspect::search_text(&out, "seifertite", 5).len(), 1, "{:?}", r[0].notes);
        std::fs::remove_dir_all(&dir).ok();
        let page_png = crate::render::RenderSnapshot::from_document(&scan).unwrap().render_page(1, OCR_DPI / 72.0).unwrap().to_png().unwrap();
        let pdf = recognize_png(&tess, &page_png, "eng").unwrap();
        apply_ocr_layer(&mut scan, 1, &pdf).unwrap();
        let hits = crate::inspect::search_text(&scan, "stishovite", 5);
        assert_eq!(hits.len(), 1, "{}", crate::text::page_text(&scan, 1));
        // Recognized again, the new text takes the place of the old one; what can be seen stays.
        assert_eq!(text_layer(&scan, 1), TextLayer::Hidden);
        let st = crate::stamp::TextStyle { size: 7.0, ..Default::default() };
        let mut again = scan.clone();
        crate::stamp::add_text_at(&mut again, 1, 0.1, 0.97, "Downloaded by a reader", &st).unwrap();
        apply_ocr_layer(&mut again, 1, &pdf).unwrap();
        for word in ["stishovite", "Downloaded"] {
            assert_eq!(crate::inspect::search_text(&again, word, 5).len(), 1, "{}", crate::text::page_text(&again, 1));
        }
        // A sheet twice as tall as what is shown of it is as much a scan.
        let mut tall = again.clone();
        let id = tall.get_pages()[&1];
        let p = tall.get_dictionary_mut(id).unwrap();
        p.set("CropBox", p.get(b"MediaBox").unwrap().clone());
        p.set("MediaBox", Object::Array([-100, -3000, 3000, 3000].map(Object::Integer).to_vec()));
        assert_eq!(text_layer(&tall, 1), TextLayer::Hidden);
        // The recognised word lies where it was drawn: upper part, left half of the page.
        let g = crate::text::page_glyphs(&scan, 1).unwrap();
        let s = g.iter().find(|g| g.text == "s").unwrap();
        let (fx, fy) = crate::stamp::page_user_to_frac(&scan, 1, s.bbox[0], s.bbox[1]).unwrap();
        assert!(fy < 0.2 && fx < 0.9, "{fx} {fy}");

        // Suspects: with the bar at 101 % every word is listed, each over its OCR text.
        let snap = crate::render::RenderSnapshot::from_document(&scan).unwrap();
        let all = ocr_suspects(&scan, &snap, &tess, &[1], "eng", 101.0).unwrap();
        let word = all.iter().find(|s| s.text.eq_ignore_ascii_case("stishovite")).expect("word listed");
        let under = crate::text::text_in_rect(&g, word.rect).into_iter().map(|l| l.text).collect::<String>();
        assert!(under.to_lowercase().contains("stishovite"), "{under:?} at {:?}", word.rect);
        // Correcting it changes the text layer and keeps the scan.
        correct_ocr_word(&mut scan, 1, word.rect, "coesite").unwrap();
        assert_eq!(crate::inspect::search_text(&scan, "stishovite", 5).len(), 0);
        assert_eq!(crate::inspect::search_text(&scan, "coesite", 5).len(), 1);
        assert_eq!(crate::text::page_images(&scan, 1).unwrap().len(), 1, "the scan image stays");
        assert!(crate::inspect::search_text(&scan, "seifertite", 5).len() == 1, "neighbouring words stay");
    }

    /// Every script that the built-in reader does not know, by the Tesseract that comes with Glyphbind.
    #[test]
    fn other_scripts_are_read_by_the_bundled_tesseract() {
        let Some(tess) = bundled_tesseract() else {
            return eprintln!("no Tesseract beside the test program (packaging/tesseract/build.sh); skipped");
        };
        let samples: &[(&str, &[u8], &[&str])] = &[
            ("rus", include_bytes!("../assets/ocr/test/rus.png"), &["Образование", "рингвудит", "давление"]),
            ("ukr", include_bytes!("../assets/ocr/test/ukr.png"), &["їхні", "мінерали", "олівін"]),
            ("ell", include_bytes!("../assets/ocr/test/ell.png"), &["Ορυκτά", "μετεωρίτες"]),
            ("hin", include_bytes!("../assets/ocr/test/hin.png"), &["खनिज", "उल्कापिंड", "1911"]),
            ("ben", include_bytes!("../assets/ocr/test/ben.png"), &["খনিজ", "চাপে"]),
            ("ara", include_bytes!("../assets/ocr/test/ara.png"), &["المعادن", "الضغط"]),
            ("fas", include_bytes!("../assets/ocr/test/fas.png"), &["فشار", "الیوین"]),
            ("kor", include_bytes!("../assets/ocr/test/kor.png"), &["감람석은", "압력에서", "25"]),
        ];
        let langs = tesseract_languages(&tess);
        for (lang, png, words) in samples {
            assert!(langs.iter().any(|l| l == lang), "{lang} is missing: {langs:?}");
            let lang = format!("{lang}+eng");
            assert_eq!(engine_for(&lang).unwrap(), tess, "{lang}");
            let mut scan = crate::media::images_to_pdf(&[png.to_vec()]).unwrap();
            apply_ocr_layer(&mut scan, 1, &recognize_png(&tess, png, &lang).unwrap()).unwrap();
            for w in *words {
                assert!(!crate::inspect::search_text(&scan, w, 5).is_empty(), "{lang}: {w} not found in {}", crate::text::page_text(&scan, 1));
            }
        }
    }

    /// Pages by the larger model on computers and the tiny one on phones; labels by the tiny one.
    #[test]
    fn each_model_is_in_its_place() {
        assert!(engine_for("eng").is_ok_and(|e| is_built_in(&e)) && engine_for("deu+jpn").is_ok_and(|e| is_built_in(&e)));
        assert!(is_built_in(&label_reader()));
        let [pages, labels] = crate::reader::model_names().unwrap();
        assert!(pages.starts_with(if cfg!(any(target_os = "android", target_os = "ios")) { "PP-OCRv6 tiny" } else { "PP-OCRv6 small" }), "{pages}");
        assert!(labels.starts_with("PP-OCRv6 tiny"), "{labels}");
    }

    #[test]
    fn language_names_and_safety_checks() {
        assert_eq!(language_name("deu"), "German");
        assert_eq!(language_name("chi_sim"), "Chinese (simplified)");
        assert_eq!(language_name("xyz"), "xyz");
        assert!(remove_language("eng").is_err(), "English is always kept");
        // Codes go into a URL and a file name: nothing but letters, digits and _.
        let tess = Path::new("C:/no/tesseract.exe");
        assert!(download_language(tess, "../evil").is_err() && download_language(tess, "").is_err());
    }

    #[test]
    fn ocr_layer_is_searchable_and_positioned() {
        // Target page is the same size but rotated, to exercise the mapping.
        let mut doc = crate::pages::blank_document(400.0, 300.0);
        crate::pages::rotate_page(&mut doc, 1, 90).unwrap(); // displayed 300 x 400
        assert!(needs_ocr(&doc, 1));
        apply_ocr_layer(&mut doc, 1, &fake_tesseract_pdf()).unwrap();
        assert_eq!(crate::text::page_text(&doc, 1).trim(), "Maskelynite");
        assert_eq!(crate::inspect::search_text(&doc, "maskelynite", 5).len(), 1);
        let g = crate::text::page_glyphs(&doc, 1).unwrap();
        let first = &g[0];
        // Displayed point (30, 350) from the bottom-left maps under /Rotate 90 to user (400-350, 30).
        let (fx, fy) = crate::stamp::page_user_to_frac(&doc, 1, first.bbox[0], first.bbox[1]).unwrap();
        assert!((fx * 300.0 - 30.0).abs() < 12.0 && ((1.0 - fy) * 400.0 - 350.0).abs() < 20.0, "{fx} {fy}");
        // No image came across.
        assert!(!doc.objects.values().any(|o| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice()))));
    }
}
