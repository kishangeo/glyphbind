//! Calibrated measurement on images (e.g. SEM / BSE micrographs): a scale bar sets
//! how many real units one PDF point represents; lengths and areas are then given
//! in those units. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

/// Real units per PDF point, from a scale bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Scale {
    pub units_per_pt: f64,
    pub unit: String,
}

impl Scale {
    /// A scale bar `bar_pt` points long that stands for `real` `unit`.
    pub fn from_bar(bar_pt: f64, real: f64, unit: &str) -> Option<Scale> {
        (bar_pt > 0.5 && real > 0.0 && real.is_finite()).then(|| Scale { units_per_pt: real / bar_pt, unit: unit.to_string() })
    }

    pub fn length(&self, pt: f64) -> f64 {
        pt * self.units_per_pt
    }

    pub fn area(&self, pt2: f64) -> f64 {
        pt2 * self.units_per_pt * self.units_per_pt
    }
}

/// Reads a scale-bar label such as "50 µm", "50um", "0.5 mm", "200 nm", "1 cm".
/// Returns the value and the unit written the usual way ("µm" for um / microns).
pub fn parse_length(text: &str) -> Option<(f64, String)> {
    let t = text.trim().replace(',', ".");
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(t.len());
    let value: f64 = t[..split].trim().parse().ok()?;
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

/// A number with sensible precision for its size (e.g. 0.0123, 1.23, 123.4, 12345).
pub fn fmt(v: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        "0".into()
    } else if a < 0.1 {
        format!("{v:.4}")
    } else if a < 10.0 {
        format!("{v:.3}")
    } else if a < 1000.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_lengths_areas_and_stats() {
        assert_eq!(parse_length("50 µm"), Some((50.0, "µm".into())));
        assert_eq!(parse_length("50um"), Some((50.0, "µm".into())));
        assert_eq!(parse_length(" 0,5 mm "), Some((0.5, "mm".into())));
        assert_eq!(parse_length("200 nm"), Some((200.0, "nm".into())));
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
    }
}
