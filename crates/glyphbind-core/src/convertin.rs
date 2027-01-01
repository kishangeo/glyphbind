//! More conversions (as in Stirling-PDF): Markdown, SVG, e-mail (.eml), EPUB e-books and
//! CBZ comics to PDF; PDF to EPUB, CBZ and a slide-show video.
//! HTML-based ones are laid out by Edge / Chrome (as web pages are), so they need one of them.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use lopdf::Document;

use crate::error::{GlyphbindError, Result};
use crate::convert::html_escape;

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

const STYLE: &str = "<style>body{font-family:Georgia,'Times New Roman',serif;max-width:44em;margin:2em auto;line-height:1.5;padding:0 1em}pre,code{font-family:Consolas,monospace;background:#f4f4f4}pre{padding:.6em;overflow-wrap:anywhere;white-space:pre-wrap}table{border-collapse:collapse}td,th{border:1px solid #bbb;padding:.2em .5em}img{max-width:100%}.gb-break{page-break-after:always}</style>";

/// Markdown (CommonMark with tables, footnotes, strikethrough, task lists) as an HTML page.
pub fn markdown_to_html(md: &str, title: &str) -> String {
    use pulldown_cmark::{html, Options, Parser};
    let mut body = String::new();
    html::push_html(&mut body, Parser::new_ext(md, Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS));
    format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title>{STYLE}</head><body>{body}</body></html>", html_escape(title))
}

/// An e-mail as an HTML page (headers, then the HTML or text body, inline pictures written
/// next to it in `dir`), and its attachments (name, bytes).
pub fn eml_to_html(raw: &[u8], dir: &Path) -> Result<(String, Vec<(String, Vec<u8>)>)> {
    use mail_parser::MimeHeaders;
    let msg = mail_parser::MessageParser::default().parse(raw).ok_or_else(|| bad("Not a readable e-mail (.eml) file"))?;
    let who = |a: Option<&mail_parser::Address>| {
        a.and_then(|a| a.as_list())
            .map(|l| l.iter().map(|x| match (x.name(), x.address()) {
                (Some(n), Some(e)) => format!("{n} <{e}>"),
                (None, Some(e)) => e.to_string(),
                (Some(n), None) => n.to_string(),
                _ => String::new(),
            }).collect::<Vec<_>>().join(", "))
            .unwrap_or_default()
    };
    let subject = msg.subject().unwrap_or("(no subject)").to_string();
    let mut head = format!("<h2>{}</h2><table>", html_escape(&subject));
    for (k, v) in [("From", who(msg.from())), ("To", who(msg.to())), ("Cc", who(msg.cc())), ("Date", msg.date().map(|d| d.to_rfc822()).unwrap_or_default())] {
        if !v.is_empty() {
            head.push_str(&format!("<tr><th style=\"text-align:left\">{k}</th><td>{}</td></tr>", html_escape(&v)));
        }
    }
    let mut attachments = Vec::new();
    std::fs::create_dir_all(dir)?;
    let mut body = match msg.body_html(0) {
        Some(h) => h.into_owned(),
        None => format!("<pre>{}</pre>", html_escape(&msg.body_text(0).unwrap_or_default())),
    };
    for (i, a) in msg.attachments().enumerate() {
        let name = a.attachment_name().map(str::to_string).unwrap_or_else(|| format!("attachment{}", i + 1));
        let data = a.contents().to_vec();
        if let Some(cid) = a.content_id() {
            // Inline picture: write it beside the page and point the cid: link at it.
            let file = format!("inline{i}_{}", name.replace(['/', '\\', ':'], "_"));
            std::fs::write(dir.join(&file), &data)?;
            body = body.replace(&format!("cid:{}", cid.trim_matches(['<', '>'])), &file);
        } else {
            attachments.push((name, data));
        }
    }
    if !attachments.is_empty() {
        head.push_str(&format!("<tr><th style=\"text-align:left\">Attachments</th><td>{}</td></tr>", html_escape(&attachments.iter().map(|a| a.0.as_str()).collect::<Vec<_>>().join(", "))));
    }
    head.push_str("</table><hr>");
    let html = format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title>{STYLE}</head><body>{head}{body}</body></html>", html_escape(&subject));
    Ok((html, attachments))
}

/// The part of `html` between <body> and </body> (all of it if there are none).
fn body_of(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<body").and_then(|i| lower[i..].find('>').map(|j| i + j + 1)).unwrap_or(0);
    let end = lower.rfind("</body>").unwrap_or(html.len());
    &html[start..end.max(start)]
}

/// Folder part of a zip path ("OEBPS/text/ch1.xhtml" → "OEBPS/text/").
fn folder(p: &str) -> &str {
    p.rfind('/').map_or("", |i| &p[..=i])
}

/// Resolves "../img/a.png" against "OEBPS/text/" → "OEBPS/img/a.png".
fn join(base: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// An EPUB's chapters, in reading order, as one HTML page in `dir` (with its pictures and
/// style sheets beside it). Returns the page's path.
pub fn epub_to_html(epub: &[u8], dir: &Path) -> Result<PathBuf> {
    let files = crate::xps::zip_entries(epub)?;
    let container = files.get("meta-inf/container.xml").ok_or_else(|| bad("Not an EPUB file (no META-INF/container.xml)"))?;
    let container = String::from_utf8_lossy(container);
    let opf_path = regex::Regex::new(r#"full-path\s*=\s*"([^"]+)""#).unwrap().captures(&container).map(|c| c[1].to_string()).ok_or_else(|| bad("The EPUB names no package file"))?;
    let opf = String::from_utf8_lossy(files.get(&opf_path.to_lowercase()).ok_or_else(|| bad("The EPUB's package file is missing"))?).into_owned();
    let base = folder(&opf_path);
    // Manifest id → href, then the spine's order.
    let attr = |tag: &str, name: &str| regex::Regex::new(&format!(r#"{name}\s*=\s*"([^"]*)""#)).unwrap().captures(tag).map(|c| c[1].to_string());
    let item_re = regex::Regex::new(r"<(?:\w+:)?item\b[^>]*>").unwrap();
    let manifest: std::collections::HashMap<String, String> = item_re.find_iter(&opf).filter_map(|m| Some((attr(m.as_str(), "id")?, attr(m.as_str(), "href")?))).collect();
    let spine: Vec<String> = regex::Regex::new(r"<(?:\w+:)?itemref\b[^>]*>").unwrap().find_iter(&opf).filter_map(|m| attr(m.as_str(), "idref")).filter_map(|id| manifest.get(&id).cloned()).collect();
    if spine.is_empty() {
        return Err(bad("The EPUB has no chapters"));
    }
    let title = regex::Regex::new(r"<dc:title[^>]*>([^<]*)</dc:title>").unwrap().captures(&opf).map(|c| c[1].to_string()).unwrap_or_else(|| "Book".into());
    std::fs::create_dir_all(dir)?;
    // Every file of the book, kept at its own path, so pictures and styles resolve.
    for (name, data) in &files {
        if name.ends_with('/') || name.contains("..") {
            continue;
        }
        let out = dir.join(name);
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(out, data)?;
    }
    let link_re = regex::Regex::new(r##"(?i)\b(src|href|xlink:href)\s*=\s*"([^"#][^"]*)""##).unwrap();
    let css_re = regex::Regex::new(r#"(?i)<link\b[^>]*rel\s*=\s*"stylesheet"[^>]*>"#).unwrap();
    let mut styles = std::collections::BTreeSet::new();
    let mut body = String::new();
    for href in &spine {
        let path = join(base, href.split('#').next().unwrap_or(href));
        let Some(data) = files.get(&path.to_lowercase()) else { continue };
        let html = String::from_utf8_lossy(data).into_owned();
        let here = folder(&path).to_string();
        for l in css_re.find_iter(&html) {
            if let Some(h) = attr(l.as_str(), "href") {
                styles.insert(join(&here, &h));
            }
        }
        // Links inside each chapter are relative to the chapter's own folder.
        let fixed = link_re.replace_all(body_of(&html), |c: &regex::Captures| {
            let target = &c[2];
            if target.contains(':') || target.starts_with('/') {
                c[0].to_string()
            } else {
                format!("{}=\"{}\"", &c[1], join(&here, target))
            }
        });
        body.push_str(&format!("<section class=\"gb-break\">{fixed}</section>\n"));
    }
    let links: String = styles.iter().map(|s| format!("<link rel=\"stylesheet\" href=\"{}\">", html_escape(s))).collect();
    let page = dir.join("glyphbind-book.html");
    std::fs::write(&page, format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title>{links}<style>img{{max-width:100%}}.gb-break{{page-break-after:always}}</style></head><body>{body}</body></html>", html_escape(&title)))?;
    Ok(page)
}

/// A CBZ comic (a zip of page pictures, in name order) as a PDF.
pub fn cbz_to_pdf(cbz: &[u8]) -> Result<Document> {
    let files = crate::xps::zip_entries(cbz)?;
    let mut names: Vec<&String> = files.keys().filter(|n| {
        let l = n.to_lowercase();
        [".jpg", ".jpeg", ".png", ".bmp"].iter().any(|e| l.ends_with(e)) && !l.contains("__macosx")
    }).collect();
    names.sort_by_key(|n| n.to_lowercase());
    if names.is_empty() {
        return Err(bad("The CBZ file holds no JPEG or PNG pages"));
    }
    let images: Vec<Vec<u8>> = names
        .iter()
        .map(|n| {
            let d = &files[*n];
            if n.to_lowercase().ends_with(".bmp") {
                let mut png = Vec::new();
                image::load_from_memory(d).map_err(|e| bad(e.to_string()))?.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| bad(e.to_string()))?;
                Ok(png)
            } else {
                Ok(d.clone())
            }
        })
        .collect::<Result<_>>()?;
    crate::media::images_to_pdf(&images)
}

/// Converts a Markdown, SVG, HTML, e-mail, EPUB or CBZ file to a PDF at `output`.
pub fn file_to_pdf(input: &Path, output: &Path) -> Result<()> {
    let ext = input.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let tmp = std::env::temp_dir().join(format!("glyphbind-conv-{}-{}", std::process::id(), output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
    let result = (|| -> Result<()> {
        match ext.as_str() {
            "cbz" => {
                cbz_to_pdf(&std::fs::read(input)?)?.save(output)?;
            }
            "md" | "markdown" => {
                let md = std::fs::read_to_string(input)?;
                std::fs::create_dir_all(&tmp)?;
                // Pictures next to the Markdown file still resolve: the page goes beside it.
                let page = input.with_file_name(format!(".glyphbind-{}.html", std::process::id()));
                let title = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                std::fs::write(&page, markdown_to_html(&md, &title))?;
                let r = crate::create::web_to_pdf(&page.to_string_lossy(), output);
                let _ = std::fs::remove_file(&page);
                r?;
            }
            "eml" => {
                let (html, attachments) = eml_to_html(&std::fs::read(input)?, &tmp)?;
                let page = tmp.join("mail.html");
                std::fs::write(&page, html)?;
                crate::create::web_to_pdf(&page.to_string_lossy(), output)?;
                if !attachments.is_empty() {
                    let mut doc = Document::load(output)?;
                    for (name, data) in attachments {
                        crate::outline::add_attachment(&mut doc, &name, data)?;
                    }
                    doc.save(output)?;
                }
            }
            "epub" => {
                let page = epub_to_html(&std::fs::read(input)?, &tmp)?;
                crate::create::web_to_pdf(&page.to_string_lossy(), output)?;
            }
            "svg" | "html" | "htm" | "xhtml" => crate::create::web_to_pdf(&input.to_string_lossy(), output)?,
            "cbr" => return Err(bad("CBR comics are RAR archives, which Glyphbind cannot open; repack them as CBZ (zip)")),
            _ => return Err(bad(format!("Cannot convert .{ext} files here"))),
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// The pages as a CBZ comic: PNG pictures at `dpi`, one per page.
pub fn pdf_to_cbz(snap: &crate::render::RenderSnapshot, pages: &[u32], dpi: f32) -> Result<Vec<u8>> {
    let mut zip = crate::office::Zip::new();
    let mut painter = snap.painter();
    for p in pages {
        zip.add(&format!("page{p:04}.png"), &painter.page(*p, dpi / 72.0)?.to_png()?)?;
    }
    Ok(zip.finish())
}

/// The document as an EPUB 3 e-book: text by sections (first bookmark level), reflowable.
pub fn pdf_to_epub(doc: &Document, title: &str) -> Result<Vec<u8>> {
    let mut pictures: Vec<(String, Vec<u8>)> = Vec::new();
    let sections = crate::convert::html_sections(doc, title, &mut |kind, data| {
        pictures.push((format!("p{:03}.{kind}", pictures.len() + 1), data.to_vec()));
        pictures[pictures.len() - 1].0.clone()
    });
    let chapters: Vec<(String, String)> = sections.into_iter().filter(|(n, _)| n != "index.html").collect();
    if chapters.is_empty() {
        return Err(bad("The document has no text"));
    }
    let mut zip = crate::office::Zip::new();
    // The mimetype must come first (stored, as Zip does).
    zip.add_stored("mimetype", b"application/epub+zip")?;
    zip.add("META-INF/container.xml", br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#)?;
    let mut items = String::new();
    let mut spine = String::new();
    let mut nav = String::new();
    let h1 = regex::Regex::new(r"<h1>(.*?)</h1>").unwrap();
    let nav_re = regex::Regex::new(r"<nav>.*?</nav>").unwrap();
    for (name, data) in &pictures {
        zip.add(&format!("OEBPS/{name}"), data)?;
        items.push_str(&format!("<item id=\"{}\" href=\"{name}\" media-type=\"image/{}\"/>", name.replace('.', "-"), name.rsplit('.').next().unwrap_or("png")));
    }
    // (An e-book has pages of its own.)
    let page = regex::Regex::new(r#"<p class="page" id="(page\d+)">[^<]*</p>"#).unwrap();
    for (i, (name, html)) in chapters.iter().enumerate() {
        let file = format!("c{:03}.xhtml", i + 1);
        let heading = h1.captures(html).map(|c| c[1].to_string()).unwrap_or_else(|| name.clone());
        // XHTML: the section's body, with void tags closed.
        let body = body_of(html).replace("<br>", "<br/>").replace("<hr>", "<hr/>");
        let body = nav_re.replace_all(&body, "");
        let body = page.replace_all(&body, r#"<div id="$1"></div>"#);
        zip.add(&format!("OEBPS/{file}"), format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>{heading}</title></head><body>{body}</body></html>").as_bytes())?;
        items.push_str(&format!("<item id=\"c{i}\" href=\"{file}\" media-type=\"application/xhtml+xml\"/>"));
        spine.push_str(&format!("<itemref idref=\"c{i}\"/>"));
        nav.push_str(&format!("<li><a href=\"{file}\">{heading}</a></li>"));
    }
    zip.add("OEBPS/nav.xhtml", format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>Contents</title></head><body><nav epub:type=\"toc\"><ol>{nav}</ol></nav></body></html>").as_bytes())?;
    let id = format!("urn:glyphbind:{:x}", chapters.iter().map(|c| c.1.len()).sum::<usize>());
    zip.add("OEBPS/book.opf", format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"id\">{id}</dc:identifier><dc:title>{}</dc:title><dc:language>en</dc:language><meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta></metadata><manifest><item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>{items}</manifest><spine>{spine}</spine></package>", html_escape(title)).as_bytes())?;
    Ok(zip.finish())
}

/// The pages as a slide-show video (Motion-JPEG AVI, `seconds` per page), `height` pixels high.
pub fn pdf_to_video(snap: &crate::render::RenderSnapshot, pages: &[u32], seconds: u32, height: u32) -> Result<Vec<u8>> {
    if pages.is_empty() || seconds == 0 {
        return Err(bad("Choose pages and at least one second per page"));
    }
    let height = height.clamp(120, 2160) & !1;
    // The frame size follows the first page; other pages are fitted onto it, on white.
    let mut painter = snap.painter();
    let first = painter.page(pages[0], 1.0)?;
    let width = ((first.width as f64 * height as f64 / first.height as f64) as u32).max(2) & !1;
    let mut frames = Vec::new();
    for p in pages {
        let r = painter.page(*p, 1.0)?;
        let scale = (height as f32 / r.height as f32).min(width as f32 / r.width as f32);
        let r = painter.page(*p, scale)?;
        let mut canvas = image::RgbImage::from_pixel(width, height, image::Rgb([255, 255, 255]));
        let (ox, oy) = ((width.saturating_sub(r.width)) / 2, (height.saturating_sub(r.height)) / 2);
        for y in 0..r.height.min(height) {
            for x in 0..r.width.min(width) {
                let i = ((y * r.width + x) * 4) as usize;
                canvas.put_pixel(x + ox, y + oy, image::Rgb([r.rgba[i], r.rgba[i + 1], r.rgba[i + 2]]));
            }
        }
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 85).encode_image(&canvas).map_err(|e| bad(e.to_string()))?;
        frames.push(jpg);
    }
    Ok(mjpeg_avi(&frames, width, height, seconds))
}

/// A minimal AVI 1.0 file of JPEG frames, one every `seconds`.
fn mjpeg_avi(frames: &[Vec<u8>], w: u32, h: u32, seconds: u32) -> Vec<u8> {
    fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        if data.len() % 2 == 1 {
            v.push(0);
        }
        v
    }
    fn list(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut d = kind.to_vec();
        d.extend(body);
        chunk(b"LIST", &d)
    }
    let le = |v: u32| v.to_le_bytes();
    let n = frames.len() as u32;
    let biggest = frames.iter().map(|f| f.len()).max().unwrap_or(0) as u32;
    let mut avih = Vec::new();
    for v in [seconds * 1_000_000, biggest, 0, 0x10, n, 0, 1, biggest, w, h, 0, 0, 0, 0] {
        avih.extend(le(v));
    }
    let mut strh = b"vidsMJPG".to_vec();
    for v in [0u32, 0, 0, seconds, 1, 0, n, biggest, u32::MAX, 0] {
        strh.extend(le(v));
    }
    strh.extend([0u8; 8]); // frame rectangle
    let mut strf = Vec::new();
    strf.extend(le(40));
    strf.extend((w as i32).to_le_bytes());
    strf.extend((h as i32).to_le_bytes());
    strf.extend(1u16.to_le_bytes());
    strf.extend(24u16.to_le_bytes());
    strf.extend(b"MJPG");
    strf.extend(le(w * h * 3));
    strf.extend([0u8; 16]);
    let strl = list(b"strl", &[chunk(b"strh", &strh), chunk(b"strf", &strf)].concat());
    let hdrl = list(b"hdrl", &[chunk(b"avih", &avih), strl].concat());
    let mut movi_body = Vec::new();
    let mut idx = Vec::new();
    for f in frames {
        idx.extend(b"00dc");
        idx.extend(le(0x10));
        idx.extend(le(movi_body.len() as u32 + 4));
        idx.extend(le(f.len() as u32));
        movi_body.extend(chunk(b"00dc", f));
    }
    let movi = list(b"movi", &movi_body);
    let mut riff = b"AVI ".to_vec();
    riff.extend(hdrl);
    riff.extend(movi);
    riff.extend(chunk(b"idx1", &idx));
    chunk(b"RIFF", &riff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_and_email_become_html() {
        let html = markdown_to_html("# Shock\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n*olivine* and `code`", "t");
        assert!(html.contains("<h1>Shock</h1>") && html.contains("<td>1</td>") && html.contains("<em>olivine</em>"));
        let eml = b"From: Kishan Tiwari <kishantiwari@iitkgp.ac.in>\r\nTo: lab@example.org\r\nSubject: =?UTF-8?Q?Raman_spectra_=E2=80=93_Katol?=\r\nDate: Mon, 30 Nov 2026 10:00:00 +0530\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSpectra attached.\r\n--b\r\nContent-Type: text/csv; name=\"r.csv\"\r\nContent-Disposition: attachment; filename=\"r.csv\"\r\nContent-Transfer-Encoding: base64\r\n\r\nc2hpZnQsaQo3ODQsMTIwMAo=\r\n--b--\r\n";
        let dir = std::env::temp_dir().join(format!("gb-eml-test-{}", std::process::id()));
        let (html, att) = eml_to_html(eml, &dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(html.contains("Raman spectra – Katol") && html.contains("Spectra attached.") && html.contains("kishantiwari@iitkgp.ac.in"));
        assert_eq!(att, [("r.csv".to_string(), b"shift,i\n784,1200\n".to_vec())]);
        assert!(eml_to_html(b"", &dir).is_err());
    }

    #[test]
    fn epub_cbz_and_video_round_trip() {
        // A tiny EPUB: two chapters in a subfolder, one with a picture one level up.
        let mut z = crate::office::Zip::new();
        z.add("mimetype", b"application/epub+zip").unwrap();
        z.add("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#).unwrap();
        z.add("OEBPS/content.opf", br#"<package><metadata><dc:title>Meteorites</dc:title></metadata><manifest><item id="a" href="text/one.xhtml"/><item id="b" href="text/two.xhtml"/></manifest><spine><itemref idref="b"/><itemref idref="a"/></spine></package>"#).unwrap();
        z.add("OEBPS/text/one.xhtml", br#"<html><body><p>First chapter</p><img src="../img/a.png"/></body></html>"#).unwrap();
        z.add("OEBPS/text/two.xhtml", b"<html><body><p>Second chapter</p></body></html>").unwrap();
        let dir = std::env::temp_dir().join(format!("gb-epub-test-{}", std::process::id()));
        let page = epub_to_html(&z.finish(), &dir).unwrap();
        let html = std::fs::read_to_string(&page).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(html.find("Second chapter").unwrap() < html.find("First chapter").unwrap(), "spine order");
        assert!(html.contains("src=\"OEBPS/img/a.png\""), "{html}");

        // PDF → CBZ → PDF keeps the page count; PDF → EPUB has a chapter; video is an AVI.
        let mut doc = crate::pages::blank_document(200.0, 300.0);
        crate::pages::insert_blank_page(&mut doc, 1, 200.0, 300.0).unwrap();
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.2, "Olivine and ringwoodite", &Default::default()).unwrap();
        let snap = crate::render::RenderSnapshot::from_document(&doc).unwrap();
        let cbz = pdf_to_cbz(&snap, &[1, 2], 72.0).unwrap();
        assert_eq!(cbz_to_pdf(&cbz).unwrap().get_pages().len(), 2);
        let epub = pdf_to_epub(&doc, "Test").unwrap();
        let files = crate::xps::zip_entries(&epub).unwrap();
        assert!(files.keys().any(|k| k.ends_with("c001.xhtml")) && files.contains_key("oebps/book.opf"));
        assert!(String::from_utf8_lossy(&files["oebps/c001.xhtml"]).contains("Olivine"));
        let avi = pdf_to_video(&snap, &[1, 2], 3, 240).unwrap();
        assert_eq!(&avi[0..4], b"RIFF");
        assert_eq!(&avi[8..12], b"AVI ");
        assert_eq!(avi.windows(4).filter(|w| *w == b"00dc").count(), 4, "two frames + two index entries");
    }
}
