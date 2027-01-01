//! Batch processing ("Action Wizard"): run the same steps over many files.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::stamp::{expand_template, stamp_pages, Anchor, TextStyle};
use crate::DocumentSession;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    RemoveHidden,
    Optimize,
    Downsample { dpi: f64, quality: u8 },
    Watermark(String),
    PageNumbers,
    FlattenComments,
    EmbedFonts,
    ConvertPdfa,
    Protect { user: String, owner: String },
    FastWebView,
    /// OCR the pages that have no text layer (Tesseract only for languages the built-in reader does not know).
    Ocr { lang: String },
    /// Protect with a saved security policy (by name).
    Policy(String),
    /// Tag the document for accessibility (structure, language) and fix tab order / title display.
    AutoTag { lang: String },
    /// Create fields on flat forms (form field recognition).
    DetectFields,
    /// Redact every match of a pattern (email, phone, card, ssn, date, url, doi).
    RedactPattern(String),
    /// Black-and-white scans with CCITT G4 compression.
    Monochrome,
}

impl Step {
    pub fn label(&self) -> String {
        match self {
            Step::RemoveHidden => "Remove scripts, actions & metadata".into(),
            Step::Optimize => "Optimize (lossless)".into(),
            Step::Downsample { dpi, quality } => format!("Downsample images to {dpi:.0} dpi (JPEG quality {quality})"),
            Step::Watermark(t) => format!("Watermark \"{t}\""),
            Step::PageNumbers => "Page numbers (footer)".into(),
            Step::FlattenComments => "Flatten comments & forms".into(),
            Step::EmbedFonts => "Embed missing fonts".into(),
            Step::ConvertPdfa => "Convert to PDF/A-2b".into(),
            Step::Protect { .. } => "Password-protect (AES-256)".into(),
            Step::FastWebView => "Fast Web View (linearize)".into(),
            Step::Ocr { lang } => format!("Recognize text in scanned pages (OCR, {lang})"),
            Step::Policy(name) => format!("Security policy \"{name}\""),
            Step::AutoTag { lang } => format!("Make accessible (tags, language {lang}, tab order)"),
            Step::DetectFields => "Detect form fields".into(),
            Step::RedactPattern(p) => format!("Redact every {p}"),
            Step::Monochrome => "Black-and-white scans (CCITT G4)".into(),
        }
    }

    /// Reads one step as written in a recipe or `--steps`: `optimize`, `watermark=DRAFT`,
    /// `downsample=150` or `downsample=150:70` (dpi:quality), `ocr` or `ocr=deu`, `protect=PASSWORD`.
    pub fn parse(s: &str) -> std::result::Result<Step, String> {
        let (name, value) = s.split_once('=').map(|(a, b)| (a.trim(), Some(b.trim()))).unwrap_or((s.trim(), None));
        Ok(match (name.to_ascii_lowercase().as_str(), value) {
            ("optimize", _) => Step::Optimize,
            ("remove-hidden", _) => Step::RemoveHidden,
            ("page-numbers", _) => Step::PageNumbers,
            ("flatten", _) => Step::FlattenComments,
            ("embed-fonts", _) => Step::EmbedFonts,
            ("pdfa", _) => Step::ConvertPdfa,
            ("fast-web-view", _) => Step::FastWebView,
            ("watermark", Some(t)) if !t.is_empty() => Step::Watermark(t.to_string()),
            ("ocr", lang) => Step::Ocr { lang: lang.filter(|l| !l.is_empty()).unwrap_or("eng").to_string() },
            ("downsample", Some(d)) => {
                let (dpi, q) = d.split_once(':').unwrap_or((d, "80"));
                let bad = || format!("downsample needs dpi or dpi:quality, e.g. downsample=150:80 (got {s})");
                let dpi: f64 = dpi.trim().parse().map_err(|_| bad())?;
                let quality: u8 = q.trim().parse().map_err(|_| bad())?;
                if dpi <= 0.0 || !(1..=100).contains(&quality) {
                    return Err(bad());
                }
                Step::Downsample { dpi, quality }
            }
            ("protect", Some(p)) if !p.is_empty() => Step::Protect { user: p.to_string(), owner: String::new() },
            ("policy", Some(p)) if !p.is_empty() => Step::Policy(p.to_string()),
            ("tag", lang) => Step::AutoTag { lang: lang.filter(|l| !l.is_empty()).unwrap_or("en").to_string() },
            ("detect-fields", _) => Step::DetectFields,
            ("monochrome", _) => Step::Monochrome,
            ("redact", Some(p)) if crate::patterns::Pattern::from_name(p).is_some() => Step::RedactPattern(p.to_lowercase()),
            _ => return Err(format!("Unknown step: {s}")),
        })
    }

    /// The step written as `parse` reads it. Passwords are not written (None for Protect).
    pub fn spec(&self) -> Option<String> {
        Some(match self {
            Step::RemoveHidden => "remove-hidden".into(),
            Step::Optimize => "optimize".into(),
            Step::Downsample { dpi, quality } => format!("downsample={dpi}:{quality}"),
            Step::Watermark(t) => format!("watermark={t}"),
            Step::PageNumbers => "page-numbers".into(),
            Step::FlattenComments => "flatten".into(),
            Step::EmbedFonts => "embed-fonts".into(),
            Step::ConvertPdfa => "pdfa".into(),
            Step::Protect { .. } => return None,
            Step::FastWebView => "fast-web-view".into(),
            Step::Ocr { lang } => format!("ocr={lang}"),
            Step::Policy(name) => format!("policy={name}"),
            Step::AutoTag { lang } => format!("tag={lang}"),
            Step::DetectFields => "detect-fields".into(),
            Step::RedactPattern(p) => format!("redact={p}"),
            Step::Monochrome => "monochrome".into(),
        })
    }
}

/// Acrobat's predefined actions (Action Wizard) as recipes: (name, description, recipe).
pub const BUILTIN_RECIPES: [(&str, &str, &str); 6] = [
    ("Make Accessible", "Recognize scanned text, detect form fields, tag the structure, set language and tab order", "ocr\ndetect-fields\ntag=en\n"),
    ("Archive Documents", "Convert to PDF/A-2b for long-term storage", "embed-fonts\npdfa\n"),
    ("Publish Sensitive Information", "Redact e-mail addresses and phone numbers, remove hidden information, reduce size", "redact=email\nredact=phone\nremove-hidden\noptimize\n"),
    ("Optimize for Web and Mobile", "Downsample images, compress, and save for Fast Web View", "downsample=150:75\noptimize\nfast-web-view\n"),
    ("Optimize Scanned Documents", "Recognize text in scanned pages, make scanned text pages black and white (CCITT G4) and compress", "ocr\nmonochrome\noptimize\n"),
    ("Prepare for Distribution", "Remove hidden information, add a watermark and page numbers", "remove-hidden\nwatermark=CONFIDENTIAL\npage-numbers\n"),
];

/// A saved recipe: one step per line, `#` starts a comment. Errors name the line.
pub fn parse_recipe(text: &str) -> std::result::Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        steps.push(Step::parse(line).map_err(|e| format!("line {}: {e}", n + 1))?);
    }
    if steps.is_empty() {
        return Err("The recipe has no steps".into());
    }
    Ok(steps)
}

/// Writes steps as a recipe file. A password step is left as a comment, never saved.
pub fn write_recipe(steps: &[Step]) -> String {
    let mut out = String::from("# Glyphbind batch recipe: one step per line, run top to bottom.\n");
    for s in steps {
        match s.spec() {
            Some(line) => out.push_str(&format!("{line}\n")),
            None => out.push_str("# protect=PASSWORD   (passwords are not saved; add it here)\n"),
        }
    }
    out
}

fn apply(session: &mut DocumentSession, step: &Step) -> Result<String> {
    let d = &mut session.document;
    Ok(match step {
        Step::RemoveHidden => {
            let r = crate::security::sanitize_document(d, true);
            format!("{} script(s) removed", r.removed_javascript_entries)
        }
        Step::Optimize => {
            let r = crate::security::optimize_document(d);
            format!("{} → {} bytes", r.bytes_before, r.bytes_after)
        }
        Step::Downsample { dpi, quality } => {
            let r = crate::media::downsample_images(d, *dpi, *quality)?;
            format!("{} image(s) resampled", r.images)
        }
        Step::Watermark(text) => {
            let style = TextStyle { size: 60.0, color: [0.8, 0.1, 0.1], opacity: 0.25, angle_deg: 45.0, margin: 36.0 };
            let n = stamp_pages(d, &[], Anchor::Center, &style, |_, _| text.clone())?;
            format!("{n} page(s) watermarked")
        }
        Step::PageNumbers => {
            let style = TextStyle { size: 9.0, margin: 28.0, ..Default::default() };
            let n = stamp_pages(d, &[], Anchor::BottomCenter, &style, |p, t| expand_template("Page {page} of {total}", p, t))?;
            format!("{n} page(s) numbered")
        }
        Step::FlattenComments => format!("{} item(s) flattened", crate::annotations::flatten(d, true)?),
        Step::EmbedFonts => {
            let r = crate::fonts::embed_missing_fonts(d);
            if r.skipped.is_empty() { format!("{} font(s) embedded", r.embedded.len()) } else { format!("{} font(s) embedded; not embedded: {}", r.embedded.len(), r.skipped.join(", ")) }
        }
        Step::ConvertPdfa => {
            let r = crate::standards::convert_to_pdfa2b(d)?;
            if r.problems.is_empty() { "PDF/A-2b".into() } else { format!("PDF/A with issues: {}", r.problems.join("; ")) }
        }
        Step::Ocr { lang } => {
            let tess = crate::ocr::engine_for(lang)?;
            let pages: Vec<u32> = (1..=d.get_pages().len() as u32).filter(|p| crate::ocr::needs_ocr(d, *p)).collect();
            let seen = crate::library::Progress::default();
            if !pages.is_empty() {
                let snap = crate::render::RenderSnapshot::from_document(d)?;
                for (p, pdf) in crate::ocr::recognize_pages(&tess, &snap, &pages, lang, &seen)? {
                    crate::ocr::apply_ocr_layer(d, p, &pdf)?;
                }
            }
            match seen.unread.into_inner() {
                0 => format!("{} page(s) recognized", pages.len()),
                n => format!("{} page(s) recognized, but {n} could hardly be read: choose their language", pages.len()),
            }
        }
        Step::AutoTag { lang } => {
            // An already tagged file keeps its tags; the fixes still apply.
            let tagged = d.catalog().is_ok_and(|c| c.has(b"StructTreeRoot"));
            let note = if tagged { "already tagged".to_string() } else {
                let r = crate::accessibility::auto_tag(d, lang)?;
                format!("tagged {} heading(s), {} paragraph(s)", r.headings, r.paragraphs)
            };
            crate::acccheck::fix(d, crate::acccheck::Fix::TabOrder, lang)?;
            crate::acccheck::fix(d, crate::acccheck::Fix::ShowTitle, lang)?;
            note
        }
        Step::Monochrome => {
            let r = crate::media::monochrome_images(d, true)?;
            format!("{} scan(s) to black and white: {} → {} bytes", r.images, r.bytes_before, r.bytes_after)
        }
        Step::DetectFields => {
            let pages: Vec<u32> = (1..=d.get_pages().len() as u32).collect();
            format!("{} field(s) created", crate::fieldrec::recognize_fields(d, &pages)?.len())
        }
        Step::RedactPattern(p) => {
            let pat = crate::patterns::Pattern::from_name(p).ok_or_else(|| crate::error::GlyphbindError::InvalidArgument(format!("Unknown pattern {p}")))?;
            let hits = crate::patterns::find_pattern(d, pat);
            let mut by_page: std::collections::BTreeMap<u32, Vec<[f64; 4]>> = std::collections::BTreeMap::new();
            for h in &hits {
                by_page.entry(h.page).or_default().extend(h.rects.iter().copied());
            }
            for (page, rects) in by_page {
                crate::text::redact(d, page, &rects, Some([0.0, 0.0, 0.0]))?;
            }
            crate::hidden::forget(d, &hits.iter().map(|h| h.text.clone()).collect::<Vec<_>>());
            format!("{} {p}(s) redacted", hits.len())
        }
        Step::Policy(name) => {
            session.protection = Some(crate::policy::find_policy(name)?.protection(None)?);
            format!("protected with policy \"{name}\"")
        }
        Step::FastWebView => {
            session.fast_web_view = true;
            "will be linearized".into()
        }
        Step::Protect { user, owner } => {
            session.protection = Some(crate::security::Protection { user_password: user.clone(), owner_password: owner.clone(), ..Default::default() });
            "protected".into()
        }
    })
}

/// Result for one input file.
#[derive(Debug, Clone)]
pub struct BatchItem {
    pub input: PathBuf,
    pub output: Option<PathBuf>,
    pub notes: Vec<String>,
    pub error: Option<String>,
}

/// Runs `steps` on each input and writes `<name>_processed.pdf` into `out_dir`.
/// Inputs are never overwritten; a failing file does not stop the others.
pub fn run_batch(inputs: &[PathBuf], steps: &[Step], out_dir: &Path) -> Vec<BatchItem> {
    run_batch_until(inputs, steps, out_dir, &std::sync::atomic::AtomicBool::new(false))
}

/// `run_batch` that stops before the next file once `cancel` is set; the files not
/// started are reported as cancelled (finished files are kept).
pub fn run_batch_until(inputs: &[PathBuf], steps: &[Step], out_dir: &Path, cancel: &std::sync::atomic::AtomicBool) -> Vec<BatchItem> {
    inputs
        .iter()
        .map(|input| {
            let mut item = BatchItem { input: input.clone(), output: None, notes: vec![], error: None };
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                item.error = Some("Cancelled".into());
                return item;
            }
            let result = (|| -> Result<PathBuf> {
                let mut s = DocumentSession::open(input)?;
                if s.repaired {
                    item.notes.push(format!("The file {}", crate::edittools::repair_note(&s.document)));
                }
                for step in steps {
                    let note = apply(&mut s, step)?;
                    item.notes.push(format!("{}: {note}", step.label()));
                }
                let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "output".into());
                let out = out_dir.join(format!("{stem}_processed.pdf"));
                s.save_as(&out)?;
                Ok(out)
            })();
            match result {
                Ok(out) => item.output = Some(out),
                Err(e) => item.error = Some(e.to_string()),
            }
            item
        })
        .collect()
}

/// A watched folder (Stirling's pipelines and folder scanning): what has been seen, so each
/// PDF is processed once, after it has stopped changing.
#[derive(Debug, Default)]
pub struct Watch {
    /// Path → (size, modified) at the last scan, and whether it has been processed.
    seen: std::collections::HashMap<PathBuf, (u64, std::time::SystemTime, bool)>,
}

impl Watch {
    /// One scan of `folder`: PDFs whose size and time are the same as at the previous scan
    /// (so they are fully written) and not processed yet are run through `steps` into
    /// `out_dir`. Call it every few seconds.
    pub fn scan(&mut self, folder: &Path, steps: &[Step], out_dir: &Path) -> Vec<BatchItem> {
        let mut ready = Vec::new();
        let Ok(dir) = std::fs::read_dir(folder) else { return vec![] };
        for e in dir.flatten() {
            let path = e.path();
            if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let now = (meta.len(), meta.modified().unwrap_or(std::time::UNIX_EPOCH));
            match self.seen.get(&path) {
                Some((size, time, done)) if (*size, *time) == now => {
                    if !done {
                        ready.push(path.clone());
                    }
                }
                _ => {
                    self.seen.insert(path, (now.0, now.1, false));
                }
            }
        }
        ready.sort();
        let items = if ready.is_empty() || std::fs::create_dir_all(out_dir).is_err() { vec![] } else { run_batch(&ready, steps, out_dir) };
        for p in &ready {
            if let Some(e) = self.seen.get_mut(p) {
                e.2 = true;
            }
        }
        items
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    #[test]
    fn watched_folder_processes_each_file_once_when_complete() {
        let base = std::env::temp_dir().join(format!("gb-watch-{}", std::process::id()));
        let (inbox, out) = (base.join("in"), base.join("out"));
        std::fs::create_dir_all(&inbox).unwrap();
        crate::pages::blank_document(100.0, 100.0).save(inbox.join("a.pdf")).unwrap();
        let steps = parse_recipe("optimize").unwrap();
        let mut w = Watch::default();
        assert!(w.scan(&inbox, &steps, &out).is_empty(), "first sight: wait until it stops changing");
        let done = w.scan(&inbox, &steps, &out);
        assert_eq!(done.len(), 1);
        assert!(done[0].output.as_ref().is_some_and(|o| o.is_file()));
        assert!(w.scan(&inbox, &steps, &out).is_empty(), "not again");
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod builtin_tests {
    use super::*;

    #[test]
    fn builtin_actions_parse_and_run() {
        for (name, _, recipe) in BUILTIN_RECIPES {
            assert!(parse_recipe(recipe).is_ok(), "{name}");
        }
        // Publish Sensitive Information on a page with an e-mail address.
        let dir = std::env::temp_dir().join(format!("glyphbind-actions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &["Contact kishan@example.org today".to_string()], &crate::stamp::TextStyle::default(), 14.0).unwrap();
        let input = dir.join("in.pdf");
        doc.save(&input).unwrap();
        let steps = parse_recipe(BUILTIN_RECIPES[2].2).unwrap();
        let r = run_batch(&[input], &steps, &dir);
        assert!(r[0].error.is_none(), "{:?}", r[0]);
        let out = lopdf::Document::load(r[0].output.as_ref().unwrap()).unwrap();
        let text = crate::text::page_text(&out, 1);
        assert!(!text.contains("kishan@example.org") && text.contains("Contact"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_processes_every_file_and_keeps_going() {
        let dir = std::env::temp_dir().join(format!("glyphbind-batch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("a.pdf");
        crate::pages::blank_document(200.0, 200.0).save(&good).unwrap();
        let broken = dir.join("broken.pdf");
        std::fs::write(&broken, b"not a pdf").unwrap();
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let steps = [Step::Watermark("DRAFT".into()), Step::PageNumbers, Step::Optimize];
        // A copy without its end is processed, and said to have been damaged.
        let cut = dir.join("cut.pdf");
        let b = std::fs::read(&good).unwrap();
        std::fs::write(&cut, &b[..b.windows(9).rposition(|w| w == b"startxref").unwrap()]).unwrap();
        let r = run_batch(&[cut, good.clone()], &steps, &out);
        assert!(r[0].output.is_some() && r[0].notes[0].contains("was damaged and has been repaired: 1 page."), "{:?}", r[0]);
        assert!(!r[1].notes[0].contains("damaged"), "{:?}", r[1]);
        let r = run_batch(&[broken.clone(), good.clone()], &steps, &out);
        assert!(r[0].error.is_some());
        let produced = r[1].output.clone().expect("second file failed");
        let text = crate::text::page_text(&lopdf::Document::load(&produced).unwrap(), 1);
        assert!(text.contains("DRAFT") && text.contains("Page 1 of 1"), "{text}");
        assert_eq!(r[1].notes.len(), 3);
        let stop = std::sync::atomic::AtomicBool::new(true);
        let r = run_batch_until(&[good.clone()], &steps, &out, &stop);
        assert_eq!(r[0].error.as_deref(), Some("Cancelled"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recipes_round_trip_and_report_bad_lines() {
        let text = "# clean up\n\nremove-hidden\nwatermark = DRAFT copy\ndownsample=150:70\nocr\nprotect=secret\n";
        let steps = parse_recipe(text).unwrap();
        assert_eq!(steps[1], Step::Watermark("DRAFT copy".into()));
        assert_eq!(steps[2], Step::Downsample { dpi: 150.0, quality: 70 });
        assert_eq!(steps[3], Step::Ocr { lang: "eng".into() });
        let written = write_recipe(&steps);
        assert!(!written.contains("secret"), "{written}");
        assert_eq!(parse_recipe(&written).unwrap(), steps[..4]);
        assert_eq!(parse_recipe("optimize\nfrobnicate").unwrap_err(), "line 2: Unknown step: frobnicate");
        assert!(parse_recipe("downsample=150:0").is_err());
        assert!(parse_recipe("# nothing\n").is_err());
    }
}
