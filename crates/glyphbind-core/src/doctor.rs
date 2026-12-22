//! Diagnostics ("doctor"): what Glyphbind found on this computer for the features that use
//! other programs (OCR, spelling, Office and web conversion, fonts), plus quick self-tests
//! of the renderer and the JavaScript engine.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

/// One line of the report.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    /// What it is needed for.
    pub used_for: String,
}

fn check(name: &str, ok: bool, detail: impl Into<String>, used_for: &str) -> Check {
    Check { name: name.into(), ok, detail: detail.into(), used_for: used_for.into() }
}

/// Font files in the Windows and per-user font folders.
fn font_count() -> usize {
    let mut dirs = vec![std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts")];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        dirs.push(std::path::PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
    }
    dirs.iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| ["ttf", "otf", "ttc"].contains(&x.to_string_lossy().to_lowercase().as_str())))
        .count()
}

/// Whether a COM program (e.g. "Word.Application") is registered.
pub(crate) fn com_registered(prog_id: &str) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("reg").args(["query", &format!(r"HKCR\{prog_id}\CLSID")]).creation_flags(0x0800_0000).output().is_ok_and(|o| o.status.success())
    }
    #[cfg(not(windows))]
    {
        let _ = prog_id;
        false
    }
}

/// Runs every check. Takes a second or two (it asks Tesseract for its languages).
pub fn run() -> Vec<Check> {
    let mut out = vec![check("Glyphbind", true, format!("version {}", env!("CARGO_PKG_VERSION")), "")];
    out.push(check("Text recognition (OCR)", true, "built in", "searchable scans, scale bars"));
    match crate::ocr::find_tesseract() {
        Some(t) => {
            let langs = crate::ocr::tesseract_languages(&t);
            out.push(check("Tesseract OCR", true, t.display().to_string(), "OCR in more scripts (optional)"));
            out.push(check("OCR languages", !langs.is_empty(), if langs.is_empty() { "none installed".to_string() } else { langs.join(", ") }, "OCR in those languages"));
        }
        None => out.push(check("Tesseract OCR", false, "not installed (winget install UB-Mannheim.TesseractOCR)", "OCR in more scripts, such as Russian or Hindi (optional)")),
    }
    let dicts = crate::spell::languages();
    out.push(check("Spelling dictionaries", !dicts.is_empty(), if dicts.is_empty() { "none found".to_string() } else { dicts.join(", ") }, "Check spelling"));
    match crate::create::find_browser() {
        Some(b) => out.push(check("Edge / Chrome", true, b.display().to_string(), "PDF from a web page or HTML file")),
        None => out.push(check("Edge / Chrome", false, "not found", "PDF from a web page or HTML file")),
    }
    let office: Vec<&str> = [("Word.Application", "Word"), ("Excel.Application", "Excel"), ("PowerPoint.Application", "PowerPoint")].into_iter().filter(|(id, _)| com_registered(id)).map(|(_, n)| n).collect();
    out.push(check("Microsoft Office", !office.is_empty(), if office.is_empty() { "not installed".to_string() } else { office.join(", ") }, "PDF from Office files"));
    if let Some(p) = crate::create::find_libreoffice() {
        out.push(check("LibreOffice", true, p.display().to_string(), "PDF from Office files"));
    }
    let fonts = font_count();
    out.push(check("Installed fonts", fonts > 0, format!("{fonts} font files"), "embedding missing fonts, editing text"));
    out.push(check("Offline mode", true, if crate::net::is_offline() { "on: no internet connections" } else { "off" }, "Crossref, timestamps, revocation checks, web pages"));
    // Self-tests.
    let doc = crate::pages::blank_document(200.0, 200.0);
    let render = crate::render::RenderSnapshot::from_document(&doc).and_then(|s| s.render_page(1, 1.0));
    out.push(match render {
        Ok(p) if p.rgba.iter().all(|v| *v == 255) => check("Page renderer", true, "a blank test page renders white", "showing, printing and exporting pages"),
        Ok(_) => check("Page renderer", false, "a blank test page did not render white", "showing, printing and exporting pages"),
        Err(e) => check("Page renderer", false, e.to_string(), "showing, printing and exporting pages"),
    });
    let mut d = doc.clone();
    out.push(match crate::js::console(&mut d, "util.printf('%.2f', 6 * 7)") {
        Ok(r) if r.result.contains("42.00") => check("JavaScript engine", true, "a test script ran", "form calculations and scripts"),
        Ok(r) => check("JavaScript engine", false, format!("unexpected result {}", r.result), "form calculations and scripts"),
        Err(e) => check("JavaScript engine", false, e.to_string(), "form calculations and scripts"),
    });
    out
}

/// The report as plain text, one check per line.
pub fn report(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| format!("{} {:<22} {}{}", if c.ok { "✔" } else { "✖" }, c.name, c.detail, if c.used_for.is_empty() { String::new() } else { format!("   ({})", c.used_for) }))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_tests_pass() {
        let c = super::run();
        for name in ["Page renderer", "JavaScript engine", "Glyphbind"] {
            let x = c.iter().find(|x| x.name == name).unwrap();
            assert!(x.ok, "{x:?}");
        }
        assert!(super::report(&c).contains("Page renderer"));
    }
}
