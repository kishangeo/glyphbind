//! `glyphbind bench`: reproducible numbers for a paper or a bug report. Speed (open, render and
//! text per page) on your own PDFs, peak memory, and the accuracy of grain sizes and plot reading
//! on synthetic inputs whose true values are known.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::error::Result;

/// Speed on one PDF: the median of `repeat` runs, in milliseconds.
#[derive(Debug, Clone)]
pub struct FileResult {
    pub file: PathBuf,
    pub pages: u32,
    pub size_mb: f64,
    pub open_ms: f64,
    /// At 150 dpi, over the first `max_pages` pages.
    pub render_ms_per_page: f64,
    pub text_ms_per_page: f64,
}

/// One accuracy check: what was measured, the true value, what Glyphbind found.
#[derive(Debug, Clone)]
pub struct Accuracy {
    pub check: String,
    pub expected: f64,
    pub measured: f64,
}

impl Accuracy {
    pub fn error_pct(&self) -> f64 {
        if self.expected == 0.0 { 0.0 } else { (self.measured - self.expected).abs() / self.expected.abs() * 100.0 }
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() { 0.0 } else { v[v.len() / 2] }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

pub fn bench_file(path: &Path, repeat: usize, max_pages: u32) -> Result<FileResult> {
    let repeat = repeat.max(1);
    let size_mb = std::fs::metadata(path)?.len() as f64 / 1e6;
    let (mut open, mut render, mut text) = (vec![], vec![], vec![]);
    let mut pages = 0;
    for _ in 0..repeat {
        let t = Instant::now();
        let s = crate::DocumentSession::open(path)?;
        open.push(ms(t));
        pages = s.document.get_pages().len() as u32;
        let n = pages.min(max_pages.max(1));
        let t = Instant::now();
        let snap = crate::render::RenderSnapshot::from_document(&s.document)?;
        for p in 1..=n {
            snap.render_page(p, 150.0 / 72.0)?;
        }
        render.push(ms(t) / n.max(1) as f64);
        let t = Instant::now();
        for p in 1..=n {
            std::hint::black_box(crate::text::page_text(&s.document, p));
        }
        text.push(ms(t) / n.max(1) as f64);
    }
    Ok(FileResult { file: path.to_path_buf(), pages, size_mb, open_ms: median(open), render_ms_per_page: median(render), text_ms_per_page: median(text) })
}

/// Peak memory of this process so far, in MB (None where the system does not say).
pub fn peak_memory_mb() -> Option<f64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: c is a valid, correctly sized out-parameter for the current process.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        (ok != 0).then(|| c.PeakWorkingSetSize as f64 / 1e6)
    }
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        let kb: f64 = s.lines().find_map(|l| l.strip_prefix("VmHWM:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
        Some(kb / 1000.0)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// Grain sizes: discs of known diameter on a noisy grey background, at 0.25 µm per pixel.
fn grains_accuracy(dir: &Path) -> Result<Vec<Accuracy>> {
    let (w, h, um) = (600usize, 400usize, 0.25);
    let radii = [6usize, 9, 12, 15, 20];
    let mut discs = vec![];
    for (i, &r) in radii.iter().enumerate() {
        for j in 0..3 {
            discs.push((60 + i * 110, 70 + j * 120, r));
        }
    }
    let mut px = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let inside = discs.iter().any(|&(cx, cy, r)| (x as i64 - cx as i64).pow(2) + (y as i64 - cy as i64).pow(2) <= (r * r) as i64);
            px[y * w + x] = if inside { 50 } else { 180 } + ((x * 7 + y * 13) % 11) as u8;
        }
    }
    let p = dir.join("bench-grains.png");
    image::GrayImage::from_raw(w as u32, h as u32, px).expect("size").save(&p).map_err(|e| crate::error::GlyphbindError::InvalidArgument(e.to_string()))?;
    let o = crate::grains::Options { um_per_px: Some(um), bottom_rows: Some(0), ..Default::default() };
    let r = crate::grains::analyse_file(&p, &o)?;
    let d = r.diameters();
    // True equivalent-circle diameters are 2r (in µm); the pixel discs are slightly larger.
    let truth: Vec<f64> = discs.iter().map(|&(_, _, r)| 2.0 * r as f64 * um).collect();
    let s = crate::grains::summary(&d);
    let t = crate::grains::summary(&truth);
    Ok(vec![
        Accuracy { check: "grains: count".into(), expected: discs.len() as f64, measured: d.len() as f64 },
        Accuracy { check: "grains: mean diameter (µm)".into(), expected: t.stats.mean, measured: s.stats.mean },
        Accuracy { check: "grains: D90 (µm)".into(), expected: t.d90, measured: s.d90 },
    ])
}

/// Plot reading: a vector line through known values, axes read from the tick labels alone.
fn plot_accuracy() -> Result<Vec<Accuracy>> {
    let mut doc = crate::pages::blank_document(600.0, 800.0);
    let id = *doc.get_pages().get(&1).expect("page");
    // Plot area: x 120..480 pt is 0..100, y 320..640 pt (from the bottom) is 0..50.
    let (x0, x1, y0, y1) = (120.0, 480.0, 320.0, 640.0);
    let px = |v: f64| x0 + v / 100.0 * (x1 - x0);
    let py = |v: f64| y0 + v / 50.0 * (y1 - y0);
    let truth = [(10.0, 5.0), (30.0, 22.0), (50.0, 18.0), (70.0, 40.0), (90.0, 33.0)];
    let mut ops = format!("0 0 0 RG {x0} {y0} m {x1} {y0} l S {x0} {y0} m {x0} {y1} l S 1 0 0 RG {} {} m", px(truth[0].0), py(truth[0].1));
    for &(x, y) in &truth[1..] {
        ops.push_str(&format!(" {} {} l", px(x), py(y)));
    }
    ops.push_str(" S");
    let sid = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), ops.into_bytes()));
    doc.get_object_mut(id)?.as_dict_mut()?.set("Contents", sid);
    let style = crate::stamp::TextStyle { size: 8.0, ..Default::default() };
    let (fx, fy) = (|x: f64| x / 600.0, |y: f64| 1.0 - y / 800.0);
    for v in [0.0, 50.0, 100.0] {
        // Centred under the tick, as plotting programs place them (Helvetica digits are 0.556 em).
        let t = format!("{v}");
        crate::stamp::add_text_at(&mut doc, 1, fx(px(v)) - t.len() as f64 * 0.556 * 8.0 / 2.0 / 600.0, fy(y0) + 0.02, &t, &style)?;
    }
    for v in [0.0, 25.0, 50.0] {
        // Right-aligned beside the tick, its middle level with it (the position is the text's top).
        let t = format!("{v}");
        crate::stamp::add_text_at(&mut doc, 1, fx(x0) - 0.01 - t.len() as f64 * 0.556 * 8.0 / 600.0, fy(py(v)) - 0.5 * 8.0 / 800.0, &t, &style)?;
    }
    let area = [fx(x0), fy(y1), fx(x1), fy(y0)];
    let (ax, ay) = crate::plotdata::find_axes(&doc, 1, area).ok_or_else(|| crate::error::GlyphbindError::InvalidArgument("axes not found".into()))?;
    let series = crate::plotdata::series_in(&doc, 1, area)?;
    let line = series.iter().find(|s| !s.markers).ok_or_else(|| crate::error::GlyphbindError::InvalidArgument("line not found".into()))?;
    let mut out = vec![Accuracy { check: "plot: points found".into(), expected: truth.len() as f64, measured: line.points.len() as f64 }];
    for (&(x, y), p) in truth.iter().zip(&line.points) {
        out.push(Accuracy { check: format!("plot: y at x = {}", ax.value(p.0).round()), expected: y, measured: ay.value(p.1) });
        let _ = x;
    }
    Ok(out)
}

/// Every accuracy check, its inputs written to a temporary folder.
pub fn accuracy() -> Result<Vec<Accuracy>> {
    let dir = std::env::temp_dir().join(format!("glyphbind-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut out = grains_accuracy(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    if let Ok(v) = &mut out {
        v.extend(plot_accuracy()?);
    }
    out
}

pub fn files_csv(rows: &[FileResult]) -> String {
    let mut s = String::from("file,pages,size_mb,open_ms,render_ms_per_page_150dpi,text_ms_per_page\n");
    for r in rows {
        let name = r.file.file_name().map(|n| n.to_string_lossy().replace(',', " ")).unwrap_or_default();
        s.push_str(&format!("{name},{},{:.2},{:.1},{:.1},{:.2}\n", r.pages, r.size_mb, r.open_ms, r.render_ms_per_page, r.text_ms_per_page));
    }
    s
}

pub fn accuracy_csv(rows: &[Accuracy]) -> String {
    let mut s = String::from("check,expected,measured,error_pct\n");
    for a in rows {
        s.push_str(&format!("{},{:.4},{:.4},{:.2}\n", a.check, a.expected, a.measured, a.error_pct()));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accuracy_checks_are_close() {
        let a = accuracy().unwrap();
        assert_eq!(a.len(), 9, "{a:?}");
        for x in &a {
            assert!(x.error_pct() < 8.0, "{x:?}");
        }
        assert_eq!(a[0].measured, 15.0);
        assert!(accuracy_csv(&a).starts_with("check,expected"));
    }

    #[test]
    fn times_a_pdf() {
        let dir = std::env::temp_dir().join(format!("glyphbind-bench-t-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("b.pdf");
        crate::pages::blank_document(595.0, 842.0).save(&p).unwrap();
        let r = bench_file(&p, 2, 5).unwrap();
        assert_eq!(r.pages, 1);
        assert!(r.render_ms_per_page > 0.0);
        assert!(files_csv(&[r]).lines().nth(1).unwrap().starts_with("b.pdf,1,"));
        let _ = std::fs::remove_dir_all(&dir);
        #[cfg(any(windows, target_os = "linux"))]
        assert!(peak_memory_mb().unwrap() > 1.0);
    }
}
