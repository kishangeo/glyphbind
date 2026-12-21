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
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    /// Area in image pixels and its centre (pixels).
    pub pixels: usize,
    pub centre: (f64, f64),
}

/// Counts grains in an RGBA image: pixels darker (or, with `bright`, lighter) than
/// `threshold` (0–255 grey) joined 8-connected; specks under `min_pixels` and grains touching
/// the edge (cut off, so their size is unknown) are left out.
pub fn particles(rgba: &[u8], width: usize, height: usize, threshold: u8, bright: bool, min_pixels: usize) -> Vec<Particle> {
    let on: Vec<bool> = rgba
        .as_chunks::<4>().0.iter()
        .map(|p| {
            let g = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            if bright { g > threshold } else { g < threshold }
        })
        .collect();
    particles_in_mask(&on, width, height, min_pixels)
}

/// Grains in a mask (`true` = grain pixel, rows of `width`), as for [`particles`].
pub fn particles_in_mask(on: &[bool], width: usize, height: usize, min_pixels: usize) -> Vec<Particle> {
    let mut seen = vec![false; on.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..on.len() {
        if !on[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut n, mut sx, mut sy, mut edge) = (0usize, 0f64, 0f64, false);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % width, i / width);
            n += 1;
            sx += x as f64;
            sy += y as f64;
            edge |= x == 0 || y == 0 || x + 1 == width || y + 1 == height;
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                        continue;
                    }
                    let j = ny as usize * width + nx as usize;
                    if on[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if n >= min_pixels && !edge {
            out.push(Particle { pixels: n, centre: (sx / n as f64, sy / n as f64) });
        }
    }
    out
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
        let p = particles(&img, w, h, 128, false, 1);
        assert_eq!(p, vec![Particle { pixels: 4, centre: (4.5, 4.5) }]);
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
