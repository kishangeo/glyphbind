//! Optional local AI (Ollama's API on this computer): alt text drafted for figures, a summary
//! of the document, and answers from your Library's search results. Only addresses on this
//! computer are accepted, so nothing leaves it; offline mode does not block it for the same
//! reason. Nothing here runs unless you ask.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

use crate::error::{GlyphbindError, Result};

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

/// Standard base64 (with padding).
pub(crate) fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// A local model server: address (e.g. http://localhost:11434) and model name.
#[derive(Debug, Clone)]
pub struct LocalAi {
    pub endpoint: String,
    pub model: String,
}

impl Default for LocalAi {
    fn default() -> Self {
        LocalAi { endpoint: "http://localhost:11434".into(), model: "llava".into() }
    }
}

/// True for http(s) addresses on this computer only.
pub fn is_local(endpoint: &str) -> bool {
    let rest = endpoint.trim().strip_prefix("http://").or_else(|| endpoint.trim().strip_prefix("https://")).unwrap_or("");
    let host = rest.split('/').next().unwrap_or("");
    let host = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { host.split(':').next().unwrap_or("").to_string() };
    matches!(host.to_lowercase().as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

impl LocalAi {
    /// One answer from the model for `prompt`, with optional pictures (PNG).
    pub fn generate(&self, prompt: &str, images: &[Vec<u8>]) -> Result<String> {
        self.request(prompt, images, false)
    }

    /// An answer that the server keeps to valid JSON (Ollama's `"format": "json"`).
    pub fn generate_json(&self, prompt: &str) -> Result<String> {
        self.request(prompt, &[], true)
    }

    fn request(&self, prompt: &str, images: &[Vec<u8>], json: bool) -> Result<String> {
        if !is_local(&self.endpoint) {
            return Err(bad("Only a model server on this computer (localhost) can be used"));
        }
        let imgs: Vec<String> = images.iter().map(|i| base64(i)).collect();
        let mut body = serde_json::json!({ "model": self.model, "prompt": prompt, "stream": false });
        if !imgs.is_empty() {
            body["images"] = serde_json::json!(imgs);
        }
        if json {
            body["format"] = serde_json::json!("json");
        }
        let url = format!("{}/api/generate", self.endpoint.trim().trim_end_matches('/'));
        let mut resp = ureq::post(&url).header("Content-Type", "application/json").send(body.to_string()).map_err(|e| bad(format!("The local model server did not answer ({e}); is Ollama running with the model \"{}\"?", self.model)))?;
        let text = resp.body_mut().read_to_string().map_err(|e| bad(e.to_string()))?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| bad("The model server gave an unexpected answer"))?;
        v.get("response").and_then(|r| r.as_str()).map(|s| s.trim().to_string()).ok_or_else(|| bad(v.get("error").and_then(|e| e.as_str()).unwrap_or("No answer").to_string()))
    }

    /// A summary of the document (its first ~12 000 characters) in a few sentences.
    pub fn summarise(&self, doc: &Document) -> Result<String> {
        let mut text = String::new();
        for p in 1..=doc.get_pages().len() as u32 {
            text.push_str(&crate::text::page_text(doc, p));
            text.push('\n');
            if text.len() > 12_000 {
                break;
            }
        }
        let text: String = text.chars().take(12_000).collect();
        if text.trim().is_empty() {
            return Err(bad("The document has no text (run OCR first)"));
        }
        self.generate(&format!("Summarise this scientific document in 5 to 8 sentences: aim, methods, main results and conclusions. Use only what the text says.\n\n{text}"), &[])
    }

    /// An answer to `question` from passages of your PDFs: (file, page, passage).
    pub fn ask(&self, question: &str, passages: &[(String, u32, String)]) -> Result<String> {
        if passages.is_empty() {
            return Err(bad("Nothing in your Library matched; try other words"));
        }
        let ctx: String = passages.iter().enumerate().map(|(i, (f, p, s))| format!("[{}] {f}, p. {p}: {s}\n", i + 1)).collect();
        self.generate(&format!("Answer the question using only these passages from the user's PDFs, citing them as [n]. Say so if they do not contain the answer.\n\n{ctx}\nQuestion: {question}"), &[])
    }

    /// LaTeX for the equation in a picture (PNG), from a model that reads pictures.
    pub fn equation_latex(&self, png: &[u8]) -> Result<String> {
        let a = self.generate("Transcribe the mathematical equation in this image into LaTeX. Reply with only the LaTeX code, without $ signs, \\[ \\] or any explanation. Keep the symbols, subscripts and superscripts exactly as printed.", &[png.to_vec()])?;
        let t = clean_latex(&a);
        if t.is_empty() {
            return Err(bad("The model gave no LaTeX"));
        }
        Ok(t)
    }

    /// LaTeX for the equation in an area of a page (fractions from the top left), rendered at
    /// 300 dpi.
    pub fn equation_latex_in(&self, doc: &Document, page: u32, from: (f64, f64), to: (f64, f64)) -> Result<String> {
        let img = crate::render::RenderSnapshot::from_document(doc)?.render_page(page, 300.0 / 72.0)?;
        let (w, h, rgb) = img.crop(from, to).ok_or_else(|| bad("Drag over a larger area"))?;
        let mut png = Vec::new();
        image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| bad("Bad picture"))?.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| bad(e.to_string()))?;
        self.equation_latex(&png)
    }

    /// Alt text drafts for the figures on `page` that have none: (Figure tag, text). Each
    /// figure tag is paired, in reading order, with a figure found on the page, whose picture
    /// and caption go to the model.
    pub fn draft_alt_texts(&self, doc: &Document, page: u32) -> Result<Vec<(lopdf::ObjectId, String)>> {
        let tags: Vec<_> = crate::acccheck::tag_tree(doc).into_iter().filter(|t| t.typ == "Figure" && t.page == Some(page) && t.alt.as_deref().is_none_or(|a| a.trim().is_empty())).collect();
        if tags.is_empty() {
            return Ok(vec![]);
        }
        let figs: Vec<_> = crate::figures::find_figures(doc).into_iter().filter(|f| f.page == page).collect();
        let snap = crate::render::RenderSnapshot::from_document(doc)?;
        let img = snap.render_page(page, 150.0 / 72.0)?;
        let (w, h) = crate::stamp::page_display_size(doc, page)?;
        let mut out = Vec::new();
        for (i, t) in tags.iter().enumerate() {
            let fig = figs.get(i);
            let crop = fig.and_then(|f| f.area).and_then(|b| {
                let a = crate::stamp::page_user_to_frac(doc, page, b[0], b[3]).ok()?;
                let c = crate::stamp::page_user_to_frac(doc, page, b[2], b[1]).ok()?;
                img.crop(a, c)
            });
            let picture = match crop {
                Some((cw, ch, rgb)) => {
                    let mut png = Vec::new();
                    image::RgbImage::from_raw(cw, ch, rgb).ok_or_else(|| bad("Bad picture"))?.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| bad(e.to_string()))?;
                    png
                }
                None => img.to_png()?,
            };
            let _ = (w, h);
            let caption = fig.map(|f| f.caption.clone()).unwrap_or_default();
            let prompt = format!("Write alt text for this figure from a scientific paper: one or two plain sentences saying what it shows (type of plot or image, what is compared, the main trend), for a reader who cannot see it. Do not start with \"This figure\".{}", if caption.is_empty() { String::new() } else { format!("\nIts caption: {caption}") });
            out.push((t.id, self.generate(&prompt, &[picture])?));
        }
        Ok(out)
    }
}

/// A model's LaTeX answer without code fences, math delimiters or a lead-in line.
pub fn clean_latex(s: &str) -> String {
    let mut t = s.trim();
    if let Some(r) = t.strip_prefix("```") {
        t = r.split_once('\n').map(|(first, rest)| if first.trim().chars().all(|c| c.is_ascii_alphabetic()) { rest } else { r }).unwrap_or(r);
        t = t.trim_end().trim_end_matches("```").trim();
    }
    // "Here is the LaTeX:" and similar lead-ins.
    if let Some((first, rest)) = t.split_once('\n') {
        if first.trim_end().ends_with(':') && !first.contains('\\') {
            t = rest.trim();
        }
    }
    for (a, b) in [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$")] {
        if t.len() > a.len() + b.len() && t.starts_with(a) && t.ends_with(b) {
            t = t[a.len()..t.len() - b.len()].trim();
            break;
        }
    }
    for env in ["equation*", "equation"] {
        if let Some(r) = t.strip_prefix(&format!("\\begin{{{env}}}")).and_then(|r| r.strip_suffix(&format!("\\end{{{env}}}"))) {
            t = r.trim();
        }
    }
    t.to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn latex_answers_are_cleaned() {
        assert_eq!(clean_latex("$$E = mc^2$$"), "E = mc^2");
        assert_eq!(clean_latex("```latex\n\\frac{a}{b}\n```"), "\\frac{a}{b}");
        assert_eq!(clean_latex("Here is the LaTeX:\n\\[ P = \\rho g h \\]"), "P = \\rho g h");
        assert_eq!(clean_latex("\\begin{equation}x_i^2\\end{equation}"), "x_i^2");
        assert_eq!(clean_latex("  a + b  "), "a + b");
    }

    #[test]
    fn equation_goes_to_the_model_as_a_picture() {
        let (endpoint, server) = fake_server("$$\\Delta G = \\Delta H - T \\Delta S$$");
        let ai = LocalAi { endpoint, model: "llava".into() };
        assert_eq!(ai.equation_latex(&[1, 2, 3]).unwrap(), "\\Delta G = \\Delta H - T \\Delta S");
        let req = server.join().unwrap();
        assert!(req.contains("\"images\":[\"AQID\"]") && req.contains("LaTeX"), "{req}");
    }

    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn only_this_computer_is_allowed() {
        assert!(is_local("http://localhost:11434"));
        assert!(is_local("http://127.0.0.1:8080/v1"));
        assert!(is_local("http://[::1]:11434"));
        assert!(!is_local("http://localhost.evil.com:11434"));
        assert!(!is_local("https://api.example.com"));
        assert!(!is_local("http://192.168.1.5:11434"));
        let ai = LocalAi { endpoint: "https://api.example.com".into(), model: "x".into() };
        assert!(ai.generate("hi", &[]).is_err());
    }

    /// A one-shot Ollama-style server on this computer that answers `response`; joins to the
    /// request it received.
    pub(crate) fn fake_server(response: &str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = serde_json::json!({ "model": "m", "response": response, "done": true }).to_string();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 1 << 20];
            let mut got = Vec::new();
            // Read the headers and the JSON body.
            loop {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got);
                if let Some(i) = text.find("\r\n\r\n") {
                    let len: usize = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                    if got.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8_lossy(&got).into_owned()
        });
        (format!("http://127.0.0.1:{port}"), server)
    }

    #[test]
    fn talks_to_an_ollama_style_server() {
        let (endpoint, server) = fake_server("  A Raman spectrum of ringwoodite.  ");
        let ai = LocalAi { endpoint, model: "llava".into() };
        let answer = ai.generate("Describe", &[vec![1, 2, 3]]).unwrap();
        assert_eq!(answer, "A Raman spectrum of ringwoodite.");
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /api/generate"), "{req}");
        assert!(req.contains("\"model\":\"llava\"") && req.contains("\"images\":[\"AQID\"]") && req.contains("\"stream\":false"), "{req}");
    }
}
