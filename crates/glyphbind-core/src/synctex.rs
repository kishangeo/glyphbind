//! SyncTeX: jump between a LaTeX source line and its place in the PDF (forward search) and
//! back (inverse search), as Skim and SumatraPDF do. Reads `name.synctex.gz` or
//! `name.synctex` beside the PDF, written by pdfLaTeX / XeLaTeX / LuaLaTeX with `-synctex=1`.
//! Coordinates follow the reference parser (synctex_parser.c): visible = value × unit +
//! offset, in PDF points from the page's top-left corner.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{GlyphbindError, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rec {
    page: u32,
    tag: u32,
    line: u32,
    /// Top-left x, baseline y (points from the page's top-left), width, height, depth.
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    d: f64,
    boxed: bool,
}

/// A parsed SyncTeX file.
#[derive(Debug, Clone, Default)]
pub struct SyncTex {
    inputs: HashMap<u32, PathBuf>,
    recs: Vec<Rec>,
}

/// The SyncTeX file of a PDF, if there is one beside it.
pub fn synctex_path(pdf: &Path) -> Option<PathBuf> {
    let stem = pdf.with_extension("");
    [stem.with_extension("synctex.gz"), stem.with_extension("synctex")].into_iter().find(|p| p.is_file())
}

impl SyncTex {
    /// Loads the SyncTeX file beside `pdf`.
    pub fn for_pdf(pdf: &Path) -> Result<SyncTex> {
        let path = synctex_path(pdf).ok_or_else(|| GlyphbindError::InvalidArgument("No .synctex.gz beside this PDF: compile with -synctex=1".into()))?;
        let raw = std::fs::read(&path)?;
        let text = if raw.starts_with(&[0x1f, 0x8b]) {
            let mut s = String::new();
            flate2::read::GzDecoder::new(&raw[..]).read_to_string(&mut s)?;
            s
        } else {
            String::from_utf8_lossy(&raw).into_owned()
        };
        Ok(Self::parse(&text, path.parent().unwrap_or(Path::new("."))))
    }

    /// Parses SyncTeX text; input paths are taken relative to `dir`.
    pub fn parse(text: &str, dir: &Path) -> SyncTex {
        let (mut pre_unit, mut mag, mut xo, mut yo) = (1.0f64, 1000.0f64, 0.0f64, 0.0f64);
        let mut st = SyncTex::default();
        let mut page = 0u32;
        let mut content = false;
        let num = |s: &str| s.trim().parse::<f64>().ok();
        for line in text.lines() {
            if !content {
                if let Some(v) = line.strip_prefix("Input:") {
                    if let Some((tag, path)) = v.split_once(':') {
                        if let Ok(t) = tag.parse() {
                            st.inputs.insert(t, dir.join(path.trim()));
                        }
                    }
                } else if let Some(v) = line.strip_prefix("Unit:") {
                    pre_unit = num(v).unwrap_or(1.0);
                } else if let Some(v) = line.strip_prefix("Magnification:") {
                    mag = num(v).unwrap_or(1000.0);
                } else if let Some(v) = line.strip_prefix("X Offset:") {
                    xo = num(v).unwrap_or(0.0);
                } else if let Some(v) = line.strip_prefix("Y Offset:") {
                    yo = num(v).unwrap_or(0.0);
                } else if line.starts_with("Content:") {
                    content = true;
                }
                continue;
            }
            // Inputs may also be declared inside the content.
            if let Some(v) = line.strip_prefix("Input:") {
                if let Some((tag, path)) = v.split_once(':') {
                    if let Ok(t) = tag.parse() {
                        st.inputs.insert(t, dir.join(path.trim()));
                    }
                }
                continue;
            }
            let Some(kind) = line.chars().next() else { continue };
            if kind == '{' {
                page = line[1..].trim().parse().unwrap_or(page + 1);
                continue;
            }
            if !"[(xkg$hv".contains(kind) {
                continue;
            }
            // kind tag,line:h,v[:W,H,D]
            let body = &line[1..];
            let mut parts = body.split(':');
            let (Some(tl), Some(hv)) = (parts.next(), parts.next()) else { continue };
            let Some((tag, ln)) = tl.split_once(',') else { continue };
            let Some((h, v)) = hv.split_once(',') else { continue };
            let (Ok(tag), Ok(ln), Some(h), Some(v)) = (tag.parse::<u32>(), ln.parse::<u32>(), num(h), num(v)) else { continue };
            let size: Vec<f64> = parts.next().map(|s| s.split(',').filter_map(num).collect()).unwrap_or_default();
            let unit = pre_unit / 65781.76 * mag / 1000.0;
            let (xoff, yoff) = (xo * pre_unit / 65781.76, yo * pre_unit / 65781.76);
            st.recs.push(Rec {
                page,
                tag,
                line: ln,
                x: h * unit + xoff,
                y: v * unit + yoff,
                w: size.first().copied().unwrap_or(0.0) * unit,
                h: size.get(1).copied().unwrap_or(0.0) * unit,
                d: size.get(2).copied().unwrap_or(0.0) * unit,
                boxed: kind == '[' || kind == '(',
            });
        }
        st
    }

    /// Inverse search: the source file and line at a point of a page (points from the page's
    /// top-left). The smallest horizontal box containing it, else the nearest record.
    pub fn inverse(&self, page: u32, x: f64, y: f64) -> Option<(PathBuf, u32)> {
        let on_page = self.recs.iter().filter(|r| r.page == page && r.line > 0);
        let inside = on_page.clone().filter(|r| r.boxed && r.w > 0.0 && x >= r.x && x <= r.x + r.w && y >= r.y - r.h && y <= r.y + r.d).min_by(|a, b| (a.w * (a.h + a.d)).total_cmp(&(b.w * (b.h + b.d))));
        let best = inside.or_else(|| on_page.min_by(|a, b| ((a.x - x).powi(2) + (a.y - y).powi(2)).total_cmp(&((b.x - x).powi(2) + (b.y - y).powi(2)))))?;
        Some((self.inputs.get(&best.tag)?.clone(), best.line))
    }

    /// Forward search: where `line` of `file` is: (page, [x0, y0, x1, y1] from the page's
    /// top-left), the union of that line's boxes on its first page. The nearest following
    /// line is used if that line made no output.
    pub fn forward(&self, file: &Path, line: u32) -> Option<(u32, [f64; 4])> {
        let want = normalise(file);
        let tags: Vec<u32> = self.inputs.iter().filter(|(_, p)| {
            let p = normalise(p);
            p == want || p.ends_with(&format!("/{}", want.rsplit('/').next().unwrap_or(""))) && want.ends_with(&format!("/{}", p.rsplit('/').next().unwrap_or("")))
        }).map(|(t, _)| *t).collect();
        let of_file: Vec<&Rec> = self.recs.iter().filter(|r| tags.contains(&r.tag)).collect();
        let target = of_file.iter().filter(|r| r.line >= line).map(|r| r.line).min()?;
        let hits: Vec<&&Rec> = of_file.iter().filter(|r| r.line == target).collect();
        let page = hits.iter().map(|r| r.page).min()?;
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for r in hits.iter().filter(|r| r.page == page) {
            let (h, d) = if r.boxed { (r.h, r.d) } else { (8.0, 2.0) };
            b = [b[0].min(r.x), b[1].min(r.y - h), b[2].max(r.x + r.w.max(1.0)), b[3].max(r.y + d)];
        }
        Some((page, b))
    }
}

fn normalise(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/").to_lowercase();
    // "./a/../b" style segments.
    let mut out: Vec<&str> = Vec::new();
    for seg in s.split('/') {
        match seg {
            "." | "" => {}
            ".." => {
                out.pop();
            }
            x => out.push(x),
        }
    }
    out.join("/")
}

/// The editor command for inverse search with `%f` (file) and `%l` (line) filled in, split
/// into program and arguments. Quotes group words.
pub fn editor_command(template: &str, file: &Path, line: u32) -> Option<(String, Vec<String>)> {
    let filled = template.replace("%f", &file.to_string_lossy()).replace("%l", &line.to_string());
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in filled.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    let program = words.first()?.clone();
    Some((program, words[1..].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A pdfLaTeX-style SyncTeX file: unit 1 sp, magnification 1000, page 1 holds line 5
    // at 1 in, 1 in (4736286 sp) and line 8 lower down; page 2 holds line 11.
    const SAMPLE: &str = "SyncTeX Version:1\nInput:1:./paper.tex\nInput:2:./sections/intro.tex\nOutput:pdf\nMagnification:1000\nUnit:1\nX Offset:0\nY Offset:0\nContent:\n!100\n{1\n[1,5:4736286,4736286:22609920,655360,196608\nh1,5:4736286,4736286:300000,655360,196608\n]\n[1,8:4736286,9472572:22609920,655360,196608\n]\nx2,3:5000000,12000000\n}1\n{2\n[1,11:4736286,4736286:22609920,655360,196608\n]\n}2\nPostamble:\nCount:6\n";

    #[test]
    fn forward_and_inverse_search() {
        let st = SyncTex::parse(SAMPLE, Path::new("C:/thesis"));
        // 4736286 sp = 72 bp.
        let (page, b) = st.forward(Path::new("C:/thesis/paper.tex"), 5).unwrap();
        assert_eq!(page, 1);
        assert!((b[0] - 72.0).abs() < 0.01 && (b[3] - 72.0 - 3.0 * 72.0 / 72.27 * 0.0 - 196608.0 / 65781.76).abs() < 0.01, "{b:?}");
        // A line with no output goes to the next one that has some.
        assert_eq!(st.forward(Path::new("C:/thesis/paper.tex"), 9).unwrap().0, 2);
        // Inverse: a point inside line 8's box.
        let (file, line) = st.inverse(1, 200.0, 143.0).unwrap();
        assert_eq!((file.file_name().unwrap().to_str().unwrap(), line), ("paper.tex", 8));
        // Near the kern from the included file.
        let (file, line) = st.inverse(1, 76.0, 182.0).unwrap();
        assert_eq!((file.file_name().unwrap().to_str().unwrap(), line), ("intro.tex", 3));
        assert!(st.forward(Path::new("C:/other.tex"), 1).is_none());
        let (prog, args) = editor_command("code -g \"%f:%l\"", Path::new("C:/My Thesis/paper.tex"), 12).unwrap();
        assert_eq!((prog.as_str(), args), ("code", vec!["-g".to_string(), "C:/My Thesis/paper.tex:12".to_string()]));
    }

    #[test]
    fn reads_the_official_sample_file() {
        // jlaurens/synctex "edit query" test file: Magnification 100000000, Unit 1.
        let text = "SyncTeX Version:1\nInput:252:./1.tex\nOutput:pdf\nMagnification:100000000\nUnit:1\nX Offset:0\nY Offset:0\nContent:\n{1\n[1,10:20,100:100,100,0\n(252,23:20,50:100,40,20\nx252,23:30,50\n(252,23:40,50:60,30,15\n[252,23:50,50:40,20,10\n(252,23:60,50:20,10,5\n)\n]\n)\n)\n]\n}\nPostamble:\nCount:0\n";
        let st = SyncTex::parse(text, Path::new("."));
        let unit = 1.0 / 65781.76 * 100000000.0 / 1000.0;
        // The innermost box of line 23 contains (60..80, 45..55) in units.
        let (f, l) = st.inverse(1, 65.0 * unit, 50.0 * unit).unwrap();
        assert_eq!((f.file_name().unwrap().to_str().unwrap(), l), ("1.tex", 23));
    }
}
