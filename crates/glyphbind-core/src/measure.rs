//! Calibrated measurement on images (e.g. SEM / BSE micrographs): a scale bar sets
//! how many real units one PDF point represents; lengths and areas are then given
//! in those units. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

/// Real units per PDF point, from a scale bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Scale {
    pub units_per_pt: f64,
    pub unit: String,
    /// The picture the scale was read from, `[x0, y0, x1, y1]` in page space: a page can
    /// hold pictures at different magnifications. `None` = the whole page.
    pub within: Option<[f64; 4]>,
}

impl Scale {
    /// A scale bar `bar_pt` points long that stands for `real` `unit`.
    pub fn from_bar(bar_pt: f64, real: f64, unit: &str) -> Option<Scale> {
        (bar_pt > 0.5 && real > 0.0 && real.is_finite()).then(|| Scale { units_per_pt: real / bar_pt, unit: unit.to_string(), within: None })
    }

    /// True when every point lies in the picture the scale belongs to (1 pt of slack).
    pub fn covers(&self, points: &[(f64, f64)]) -> bool {
        self.within.is_none_or(|r| points.iter().all(|p| p.0 >= r[0] - 1.0 && p.0 <= r[2] + 1.0 && p.1 >= r[1] - 1.0 && p.1 <= r[3] + 1.0))
    }

    pub fn length(&self, pt: f64) -> f64 {
        pt * self.units_per_pt
    }

    pub fn area(&self, pt2: f64) -> f64 {
        pt2 * self.units_per_pt * self.units_per_pt
    }
}

/// Reads a number as people type and print it: "0,5" (decimal comma), "1,000" and "1,250.5"
/// (thousands), "−2" (a printed minus), "1e-3". A single comma before exactly three digits is a
/// thousands mark, unless the number starts with 0 ("0,125").
pub fn parse_number(text: &str) -> Option<f64> {
    let t = text.trim().replace(['\u{2212}', '\u{2013}'], "-");
    let digits = t.trim_start_matches(['-', '+']);
    let t = match (t.rfind(','), t.rfind('.')) {
        (None, _) => t,
        (Some(c), Some(p)) if c > p => t.replace('.', "").replace(',', "."), // 1.250,5
        (Some(_), Some(_)) => t.replace(',', ""),
        (Some(_), None) => {
            let mut groups = digits.split(',');
            let first = groups.next().unwrap_or_default();
            let thousands = (1..=3).contains(&first.len()) && !first.starts_with('0') && groups.all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit()));
            t.replace(',', if thousands { "" } else { "." })
        }
    };
    t.parse().ok().filter(|v: &f64| v.is_finite())
}

/// Reads a scale-bar label such as "50 µm", "50um", "0.5 mm", "1,000 nm", "1 cm".
/// Returns the value and the unit written the usual way ("µm" for um / microns).
pub fn parse_length(text: &str) -> Option<(f64, String)> {
    let t = text.trim();
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',' || c == '-' || c == '+')).unwrap_or(t.len());
    let value = parse_number(&t[..split])?;
    let unit = t[split..].trim().to_lowercase();
    let unit = match unit.as_str() {
        "µm" | "μm" | "um" | "micron" | "microns" | "micrometre" | "micrometer" | "micrometres" | "micrometers" => "µm",
        "nm" | "nanometre" | "nanometer" => "nm",
        "mm" | "millimetre" | "millimeter" => "mm",
        "cm" => "cm",
        "m" => "m",
        "km" => "km",
        "å" | "a" | "angstrom" => "Å",
        "" => return None,
        _ => return None,
    };
    (value > 0.0).then(|| (value, unit.to_string()))
}

/// Distance between two points.
pub fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

/// Area enclosed by a polygon (shoelace formula), whatever the winding direction.
pub fn polygon_area(pts: &[(f64, f64)]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0
}

/// Length around a polygon (closed) or along a line through the points.
pub fn path_length(pts: &[(f64, f64)], closed: bool) -> f64 {
    let open: f64 = pts.windows(2).map(|w| distance(w[0], w[1])).sum();
    match (closed, pts.first(), pts.last()) {
        (true, Some(f), Some(l)) if pts.len() > 2 => open + distance(*l, *f),
        _ => open,
    }
}

/// Diameter of the circle with the same area (a common grain-size measure).
pub fn equivalent_diameter(area: f64) -> f64 {
    (4.0 * area / std::f64::consts::PI).sqrt()
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub n: usize,
    pub mean: f64,
    /// Sample standard deviation (n − 1); 0 for a single value.
    pub sd: f64,
    pub min: f64,
    pub median: f64,
    pub max: f64,
}

pub fn stats(values: &[f64]) -> Stats {
    let n = values.len();
    if n == 0 {
        return Stats::default();
    }
    let mean = values.iter().sum::<f64>() / n as f64;
    let sd = if n > 1 { (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt() } else { 0.0 };
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = if n % 2 == 1 { sorted[n / 2] } else { (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0 };
    Stats { n, mean, sd, min: sorted[0], median, max: sorted[n - 1] }
}

/// A number with sensible precision for its size (e.g. 1.20e-9, 0.0123, 1.234, 123.4, 12345).
pub fn fmt(v: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        "0".into()
    } else if a < 1e-6 {
        format!("{v:.2e}")
    } else if a < 0.1 {
        // Three digits that count, however small: 0.0000 would read as nothing.
        format!("{v:.*}", (2.0 - a.log10().floor()) as usize)
    } else if a < 10.0 {
        format!("{v:.3}")
    } else if a < 1000.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    }
}

/// One axis of a plot for digitizing: two known ticks (page coordinate, value), linear or
/// logarithmic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub a: (f64, f64),
    pub b: (f64, f64),
    pub log: bool,
}

impl Axis {
    /// The value at page coordinate `p` along this axis.
    pub fn value(&self, p: f64) -> f64 {
        let f = |v: f64| if self.log { v.log10() } else { v };
        let t = (p - self.a.0) / (self.b.0 - self.a.0);
        let v = f(self.a.1) + t * (f(self.b.1) - f(self.a.1));
        if self.log { 10f64.powf(v) } else { v }
    }

    /// An axis from two ticks, or what is wrong with them.
    pub fn new(a: (f64, f64), b: (f64, f64), log: bool) -> std::result::Result<Axis, &'static str> {
        if (a.0 - b.0).abs() < 1e-9 {
            Err("the two ticks were clicked at the same place")
        } else if a.1 == b.1 {
            Err("the two ticks have the same value")
        } else if log && (a.1 <= 0.0 || b.1 <= 0.0) {
            Err("a log axis needs tick values above 0")
        } else {
            Ok(Axis { a, b, log })
        }
    }

    /// The value at `p` for a table: 8 digits that count, so small values are kept, and a
    /// linear axis' zero is 0 and not a rounding left-over such as 1e-17.
    pub fn text(&self, p: f64) -> String {
        let v = self.value(p);
        if !self.log && v.abs() < 1e-9 * (self.b.1 - self.a.1).abs() {
            return "0".into();
        }
        format!("{v:.7e}").parse::<f64>().map_or_else(|_| v.to_string(), |r| if r != 0.0 && r.abs() < 1e-6 { format!("{r:e}") } else { r.to_string() })
    }
}

/// Data points read off a plot: page points → (x, y) values, as CSV with a header.
pub fn digitize_csv(x: &Axis, y: &Axis, points: &[(f64, f64)], names: (&str, &str)) -> String {
    let mut out = format!("{},{}\n", names.0, names.1);
    for p in points {
        out.push_str(&format!("{},{}\n", x.text(p.0), y.text(p.1)));
    }
    out
}

/// One grain or particle found on an image.
#[derive(Debug, Clone, PartialEq)]
pub struct Particle {
    /// Area in image pixels and its centre (pixels).
    pub pixels: usize,
    pub centre: (f64, f64),
    /// Its outline, closed, in pixels from the top left corner of the image.
    pub outline: Vec<(f64, f64)>,
}

/// Counts grains in an RGBA image: pixels darker (or, with `bright`, lighter) than
/// `threshold` (0–255 grey) joined 8-connected; specks under `min_pixels` and grains touching
/// the edge (cut off, so their size is unknown) are left out. `split` parts touching grains.
pub fn particles(rgba: &[u8], width: usize, height: usize, threshold: u8, bright: bool, min_pixels: usize, split: bool) -> Vec<Particle> {
    let gray: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).round() as u8).collect();
    let mask = grain_mask(&gray, width, height, threshold, bright, min_pixels);
    particles_of(&label_grains(&mask, width, height, split), width, height, min_pixels)
}

/// The grain pixels of a grey image: darker than `threshold` (or not darker, with `bright`).
/// A noisy image is smoothed first (median of 3 × 3), and what is smaller than `min_pixels` is
/// noise: specks between the grains are left out, holes in the grains filled.
pub fn grain_mask(gray: &[u8], width: usize, height: usize, threshold: u8, bright: bool, min_pixels: usize) -> Vec<bool> {
    let of = |g: &[u8]| -> Vec<bool> { g.iter().map(|v| (*v < threshold) != bright).collect() };
    let mut mask = if noisy(gray, width, height, threshold) { of(&median3(gray, width, height)) } else { of(gray) };
    for value in [true, false] {
        for part in parts(&mask, width, height, value) {
            // (What goes on beyond the edge may be larger.)
            let cut = |i: &usize| i % width == 0 || i % width + 1 == width || *i < width || i / width + 1 == height;
            if part.len() < min_pixels && !part.iter().any(cut) {
                part.iter().for_each(|i| mask[*i] = !value);
            }
        }
    }
    mask
}

/// Whether the noise (Immerkær's estimate) is more than a tenth of the difference between the
/// grains and the rest, so that single pixels fall on the wrong side of the threshold.
fn noisy(gray: &[u8], w: usize, h: usize, threshold: u8) -> bool {
    if w < 3 || h < 3 {
        return false;
    }
    let at = |x: usize, y: usize| gray[y * w + x] as i64;
    let mut sum = 0i64;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            sum += (at(x - 1, y - 1) + at(x + 1, y - 1) + at(x - 1, y + 1) + at(x + 1, y + 1) - 2 * (at(x, y - 1) + at(x - 1, y) + at(x + 1, y) + at(x, y + 1)) + 4 * at(x, y)).abs();
        }
    }
    let sigma = (std::f64::consts::FRAC_PI_2).sqrt() * sum as f64 / (6.0 * (w - 2) as f64 * (h - 2) as f64);
    let mean = |dark: bool| {
        let (n, s) = gray.iter().filter(|v| (**v < threshold) == dark).fold((0u64, 0u64), |a, v| (a.0 + 1, a.1 + *v as u64));
        s as f64 / n.max(1) as f64
    };
    sigma > 0.1 * (mean(false) - mean(true)).abs()
}

fn median3(gray: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = gray.to_vec();
    for y in 0..h {
        for x in 0..w {
            let mut v = [0u8; 9];
            let mut n = 0;
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    v[n] = gray[yy * w + xx];
                    n += 1;
                }
            }
            v[..n].sort_unstable();
            out[y * w + x] = v[n / 2];
        }
    }
    out
}

/// The connected parts of the pixels that are `value`: grains 8-connected, the rest between
/// them 4-connected.
fn parts(mask: &[bool], w: usize, h: usize, value: bool) -> Vec<Vec<usize>> {
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    for start in 0..mask.len() {
        if mask[start] != value || seen[start] {
            continue;
        }
        seen[start] = true;
        let mut part = vec![start];
        let mut k = 0;
        while k < part.len() {
            around(part[k], w, h, |j, corner| {
                if mask[j] == value && !seen[j] && (value || !corner) {
                    seen[j] = true;
                    part.push(j);
                }
            });
            k += 1;
        }
        out.push(part);
    }
    out
}

/// The up to eight neighbours of pixel `i`, and whether each is a corner one.
fn around(i: usize, w: usize, h: usize, mut f: impl FnMut(usize, bool)) {
    let (x, y) = (i % w, i / w);
    for yy in y.saturating_sub(1)..(y + 2).min(h) {
        for xx in x.saturating_sub(1)..(x + 2).min(w) {
            if (xx, yy) != (x, y) {
                f(yy * w + xx, xx != x && yy != y);
            }
        }
    }
}

/// The number of the grain each pixel belongs to (0: none), from a mask of grain pixels.
///
/// With `split`, grains that touch are parted at their necks (a watershed of the distance to
/// the grain's border): where the neck is narrower than 0.7 of the smaller grain. A single grain
/// that is oval, long or uneven has no such neck and stays whole.
pub fn label_grains(mask: &[bool], w: usize, h: usize, split: bool) -> Vec<u32> {
    let mut label = vec![0u32; mask.len()];
    if !split {
        for (k, part) in parts(mask, w, h, true).iter().enumerate() {
            part.iter().for_each(|i| label[*i] = k as u32 + 1);
        }
        return label;
    }
    const NECK: f32 = 0.7;
    let dist = depth_in_grain(mask, w, h);
    let mut order: Vec<u32> = (0..mask.len() as u32).filter(|i| mask[*i as usize]).collect();
    order.sort_by(|a, b| dist[*b as usize].total_cmp(&dist[*a as usize]).then(a.cmp(b)));
    // From the middle of the grains outwards. `parent` and `peak` of each start; two that meet
    // become one unless the place where they meet is a neck.
    let (mut parent, mut peak): (Vec<u32>, Vec<f32>) = (vec![0], vec![0.0]);
    fn root(parent: &mut [u32], mut a: u32) -> u32 {
        while parent[a as usize] != a {
            parent[a as usize] = parent[parent[a as usize] as usize];
            a = parent[a as usize];
        }
        a
    }
    for i in order {
        let d = dist[i as usize];
        let mut best: Option<(f32, u32)> = None;
        let mut near = [0u32; 8];
        let mut n = 0;
        around(i as usize, w, h, |j, _| {
            if label[j] != 0 {
                near[n] = label[j];
                n += 1;
                if best.is_none_or(|b| dist[j] > b.0) {
                    best = Some((dist[j], label[j]));
                }
            }
        });
        let Some((_, mine)) = best else {
            parent.push(parent.len() as u32);
            peak.push(d);
            label[i as usize] = parent.len() as u32 - 1;
            continue;
        };
        label[i as usize] = mine;
        for l in &near[..n] {
            let (a, b) = (root(&mut parent, mine), root(&mut parent, *l));
            let low = peak[a as usize].min(peak[b as usize]);
            // (Bumps of a pixel or two on the border are no grains.)
            if a != b && (d >= NECK * low || low < 2.5) {
                let (a, b) = if peak[a as usize] >= peak[b as usize] { (a, b) } else { (b, a) };
                parent[b as usize] = a;
            }
        }
    }
    // Numbered from the top of the image.
    let mut number = vec![0u32; parent.len()];
    let mut next = 0;
    for l in label.iter_mut().filter(|l| **l != 0) {
        let r = root(&mut parent, *l) as usize;
        if number[r] == 0 {
            next += 1;
            number[r] = next;
        }
        *l = number[r];
    }
    label
}

/// Distance of each grain pixel to the nearest pixel that is none (exact; Felzenszwalb and
/// Huttenlocher's method). Beyond the image's edge nothing is known, so it does not count.
fn depth_in_grain(mask: &[bool], w: usize, h: usize) -> Vec<f32> {
    const FAR: f64 = 1e12;
    let line = |f: &[f64], out: &mut [f64], v: &mut Vec<usize>, z: &mut Vec<f64>| {
        v.clear();
        z.clear();
        for q in 0..f.len() {
            loop {
                let Some(&p) = v.last() else {
                    v.push(q);
                    z.push(f64::NEG_INFINITY);
                    break;
                };
                let s = ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2 * (q - p)) as f64;
                if s <= *z.last().unwrap_or(&f64::NEG_INFINITY) {
                    v.pop();
                    z.pop();
                } else {
                    v.push(q);
                    z.push(s);
                    break;
                }
            }
        }
        let mut k = 0;
        for (q, o) in out.iter_mut().enumerate() {
            while k + 1 < v.len() && z[k + 1] < q as f64 {
                k += 1;
            }
            *o = (q as f64 - v[k] as f64).powi(2) + f[v[k]];
        }
    };
    let mut d: Vec<f64> = mask.iter().map(|m| if *m { FAR } else { 0.0 }).collect();
    let (mut v, mut z) = (Vec::new(), Vec::new());
    let (mut col, mut out) = (vec![0.0; h], vec![0.0; h]);
    for x in 0..w {
        for y in 0..h {
            col[y] = d[y * w + x];
        }
        line(&col, &mut out, &mut v, &mut z);
        for y in 0..h {
            d[y * w + x] = out[y];
        }
    }
    let mut out = vec![0.0; w];
    for row in d.chunks_exact_mut(w.max(1)) {
        line(row, &mut out, &mut v, &mut z);
        row.copy_from_slice(&out);
    }
    d.iter().map(|v| v.sqrt() as f32).collect()
}

/// The outline of the part labelled like pixel `start`, the first of it in reading order: the
/// middles of the pixel sides around it, smoothed so that its length is that of the grain and not
/// of the steps between the pixels.
fn outline(label: &[u32], width: usize, height: usize, start: usize) -> Vec<(f64, f64)> {
    let inside = |x: i64, y: i64| x >= 0 && y >= 0 && x < width as i64 && y < height as i64 && label[y as usize * width + x as usize] == label[start];
    let first = ((start % width) as i64, (start / width) as i64);
    // From corner to corner with the grain on the right.
    let ((mut x, mut y), mut d) = (first, (1i64, 0i64));
    let mut sides = Vec::new();
    loop {
        sides.push((x as f64 + d.0 as f64 / 2.0, y as f64 + d.1 as f64 / 2.0));
        (x, y) = (x + d.0, y + d.1);
        // The two pixels ahead of this corner, left and right.
        let ahead = |side: (i64, i64)| inside(x + (d.0 + side.0 - 1) / 2, y + (d.1 + side.1 - 1) / 2);
        let (left, right) = ((d.1, -d.0), (-d.1, d.0));
        if ahead(left) {
            d = left;
        } else if !ahead(right) {
            d = right;
        }
        if ((x, y), d) == (first, (1, 0)) {
            break;
        }
    }
    let n = sides.len();
    let mean = |i: usize| (0..5).map(|k| sides[(i + n + k - 2) % n]).fold((0.0, 0.0), |a, p| (a.0 + p.0 / 5.0, a.1 + p.1 / 5.0));
    if n < 12 { sides } else { (0..n).map(mean).collect() }
}

/// The grains of [`label_grains`] with their sizes; those under `min_pixels` and those the edge
/// cuts are left out.
pub fn particles_of(label: &[u32], width: usize, height: usize, min_pixels: usize) -> Vec<Particle> {
    let n = label.iter().max().map_or(0, |m| *m as usize);
    let mut sum = vec![(0usize, 0f64, 0f64, false); n + 1];
    let mut first = vec![0usize; n + 1];
    for (i, l) in label.iter().enumerate().filter(|l| *l.1 != 0) {
        let (x, y) = (i % width, i / width);
        let s = &mut sum[*l as usize];
        if s.0 == 0 {
            first[*l as usize] = i;
        }
        *s = (s.0 + 1, s.1 + x as f64, s.2 + y as f64, s.3 || x == 0 || y == 0 || x + 1 == width || y + 1 == height);
    }
    sum.iter().zip(first).skip(1).filter(|(s, _)| s.0 >= min_pixels.max(1) && !s.3).map(|(s, i)| Particle { pixels: s.0, centre: (s.1 / s.0 as f64, s.2 / s.0 as f64), outline: outline(label, width, height, i) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digitizer_and_particles() {
        let x = Axis { a: (100.0, 0.0), b: (300.0, 10.0), log: false };
        let y = Axis { a: (100.0, 1.0), b: (300.0, 1000.0), log: true };
        assert!((x.value(200.0) - 5.0).abs() < 1e-9);
        assert!((y.value(166.666_666_666_7) - 10.0).abs() < 1e-6);
        assert_eq!(digitize_csv(&x, &y, &[(100.0, 100.0)], ("x", "y")), "x,y\n0,1\n");
        // Small values on a log axis are kept; ticks that cannot make an axis are refused.
        let small = Axis::new((0.0, 1e-12), (1.0, 1e-6), true).unwrap();
        assert!((small.text(0.5).parse::<f64>().unwrap() / 1e-9 - 1.0).abs() < 1e-6, "{}", small.text(0.5));
        assert!(Axis::new((0.0, 0.0), (1.0, 10.0), true).is_err());
        assert!(Axis::new((0.5, 0.0), (0.5, 10.0), false).is_err());
        assert!(Axis::new((0.0, 3.0), (1.0, 3.0), false).is_err());

        // 10 × 10 white image: one dark 2 × 2 grain inside, one touching the edge.
        let (w, h) = (10, 10);
        let mut img = vec![255u8; w * h * 4];
        for (x, y) in [(4, 4), (5, 4), (4, 5), (5, 5), (0, 8)] {
            img[(y * w + x) * 4..(y * w + x) * 4 + 3].fill(0);
        }
        let p = particles(&img, w, h, 128, false, 1, true);
        assert_eq!((p.len(), p[0].pixels, p[0].centre), (1, 4, (4.5, 4.5)));
        assert_eq!(p[0].outline.len(), 8);
        // Outlines go round the grain, and are as long as it is round.
        for r in [6.0, 15.0, 40.0] {
            let disc: Vec<u32> = (0..100 * 100).map(|i| (((i % 100) as f64 - 50.0).hypot((i / 100) as f64 - 50.0) <= r) as u32).collect();
            let p = &particles_of(&disc, 100, 100, 1)[0];
            let length = path_length(&p.outline, true) / (std::f64::consts::TAU * equivalent_diameter(p.pixels as f64) / 2.0);
            assert!((length - 1.0).abs() < 0.03, "{r}: {length}");
            assert!((polygon_area(&p.outline) / p.pixels as f64 - 1.0).abs() < 0.05);
        }
    }

    #[test]
    fn touching_grains_are_parted_and_single_ones_stay_whole() {
        // Discs of radius 20 and 14 that overlap in a neck, a long oval, a speck, a hole.
        let (w, h) = (200, 120);
        let mut gray = vec![180u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let r = |cx: f64, cy: f64| (x as f64 - cx).hypot(y as f64 - cy);
                let oval = ((x as f64 - 130.0) / 45.0).powi(2) + ((y as f64 - 60.0) / 12.0).powi(2) <= 1.0;
                if r(40.0, 50.0) <= 20.0 || r(40.0, 80.0) <= 14.0 || oval || (x, y) == (190, 10) {
                    gray[y * w + x] = 60;
                }
            }
        }
        gray[50 * w + 40] = 200;
        let mask = grain_mask(&gray, w, h, 120, false, 20);
        assert!(mask[50 * w + 40] && !mask[10 * w + 190], "the hole is filled, the speck left out");
        let size = |split| particles_of(&label_grains(&mask, w, h, split), w, h, 20);
        assert_eq!(size(false).len(), 2);
        let p = size(true);
        assert_eq!(p.len(), 3, "{p:?}");
        assert_eq!(p.iter().map(|p| p.pixels).sum::<usize>(), mask.iter().filter(|m| **m).count(), "no pixel is lost");
        let d = equivalent_diameter(p[0].pixels as f64);
        assert!((d - 40.0).abs() < 1.5, "{d}");
        // Lighter grains: a pixel at the threshold itself is one of them, never of neither.
        let both = |t| [false, true].map(|b| grain_mask(&gray, w, h, t, b, 1).iter().filter(|m| **m).count()).iter().sum::<usize>();
        assert_eq!((both(60), both(180)), (w * h, w * h));
    }

    #[test]
    fn scale_lengths_areas_and_stats() {
        assert_eq!(parse_length("50 µm"), Some((50.0, "µm".into())));
        assert_eq!(parse_length("50um"), Some((50.0, "µm".into())));
        assert_eq!(parse_length(" 0,5 mm "), Some((0.5, "mm".into())));
        assert_eq!(parse_length("200 nm"), Some((200.0, "nm".into())));
        // Thousands marks and decimal commas.
        assert_eq!(parse_length("1,000 nm"), Some((1000.0, "nm".into())));
        assert_eq!(parse_number("0,125"), Some(0.125));
        assert_eq!(parse_number("1,5"), Some(1.5));
        assert_eq!(parse_number("1,234,567"), Some(1_234_567.0));
        assert_eq!((parse_number("1,250.5"), parse_number("1.250,5")), (Some(1250.5), Some(1250.5)));
        assert_eq!((parse_number("\u{2212}2,5"), parse_number("\u{2212}1,000")), (Some(-2.5), Some(-1000.0)));
        assert_eq!((parse_number("1,5,2"), parse_number(""), parse_number("nan")), (None, None, None));
        assert_eq!(parse_length("50"), None);
        assert_eq!(parse_length("fifty µm"), None);
        assert_eq!(parse_length("-5 µm"), None);

        // A 100-pt scale bar is 50 µm: 0.5 µm per point.
        let s = Scale::from_bar(100.0, 50.0, "µm").unwrap();
        assert!((s.length(distance((0.0, 0.0), (30.0, 40.0))) - 25.0).abs() < 1e-9);
        // A 20 × 10 pt rectangle, drawn in either direction: 200 pt² = 50 µm².
        let rect = [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)];
        assert!((s.area(polygon_area(&rect)) - 50.0).abs() < 1e-9);
        let rev: Vec<_> = rect.iter().rev().copied().collect();
        assert_eq!(polygon_area(&rect), polygon_area(&rev));
        assert_eq!(path_length(&rect, true), 60.0);
        assert_eq!(path_length(&rect, false), 50.0);
        assert!((equivalent_diameter(std::f64::consts::PI * 25.0) - 10.0).abs() < 1e-9);
        assert!(Scale::from_bar(0.0, 50.0, "µm").is_none());

        let st = stats(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]);
        assert_eq!((st.n, st.mean, st.min, st.median, st.max), (8, 5.0, 2.0, 4.5, 9.0));
        assert!((st.sd - 2.138).abs() < 1e-3);
        assert_eq!(stats(&[3.0]).sd, 0.0);
        assert_eq!(fmt(0.01234), "0.0123");
        assert_eq!(fmt(12.345), "12.3");
        assert_eq!((fmt(0.00001234).as_str(), fmt(-0.0005).as_str(), fmt(1.2e-9).as_str()), ("0.0000123", "-0.000500", "1.20e-9"));
    }
}
