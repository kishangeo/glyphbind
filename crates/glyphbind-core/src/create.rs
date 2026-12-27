//! Creating PDFs from Office documents and web pages, through the applications
//! installed on this computer (Microsoft Office via COM, Edge/Chrome headless),
//! like Acrobat's PDFMaker. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::{GlyphbindError, Result};

fn bad(msg: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

/// File types Office can convert, and which application handles them.
pub fn office_app(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    match ext.as_str() {
        "doc" | "docx" | "rtf" | "odt" | "txt" => Some("Word"),
        "xls" | "xlsx" | "csv" | "ods" => Some("Excel"),
        "ppt" | "pptx" | "odp" => Some("PowerPoint"),
        _ => None,
    }
}

/// Runs a command, giving up after `limit`.
fn run(mut cmd: Command, limit: Duration) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| bad(format!("Could not start the converter: {e}")))?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut e, &mut err);
            }
            let first = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("the converter failed").to_string();
            return Err(bad(first));
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            return Err(bad("The conversion took too long and was stopped"));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// An absolute path without Windows' `\\?\` prefix, which Office and browsers reject.
fn absolute(p: &Path) -> Result<PathBuf> {
    let full = std::fs::canonicalize(p)?;
    let s = full.to_string_lossy();
    Ok(PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()))
}

/// A program in one of these places, or on PATH under one of these names.
fn find_program(places: &[&str], names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    places.iter().map(PathBuf::from).chain(std::env::split_paths(&path).flat_map(|d| names.iter().map(move |n| d.join(n)))).find(|p| p.is_file())
}

/// LibreOffice, if installed.
pub fn find_libreoffice() -> Option<PathBuf> {
    find_program(
        &["C:\\Program Files\\LibreOffice\\program\\soffice.exe", "C:\\Program Files (x86)\\LibreOffice\\program\\soffice.exe", "/Applications/LibreOffice.app/Contents/MacOS/soffice"],
        &["soffice", "libreoffice"],
    )
}

/// LibreOffice writes the PDF under the document's own name into a folder: a folder of our own,
/// from which it is moved to `output`.
fn libreoffice_to_pdf(soffice: &Path, input: &Path, output: &Path) -> Result<()> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("glyphbind-office-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&dir)?;
    let mut cmd = Command::new(soffice);
    // A profile of its own: with a LibreOffice window open, a second one with the same profile does nothing.
    let profile = dir.join("profile").to_string_lossy().replace('\\', "/").replace(' ', "%20");
    cmd.arg(format!("-env:UserInstallation=file:///{}", profile.trim_start_matches('/')));
    cmd.args(["--headless", "--convert-to", "pdf", "--outdir"]).arg(&dir).arg(input);
    let done = run(cmd, Duration::from_secs(180));
    let made = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "pdf"));
    let result = match (done, made) {
        (_, Some(pdf)) => std::fs::copy(pdf, output).map(|_| ()).map_err(Into::into),
        (Err(e), None) => Err(e),
        (Ok(_), None) => Err(bad("LibreOffice did not produce a PDF")),
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Converts a Word, Excel or PowerPoint file to PDF with Microsoft Office, or with LibreOffice
/// where Office is not installed. Links stay links, headings become bookmarks, and web and mail
/// addresses typed as plain text become links too, as Acrobat does.
pub fn office_to_pdf(input: &Path, output: &Path) -> Result<()> {
    export_office(input, output)?;
    let mut doc = lopdf::Document::load(output)?;
    if crate::patterns::link_addresses(&mut doc)? > 0 {
        doc.save(output)?;
    }
    Ok(())
}

fn export_office(input: &Path, output: &Path) -> Result<()> {
    if office_app(input).is_some_and(|app| !crate::doctor::com_registered(&format!("{app}.Application"))) {
        let soffice = find_libreoffice().ok_or_else(|| bad(if cfg!(windows) { "Converting Office files needs Microsoft Office or LibreOffice" } else { "Converting Office files needs LibreOffice (libreoffice.org)" }))?;
        return libreoffice_to_pdf(&soffice, &absolute(input)?, output);
    }
    let app = office_app(input).ok_or_else(|| bad("Not an Office document"))?;
    let input = absolute(input)?;
    let out_dir = output.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let output = absolute(&out_dir)?.join(output.file_name().ok_or_else(|| bad("No output name"))?);
    // Paths travel in environment variables, so no quoting issues. PowerPoint has one instance
    // for everyone: it is left running when the user has presentations open.
    let script = match app {
        "Word" => "$ErrorActionPreference='Stop'; $a = New-Object -ComObject Word.Application; $a.Visible = $false; $a.DisplayAlerts = 0; try { $d = $a.Documents.Open($env:GB_IN, $false, $true); $d.ExportAsFixedFormat($env:GB_OUT, 17, $false, 0, 0, 1, 1, 0, $true, $true, 1, $true, $true, $false); $d.Close(0) } finally { $a.Quit() }",
        "Excel" => "$ErrorActionPreference='Stop'; $a = New-Object -ComObject Excel.Application; $a.Visible = $false; $a.DisplayAlerts = $false; try { $b = $a.Workbooks.Open($env:GB_IN, 0, $true); $b.ExportAsFixedFormat(0, $env:GB_OUT); $b.Close($false) } finally { $a.Quit() }",
        _ => "$ErrorActionPreference='Stop'; $a = New-Object -ComObject PowerPoint.Application; try { $p = $a.Presentations.Open($env:GB_IN, -1, 0, 0); $p.SaveAs($env:GB_OUT, 32); $p.Close() } finally { if ($a.Presentations.Count -eq 0) { $a.Quit() } }",
    };
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]).env("GB_IN", &input).env("GB_OUT", &output);
    let _ = std::fs::remove_file(&output);
    run(cmd, Duration::from_secs(180))?;
    if !output.is_file() {
        return Err(bad(format!("{app} did not produce a PDF")));
    }
    Ok(())
}

/// Microsoft Edge or Google Chrome, if installed.
pub fn find_browser() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for base in ["C:\\Program Files (x86)", "C:\\Program Files"] {
        candidates.push(Path::new(base).join("Microsoft\\Edge\\Application\\msedge.exe"));
        candidates.push(Path::new(base).join("Google\\Chrome\\Application\\chrome.exe"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(Path::new(&local).join("Google\\Chrome\\Application\\chrome.exe"));
    }
    for app in ["Google Chrome", "Microsoft Edge", "Chromium", "Brave Browser"] {
        candidates.push(Path::new("/Applications").join(format!("{app}.app/Contents/MacOS/{app}")));
    }
    for name in ["microsoft-edge", "microsoft-edge-stable", "google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "brave-browser"] {
        if let Some(p) = std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())) {
            candidates.push(p);
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Prints a web page (http/https URL) or a local HTML file to PDF with a
/// headless Edge/Chrome.
pub fn web_to_pdf(url_or_file: &str, output: &Path) -> Result<()> {
    let browser = find_browser().ok_or_else(|| bad("Microsoft Edge or Google Chrome is needed to convert web pages"))?;
    let target = url_or_file.trim();
    let remote = target.starts_with("http://") || target.starts_with("https://");
    if remote {
        crate::net::allowed("converting a web page")?;
    }
    let url = if remote || target.starts_with("file:") {
        target.to_string()
    } else {
        let p = absolute(Path::new(target)).map_err(|_| bad("Enter a web address (https://…) or an existing HTML file"))?;
        format!("file:///{}", p.to_string_lossy().replace('\\', "/"))
    };
    let out_dir = output.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let output = absolute(&out_dir)?.join(output.file_name().ok_or_else(|| bad("No output name"))?);
    let _ = std::fs::remove_file(&output);
    // A private, throw-away profile so the user's browser session is not touched.
    let profile = std::env::temp_dir().join(format!("glyphbind-web-{}", std::process::id()));
    let mut cmd = Command::new(browser);
    if crate::net::is_offline() {
        // A local HTML file may still link to images or styles online: resolve no host names.
        cmd.arg("--host-resolver-rules=MAP * ~NOTFOUND");
    }
    cmd.arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-pdf-header-footer")
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("--print-to-pdf={}", output.display()))
        .arg(&url);
    let result = run(cmd, Duration::from_secs(120));
    let _ = std::fs::remove_dir_all(&profile);
    result?;
    if !output.is_file() {
        return Err(bad("The browser did not produce a PDF"));
    }
    Ok(())
}

/// Links of an HTML page resolved against its address: (absolute URL, title of the page).
pub fn page_links(base: &str, html: &str) -> (Vec<String>, String) {
    let title = regex::Regex::new(r"(?is)<title[^>]*>(.*?)</title>").ok().and_then(|re| re.captures(html)).map(|c| html_text(&c[1].split_whitespace().collect::<Vec<_>>().join(" "))).unwrap_or_default();
    let Ok(re) = regex::Regex::new(r##"(?i)<a\s[^>]*?href\s*=\s*(?:"([^"#]*)|'([^'#]*)|([^\s>"'#]+))"##) else { return (vec![], title) };
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let host_end = rest.find('/').unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..host_end]);
    let dir = match rest[host_end..].rfind('/') {
        Some(i) => format!("{origin}{}", &rest[host_end..host_end + i + 1]),
        None => format!("{origin}/"),
    };
    let mut out: Vec<String> = Vec::new();
    for c in re.captures_iter(html) {
        let Some(h) = c.get(1).or(c.get(2)).or(c.get(3)).map(|m| m.as_str().trim().replace("&amp;", "&")).filter(|h| !h.is_empty()) else { continue };
        let url = if h.starts_with("http://") || h.starts_with("https://") {
            h
        } else if let Some(r) = h.strip_prefix("//") {
            format!("{scheme}://{r}")
        } else if h.starts_with('/') {
            format!("{origin}{h}")
        } else if h.contains(':') {
            continue; // mailto:, javascript:, …
        } else {
            format!("{dir}{h}")
        };
        let url = normalise(&url);
        // Pages only, not downloads.
        let path = url.split(['?', '#']).next().unwrap_or("").to_lowercase();
        if [".pdf", ".jpg", ".jpeg", ".png", ".gif", ".zip", ".css", ".js", ".mp4", ".mp3", ".svg", ".xml", ".docx", ".xlsx"].iter().any(|e| path.ends_with(e)) {
            continue;
        }
        if !out.contains(&url) {
            out.push(url);
        }
    }
    (out, title)
}

/// Decodes the HTML entities found in titles (&amp; &#8212; &#x2014; …).
fn html_text(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = tail.find(';').filter(|e| *e <= 10);
        let ch = end.and_then(|e| match &tail[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32),
            n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        });
        match (ch, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &tail[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Removes `.` and `..` segments from a URL's path.
fn normalise(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (path, query) = path.split_at(path.find(['?', '#']).unwrap_or(path.len()));
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/').skip(1) {
        match seg {
            "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    format!("{scheme}://{host}/{}{query}", parts.join("/"))
}

fn host(url: &str) -> &str {
    url.split_once("://").map(|(_, r)| r.split(['/', '?', '#']).next().unwrap_or("")).unwrap_or("")
}

/// Web Capture with levels (Acrobat's "Create PDF from Web Page" → capture multiple levels):
/// the page, then the pages it links to, `levels` deep, up to `max_pages`, optionally only on
/// the same site. One PDF with a bookmark per web page. Returns the captured addresses.
pub fn web_capture(start: &str, levels: u32, same_site: bool, max_pages: usize, output: &Path) -> Result<Vec<String>> {
    crate::net::allowed("capturing web pages")?;
    let start = start.trim().to_string();
    if !start.starts_with("http://") && !start.starts_with("https://") {
        return Err(bad("Web capture needs a web address (https://…)"));
    }
    let site = host(&start).to_string();
    let mut queue = std::collections::VecDeque::from([(start.clone(), 0u32)]);
    let mut seen = vec![start.clone()];
    let mut pages: Vec<(String, String, PathBuf)> = Vec::new();
    let mut last_error = String::new();
    let dir = std::env::temp_dir().join(format!("glyphbind-capture-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    while let Some((url, depth)) = queue.pop_front() {
        if pages.len() >= max_pages.max(1) {
            break;
        }
        let html = ureq::get(&url).header("User-Agent", "Glyphbind/0.1 (desktop PDF editor)").call().map_err(|e| e.to_string()).and_then(|mut r| r.body_mut().read_to_string().map_err(|e| e.to_string()));
        let html = match html {
            Ok(h) => h,
            Err(e) => {
                last_error = format!("{url}: {e}");
                continue;
            }
        };
        let (links, title) = page_links(&url, &html);
        let pdf = dir.join(format!("{}.pdf", pages.len()));
        if let Err(e) = web_to_pdf(&url, &pdf) {
            last_error = format!("{url}: {e}");
            continue;
        }
        pages.push((url.clone(), if title.is_empty() { url.clone() } else { title }, pdf));
        if depth < levels {
            for l in links {
                if (!same_site || host(&l) == site) && !seen.contains(&l) {
                    seen.push(l.clone());
                    queue.push_back((l, depth + 1));
                }
            }
        }
    }
    if pages.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(bad(format!("No page could be captured ({last_error})")));
    }
    let (files, titles): (Vec<_>, Vec<_>) = pages.iter().map(|p| (p.2.clone(), p.1.clone())).unzip();
    let mut doc = if files.len() == 1 { lopdf::Document::load(&files[0])? } else { crate::pages::merge_named(&files, &titles)? };
    if files.len() == 1 {
        crate::outline::add_bookmark(&mut doc, &titles[0], 1)?;
    }
    let _ = std::fs::remove_dir_all(&dir);
    doc.save(output)?;
    Ok(pages.into_iter().map(|p| p.0).collect())
}

/// A PDF Portfolio: a cover page listing the files, with the files themselves embedded
/// unchanged (any type) and the catalog's /Collection set, so Acrobat shows it as a
/// portfolio and other viewers show the attachments panel. `files` are (name, bytes).
pub fn create_portfolio(title: &str, files: &[(String, Vec<u8>)]) -> Result<lopdf::Document> {
    use lopdf::{Dictionary, Object};
    if files.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Choose the files for the portfolio".into()));
    }
    let mut doc = crate::pages::blank_document(595.0, 842.0);
    let heading = crate::stamp::TextStyle { size: 20.0, ..Default::default() };
    crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.08, &[title.trim().to_string()], &heading, 24.0)?;
    let size = |n: usize| if n >= 1 << 20 { format!("{:.1} MB", n as f64 / 1048576.0) } else { format!("{} KB", n.div_ceil(1024)) };
    let mut lines = vec![format!("PDF Portfolio with {} file(s). Open them from the attachments panel.", files.len()), String::new()];
    lines.extend(files.iter().enumerate().map(|(i, (name, data))| format!("{}.  {name}   ({})", i + 1, size(data.len()))));
    let body = crate::stamp::TextStyle { size: 10.0, ..Default::default() };
    // ponytail: one cover page; very long lists run off its foot (about 60 files fit).
    crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.14, &lines, &body, 15.0)?;
    for (name, data) in files {
        crate::outline::add_attachment(&mut doc, name, data.clone())?;
    }
    let first_pdf = files.iter().map(|f| &f.0).find(|n| n.to_ascii_lowercase().ends_with(".pdf")).unwrap_or(&files[0].0);
    let mut collection = Dictionary::from_iter(vec![("Type", Object::Name(b"Collection".to_vec())), ("View", Object::Name(b"D".to_vec()))]);
    collection.set("D", crate::inspect::encode_text_string(first_pdf));
    let cat = doc.catalog_mut()?;
    cat.set("Collection", Object::Dictionary(collection));
    cat.set("PageMode", Object::Name(b"UseAttachments".to_vec()));
    Ok(doc)
}

/// Whether the document is a PDF Portfolio (has a /Collection).
pub fn is_portfolio(doc: &lopdf::Document) -> bool {
    doc.catalog().is_ok_and(|c| c.has(b"Collection"))
}

#[cfg(test)]
mod capture_tests {
    #[test]
    fn links_are_resolved_and_downloads_skipped() {
        let html = r#"<html><head><title> Katol  meteorite </title></head><body>
            <a href="/about.html">a</a> <a class=x href='team/'>b</a> <a href="https://other.org/p">c</a>
            <a href=//cdn.example.org/x>d</a> <a href="paper.pdf">e</a> <a href="mailto:x@y.z">f</a>
            <a href="team/#top">g</a> <a href="/about.html">dup</a></body></html>"#;
        let (links, title) = super::page_links("https://example.org/research/index.html", html);
        assert_eq!(title, "Katol meteorite");
        assert_eq!(links, ["https://example.org/about.html", "https://example.org/research/team/", "https://other.org/p", "https://cdn.example.org/x"]);
        assert_eq!(super::host("https://example.org:8080/a?b"), "example.org:8080");
        assert_eq!(super::normalise("https://d.org/3/tutorial/../whatsnew/./x.html?a=1"), "https://d.org/3/whatsnew/x.html?a=1");
        assert_eq!(super::html_text("Tutorial &#8212; Python &amp; more &#x41; &bogus"), "Tutorial \u{2014} Python & more A &bogus");
    }
}

#[cfg(test)]
mod tests {
    /// Where LibreOffice is installed: a document becomes a PDF with its text.
    #[test]
    fn libreoffice_converts_a_document() {
        let Some(soffice) = super::find_libreoffice() else { return };
        let dir = std::env::temp_dir().join(format!("glyphbind lo {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a note.txt"), "Ringwoodite in Tenham").unwrap();
        super::libreoffice_to_pdf(&soffice, &dir.join("a note.txt"), &dir.join("out.pdf")).unwrap();
        let doc = lopdf::Document::load(dir.join("out.pdf")).unwrap();
        assert!(crate::text::page_text(&doc, 1).contains("Ringwoodite"));
        std::fs::remove_dir_all(&dir).ok();
    }

    use super::*;

    #[test]
    fn portfolio_embeds_files_and_marks_the_collection() {
        let pdf = crate::save_bytes(&mut crate::pages::blank_document(100.0, 100.0), false).unwrap();
        let files = vec![("Katol.pdf".to_string(), pdf.clone()), ("data.csv".to_string(), b"a,b
1,2
".to_vec())];
        let doc = create_portfolio("Katol project", &files).unwrap();
        assert!(is_portfolio(&doc));
        let names: Vec<String> = crate::outline::list_attachments(&doc).into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["Katol.pdf", "data.csv"]);
        assert_eq!(crate::outline::attachment_data(&doc, "Katol.pdf").unwrap(), pdf);
        let text = crate::text::page_text(&doc, 1);
        assert!(text.contains("Katol project") && text.contains("data.csv"), "{text}");
        assert!(create_portfolio("x", &[]).is_err());
    }

    #[test]
    fn office_types() {
        assert_eq!(office_app(Path::new("a.DOCX")), Some("Word"));
        assert_eq!(office_app(Path::new("b.xlsx")), Some("Excel"));
        assert_eq!(office_app(Path::new("c.pptx")), Some("PowerPoint"));
        assert_eq!(office_app(Path::new("d.pdf")), None);
    }
}
