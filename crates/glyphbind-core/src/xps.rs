//! XPS (and OpenXPS) to PDF, as Acrobat's XPS2PDF does: fixed pages with their paths,
//! brushes, images, transforms, clips, opacity and embedded (de-obfuscated) fonts, so the text
//! stays text. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Read;

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};

fn bad(s: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(s.into())
}

// ---------------------------------------------------------------- ZIP

/// Every file in a ZIP, keyed by lower-case path without a leading slash. Interleaved parts
/// (`name/[0].piece`, `name/[1].last.piece`) are joined back into `name`.
pub(crate) fn zip_entries(data: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let u16_at = |i: usize| data.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(|| bad("Damaged ZIP"));
    let u32_at = |i: usize| data.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(|| bad("Damaged ZIP"));
    let eocd = (0..data.len().saturating_sub(21)).rev().take(70_000).find(|&i| data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or_else(|| bad("Not an XPS file (no ZIP directory)"))?;
    let count = u16_at(eocd + 10)?;
    let mut at = u32_at(eocd + 16)?;
    let mut out = HashMap::new();
    let mut pieces: BTreeMap<String, Vec<(usize, Vec<u8>)>> = BTreeMap::new();
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad("Damaged ZIP directory"));
        }
        let (method, csize) = (u16_at(at + 10)?, u32_at(at + 20)?);
        let (nlen, elen, clen) = (u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?);
        let local = u32_at(at + 42)?;
        let name = String::from_utf8_lossy(data.get(at + 46..at + 46 + nlen).ok_or_else(|| bad("Damaged ZIP"))?).into_owned();
        at += 46 + nlen + elen + clen;
        let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
        let raw = data.get(start..start + csize).ok_or_else(|| bad("Damaged ZIP entry"))?;
        let bytes = match method {
            0 => raw.to_vec(),
            8 => {
                let mut v = Vec::new();
                flate2::read::DeflateDecoder::new(raw).read_to_end(&mut v)?;
                v
            }
            m => return Err(bad(format!("ZIP compression {m} is not supported"))),
        };
        let key = name.trim_start_matches('/').to_lowercase();
        // "[3].piece" / "[4].last.piece" belong to their folder's name.
        if let Some((dir, file)) = key.rsplit_once('/') {
            if let Some(n) = file.strip_prefix('[').and_then(|f| f.split(']').next()).and_then(|n| n.parse::<usize>().ok()) {
                if file.ends_with(".piece") {
                    pieces.entry(dir.to_string()).or_default().push((n, bytes));
                    continue;
                }
            }
        }
        out.insert(key, bytes);
    }
    for (name, mut parts) in pieces {
        parts.sort_by_key(|p| p.0);
        out.insert(name, parts.into_iter().flat_map(|p| p.1).collect());
    }
    Ok(out)
}

// ---------------------------------------------------------------- XML

#[derive(Debug, Clone, Default)]
struct El {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<El>,
}

impl El {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == k || n.rsplit(':').next() == Some(k)).map(|(_, v)| v.as_str())
    }
    fn num(&self, k: &str) -> Option<f64> {
        self.attr(k).and_then(|v| v.trim().parse().ok())
    }
    fn kid(&self, name: &str) -> Option<&El> {
        self.kids.iter().find(|k| k.name == name)
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(e) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let ent = &tail[1..e];
        match ent {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            n if n.starts_with("#x") => out.extend(u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32)),
            n if n.starts_with('#') => out.extend(n[1..].parse().ok().and_then(char::from_u32)),
            _ => out.push_str(&tail[..=e]),
        }
        rest = &tail[e + 1..];
    }
    out.push_str(rest);
    out
}

/// A small XML reader: elements and attributes (namespace prefixes dropped from element
/// names), text ignored, which is all XPS markup needs.
fn parse_xml(bytes: &[u8]) -> Option<El> {
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&bytes[2..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).into_owned()
    };
    let s = text.as_bytes();
    let mut stack: Vec<El> = vec![El::default()];
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'<' {
            i += 1;
            continue;
        }
        if text[i..].starts_with("<!--") {
            i = text[i..].find("-->").map(|e| i + e + 3)?;
            continue;
        }
        if s.get(i + 1).is_some_and(|c| *c == b'?' || *c == b'!') {
            i = text[i..].find('>').map(|e| i + e + 1)?;
            continue;
        }
        if s.get(i + 1) == Some(&b'/') {
            let done = stack.pop()?;
            stack.last_mut()?.kids.push(done);
            i = text[i..].find('>').map(|e| i + e + 1)?;
            continue;
        }
        // Start tag: name, then attributes until > or />.
        let mut j = i + 1;
        while j < s.len() && !s[j].is_ascii_whitespace() && s[j] != b'>' && s[j] != b'/' {
            j += 1;
        }
        let full = &text[i + 1..j];
        let mut el = El { name: full.rsplit(':').next().unwrap_or(full).to_string(), ..Default::default() };
        loop {
            while j < s.len() && s[j].is_ascii_whitespace() {
                j += 1;
            }
            match s.get(j)? {
                b'>' => {
                    stack.push(el);
                    j += 1;
                    break;
                }
                b'/' => {
                    stack.last_mut()?.kids.push(el);
                    j = text[j..].find('>').map(|e| j + e + 1)?;
                    break;
                }
                _ => {
                    let k0 = j;
                    while j < s.len() && s[j] != b'=' && !s[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    let key = text[k0..j].to_string();
                    while j < s.len() && s[j] != b'"' && s[j] != b'\'' {
                        j += 1;
                    }
                    let q = *s.get(j)?;
                    let v0 = j + 1;
                    let v1 = v0 + text[v0..].find(q as char)?;
                    el.attrs.push((key, unescape(&text[v0..v1])));
                    j = v1 + 1;
                }
            }
        }
        i = j;
    }
    while stack.len() > 1 {
        let done = stack.pop()?;
        stack.last_mut()?.kids.push(done);
    }
    stack.pop()?.kids.into_iter().next()
}

// ---------------------------------------------------------------- package

fn resolve(base: &str, uri: &str) -> String {
    let uri = uri.split('#').next().unwrap_or("");
    let joined = if let Some(abs) = uri.strip_prefix('/') { abs.to_string() } else { format!("{}{uri}", base.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default()) };
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/").to_lowercase()
}

/// The fixed pages in reading order (via the document sequence, else every .fpage).
fn page_list(zip: &HashMap<String, Vec<u8>>) -> Vec<String> {
    let seq = zip.get("_rels/.rels").and_then(|r| parse_xml(r)).and_then(|r| {
        r.kids.iter().find(|k| k.attr("Type").is_some_and(|t| t.to_lowercase().ends_with("/fixedrepresentation"))).and_then(|k| k.attr("Target")).map(|t| resolve("", t))
    });
    let mut pages = Vec::new();
    if let Some(seq_path) = seq {
        if let Some(seq) = zip.get(&seq_path).and_then(|b| parse_xml(b)) {
            for d in seq.kids.iter().filter(|k| k.name == "DocumentReference") {
                let Some(doc_path) = d.attr("Source").map(|s| resolve(&seq_path, s)) else { continue };
                let Some(fdoc) = zip.get(&doc_path).and_then(|b| parse_xml(b)) else { continue };
                for pc in fdoc.kids.iter().filter(|k| k.name == "PageContent") {
                    if let Some(src) = pc.attr("Source") {
                        pages.push(resolve(&doc_path, src));
                    }
                }
            }
        }
    }
    if pages.is_empty() {
        let mut all: Vec<String> = zip.keys().filter(|k| k.ends_with(".fpage")).cloned().collect();
        // Natural order: page 2 before page 10.
        all.sort_by_key(|k| k.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u64>().ok()).collect::<Vec<_>>());
        pages = all;
    }
    pages
}

// ---------------------------------------------------------------- geometry

#[derive(Debug, Clone, Copy, PartialEq)]
enum Seg {
    M(f64, f64),
    L(f64, f64),
    C(f64, f64, f64, f64, f64, f64),
    Z,
}

/// Arc (SVG/XPS endpoint form) as cubic Béziers.
#[allow(clippy::too_many_arguments)]
fn arc(out: &mut Vec<Seg>, x0: f64, y0: f64, mut rx: f64, mut ry: f64, angle: f64, large: bool, sweep: bool, x: f64, y: f64) {
    if rx.abs() < 1e-9 || ry.abs() < 1e-9 || (x0 == x && y0 == y) {
        out.push(Seg::L(x, y));
        return;
    }
    (rx, ry) = (rx.abs(), ry.abs());
    let phi = angle.to_radians();
    let (c, s) = (phi.cos(), phi.sin());
    let (dx, dy) = ((x0 - x) / 2.0, (y0 - y) / 2.0);
    let (x1, y1) = (c * dx + s * dy, -s * dx + c * dy);
    let l = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if l > 1.0 {
        rx *= l.sqrt();
        ry *= l.sqrt();
    }
    let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut k = (num / den).max(0.0).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let (cx, cy) = (c * cx1 - s * cy1 + (x0 + x) / 2.0, s * cx1 + c * cy1 + (y0 + y) / 2.0);
    let ang = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let t1 = ang(1.0, 0.0, (x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut dt = ang((x1 - cx1) / rx, (y1 - cy1) / ry, (-x1 - cx1) / rx, (-y1 - cy1) / ry);
    if !sweep && dt > 0.0 {
        dt -= std::f64::consts::TAU;
    } else if sweep && dt < 0.0 {
        dt += std::f64::consts::TAU;
    }
    let n = (dt.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = dt / n as f64;
    let alpha = 4.0 / 3.0 * (step / 4.0).tan();
    let pt = |t: f64| (cx + rx * t.cos() * c - ry * t.sin() * s, cy + rx * t.cos() * s + ry * t.sin() * c);
    let d = |t: f64| (-rx * t.sin() * c - ry * t.cos() * s, -rx * t.sin() * s + ry * t.cos() * c);
    let mut t = t1;
    for i in 0..n {
        let (p0, d0) = (pt(t), d(t));
        let t2 = t + step;
        let (p3, d3) = (if i + 1 == n { (x, y) } else { pt(t2) }, d(t2));
        out.push(Seg::C(p0.0 + alpha * d0.0, p0.1 + alpha * d0.1, p3.0 - alpha * d3.0, p3.1 - alpha * d3.1, p3.0, p3.1));
        t = t2;
    }
}

/// The abbreviated geometry syntax (`M 0,0 L 10,0 C … A … Z`, `F1` = non-zero fill).
/// Returns the segments and whether the fill rule is non-zero.
fn parse_path(d: &str) -> (Vec<Seg>, bool) {
    let mut toks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() && ch != 'e' && ch != 'E' {
            if !cur.is_empty() {
                toks.push(std::mem::take(&mut cur));
            }
            toks.push(ch.to_string());
        } else if ch == ',' || ch.is_whitespace() {
            if !cur.is_empty() {
                toks.push(std::mem::take(&mut cur));
            }
        } else if ch == '-' && !cur.is_empty() && !cur.ends_with(['e', 'E']) {
            toks.push(std::mem::take(&mut cur));
            cur.push(ch);
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    let mut out = Vec::new();
    let (mut x, mut y, mut sx, mut sy) = (0.0, 0.0, 0.0, 0.0);
    let mut last_ctrl: Option<(f64, f64)> = None;
    let mut nonzero = false;
    let mut i = 0;
    let mut cmd = 'M';
    let num = |i: &mut usize| -> Option<f64> {
        let v = toks.get(*i)?.parse().ok()?;
        *i += 1;
        Some(v)
    };
    while i < toks.len() {
        if toks[i].len() == 1 && toks[i].chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            cmd = toks[i].chars().next().unwrap_or('M');
            i += 1;
            if cmd == 'F' {
                nonzero = toks.get(i).map(String::as_str) == Some("1");
                i += 1;
                continue;
            }
            if cmd == 'Z' || cmd == 'z' {
                out.push(Seg::Z);
                (x, y) = (sx, sy);
                continue;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let start = i;
        match cmd.to_ascii_uppercase() {
            'M' => {
                let (Some(a), Some(b)) = (num(&mut i), num(&mut i)) else { break };
                (x, y) = (ox + a, oy + b);
                (sx, sy) = (x, y);
                out.push(Seg::M(x, y));
                cmd = if rel { 'l' } else { 'L' }; // further pairs are lines
                last_ctrl = None;
            }
            'L' => {
                let (Some(a), Some(b)) = (num(&mut i), num(&mut i)) else { break };
                (x, y) = (ox + a, oy + b);
                out.push(Seg::L(x, y));
                last_ctrl = None;
            }
            'H' => {
                let Some(a) = num(&mut i) else { break };
                x = ox + a;
                out.push(Seg::L(x, y));
            }
            'V' => {
                let Some(b) = num(&mut i) else { break };
                y = (if rel { y } else { 0.0 }) + b;
                out.push(Seg::L(x, y));
            }
            'C' => {
                let v: Vec<f64> = (0..6).filter_map(|_| num(&mut i)).collect();
                if v.len() < 6 {
                    break;
                }
                out.push(Seg::C(ox + v[0], oy + v[1], ox + v[2], oy + v[3], ox + v[4], oy + v[5]));
                last_ctrl = Some((ox + v[2], oy + v[3]));
                (x, y) = (ox + v[4], oy + v[5]);
            }
            'S' => {
                let v: Vec<f64> = (0..4).filter_map(|_| num(&mut i)).collect();
                if v.len() < 4 {
                    break;
                }
                let (c1x, c1y) = last_ctrl.map(|(cx, cy)| (2.0 * x - cx, 2.0 * y - cy)).unwrap_or((x, y));
                out.push(Seg::C(c1x, c1y, ox + v[0], oy + v[1], ox + v[2], oy + v[3]));
                last_ctrl = Some((ox + v[0], oy + v[1]));
                (x, y) = (ox + v[2], oy + v[3]);
            }
            'Q' => {
                let v: Vec<f64> = (0..4).filter_map(|_| num(&mut i)).collect();
                if v.len() < 4 {
                    break;
                }
                let (qx, qy, ex, ey) = (ox + v[0], oy + v[1], ox + v[2], oy + v[3]);
                out.push(Seg::C(x + 2.0 / 3.0 * (qx - x), y + 2.0 / 3.0 * (qy - y), ex + 2.0 / 3.0 * (qx - ex), ey + 2.0 / 3.0 * (qy - ey), ex, ey));
                (x, y) = (ex, ey);
                last_ctrl = None;
            }
            'A' => {
                let v: Vec<f64> = (0..7).filter_map(|_| num(&mut i)).collect();
                if v.len() < 7 {
                    break;
                }
                let (ex, ey) = (ox + v[5], oy + v[6]);
                arc(&mut out, x, y, v[0], v[1], v[2], v[3] != 0.0, v[4] != 0.0, ex, ey);
                (x, y) = (ex, ey);
                last_ctrl = None;
            }
            _ => i += 1,
        }
        if i == start {
            i += 1; // never loop on a token we cannot read
        }
    }
    (out, nonzero)
}

/// PathGeometry / PathFigure markup as segments.
fn geometry_el(g: &El) -> (Vec<Seg>, bool) {
    let mut out = Vec::new();
    let mut nonzero = g.attr("FillRule") == Some("NonZero");
    if let Some(f) = g.attr("Figures") {
        let (s, nz) = parse_path(f);
        out.extend(s);
        nonzero |= nz;
    }
    for fig in g.kids.iter().filter(|k| k.name == "PathFigure") {
        let pts = |s: &str| -> Vec<f64> { s.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|t| t.parse().ok()).collect() };
        let start = pts(fig.attr("StartPoint").unwrap_or("0,0"));
        let (mut x, mut y) = (start.first().copied().unwrap_or(0.0), start.get(1).copied().unwrap_or(0.0));
        out.push(Seg::M(x, y));
        for seg in &fig.kids {
            match seg.name.as_str() {
                "PolyLineSegment" => {
                    for p in pts(seg.attr("Points").unwrap_or("")).as_chunks::<2>().0 {
                        (x, y) = (p[0], p[1]);
                        out.push(Seg::L(x, y));
                    }
                }
                "PolyBezierSegment" => {
                    for p in pts(seg.attr("Points").unwrap_or("")).as_chunks::<6>().0 {
                        out.push(Seg::C(p[0], p[1], p[2], p[3], p[4], p[5]));
                        (x, y) = (p[4], p[5]);
                    }
                }
                "PolyQuadraticBezierSegment" => {
                    for p in pts(seg.attr("Points").unwrap_or("")).as_chunks::<4>().0 {
                        out.push(Seg::C(x + 2.0 / 3.0 * (p[0] - x), y + 2.0 / 3.0 * (p[1] - y), p[2] + 2.0 / 3.0 * (p[0] - p[2]), p[3] + 2.0 / 3.0 * (p[1] - p[3]), p[2], p[3]));
                        (x, y) = (p[2], p[3]);
                    }
                }
                "ArcSegment" => {
                    let p = pts(seg.attr("Point").unwrap_or(""));
                    let r = pts(seg.attr("Size").unwrap_or(""));
                    if p.len() == 2 && r.len() == 2 {
                        arc(&mut out, x, y, r[0], r[1], seg.num("RotationAngle").unwrap_or(0.0), seg.attr("IsLargeArc") == Some("true"), seg.attr("SweepDirection") == Some("Clockwise"), p[0], p[1]);
                        (x, y) = (p[0], p[1]);
                    }
                }
                _ => {}
            }
        }
        if fig.attr("IsClosed") == Some("true") {
            out.push(Seg::Z);
        }
    }
    (out, nonzero)
}

fn path_ops(segs: &[Seg]) -> String {
    let mut s = String::new();
    for g in segs {
        match g {
            Seg::M(x, y) => write!(s, "{x:.3} {y:.3} m ").ok(),
            Seg::L(x, y) => write!(s, "{x:.3} {y:.3} l ").ok(),
            Seg::C(a, b, c, d, e, f) => write!(s, "{a:.3} {b:.3} {c:.3} {d:.3} {e:.3} {f:.3} c ").ok(),
            Seg::Z => write!(s, "h ").ok(),
        };
    }
    s
}

/// "#AARRGGBB", "#RRGGBB" or "sc#a,r,g,b" (0–1) → (r, g, b, alpha), 0–1.
fn colour(s: &str) -> Option<(f64, f64, f64, f64)> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#') {
        let v = u32::from_str_radix(h, 16).ok()?;
        let (a, rgb) = match h.len() {
            8 => ((v >> 24) as f64 / 255.0, v & 0xFF_FFFF),
            6 => (1.0, v),
            _ => return None,
        };
        return Some((((rgb >> 16) & 255) as f64 / 255.0, ((rgb >> 8) & 255) as f64 / 255.0, (rgb & 255) as f64 / 255.0, a));
    }
    if let Some(sc) = s.strip_prefix("sc#") {
        let v: Vec<f64> = sc.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        return match v.as_slice() {
            [a, r, g, b] => Some((*r, *g, *b, *a)),
            [r, g, b] => Some((*r, *g, *b, 1.0)),
            _ => None,
        };
    }
    None
}

fn matrix(s: &str) -> Option<[f64; 6]> {
    let v: Vec<f64> = s.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|t| t.parse().ok()).collect();
    (v.len() == 6).then(|| [v[0], v[1], v[2], v[3], v[4], v[5]])
}

// ---------------------------------------------------------------- fonts

/// Undoes XPS font obfuscation: the first 32 bytes are XORed with the GUID in the file name.
fn deobfuscate(name: &str, data: &mut [u8]) {
    let file = name.rsplit('/').next().unwrap_or(name);
    let hex: Vec<u8> = file.chars().filter(|c| c.is_ascii_hexdigit()).take(32).filter_map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    if hex.len() < 32 || data.len() < 32 {
        return;
    }
    let key: Vec<u8> = (0..16).map(|i| hex[i * 2] * 16 + hex[i * 2 + 1]).collect();
    for i in 0..16 {
        data[i] ^= key[15 - i];
        data[i + 16] ^= key[15 - i];
    }
}

struct FontRes {
    name: String,
    data: Vec<u8>,
    upem: f64,
    used: BTreeMap<u16, String>,
}

// ---------------------------------------------------------------- pages

struct Page<'a> {
    zip: &'a HashMap<String, Vec<u8>>,
    path: String,
    content: String,
    keys: HashMap<String, El>,
}

struct Shared {
    fonts: HashMap<String, FontRes>,
    images: HashMap<String, Option<ObjectId>>,
    alphas: BTreeMap<u32, String>,
    xobjects: Dictionary,
    /// The page's gradients (PDF shadings).
    shadings: Dictionary,
}

impl Page<'_> {
    /// An attribute's value, or the element a "{StaticResource key}" points to.
    fn resource<'e>(&'e self, v: &str) -> Option<&'e El> {
        let key = v.trim().strip_prefix("{StaticResource")?.trim().trim_end_matches('}').trim();
        self.keys.get(key)
    }

    fn alpha(&mut self, sh: &mut Shared, a: f64) {
        if a < 0.999 {
            let k = (a.clamp(0.0, 1.0) * 1000.0).round() as u32;
            let n = sh.alphas.len();
            let name = sh.alphas.entry(k).or_insert_with(|| format!("GA{n}")).clone();
            let _ = write!(self.content, "/{name} gs ");
        }
    }

    fn transform(&mut self, el: &El) {
        let m = el.attr("RenderTransform").and_then(|v| self.resource(v).and_then(|r| r.attr("Matrix")).or(Some(v))).and_then(matrix).or_else(|| {
            el.kids.iter().find(|k| k.name.ends_with(".RenderTransform")).and_then(|k| k.kid("MatrixTransform")).and_then(|t| t.attr("Matrix")).and_then(matrix)
        });
        if let Some(m) = m {
            let _ = write!(self.content, "{:.5} {:.5} {:.5} {:.5} {:.3} {:.3} cm ", m[0], m[1], m[2], m[3], m[4], m[5]);
        }
    }

    fn clip(&mut self, el: &El) {
        let geo = el.attr("Clip").map(|v| match self.resource(v) {
            Some(g) => geometry_el(g),
            None => parse_path(v),
        });
        let geo = geo.or_else(|| el.kids.iter().find(|k| k.name.ends_with(".Clip")).and_then(|k| k.kid("PathGeometry")).map(geometry_el));
        if let Some((segs, nz)) = geo.filter(|g| !g.0.is_empty()) {
            let _ = write!(self.content, "{}{} n ", path_ops(&segs), if nz { "W" } else { "W*" });
        }
    }

    fn walk(&mut self, doc: &mut Document, sh: &mut Shared, el: &El, depth: usize) {
        if depth > 64 {
            return;
        }
        match el.name.as_str() {
            "Canvas" => {
                self.content.push_str("q ");
                self.transform(el);
                self.clip(el);
                self.alpha(sh, el.num("Opacity").unwrap_or(1.0));
                for k in &el.kids {
                    self.walk(doc, sh, k, depth + 1);
                }
                self.content.push_str("Q ");
            }
            "Path" => self.path(doc, sh, el),
            "Glyphs" => self.glyphs(doc, sh, el),
            n if n.ends_with(".Resources") => {}
            _ => {
                for k in &el.kids {
                    self.walk(doc, sh, k, depth + 1);
                }
            }
        }
    }

    /// A brush: Some((r, g, b, alpha)) for solid ones (gradients use their first stop), or
    /// an image brush element.
    fn brush<'e>(&'e self, el: &'e El, attr: &str) -> (Option<(f64, f64, f64, f64)>, Option<&'e El>) {
        let el_b = match el.attr(attr) {
            Some(v) => match self.resource(v) {
                Some(r) => Some(r),
                None => return (colour(v), None),
            },
            None => el.kids.iter().find(|k| k.name.ends_with(&format!(".{attr}"))).and_then(|k| k.kids.first()),
        };
        let Some(b) = el_b else { return (None, None) };
        let op = b.num("Opacity").unwrap_or(1.0);
        match b.name.as_str() {
            "SolidColorBrush" => (b.attr("Color").and_then(colour).map(|(r, g, bl, a)| (r, g, bl, a * op)), None),
            "ImageBrush" => (None, Some(b)),
            // Gradients: drawn as shadings by `path`; their first colour serves text.
            _ => {
                let stop = b.kids.iter().flat_map(|k| k.kids.iter().chain(std::iter::once(k))).find(|k| k.name == "GradientStop");
                (stop.and_then(|s| s.attr("Color")).and_then(colour).map(|(r, g, bl, a)| (r, g, bl, a * op)), b.name.ends_with("GradientBrush").then_some(b))
            }
        }
    }

    /// A linear or radial gradient as a shading; returns the operators that paint it
    /// (`/ShN sh`, after any transform the brush needs).
    fn gradient(&mut self, doc: &mut Document, sh: &mut Shared, b: &El) -> Option<String> {
        let mut stops: Vec<(f64, (f64, f64, f64))> = b
            .kids
            .iter()
            .flat_map(|k| if k.name == "GradientStop" { vec![k] } else { k.kids.iter().filter(|s| s.name == "GradientStop").collect() })
            .filter_map(|s| Some((s.num("Offset").unwrap_or(0.0).clamp(0.0, 1.0), s.attr("Color").and_then(colour).map(|c| (c.0, c.1, c.2))?)))
            .collect();
        if stops.is_empty() {
            return None;
        }
        stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        if stops.len() == 1 {
            stops.push((1.0, stops[0].1));
        }
        let c = |v: (f64, f64, f64)| vec![Object::Real(v.0 as f32), Object::Real(v.1 as f32), Object::Real(v.2 as f32)];
        let pieces: Vec<Object> = stops.windows(2).map(|w| Object::Dictionary(dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "C0" => c(w[0].1), "C1" => c(w[1].1), "N" => 1 })).collect();
        // Before the first stop and after the last, the end colours continue.
        let (first, last) = (stops[0].0, stops[stops.len() - 1].0);
        let function = if pieces.len() == 1 {
            pieces[0].clone()
        } else {
            let bounds: Vec<Object> = stops[1..stops.len() - 1].iter().map(|s| Object::Real(s.0 as f32)).collect();
            let encode: Vec<Object> = (0..pieces.len()).flat_map(|_| [Object::Integer(0), Object::Integer(1)]).collect();
            Object::Dictionary(dictionary! { "FunctionType" => 3, "Domain" => vec![Object::Real(first as f32), Object::Real(last as f32)], "Functions" => pieces, "Bounds" => bounds, "Encode" => encode })
        };
        let pt = |v: Option<&str>| -> Option<(f64, f64)> {
            let n: Vec<f64> = v?.split(|ch: char| ch == ',' || ch.is_whitespace()).filter_map(|t| t.parse().ok()).collect();
            (n.len() == 2).then(|| (n[0], n[1]))
        };
        let mut pre = String::new();
        let shading = if b.name == "LinearGradientBrush" {
            let (a, z) = (pt(b.attr("StartPoint"))?, pt(b.attr("EndPoint"))?);
            // Offsets 0..1 run from StartPoint to EndPoint; the stops' range is mapped onto that.
            let p = |t: f64| (a.0 + (z.0 - a.0) * t, a.1 + (z.1 - a.1) * t);
            let (s0, s1) = (p(first), p(last));
            dictionary! { "ShadingType" => 2, "ColorSpace" => "DeviceRGB", "Coords" => vec![Object::Real(s0.0 as f32), Object::Real(s0.1 as f32), Object::Real(s1.0 as f32), Object::Real(s1.1 as f32)], "Function" => function, "Extend" => vec![true.into(), true.into()] }
        } else {
            let (cx, cy) = pt(b.attr("Center"))?;
            let (fx, fy) = pt(b.attr("GradientOrigin")).unwrap_or((cx, cy));
            let (rx, ry) = (b.num("RadiusX")?.max(1e-6), b.num("RadiusY")?.max(1e-6));
            // An ellipse is a circle scaled vertically.
            let k = ry / rx;
            let _ = write!(pre, "1 0 0 {k:.5} 0 {:.3} cm ", cy - cy * k);
            dictionary! { "ShadingType" => 3, "ColorSpace" => "DeviceRGB", "Coords" => vec![Object::Real(fx as f32), Object::Real((fy - cy) as f32 / k as f32 + cy as f32), 0.into(), Object::Real(cx as f32), Object::Real(cy as f32), Object::Real((rx * last) as f32)], "Function" => function, "Extend" => vec![true.into(), true.into()] }
        };
        let id = doc.add_object(shading);
        let name = format!("Sh{}", id.0);
        sh.shadings.set(name.as_bytes().to_vec(), Object::Reference(id));
        // The brush's own transform applies to the gradient.
        let m = b.attr("Transform").and_then(matrix).or_else(|| b.kids.iter().find(|k| k.name.ends_with(".Transform")).and_then(|k| k.kid("MatrixTransform")).and_then(|t| t.attr("Matrix")).and_then(matrix));
        let tm = m.map(|m| format!("{:.5} {:.5} {:.5} {:.5} {:.3} {:.3} cm ", m[0], m[1], m[2], m[3], m[4], m[5])).unwrap_or_default();
        Some(format!("{tm}{pre}/{name} sh"))
    }

    fn image(&mut self, doc: &mut Document, sh: &mut Shared, uri: &str) -> Option<String> {
        let key = resolve(&self.path, uri);
        if !sh.images.contains_key(&key) {
            let id = self.zip.get(&key).and_then(|data| {
                let png;
                let bytes: &[u8] = if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
                    // TIFF: re-encode as PNG.
                    let mut dec = tiff::decoder::Decoder::new(std::io::Cursor::new(data)).ok()?;
                    let (w, h) = dec.dimensions().ok()?;
                    let px = match dec.read_image().ok()? {
                        tiff::decoder::DecodingResult::U8(v) => v,
                        _ => return None,
                    };
                    let ch = px.len() / (w as usize * h as usize).max(1);
                    let img = match ch {
                        1 => image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, px)?),
                        3 => image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, px)?),
                        4 => image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, px)?),
                        _ => return None,
                    };
                    let mut out = Vec::new();
                    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
                    png = out;
                    &png
                } else {
                    data
                };
                crate::media::embed_image(doc, bytes).ok().map(|r| r.0)
            });
            sh.images.insert(key.clone(), id);
        }
        let id = (*sh.images.get(&key)?)?;
        let name = format!("Im{}", id.0);
        sh.xobjects.set(name.as_bytes().to_vec(), Object::Reference(id));
        Some(name)
    }

    fn path(&mut self, doc: &mut Document, sh: &mut Shared, el: &El) {
        let data = el.attr("Data").map(|v| match self.resource(v) {
            Some(g) => geometry_el(g),
            None => parse_path(v),
        });
        let (segs, nonzero) = data.or_else(|| el.kids.iter().find(|k| k.name == "Path.Data").and_then(|k| k.kid("PathGeometry")).map(geometry_el)).unwrap_or_default();
        if segs.is_empty() {
            return;
        }
        let ops = path_ops(&segs);
        self.content.push_str("q ");
        self.transform(el);
        self.clip(el);
        self.alpha(sh, el.num("Opacity").unwrap_or(1.0));
        let (mut fill, img) = self.brush(el, "Fill");
        let img = img.cloned();
        if let Some(g) = img.as_ref().filter(|b| b.name.ends_with("GradientBrush")) {
            if let Some(name) = self.gradient(doc, sh, g) {
                let _ = write!(self.content, "q {ops}{} n {name} Q ", if nonzero { "W" } else { "W*" });
                fill = None;
            }
        }
        if let Some(b) = img.filter(|b| b.name == "ImageBrush") {
            // The picture fills its viewport, clipped to the path.
            let vp: Vec<f64> = b.attr("Viewport").unwrap_or("").split(|c: char| c == ',' || c.is_whitespace()).filter_map(|t| t.parse().ok()).collect();
            if let (Some(src), [x, y, w, h]) = (b.attr("ImageSource"), vp.as_slice()) {
                if let Some(name) = self.image(doc, sh, src) {
                    let _ = write!(self.content, "q {ops}{} n ", if nonzero { "W" } else { "W*" });
                    let _ = write!(self.content, "{w:.3} 0 0 {:.3} {x:.3} {:.3} cm /{name} Do Q ", -h, y + h);
                }
            }
        }
        let stroke = self.brush(el, "Stroke").0;
        let width = el.num("StrokeThickness").unwrap_or(1.0);
        if let Some((r, g, b, a)) = fill {
            self.content.push_str("q ");
            self.alpha(sh, a);
            let _ = write!(self.content, "{r:.4} {g:.4} {b:.4} rg {ops}{} Q ", if nonzero { "f" } else { "f*" });
        }
        if let Some((r, g, b, a)) = stroke {
            self.content.push_str("q ");
            self.alpha(sh, a);
            let join = match el.attr("StrokeLineJoin") {
                Some("Round") => 1,
                Some("Bevel") => 2,
                _ => 0,
            };
            let cap = match el.attr("StrokeStartLineCap") {
                Some("Round") => 1,
                Some("Square") => 2,
                _ => 0,
            };
            let _ = write!(self.content, "{r:.4} {g:.4} {b:.4} RG {width:.3} w {join} j {cap} J {ops}S Q ");
        }
        self.content.push_str("Q ");
    }

    fn glyphs(&mut self, _doc: &mut Document, sh: &mut Shared, el: &El) {
        let (Some(uri), Some(size)) = (el.attr("FontUri"), el.num("FontRenderingEmSize")) else { return };
        let key = resolve(&self.path, uri);
        if !sh.fonts.contains_key(&key) {
            let Some(mut data) = self.zip.get(&key).cloned() else { return };
            if key.ends_with(".odttf") || ttf_parser::Face::parse(&data, 0).is_err() {
                deobfuscate(&key, &mut data);
            }
            let Ok(face) = ttf_parser::Face::parse(&data, 0) else { return };
            let upem = face.units_per_em() as f64;
            let n = sh.fonts.len();
            sh.fonts.insert(key.clone(), FontRes { name: format!("XF{n}"), data, upem, used: BTreeMap::new() });
        }
        let fill = self.brush(el, "Fill").0.unwrap_or((0.0, 0.0, 0.0, 1.0));
        self.content.push_str("q ");
        self.transform(el);
        self.clip(el);
        self.alpha(sh, el.num("Opacity").unwrap_or(1.0) * fill.3);
        let face = sh.fonts.get(&key).and_then(|f| ttf_parser::Face::parse(&f.data, 0).ok().map(|_| ()));
        let (Some(font), Some(())) = (sh.fonts.get_mut(&key), face) else {
            self.content.push_str("Q ");
            return;
        };
        let Ok(face) = ttf_parser::Face::parse(&font.data, 0) else { return };
        let text: Vec<char> = el.attr("UnicodeString").map(|s| s.strip_prefix("{}").unwrap_or(s).chars().collect()).unwrap_or_default();
        // Indices: "[(c:g)]gid[,advance[,uOffset[,vOffset]]];…"
        let entries: Vec<(Option<u16>, Option<f64>, f64, f64)> = el
            .attr("Indices")
            .unwrap_or("")
            .split(';')
            .map(|e| {
                let e = e.rsplit(')').next().unwrap_or(e);
                let p: Vec<&str> = e.split(',').collect();
                let num = |i: usize| p.get(i).and_then(|v| v.trim().parse::<f64>().ok());
                (p.first().and_then(|g| g.trim().parse().ok()), num(1), num(2).unwrap_or(0.0), num(3).unwrap_or(0.0))
            })
            .collect();
        let count = text.len().max(if el.attr("Indices").is_some_and(|s| !s.trim().is_empty()) { entries.len() } else { 0 });
        let (mut x, y0) = (el.num("OriginX").unwrap_or(0.0), el.num("OriginY").unwrap_or(0.0));
        let _ = write!(self.content, "{:.4} {:.4} {:.4} rg BT /{} 1 Tf ", fill.0, fill.1, fill.2, font.name);
        for i in 0..count {
            let (gid, adv, uo, vo) = entries.get(i).cloned().unwrap_or((None, None, 0.0, 0.0));
            let ch = text.get(i).copied();
            let Some(gid) = gid.or_else(|| ch.and_then(|c| face.glyph_index(c)).map(|g| g.0)) else { continue };
            if let Some(c) = ch {
                font.used.entry(gid).or_insert_with(|| c.to_string());
            } else {
                font.used.entry(gid).or_default();
            }
            let gx = x + uo * size / 100.0;
            let gy = y0 - vo * size / 100.0;
            let _ = write!(self.content, "{size:.3} 0 0 {:.3} {gx:.3} {gy:.3} Tm <{gid:04X}> Tj ", -size);
            let advance = adv.unwrap_or_else(|| face.glyph_hor_advance(ttf_parser::GlyphId(gid)).unwrap_or(0) as f64 * 100.0 / font.upem);
            x += advance * size / 100.0;
        }
        self.content.push_str("ET Q ");
    }
}

/// The font as a Type 0 / CIDFontType2 with the glyph ids as character codes, a ToUnicode map
/// and widths for the glyphs used.
fn embed_font(doc: &mut Document, f: &FontRes) -> Option<ObjectId> {
    let face = ttf_parser::Face::parse(&f.data, 0).ok()?;
    let scale = 1000.0 / f.upem;
    let base = face
        .names()
        .into_iter()
        .find(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
        .and_then(|n| n.to_string())
        .unwrap_or_else(|| f.name.clone())
        .replace([' ', '/', '(', ')', '[', ']', '<', '>', '{', '}', '%'], "");
    let bb = face.global_bounding_box();
    let mut file = Stream::new(dictionary! { "Length1" => f.data.len() as i64 }, f.data.clone());
    let _ = file.compress();
    let file = doc.add_object(file);
    let desc = doc.add_object(dictionary! {
        "Type" => "FontDescriptor", "FontName" => Object::Name(base.as_bytes().to_vec()), "Flags" => 4,
        "FontBBox" => vec![(bb.x_min as f64 * scale).into(), (bb.y_min as f64 * scale).into(), (bb.x_max as f64 * scale).into(), (bb.y_max as f64 * scale).into()],
        "ItalicAngle" => 0, "Ascent" => (face.ascender() as f64 * scale) as i64, "Descent" => (face.descender() as f64 * scale) as i64,
        "CapHeight" => (face.capital_height().unwrap_or(face.ascender()) as f64 * scale) as i64, "StemV" => 80, "FontFile2" => file,
    });
    let widths: Vec<Object> = f.used.keys().flat_map(|g| [Object::Integer(*g as i64), Object::Array(vec![Object::Real((face.glyph_hor_advance(ttf_parser::GlyphId(*g)).unwrap_or(0) as f64 * scale) as f32)])]).collect();
    let cid = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => Object::Name(base.as_bytes().to_vec()),
        "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
        "FontDescriptor" => desc, "CIDToGIDMap" => "Identity", "W" => widths,
    });
    let mut cmap = String::from("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def /CMapName /Adobe-Identity-UCS def /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange\n");
    let pairs: Vec<(&u16, &String)> = f.used.iter().filter(|(_, t)| !t.is_empty()).collect();
    for chunk in pairs.chunks(100) {
        let _ = writeln!(cmap, "{} beginbfchar", chunk.len());
        for (g, t) in chunk {
            let hex: String = t.encode_utf16().map(|u| format!("{u:04X}")).collect();
            let _ = writeln!(cmap, "<{g:04X}> <{hex}>");
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap CMapName currentdict /CMap defineresource pop end end");
    let mut tu = Stream::new(Dictionary::new(), cmap.into_bytes());
    let _ = tu.compress();
    let tu = doc.add_object(tu);
    Some(doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => Object::Name(base.as_bytes().to_vec()),
        "Encoding" => "Identity-H", "DescendantFonts" => vec![cid.into()], "ToUnicode" => tu,
    }))
}

/// Converts an XPS or OpenXPS document to PDF.
pub fn xps_to_pdf(data: &[u8]) -> Result<Document> {
    let zip = zip_entries(data)?;
    let pages = page_list(&zip);
    if pages.is_empty() {
        return Err(bad("No pages in this XPS file"));
    }
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut sh = Shared { fonts: HashMap::new(), images: HashMap::new(), alphas: BTreeMap::new(), xobjects: Dictionary::new(), shadings: Dictionary::new() };
    let mut made: Vec<(ObjectId, f64, f64, Dictionary, Dictionary)> = Vec::new();
    for path in &pages {
        let Some(root) = zip.get(path).and_then(|b| parse_xml(b)) else { continue };
        let (w, h) = (root.num("Width").unwrap_or(816.0), root.num("Height").unwrap_or(1056.0));
        // Resources with x:Key (geometries, brushes, transforms) anywhere on the page.
        let mut keys = HashMap::new();
        fn collect(el: &El, keys: &mut HashMap<String, El>) {
            for k in &el.kids {
                if let Some(key) = k.attr("Key") {
                    keys.insert(key.to_string(), k.clone());
                }
                collect(k, keys);
            }
        }
        collect(&root, &mut keys);
        let mut pg = Page { zip: &zip, path: path.clone(), content: String::new(), keys };
        // XPS units are 1/96 inch with y down.
        let _ = write!(pg.content, "0.75 0 0 -0.75 0 {:.3} cm ", h * 0.75);
        sh.xobjects = Dictionary::new();
        sh.shadings = Dictionary::new();
        for k in &root.kids {
            pg.walk(&mut doc, &mut sh, k, 0);
        }
        let content = doc.add_object(Stream::new(Dictionary::new(), pg.content.into_bytes()));
        made.push((content, w * 0.75, h * 0.75, sh.xobjects.clone(), sh.shadings.clone()));
    }
    // Fonts and transparency states are shared by every page.
    let mut font_dict = Dictionary::new();
    for f in sh.fonts.values() {
        if let Some(id) = embed_font(&mut doc, f) {
            font_dict.set(f.name.as_bytes().to_vec(), Object::Reference(id));
        }
    }
    let mut gs = Dictionary::new();
    for (k, name) in &sh.alphas {
        let a = *k as f32 / 1000.0;
        gs.set(name.as_bytes().to_vec(), Object::Dictionary(dictionary! { "Type" => "ExtGState", "ca" => a, "CA" => a }));
    }
    let mut kids = Vec::new();
    for (content, w, h, xobj, shadings) in made {
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)],
            "Resources" => dictionary! { "Font" => font_dict.clone(), "XObject" => xobj, "ExtGState" => gs.clone(), "Shading" => shadings },
        });
        kids.push(Object::Reference(page));
    }
    let n = kids.len() as i64;
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => n }));
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_syntax_and_arcs() {
        let (s, nz) = parse_path("F1 M 10,10 L 110,10 110,60 h -100 Z m 5 5 c 1 1 2 2 3 3");
        assert!(nz);
        assert_eq!(s[0], Seg::M(10.0, 10.0));
        assert_eq!(s[2], Seg::L(110.0, 60.0));
        assert_eq!(s[3], Seg::L(10.0, 60.0));
        assert_eq!(s[4], Seg::Z);
        assert_eq!(s[5], Seg::M(15.0, 15.0));
        assert_eq!(s[6], Seg::C(16.0, 16.0, 17.0, 17.0, 18.0, 18.0));
        // A half circle ends exactly at its end point.
        let (a, _) = parse_path("M 0,0 A 50,50 0 0 1 100,0");
        assert!(matches!(a.last(), Some(Seg::C(.., x, y)) if (*x - 100.0).abs() < 1e-9 && y.abs() < 1e-9));
        assert_eq!(colour("#80FF0000"), Some((1.0, 0.0, 0.0, 128.0 / 255.0)));
        assert_eq!(colour("sc#1,0,0.5,1"), Some((0.0, 0.5, 1.0, 1.0)));
        assert_eq!(resolve("Documents/1/FixedDoc.fdoc", "Pages/1.fpage"), "documents/1/pages/1.fpage");
        assert_eq!(resolve("Documents/1/Pages/1.fpage", "../../../Resources/f.odttf"), "resources/f.odttf");
    }

    #[cfg(windows)]
    #[test]
    fn an_xps_package_becomes_a_pdf_with_real_text() {
        let font = std::fs::read("C:/Windows/Fonts/arial.ttf").expect("Arial");
        // Obfuscate the font the way XPS writers do, under a GUID name.
        let guid = "0B1C2D3E-4F50-6172-8394-A5B6C7D8E9F0";
        let mut odttf = font.clone();
        deobfuscate(&format!("{guid}.odttf"), &mut odttf); // XOR is its own inverse
        let page = format!(
            r##"<FixedPage xmlns="http://schemas.microsoft.com/xps/2005/06" Width="400" Height="200" xml:lang="en">
  <Path Data="M 10,10 L 110,10 110,60 10,60 Z" Fill="#FFFF0000" />
  <Canvas RenderTransform="1,0,0,1,0,100"><Path Stroke="#FF0000FF" StrokeThickness="4" Data="M 10,10 L 200,10" /></Canvas>
  <Path Data="M 250,10 L 390,10 390,90 250,90 Z"><Path.Fill><LinearGradientBrush MappingMode="Absolute" StartPoint="250,0" EndPoint="390,0"><LinearGradientBrush.GradientStops><GradientStop Color="#FF00FF00" Offset="0" /><GradientStop Color="#FF0000FF" Offset="1" /></LinearGradientBrush.GradientStops></LinearGradientBrush></Path.Fill></Path>
  <Glyphs FontUri="/Resources/{guid}.odttf" FontRenderingEmSize="24" OriginX="150" OriginY="50" UnicodeString="Katol L6" Fill="#FF000000" />
</FixedPage>"##
        );
        let mut z = crate::office::Zip::new();
        z.add("_rels/.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="http://schemas.microsoft.com/xps/2005/06/fixedrepresentation" Target="/FixedDocSeq.fdseq" Id="R0" /></Relationships>"#).unwrap();
        z.add("FixedDocSeq.fdseq", br#"<FixedDocumentSequence xmlns="http://schemas.microsoft.com/xps/2005/06"><DocumentReference Source="Documents/1/FixedDoc.fdoc" /></FixedDocumentSequence>"#).unwrap();
        z.add("Documents/1/FixedDoc.fdoc", br#"<FixedDocument xmlns="http://schemas.microsoft.com/xps/2005/06"><PageContent Source="Pages/1.fpage" /></FixedDocument>"#).unwrap();
        z.add("Documents/1/Pages/1.fpage", page.as_bytes()).unwrap();
        z.add(&format!("Resources/{guid}.odttf"), &odttf).unwrap();
        let xps = z.finish();
        let doc = xps_to_pdf(&xps).unwrap();
        let mut bytes = Vec::new();
        doc.clone().save_to(&mut bytes).unwrap();
        let doc = Document::load_mem(&bytes).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
        assert!(crate::text::page_text(&doc, 1).contains("Katol L6"), "{}", crate::text::page_text(&doc, 1));
        let img = crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        // 400 × 200 XPS units = 300 × 150 pt; the red box covers (7.5..82.5, 7.5..45) pt.
        let px = |x: usize, y: usize| &img.rgba[(y * img.width as usize + x) * 4..][..3];
        assert_eq!(img.width, 300);
        assert!(px(40, 25)[0] > 200 && px(40, 25)[1] < 60, "{:?}", px(40, 25));
        // The blue line, moved down 100 units by its canvas: y = 110 units = 82.5 pt.
        assert!(px(60, 82)[2] > 200 && px(60, 82)[0] < 60, "{:?}", px(60, 82));
        // The gradient runs green (left, x = 250 units) to blue (right, 390 units).
        let (l, r) = (px(192, 37), px(290, 37));
        assert!(l[1] > 180 && l[2] < 80 && r[2] > 180 && r[1] < 80, "{l:?} {r:?}");
    }
}
