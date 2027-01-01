//! Text recognition built into Glyphbind: PP-OCRv6 (PaddleOCR) run by rten, all in Rust, so OCR
//! needs no other program and works on Android. One model finds the lines of text, the other
//! reads each line. Models and licences: assets/ocr/README.md.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use crate::error::{GlyphbindError, Result};
use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use std::sync::{Arc, OnceLock};

/// A word read from a picture.
#[derive(Debug, Clone)]
pub struct Word {
    pub text: String,
    /// In pixels: left, top, right, bottom.
    pub bbox: [f32; 4],
    /// 0-100.
    pub confidence: f32,
    /// Number of its line, in reading order.
    pub line: u32,
    /// Degrees its text is turned: 0, 90 (reads up the page) or 270 (reads down it).
    pub turn: u16,
}

/// An RGB picture, 3 bytes a pixel.
pub struct Picture {
    pub rgb: Vec<u8>,
    pub w: usize,
    pub h: usize,
}

struct Models {
    det: Model,
    rec: Model,
    chars: Vec<&'static str>,
}

/// A line found: its box, and how much it falls for each pixel to the right (a tilted scan).
struct Line {
    bbox: [f32; 4],
    slope: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Turn {
    None,
    /// Read from bottom to top (an axis title).
    Up,
    /// Read from top to bottom (a margin note).
    Down,
    Over,
}

/// The longer side pages are shrunk to for finding lines. (On 30 papers 960 lost words and 2000
/// was slower without finding more.)
const FIND_SIDE: f32 = 1280.0;
/// Readings less sure than this are specks and drawings, not words.
const MIN_CONFIDENCE: f32 = 40.0;

fn err(e: impl std::fmt::Display) -> GlyphbindError {
    GlyphbindError::InvalidArgument(format!("Text recognition failed: {e}"))
}

/// The models for whole pages, or for the labels in pictures (scale bars).
///
/// Computers read pages with the larger model: on 30 scanned pages it got 95.5 % of the words and
/// 83 % of the numbers right, the tiny one 94 % and 78 %, in 3 s a page instead of 1. On scale
/// bars the tiny one is the better reader (the larger one lost two bars of 42). Phones do
/// everything with the tiny one (4 MB instead of 21).
fn models(pages: bool) -> Result<&'static Models> {
    type Loaded = OnceLock<std::result::Result<Models, String>>;
    static LABELS: Loaded = OnceLock::new();
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if pages {
        static PAGES: Loaded = OnceLock::new();
        return load(&PAGES, include_bytes!("../assets/ocr/rec-large.onnx"), include_str!("../assets/ocr/characters-large.txt"));
    }
    let _ = pages;
    load(&LABELS, include_bytes!("../assets/ocr/rec.onnx"), include_str!("../assets/ocr/characters.txt"))
}

/// The models that read pages and labels here, by the characters they know.
pub fn model_names() -> Result<[String; 2]> {
    let name = |m: &Models| match m.chars.len() {
        n if n > 10_000 => format!("PP-OCRv6 small ({n} characters)"),
        n => format!("PP-OCRv6 tiny ({n} characters)"),
    };
    Ok([name(models(true)?), name(models(false)?)])
}

fn load(slot: &'static OnceLock<std::result::Result<Models, String>>, rec: &'static [u8], characters: &'static str) -> Result<&'static Models> {
    slot.get_or_init(|| {
        let load = |b: &'static [u8]| Model::load_static_slice(b).map_err(|e| e.to_string());
        // Class 0 is "nothing"; after the listed characters comes the space.
        let mut chars = vec![""];
        chars.extend(characters.split('\n').map(|c| c.trim_end_matches('\r')));
        chars.push(" ");
        Ok(Models { det: load(include_bytes!("../assets/ocr/det.onnx"))?, rec: load(rec)?, chars })
    })
    .as_ref()
    .map_err(err)
}

impl Picture {
    pub fn from_png(png: &[u8]) -> Result<Self> {
        let i = image::load_from_memory(png).map_err(err)?.into_rgb8();
        Ok(Picture { w: i.width() as usize, h: i.height() as usize, rgb: i.into_raw() })
    }

    pub fn from_page(p: &crate::render::RenderedPage) -> Self {
        Picture { rgb: p.rgba.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect(), w: p.width as usize, h: p.height as usize }
    }
}

/// Every word on a page, line by line in reading order.
pub fn read(pic: &Picture) -> Result<Vec<Word>> {
    Ok(read_with(pic, true)?.0)
}

/// As [`read`], with the share of the lines that could not be read (0 to 1). Of pages in a script
/// these models do not know it was 0.67 to 0.97 (Korean, Russian, Arabic), of others 0.02 to 0.19.
pub fn read_page(pic: &Picture) -> Result<(Vec<Word>, f32)> {
    read_with(pic, true)
}

/// Every word in a picture or a part of one: labels, scale bars.
pub fn read_labels(pic: &Picture) -> Result<Vec<Word>> {
    Ok(read_with(pic, false)?.0)
}

fn read_with(pic: &Picture, pages: bool) -> Result<(Vec<Word>, f32)> {
    if pic.w < 8 || pic.h < 8 {
        return Ok((vec![], 0.0));
    }
    let m = models(pages)?;
    let lines = in_reading_order(find_lines(m, pic)?);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found = std::sync::Mutex::new(Ok(Vec::new()));
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8).min(lines.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let one = Arc::new(ThreadPool::with_num_threads(1));
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(l) = lines.get(i) else { break };
                    let r = read_line(m, pic, l, i as u32, &one);
                    let mut f = found.lock().unwrap();
                    match (r, f.as_mut()) {
                        (Ok(words), Ok(all)) => all.extend(words),
                        (Err(e), Ok(_)) => *f = Err(e),
                        _ => break,
                    }
                }
            });
        }
    });
    let mut out: Vec<Word> = found.into_inner().unwrap()?;
    out.sort_by_key(|w| w.line); // stable: words stay in the order of their line
    out.retain(|w| w.confidence >= MIN_CONFIDENCE);
    // Lines long enough to be text, and how much of them is words read with some certainty.
    let (mut all, mut sure) = (0.0, 0.0);
    for (i, l) in lines.iter().enumerate().filter(|(_, l)| l.bbox[2] - l.bbox[0] > 6.0 * (l.bbox[3] - l.bbox[1])) {
        let wide = |b: &[f32; 4]| b[2] - b[0];
        all += wide(&l.bbox);
        sure += out.iter().filter(|w| w.line == i as u32 && w.confidence >= 75.0).map(|w| wide(&w.bbox)).sum::<f32>().min(wide(&l.bbox));
    }
    Ok((out, if all > 0.0 { 1.0 - sure / all } else { 0.0 }))
}

/// The box drawn in to the letters themselves: a scale bar just under its label must not lie
/// inside the label's box. Unchanged where the background is too uneven to tell.
pub fn to_the_ink(pic: &Picture, b: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (b[0].max(0.0) as usize, b[1].max(0.0) as usize);
    let (x1, y1) = ((b[2].max(0.0).ceil() as usize).min(pic.w), (b[3].max(0.0).ceil() as usize).min(pic.h));
    if x1 < x0 + 4 || y1 < y0 + 6 {
        return b;
    }
    let v = |x: usize, y: usize| pic.rgb[(y * pic.w + x) * 3..][..3].iter().map(|c| *c as i32).sum::<i32>() / 3;
    // The background: the commonest shade in the box.
    let mut shades = [0u32; 16];
    (y0..y1).for_each(|y| (x0..x1).for_each(|x| shades[(v(x, y) / 16) as usize] += 1));
    let paper = (0..16).max_by_key(|i| shades[*i]).unwrap_or(0) as i32 * 16 + 8;
    let ink = |x: usize, y: usize| (v(x, y) - paper).abs() > 80;
    let rows: Vec<bool> = (y0..y1).map(|y| (x0..x1).any(|x| ink(x, y))).collect();
    // From the middle row to the first clear gap above and below (the dot of an i is nearer).
    let (gap, mid) = ((rows.len() / 12).max(1), rows.len() / 2);
    let reach = |step: isize| {
        let (mut at, mut last, mut clear) = (mid as isize, mid as isize, 0);
        while at >= 0 && at < rows.len() as isize && clear <= gap {
            if rows[at as usize] {
                (last, clear) = (at, 0);
            } else {
                clear += 1;
            }
            at += step;
        }
        last as usize
    };
    let (top, bottom) = (reach(-1), reach(1));
    if bottom < top + 4 {
        return b;
    }
    let col = |x: &usize| (y0 + top..=y0 + bottom).any(|y| ink(*x, y));
    let (left, right) = ((x0..x1).find(col).unwrap_or(x0), (x0..x1).rev().find(col).unwrap_or(x1 - 1));
    [left as f32, (y0 + top) as f32, right as f32 + 1.0, (y0 + bottom) as f32 + 1.0]
}

/// Degrees the page must turn clockwise to read upright (0, 90, 180 or 270), from its longest
/// lines read both ways; None when there is too little text to tell.
pub fn orientation(pic: &Picture) -> Result<Option<i64>> {
    let m = models(false)?;
    let mut lines = find_lines(m, pic)?;
    let long = |l: &Line| (l.bbox[2] - l.bbox[0]).max(l.bbox[3] - l.bbox[1]);
    lines.sort_by(|a, b| long(b).total_cmp(&long(a)));
    lines.truncate(9);
    if lines.len() < 3 {
        return Ok(None);
    }
    let tall = lines.iter().filter(|l| is_tall(l)).count() * 2 > lines.len();
    let (a, b) = if tall { (Turn::Up, Turn::Down) } else { (Turn::None, Turn::Over) };
    let pool = Arc::new(ThreadPool::with_num_threads(std::thread::available_parallelism().map_or(2, |n| n.get()).min(8)));
    let mut votes = 0i32;
    let mut sure = 0.0;
    for l in lines.iter().filter(|l| is_tall(l) == tall) {
        let (x, y) = (sureness(&words(m, pic, l, 0, a, &pool)?), sureness(&words(m, pic, l, 0, b, &pool)?));
        votes += if x >= y { 1 } else { -1 };
        sure += x.max(y) / lines.len() as f32;
    }
    if votes.abs() < 2 || sure < 60.0 {
        return Ok(None);
    }
    Ok(Some(match (tall, votes > 0) {
        (false, true) => 0,
        (false, false) => 180,
        (true, true) => 90,
        (true, false) => 270,
    }))
}

fn is_tall(l: &Line) -> bool {
    l.bbox[3] - l.bbox[1] > 1.5 * (l.bbox[2] - l.bbox[0])
}

/// Mean confidence of a reading, each character counting once.
fn sureness(v: &[Word]) -> f32 {
    v.iter().map(|w| w.confidence * w.text.chars().count() as f32).sum::<f32>() / v.iter().map(|w| w.text.chars().count()).sum::<usize>().max(1) as f32
}

fn read_line(m: &Models, pic: &Picture, l: &Line, i: u32, pool: &Arc<ThreadPool>) -> Result<Vec<Word>> {
    if !is_tall(l) {
        return words(m, pic, l, i, Turn::None, pool);
    }
    // One tall letter is not sideways text.
    let [x0, y0, x1, y1] = l.bbox;
    let (a, b) = (words(m, pic, l, i, Turn::Up, pool)?, words(m, pic, l, i, Turn::Down, pool)?);
    let best = if sureness(&a) >= sureness(&b) { a } else { b };
    if y1 - y0 < 3.0 * (x1 - x0) {
        let c = words(m, pic, l, i, Turn::None, pool)?;
        if sureness(&c) > sureness(&best) {
            return Ok(c);
        }
    }
    Ok(best)
}

/// Lines below one another make a block (a column, a caption); blocks are read left to right,
/// top to bottom.
fn in_reading_order(mut lines: Vec<Line>) -> Vec<Line> {
    lines.sort_by(|a, b| a.bbox[1].total_cmp(&b.bbox[1]));
    let mut blocks: Vec<Vec<Line>> = Vec::new();
    for l in lines {
        let [x0, y0, x1, y1] = l.bbox;
        let h = y1 - y0;
        let under = blocks.iter().position(|b| {
            let p = &b[b.len() - 1].bbox;
            let (w, both) = ((x1 - x0).min(p[2] - p[0]), x1.min(p[2]) - x0.max(p[0]));
            both > 0.5 * w && y0 - p[3] < 1.5 * h && y0 > p[1] && (h / (p[3] - p[1])).clamp(0.5, 2.0) == h / (p[3] - p[1])
                // A wide line under one column of several is not part of that column.
                && (x1 - x0) < 1.6 * b.iter().map(|q| q.bbox[2] - q.bbox[0]).fold(0.0, f32::max)
        });
        match under {
            Some(i) => blocks[i].push(l),
            None => blocks.push(vec![l]),
        }
    }
    let frame = |b: &Vec<Line>| b.iter().fold([f32::MAX, f32::MAX, 0.0f32, 0.0f32], |f, l| [f[0].min(l.bbox[0]), f[1].min(l.bbox[1]), f[2].max(l.bbox[2]), f[3].max(l.bbox[3])]);
    let mut left: Vec<([f32; 4], Vec<Line>)> = blocks.into_iter().map(|b| (frame(&b), b)).collect();
    let mut out = Vec::new();
    // Next is the topmost block with nothing unread to its left beside it.
    while !left.is_empty() {
        let mut k = (0..left.len()).min_by(|&a, &b| left[a].0[1].total_cmp(&left[b].0[1])).unwrap_or(0);
        for _ in 0..left.len() {
            let f = left[k].0;
            match (0..left.len()).filter(|&j| j != k && left[j].0[2] <= f[0] + 0.1 * (f[2] - f[0]) && left[j].0[1] < f[3] && left[j].0[3] > f[1]).min_by(|&a, &b| left[a].0[1].total_cmp(&left[b].0[1])) {
                Some(j) => k = j,
                None => break,
            }
        }
        out.extend(left.remove(k).1);
    }
    out
}

/// The lines of text: the first model marks where text is; each connected mark is a line.
fn find_lines(m: &Models, pic: &Picture) -> Result<Vec<Line>> {
    let (w, h) = (pic.w, pic.h);
    let k = (FIND_SIDE / w.max(h) as f32).min(1.0);
    let fit = |n: usize| ((n as f32 * k / 32.0).round() as usize).max(1) * 32;
    let (dw, dh) = (fit(w), fit(h));
    let (sx, sy) = (w as f32 / dw as f32, h as f32 / dh as f32);
    let mut t = NdTensor::<f32, 4>::zeros([1, 3, dh, dw]);
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    for y in 0..dh {
        for x in 0..dw {
            let px = area(pic, x as f32 * sx, y as f32 * sy, sx, sy);
            for c in 0..3 {
                t[[0, c, y, x]] = (px[2 - c] / 255.0 - MEAN[c]) / STD[c]; // the model takes BGR
            }
        }
    }
    let map: NdTensor<f32, 4> = m.det.run_one(t.view().into(), None).map_err(err)?.try_into().map_err(|_| err("unexpected result"))?;
    let map = map.to_vec();
    if map.len() != dw * dh {
        return Err(err("unexpected size"));
    }
    let on = |i: usize| map[i] > 0.2;
    let mut seen = vec![false; map.len()];
    let mut lines = Vec::new();
    for start in 0..map.len() {
        if seen[start] || !on(start) {
            continue;
        }
        seen[start] = true;
        let mut todo = vec![start];
        let (mut x0, mut y0, mut x1, mut y1) = (dw, dh, 0, 0);
        let (mut sum, mut n, mut mx, mut my, mut mxx, mut mxy) = (0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
        while let Some(i) = todo.pop() {
            let (x, y) = (i % dw, i / dw);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            let (a, b) = (x as f64, y as f64);
            (sum, n, mx, my, mxx, mxy) = (sum + map[i] as f64, n + 1.0, mx + a, my + b, mxx + a * a, mxy + a * b);
            for b in y.saturating_sub(1)..(y + 2).min(dh) {
                for a in x.saturating_sub(1)..(x + 2).min(dw) {
                    let j = b * dw + a;
                    if !seen[j] && on(j) {
                        seen[j] = true;
                        todo.push(j);
                    }
                }
            }
        }
        if n < 10.0 || sum / n < 0.45 {
            continue;
        }
        let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        // The tilt of a long line (a scan laid down crooked): the line through its marks.
        let slope = if bw > 6.0 * (n as f32 / bw) { ((mxy - mx * my / n) / (mxx - mx * mx / n).max(1e-6)) as f32 } else { 0.0 };
        let slope = if slope.abs() < 0.12 { slope } else { 0.0 };
        let th = (bh - slope.abs() * bw).max(3.0);
        // The marks are thinner than the text: grow them back.
        let d = bw * th * 1.4 / (2.0 * (bw + th));
        let (cx, cy) = ((x0 + x1 + 1) as f32 / 2.0, (y0 + y1 + 1) as f32 / 2.0);
        let (hw, hh) = (bw / 2.0 + d, th / 2.0 + d);
        lines.push(Line { bbox: [(cx - hw).max(0.0) * sx, (cy - hh).max(0.0) * sy, (cx + hw).min(dw as f32) * sx, (cy + hh).min(dh as f32) * sy], slope: slope * sy / sx });
    }
    Ok(lines)
}

/// The model writes lowered and raised digits as markup ("TiO_{2", "K_2O", "P2O{5", "Al2O₃"):
/// without it. Faces of a crystal, {111}, keep their braces.
fn plain(t: &str) -> String {
    let c: Vec<char> = t.chars().collect();
    let digit = |i: usize| c.get(i).is_some_and(|c| c.is_ascii_digit());
    let count = |x: char| c.iter().filter(|c| **c == x).count();
    let (open, close, sign) = (count('{'), count('}'), t.contains(['_', '^']));
    let element = |i: usize| i > 0 && (c[i - 1].is_uppercase() || i > 1 && c[i - 1].is_lowercase() && c[i - 2].is_uppercase());
    let one_digit = (0..c.len()).any(|i| "_^".contains(c[i]) && element(i) && digit(i + 1) && !digit(i + 2));
    let left_open = open != close && !(0..c.len()).any(|i| c[i] == '{' && digit(i + 1) && digit(i + 2));
    let markup = t.contains(char::is_alphabetic) && (sign && open + close > 0 || left_open || one_digit);
    c.into_iter()
        .filter(|c| !(markup && "_^{}".contains(*c)))
        .map(|c| match c {
            '₀'..='₉' => (b'0' + (c as u32 - '₀' as u32) as u8) as char,
            _ => c,
        })
        .collect()
}

/// Reads one line, turned as told, and cuts it into words at its spaces.
fn words(m: &Models, pic: &Picture, l: &Line, line: u32, turn: Turn, pool: &Arc<ThreadPool>) -> Result<Vec<Word>> {
    let [x0, y0, x1, y1] = l.bbox;
    let (bw, bh) = (x1 - x0, y1 - y0);
    if bw < 4.0 || bh < 4.0 {
        return Ok(vec![]);
    }
    let sideways = matches!(turn, Turn::Up | Turn::Down);
    let (lw, lh) = if sideways { (bh, bw) } else { (bw, bh) };
    let k = lh / 48.0; // the model reads lines 48 pixels high
    let tw = ((lw / k).round() as usize).clamp(8, 4000);
    let kx = lw / tw as f32;
    let width = tw.max(160);
    let mut t = NdTensor::<f32, 4>::zeros([1, 3, 48, width]);
    for y in 0..48 {
        for x in 0..tw {
            let (u, v) = (x as f32 * kx, y as f32 * k);
            let (px, py) = match turn {
                Turn::None => (x0 + u, y0 + v + l.slope * (u - bw / 2.0)),
                Turn::Up => (x0 + v, y1 - u),
                Turn::Down => (x1 - v, y0 + u),
                Turn::Over => (x1 - u, y1 - v + l.slope * (bw / 2.0 - u)),
            };
            let p = area(pic, px, py, kx, k);
            for c in 0..3 {
                t[[0, c, y, x]] = p[2 - c] / 127.5 - 1.0;
            }
        }
    }
    let opts = RunOptions::default().with_thread_pool(Some(pool.clone()));
    let r: NdTensor<f32, 3> = m.rec.run_one(t.view().into(), Some(opts)).map_err(err)?.try_into().map_err(|_| err("unexpected result"))?;
    let [_, steps, classes] = r.shape();
    let r = r.to_vec();
    let per = width as f32 / steps.max(1) as f32 * kx;
    let mut out = Vec::new();
    // The word being read: text, first and last step, sum of confidences, characters.
    let mut cur: Option<(String, usize, usize, f32, f32)> = None;
    let mut finish = |c: Option<(String, usize, usize, f32, f32)>| {
        if let Some((text, a, b, s, n)) = c {
            // A character is marked near its middle: a little more on both sides.
            let (a, b) = ((a as f32 * per - 0.15 * lh).max(0.0), ((b + 1) as f32 * per + 0.15 * lh).min(lw));
            let dy = l.slope * ((a + b) / 2.0 - bw / 2.0);
            let bbox = match turn {
                Turn::None => [x0 + a, y0 + dy, x0 + b, y1 + dy],
                Turn::Up => [x0, y1 - b, x1, y1 - a],
                Turn::Down => [x0, y0 + a, x1, y0 + b],
                Turn::Over => [x1 - b, y0, x1 - a, y1],
            };
            out.push(Word { text: plain(&text), bbox, confidence: s / n * 100.0, line, turn: match turn { Turn::Up => 90, Turn::Down => 270, _ => 0 } });
        }
    };
    let mut last = 0;
    for (s, row) in r.chunks_exact(classes.max(1)).enumerate() {
        let (best, p) = row.iter().enumerate().fold((0, f32::MIN), |b, (i, &v)| if v > b.1 { (i, v) } else { b });
        if best != 0 && best != last {
            let ch = m.chars.get(best).copied().unwrap_or("");
            if ch.trim().is_empty() {
                finish(cur.take());
            } else {
                let c = cur.get_or_insert((String::new(), s, s, 0.0, 0.0));
                c.0.push_str(ch);
                (c.2, c.3, c.4) = (s, c.3 + p, c.4 + 1.0);
            }
        }
        last = best;
    }
    finish(cur.take());
    Ok(out)
}

/// Mean colour under a pixel of a smaller picture: x, y is its corner, sx, sy its size.
fn area(pic: &Picture, x: f32, y: f32, sx: f32, sy: f32) -> [f32; 3] {
    let (nx, ny) = ((sx.ceil() as usize).clamp(1, 4), (sy.ceil() as usize).clamp(1, 4));
    let mut s = [0.0f32; 3];
    for j in 0..ny {
        for i in 0..nx {
            let fx = (x + (i as f32 + 0.5) * sx / nx as f32 - 0.5).clamp(0.0, (pic.w - 1) as f32);
            let fy = (y + (j as f32 + 0.5) * sy / ny as f32 - 0.5).clamp(0.0, (pic.h - 1) as f32);
            let (ix, iy) = (fx as usize, fy as usize);
            let (jx, jy) = ((ix + 1).min(pic.w - 1), (iy + 1).min(pic.h - 1));
            let (ax, ay) = (fx - ix as f32, fy - iy as f32);
            for (c, s) in s.iter_mut().enumerate() {
                let g = |x: usize, y: usize| pic.rgb[(y * pic.w + x) * 3 + c] as f32;
                *s += (g(ix, iy) * (1.0 - ax) + g(jx, iy) * ax) * (1.0 - ay) + (g(ix, jy) * (1.0 - ax) + g(jx, jy) * ax) * ay;
            }
        }
    }
    s.map(|v| v / (nx * ny) as f32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn markup_of_lowered_digits_goes() {
        for (a, b) in [("TiO_{2", "TiO2"), ("Al2_O{3}", "Al2O3"), ("Cr2}O3}", "Cr2O3"), ("K_2O", "K2O"), ("P2O{5", "P2O5"), ("(PO₄)2", "(PO4)2")] {
            assert_eq!(super::plain(a), b);
        }
        for same in ["{111}", "{10-11}", "{1", "1}", "my_file", "IMG_2031", "x^2"] {
            assert_eq!(super::plain(same), same);
        }
    }
}
