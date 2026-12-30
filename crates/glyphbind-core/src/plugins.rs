//! Plugins without recompiling: a folder (`%APPDATA%\Glyphbind\plugins`) holding
//! - redaction pattern packs, `*.patterns`: one `Label = regular expression` per line;
//! - exporters and transforms, also `*.js`: `exportDoc(doc)` returning `{ext, text}` (a file
//!   in your own format) and `metadata(doc)` returning `{title, author, subject, keywords}`;
//! - check rules, `*.js`: a `check(doc)` function returning a list of problems, run in the
//!   built-in JavaScript engine with no file, network or system access. `doc` has `pages`,
//!   `text` (one string per page), `title`, `author`, `subject`, `keywords`, `fonts`,
//!   `fields` (names) and `comments` (count).
//!
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use boa_engine::{Context, Source};
use lopdf::Document;

use crate::error::{GlyphbindError, Result};

/// The plugin folder.
pub fn plugins_dir() -> PathBuf {
    crate::data_dir().join("plugins")
}

/// A named regular expression from a pattern pack.
#[derive(Debug, Clone)]
pub struct PluginPattern {
    pub pack: String,
    pub label: String,
    pub regex: String,
}

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))).collect()).unwrap_or_default();
    v.sort();
    v
}

/// Every pattern in the folder's packs; lines that are not `Label = regex`, or whose regex
/// does not compile, are reported in the second list.
pub fn patterns(dir: &Path) -> (Vec<PluginPattern>, Vec<String>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for f in files(dir, "patterns") {
        let pack = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        for (i, line) in std::fs::read_to_string(&f).unwrap_or_default().lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match line.split_once('=') {
                Some((label, re)) if regex::Regex::new(re.trim()).is_ok() => ok.push(PluginPattern { pack: pack.clone(), label: label.trim().to_string(), regex: re.trim().to_string() }),
                _ => bad.push(format!("{}:{}: not \"Label = regex\" or the regex is invalid", f.display(), i + 1)),
            }
        }
    }
    (ok, bad)
}

fn doc_json(doc: &Document) -> String {
    let n = doc.get_pages().len() as u32;
    let meta = crate::inspect::extract_metadata(doc);
    let text: Vec<String> = crate::text::by_page(1..=n, |p| crate::text::page_text(doc, p));
    let fields: Vec<String> = crate::forms::list_fields(doc).into_iter().map(|f| f.name).collect();
    let fonts = crate::standards::unembedded_fonts(doc);
    serde_json::json!({
        "pages": n,
        "text": text,
        "title": meta.title,
        "author": meta.author,
        "subject": meta.subject,
        "keywords": meta.keywords,
        "unembeddedFonts": fonts,
        "fields": fields,
        "comments": crate::annotations::list_annotations(doc).len(),
    })
    .to_string()
}

/// Runs one check script on `doc`: the problems it reports.
pub fn run_check(source: &str, doc: &Document) -> Result<Vec<String>> {
    let mut ctx = Context::default();
    ctx.runtime_limits_mut().set_loop_iteration_limit(5_000_000);
    let program = format!("var doc = {};\n{source}\n;JSON.stringify((typeof check === 'function') ? check(doc) : [])", doc_json(doc));
    let v = ctx.eval(Source::from_bytes(&program)).map_err(|e| GlyphbindError::InvalidArgument(format!("Script error: {e}")))?;
    let s = v.as_string().map(|s| s.to_std_string_escaped()).unwrap_or_else(|| "[]".into());
    let list: Vec<serde_json::Value> = serde_json::from_str(&s).unwrap_or_default();
    Ok(list.into_iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect())
}

fn eval_json(source: &str, doc: &Document, call: &str) -> Result<serde_json::Value> {
    let mut ctx = Context::default();
    ctx.runtime_limits_mut().set_loop_iteration_limit(5_000_000);
    let program = format!("var doc = {};\n{source}\n;JSON.stringify({call})", doc_json(doc));
    let v = ctx.eval(Source::from_bytes(&program)).map_err(|e| GlyphbindError::InvalidArgument(format!("Script error: {e}")))?;
    let s = v.as_string().map(|s| s.to_std_string_escaped()).unwrap_or_else(|| "null".into());
    serde_json::from_str(&s).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))
}

/// Scripts in the folder that define `name` (e.g. "exportDoc"): (file name, source).
pub fn scripts_with(dir: &Path, name: &str) -> Vec<(String, String)> {
    let re = regex::Regex::new(&format!(r"function\s+{name}\s*\(")).unwrap();
    files(dir, "js")
        .into_iter()
        .filter_map(|f| {
            let src = std::fs::read_to_string(&f).ok()?;
            re.is_match(&src).then(|| (f.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), src))
        })
        .collect()
}

/// Runs an exporter: (file extension, contents).
pub fn run_export(source: &str, doc: &Document) -> Result<(String, String)> {
    let v = eval_json(source, doc, "exportDoc(doc)")?;
    let ext = v.get("ext").and_then(|e| e.as_str()).unwrap_or("txt").trim_start_matches('.').to_string();
    let text = v.get("text").and_then(|t| t.as_str()).ok_or_else(|| GlyphbindError::InvalidArgument("exportDoc must return {ext, text}".into()))?.to_string();
    if ext.is_empty() || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(GlyphbindError::InvalidArgument("exportDoc returned a bad file extension".into()));
    }
    Ok((ext, text))
}

/// Runs a metadata transform and applies what it returns; returns the fields it set.
pub fn run_metadata(source: &str, doc: &mut Document) -> Result<Vec<String>> {
    let v = eval_json(source, doc, "metadata(doc)")?;
    let mut meta = crate::inspect::extract_metadata(doc);
    let mut set = Vec::new();
    for (k, slot) in [("title", &mut meta.title), ("author", &mut meta.author), ("subject", &mut meta.subject), ("keywords", &mut meta.keywords)] {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            *slot = s.to_string();
            set.push(k.to_string());
        }
    }
    crate::inspect::update_metadata(doc, &meta);
    Ok(set)
}

/// Runs every `*.js` check in the folder: (script name, problems or the error it raised).
pub fn run_checks(dir: &Path, doc: &Document) -> Vec<(String, std::result::Result<Vec<String>, String>)> {
    files(dir, "js")
        .into_iter()
        .map(|f| {
            let name = f.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let r = std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|src| run_check(&src, doc).map_err(|e| e.to_string()));
            (name, r)
        })
        .collect()
}

/// Puts two examples in an empty plugin folder, so there is something to copy from.
pub fn write_examples(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let p = dir.join("example.patterns");
    if !p.exists() {
        std::fs::write(&p, "# Redaction patterns: Label = regular expression (one per line)\nSample ID = \\b[A-Z]{2,3}-\\d{4,6}\\b\nIndian PAN = \\b[A-Z]{5}\\d{4}[A-Z]\\b\n")?;
    }
    let j = dir.join("example-check.js");
    if !j.exists() {
        std::fs::write(&j, "// A check rule: return a list of problems found in `doc`.\nfunction check(doc) {\n  var problems = [];\n  if (!doc.title) problems.push('No title in the document properties');\n  for (var i = 0; i < doc.pages; i++) {\n    if (/\\bTODO\\b|\\?\\?/.test(doc.text[i])) problems.push('Page ' + (i + 1) + ': unresolved TODO or ?? left in the text');\n  }\n  return problems;\n}\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_packs_and_check_scripts() {
        let dir = std::env::temp_dir().join(format!("gb-plugins-{}", std::process::id()));
        write_examples(&dir).unwrap();
        std::fs::write(dir.join("broken.patterns"), "no equals sign here\nBad = ([\n").unwrap();
        let (ok, bad) = patterns(&dir);
        assert!(ok.iter().any(|p| p.label == "Sample ID" && p.pack == "example"));
        assert_eq!(bad.len(), 2);
        let mut doc = crate::pages::blank_document(200.0, 200.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.5, "Pressure was ?? GPa", &Default::default()).unwrap();
        let r = run_checks(&dir, &doc);
        let probs = r.iter().find(|(n, _)| n == "example-check.js").unwrap().1.clone().unwrap();
        assert!(probs.iter().any(|p| p.contains("No title")) && probs.iter().any(|p| p.contains("Page 1")), "{probs:?}");
        assert!(run_check("while(true){}", &doc).is_err(), "runaway loops stop");
        // An exporter and a metadata transform.
        std::fs::write(dir.join("csv-export.js"), "function exportDoc(doc) { return {ext: 'csv', text: 'page,chars\\n' + doc.text.map(function(t, i){ return (i+1) + ',' + t.length; }).join('\\n')}; }").unwrap();
        std::fs::write(dir.join("meta.js"), "function metadata(doc) { return {title: doc.text[0].split(' ')[0] + ' report', keywords: 'shock; meteorite'}; }").unwrap();
        let ex = scripts_with(&dir, "exportDoc");
        assert_eq!(ex.len(), 1);
        let (ext, text) = run_export(&ex[0].1, &doc).unwrap();
        assert_eq!(ext, "csv");
        assert!(text.starts_with("page,chars\n1,"), "{text}");
        let mut d2 = doc.clone();
        let m = scripts_with(&dir, "metadata");
        assert_eq!(run_metadata(&m[0].1, &mut d2).unwrap(), ["title", "keywords"]);
        assert_eq!(crate::inspect::extract_metadata(&d2).title, "Pressure report");
        assert!(run_export("function exportDoc(d){ return {ext: '../x', text: ''}; }", &doc).is_err(), "no paths as extensions");
        assert!(run_check("function check(d){ return [typeof require, typeof fetch]; }", &doc).unwrap() == ["undefined", "undefined"], "no file or network access");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
