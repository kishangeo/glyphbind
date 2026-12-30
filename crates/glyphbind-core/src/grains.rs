//! Grain sizes of a whole folder of micrographs (SEM / BSE images as TIFF, PNG, JPEG or BMP):
//! each image's scale comes from the microscope's own metadata (FEI / Thermo Fisher, Zeiss,
//! Tescan), else from its scale bar (read with Tesseract), else a scale typed in; the
//! microscope's data bar is left out; grains darker (or lighter) than a threshold are counted
//! and sized by their equivalent diameter. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use crate::error::{GlyphbindError, Result};
use crate::measure::{equivalent_diameter, grain_mask, label_grains, particles_of, stats, Stats};

/// File types read as micrographs.
pub const EXTENSIONS: [&str; 6] = ["tif", "tiff", "png", "jpg", "jpeg", "bmp"];

/// How the grains are found.
#[derive(Debug, Clone)]
pub struct Options {
    /// Grey level (0–255) that separates grains from the rest; `None` picks it for each image
    /// (Otsu's method).
    pub threshold: Option<u8>,
    /// Grains are lighter than the threshold (else darker).
    pub bright: bool,
    /// Specks smaller than this many pixels are noise.
    pub min_px: usize,
    /// Grains that touch are parted at their necks (else they count as one).
    pub split: bool,
    /// Micrometres per pixel for images that carry no scale (and have no readable scale bar).
    pub um_per_px: Option<f64>,
    /// Rows at the bottom to leave out (the data bar); `None` finds them.
    pub bottom_rows: Option<usize>,
    /// Tesseract, to read scale bars burned into images without metadata.
    pub tesseract: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Options { threshold: None, bright: false, min_px: 20, split: true, um_per_px: None, bottom_rows: None, tesseract: None }
    }
}

/// One grain: area and equivalent diameter in µm (or pixels when the image has no scale).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grain {
    pub area: f64,
    pub diameter: f64,
    /// Centre in pixels (x right, y down).
    pub centre: (f64, f64),
}

/// The grains of one image.
#[derive(Debug, Clone)]
pub struct ImageResult {
    pub file: PathBuf,
    pub width: usize,
    pub height: usize,
    /// Rows analysed (the image above its data bar).
    pub rows: usize,
    pub threshold: u8,
    pub um_per_px: Option<f64>,
    /// Where the scale came from, e.g. "FEI metadata", "scale bar 50 µm", "typed in".
    pub scale_source: String,
    pub grains: Vec<Grain>,
    /// Share of the analysed area that is grain (0–1), including grains cut by the edge.
    pub phase_fraction: f64,
}

impl ImageResult {
    pub fn unit(&self) -> &'static str {
        if self.um_per_px.is_some() { "µm" } else { "px" }
    }

    pub fn diameters(&self) -> Vec<f64> {
        self.grains.iter().map(|g| g.diameter).collect()
    }
}

/// Grain-size summary: count, mean ± sd, median, D10 / D90 (10 % / 90 % of grains are smaller).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Summary {
    pub stats: Stats,
    pub d10: f64,
    pub d90: f64,
}

pub fn summary(diameters: &[f64]) -> Summary {
    let mut s = diameters.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    Summary { stats: stats(diameters), d10: percentile(&s, 10.0), d90: percentile(&s, 90.0) }
}

/// Percentile of sorted values, interpolated between neighbours (0 for none).
fn percentile(sorted: &[f64], p: f64) -> f64 {
    match sorted.len() {
        0 => 0.0,
        n => {
            let r = p / 100.0 * (n - 1) as f64;
            let (lo, hi) = (r.floor() as usize, r.ceil() as usize);
            sorted[lo] + (sorted[hi] - sorted[lo]) * (r - lo as f64)
        }
    }
}

/// The micrographs in a folder (not its subfolders), sorted by name.
pub fn list_images(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x))))
        .collect();
    v.sort();
    Ok(v)
}

/// A grey image: one byte per pixel, rows of `width`.
struct Gray {
    px: Vec<u8>,
    width: usize,
    height: usize,
}

fn decode(data: &[u8]) -> Result<Gray> {
    let bad = |e: String| GlyphbindError::InvalidArgument(format!("Cannot read the image: {e}"));
    if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        use tiff::decoder::{Decoder, DecodingResult};
        let mut dec = Decoder::new(std::io::Cursor::new(data)).map_err(|e| bad(e.to_string()))?;
        let (w, h) = dec.dimensions().map_err(|e| bad(e.to_string()))?;
        let n = w as usize * h as usize;
        // 16-bit images are read over the range they use: many cameras fill 12 of the 16 bits.
        let px: Vec<u8> = match dec.read_image().map_err(|e| bad(e.to_string()))? {
            DecodingResult::U8(v) => v,
            DecodingResult::U16(v) => {
                let top = v.iter().max().copied().unwrap_or(0).max(255) as u32;
                v.iter().map(|x| (*x as u32 * 255 / top) as u8).collect()
            }
            _ => return Err(bad("unsupported TIFF sample format".into())),
        };
        let ch = px.len() / n.max(1);
        let gray = match ch {
            1 => px,
            3 | 4 => px.chunks_exact(ch).map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).round() as u8).collect(),
            2 => px.as_chunks::<2>().0.iter().map(|p| p[0]).collect(), // grey + alpha
            _ => return Err(bad("unsupported TIFF colour type".into())),
        };
        return Ok(Gray { px: gray, width: w as usize, height: h as usize });
    }
    let img = image::load_from_memory(data).map_err(|e| bad(e.to_string()))?.into_luma8();
    let (w, h) = img.dimensions();
    Ok(Gray { px: img.into_raw(), width: w as usize, height: h as usize })
}

/// The number after `key` in text such as "PixelWidth=1.2e-08".
fn number_after(text: &str, key: &str) -> Option<(f64, String)> {
    let rest = &text[text.find(key)? + key.len()..];
    let rest = rest.trim_start_matches([' ', '=', ':', '\t']);
    let end = rest.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(rest.len());
    let v: f64 = rest[..end].parse().ok()?;
    // The unit as written up to the line's end ("nm", "µm"; Zeiss files may hold a broken µ).
    let unit: String = rest[end..].trim_start().chars().take_while(|c| !c.is_whitespace()).collect();
    (v > 0.0 && v.is_finite()).then_some((v, unit))
}

/// The pixel size the microscope wrote into the file, in µm, and (FEI) the image's height
/// without its data bar.
fn metadata_scale(data: &[u8]) -> Option<(f64, &'static str, Option<usize>)> {
    let text = String::from_utf8_lossy(data);
    // FEI / Thermo Fisher: an INI block with "[Scan] PixelWidth=…" in metres.
    if let Some((m, _)) = number_after(&text, "PixelWidth=") {
        let rows = number_after(&text, "ResolutionY=").map(|(r, _)| r as usize);
        return Some((m * 1e6, "FEI metadata", rows));
    }
    // Zeiss: "AP_PIXEL_SIZE / Pixel Size = 12.34 nm" (or "Image Pixel Size = …").
    let zeiss = text.find("AP_PIXEL_SIZE").and_then(|i| number_after(&text[i..], "Pixel Size")).or_else(|| number_after(&text, "Image Pixel Size"));
    if let Some((v, unit)) = zeiss {
        let f = match unit.as_str() {
            "pm" => 1e-6,
            "nm" => 1e-3,
            "mm" => 1e3,
            // µm, um, or µ written in another encoding.
            u if u.ends_with('m') && u.chars().count() == 2 => 1.0,
            _ => return None,
        };
        return Some((v * f, "Zeiss metadata", None));
    }
    // Tescan: "PixelSizeX=1.2e-08" in metres.
    number_after(&text, "PixelSizeX=").map(|(m, _)| (m * 1e6, "Tescan metadata", None))
}

/// Rows above the microscope's data bar. The bar is a strip at the bottom whose rows are
/// mostly one flat colour (black or white, with the text and logo on it); a micrograph's own
/// rows are never that flat (noise).
// ponytail: a data bar of noisy grey, or one at the top, is not found: type the rows instead.
fn data_bar_top(g: &Gray) -> usize {
    let flat = |y: usize| {
        let row = &g.px[y * g.width..(y + 1) * g.width];
        let mut hist = [0usize; 256];
        for v in row {
            hist[*v as usize] += 1;
        }
        let top = hist.iter().max().copied().unwrap_or(0);
        top * 10 >= g.width * 6
    };
    let from = g.height - g.height * 35 / 100;
    let mut top = g.height;
    let mut flat_rows = 0;
    for y in (from..g.height).rev() {
        if flat(y) {
            flat_rows += 1;
            // Keep growing while at least half of the strip is flat.
            if flat_rows * 2 >= g.height - y {
                top = y;
            }
        }
    }
    // A strip of a few rows is a border, not a data bar.
    if g.height - top >= 8 { top } else { g.height }
}

/// The scale bar burned into the image (read with Tesseract): µm per pixel and its label.
fn scale_bar_scale(g: &Gray, tesseract: &Path) -> Option<(f64, String)> {
    let mut png = Vec::new();
    image::GrayImage::from_raw(g.width as u32, g.height as u32, g.px.clone())?
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    let doc = crate::media::images_to_pdf(&[png]).ok()?;
    let snap = crate::render::RenderSnapshot::from_document(&doc).ok()?;
    let bar = crate::scalebar::find_scale_bars(&doc, &snap, 1, Some(tesseract)).ok()?.into_iter().next()?;
    let to_um = match bar.unit.as_str() {
        "nm" => 1e-3,
        "µm" => 1.0,
        "mm" => 1e3,
        "cm" => 1e4,
        "Å" => 1e-4,
        _ => return None,
    };
    // The page is drawn at 0.75 pt per pixel.
    let bar_px = bar.length_pt / 0.75;
    (bar_px > 2.0).then(|| (bar.value * to_um / bar_px, format!("scale bar {} {}", crate::measure::fmt(bar.value), bar.unit)))
}

/// An image read for analysis: the picture, its metadata scale, the rows above the data bar,
/// the threshold and the grain mask of those rows.
struct Prepared {
    g: Gray,
    meta: Option<(f64, &'static str, Option<usize>)>,
    rows: usize,
    threshold: u8,
    mask: Vec<bool>,
}

fn prepare(path: &Path, o: &Options) -> Result<Prepared> {
    let data = std::fs::read(path)?;
    let g = decode(&data)?;
    if g.width < 8 || g.height < 8 {
        return Err(GlyphbindError::InvalidArgument("The image is too small".into()));
    }
    let meta = metadata_scale(&data);
    let rows = o
        .bottom_rows
        .map(|b| g.height.saturating_sub(b))
        .or(meta.and_then(|m| m.2).filter(|r| *r > 0 && *r <= g.height))
        .unwrap_or_else(|| data_bar_top(&g))
        .max(1);
    let px = &g.px[..rows * g.width];
    let threshold = o.threshold.unwrap_or_else(|| crate::media::otsu(px));
    let mask = grain_mask(px, g.width, rows, threshold, o.bright, o.min_px);
    Ok(Prepared { g, meta, rows, threshold, mask })
}

/// Finds and sizes the grains of one image file.
pub fn analyse_file(path: &Path, o: &Options) -> Result<ImageResult> {
    let Prepared { g, meta, rows, threshold, mask } = prepare(path, o)?;
    let (um_per_px, scale_source) = match meta {
        Some((s, src, _)) => (Some(s), src.to_string()),
        None => match o.tesseract.as_deref().and_then(|t| scale_bar_scale(&g, t)) {
            Some((s, src)) => (Some(s), src),
            None => match o.um_per_px {
                Some(s) => (Some(s), "typed in".into()),
                None => (None, "none (sizes in pixels)".into()),
            },
        },
    };
    let phase_fraction = mask.iter().filter(|m| **m).count() as f64 / mask.len() as f64;
    let grains = particles_of(&label_grains(&mask, g.width, rows, o.split), g.width, rows, o.min_px)
        .into_iter()
        .map(|p| {
            let s = um_per_px.unwrap_or(1.0);
            let area = p.pixels as f64 * s * s;
            Grain { area, diameter: equivalent_diameter(area), centre: p.centre }
        })
        .collect();
    Ok(ImageResult { file: path.to_path_buf(), width: g.width, height: g.height, rows, threshold, um_per_px, scale_source, grains, phase_fraction })
}

/// What the analysis sees, to check the threshold: the image in grey with grain pixels in
/// orange, dark lines where touching grains are parted, and the left-out data bar darkened. Returns width, height, RGBA and the threshold.
pub fn preview(path: &Path, o: &Options) -> Result<(usize, usize, Vec<u8>, u8)> {
    let Prepared { g, threshold, mask, rows, .. } = prepare(path, o)?;
    let label = label_grains(&mask, g.width, rows, o.split);
    // The last pixel of a grain before another one.
    let parted = |i: usize| [(i + 1, !(i + 1).is_multiple_of(g.width)), (i + g.width, true)].iter().any(|(j, within)| *within && label.get(*j).is_some_and(|l| *l != 0 && *l != label[i]));
    let mut rgba = Vec::with_capacity(g.px.len() * 4);
    for (i, v) in g.px.iter().enumerate() {
        rgba.extend_from_slice(&match mask.get(i) {
            Some(true) if parted(i) => [60, 20, 0, 255],
            Some(true) => [255, 140, 0, 255],
            Some(false) => [*v, *v, *v, 255],
            None => [v / 3, v / 3, v / 3, 255],
        });
    }
    Ok((g.width, g.height, rgba, threshold))
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn name(p: &Path) -> String {
    csv_field(&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

/// Every grain of every image: file, grain number, area, equivalent diameter, unit, centre.
pub fn grains_csv(results: &[ImageResult]) -> String {
    let mut out = String::from("file,grain,area,equivalent_diameter,unit,x_px,y_px\n");
    for r in results {
        let unit = r.unit();
        for (i, g) in r.grains.iter().enumerate() {
            out.push_str(&format!("{},{},{},{},{unit},{:.1},{:.1}\n", name(&r.file), i + 1, g.area, g.diameter, g.centre.0, g.centre.1));
        }
    }
    out
}

/// One line per image, then one for all images with the same unit (µm when any has a scale).
pub fn summary_csv(results: &[ImageResult]) -> String {
    let mut out = String::from("file,grains,mean_diameter,sd,median,d10,d90,min,max,unit,phase_percent,threshold,um_per_px,scale_source,rows_measured\n");
    let line = |file: &str, d: &[f64], unit: &str, phase: String, thr: String, scale: String, src: &str, rows: String| {
        let s = summary(d);
        let st = s.stats;
        format!("{file},{},{},{},{},{},{},{},{},{unit},{phase},{thr},{scale},{},{rows}\n", st.n, st.mean, st.sd, st.median, s.d10, s.d90, st.min, st.max, csv_field(src))
    };
    for r in results {
        let scale = r.um_per_px.map(|s| s.to_string()).unwrap_or_default();
        out.push_str(&line(&name(&r.file), &r.diameters(), r.unit(), format!("{:.2}", r.phase_fraction * 100.0), r.threshold.to_string(), scale, &r.scale_source, r.rows.to_string()));
    }
    let (unit, all) = pooled(results);
    if results.len() > 1 {
        out.push_str(&line("All images", &all, unit, String::new(), String::new(), String::new(), "", String::new()));
    }
    out
}

/// The diameters of all images together: those in µm when any image has a scale, else pixels.
pub fn pooled(results: &[ImageResult]) -> (&'static str, Vec<f64>) {
    let unit = if results.iter().any(|r| r.um_per_px.is_some()) { "µm" } else { "px" };
    (unit, results.iter().filter(|r| r.unit() == unit).flat_map(|r| r.diameters()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey micrograph with dark round grains and a black data bar with white "text".
    fn micrograph(w: usize, h: usize, bar: usize, grains: &[(usize, usize, usize)]) -> Vec<u8> {
        let mut px = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                px[y * w + x] = if y >= h - bar {
                    if (x / 3 + y) % 7 == 0 && x < w / 3 { 255 } else { 0 }
                } else {
                    let inside = grains.iter().any(|&(cx, cy, r)| (x as i64 - cx as i64).pow(2) + (y as i64 - cy as i64).pow(2) <= (r * r) as i64);
                    // Noise of a few grey levels, as in a real image.
                    let noise = ((x * 7 + y * 13) % 9) as u8;
                    if inside { 40 + noise } else { 170 + noise }
                };
            }
        }
        px
    }

    fn write_png(dir: &Path, name: &str, w: usize, h: usize, px: Vec<u8>) -> PathBuf {
        let p = dir.join(name);
        image::GrayImage::from_raw(w as u32, h as u32, px).unwrap().save(&p).unwrap();
        p
    }

    #[test]
    fn grains_of_a_folder_with_data_bars_and_scales() {
        let dir = std::env::temp_dir().join(format!("glyphbind-grains-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Three grains of radius 10 px and one cut by the left edge; a 30-row data bar.
        let (w, h) = (200, 160);
        let a = write_png(&dir, "a.png", w, h, micrograph(w, h, 30, &[(40, 40, 10), (100, 60, 10), (150, 90, 10), (0, 100, 8)]));
        // The same picture as an FEI TIFF: 0.5 µm pixels, data bar given by ResolutionY.
        let px = micrograph(w, h, 30, &[(40, 40, 10), (100, 60, 10), (150, 90, 10)]);
        let tif = dir.join("b.tif");
        {
            let f = std::fs::File::create(&tif).unwrap();
            let mut enc = tiff::encoder::TiffEncoder::new(f).unwrap();
            let mut img = enc.new_image::<tiff::encoder::colortype::Gray8>(w as u32, h as u32).unwrap();
            img.encoder().write_tag(tiff::tags::Tag::Unknown(34682), "[Scan]\r\nPixelWidth=5e-007\r\n[Image]\r\nResolutionY=130\r\n").unwrap();
            img.write_data(&px).unwrap();
        }
        std::fs::write(dir.join("notes.txt"), "not an image").unwrap();

        let files = list_images(&dir).unwrap();
        assert_eq!(files, vec![a.clone(), tif.clone()]);
        let o = Options::default();
        let ra = analyse_file(&a, &o).unwrap();
        assert_eq!(ra.rows, 130, "the data bar is found and left out");
        assert_eq!(ra.grains.len(), 3, "the grain cut by the edge is left out");
        assert_eq!(ra.unit(), "px");
        let d = ra.grains[0].diameter;
        assert!((d - 21.0).abs() < 1.5, "equivalent diameter of a radius-10 disc: {d}");

        let rb = analyse_file(&tif, &o).unwrap();
        assert_eq!((rb.rows, rb.scale_source.as_str()), (130, "FEI metadata"));
        assert!((rb.um_per_px.unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(rb.grains.len(), 3);
        assert!((rb.grains[0].diameter - d * 0.5).abs() < 1e-9, "same grain, in µm");
        let frac = 3.0 * std::f64::consts::PI * 100.0 / (200.0 * 130.0);
        assert!((rb.phase_fraction - frac).abs() < 0.01, "{}", rb.phase_fraction);

        // A typed-in scale for the image without metadata; pooled in µm.
        let rc = analyse_file(&a, &Options { um_per_px: Some(0.5), ..Options::default() }).unwrap();
        assert_eq!(rc.scale_source, "typed in");
        let (unit, all) = pooled(&[rc.clone(), rb.clone()]);
        assert_eq!((unit, all.len()), ("µm", 6));
        let csv = summary_csv(&[rc, rb]);
        assert_eq!(csv.lines().count(), 4);
        assert!(csv.lines().all(|l| l.matches(',').count() == 14), "every row has a value for every column: {csv}");
        assert!(csv.lines().last().unwrap().starts_with("All images,6,"));
        assert!(grains_csv(&[ra]).lines().nth(1).unwrap().starts_with("a.png,1,"));
        let (pw, ph, rgba, _) = preview(&a, &o).unwrap();
        assert_eq!((pw, ph, rgba.len()), (w, h, w * h * 4));
        assert_eq!(&rgba[(40 * w + 40) * 4..(40 * w + 40) * 4 + 3], &[255, 140, 0], "a grain pixel is orange");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn metadata_and_percentiles() {
        assert_eq!(metadata_scale(b"..Image Pixel Size = 12.5 nm\r\n.."), Some((0.0125, "Zeiss metadata", None)));
        assert_eq!(metadata_scale(b"[MAIN]\nPixelSizeX=2e-06\n").map(|m| (m.0, m.1)), Some((2.0, "Tescan metadata")));
        assert_eq!(metadata_scale(b"no scale here"), None);
        let s = summary(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0]);
        assert_eq!((s.d10, s.stats.median, s.d90), (2.0, 6.0, 10.0));
        assert_eq!(summary(&[]).d90, 0.0);
    }
}
