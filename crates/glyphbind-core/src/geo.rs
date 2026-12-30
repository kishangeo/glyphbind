//! Geospatial PDFs (Acrobat's Geospatial tools): geo-registered map areas (/VP viewports with
//! a /GEO measure), page point → latitude / longitude, geodesic distance and area, and
//! registering a map yourself from known corner coordinates.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{dictionary, Document, Object};

use crate::error::{GlyphbindError, Result};
use crate::inspect::deref;

/// A geo-registered area of a page.
#[derive(Debug, Clone, PartialEq)]
pub struct GeoMap {
    pub page: u32,
    pub name: String,
    /// The area in page (user-space) coordinates: x0, y0, x1, y1.
    pub bbox: [f64; 4],
    /// lat = a[0]·x + a[1]·y + a[2]; lon = a[3]·x + a[4]·y + a[5] (page coordinates).
    a: [f64; 6],
    /// The coordinate system's name or WKT, if given.
    pub gcs: String,
    /// A projected map (UTM / Transverse Mercator): `a` then gives northing / easting (metres).
    proj: Option<Tm>,
}

/// Transverse Mercator on WGS 84 (Snyder 1987, eqs. 8-9 to 8-25); UTM is a special case.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tm {
    lon0: f64,
    lat0: f64,
    k0: f64,
    fe: f64,
    fn_: f64,
}

const WGS_A: f64 = 6_378_137.0;
const WGS_E2: f64 = 0.006_694_379_990_141_317;

impl Tm {
    fn utm(zone: f64, south: bool) -> Tm {
        Tm { lon0: (zone * 6.0 - 183.0).to_radians(), lat0: 0.0, k0: 0.9996, fe: 500_000.0, fn_: if south { 10_000_000.0 } else { 0.0 } }
    }
    /// Meridian arc length from the equator.
    fn m(phi: f64) -> f64 {
        let (e2, e4, e6) = (WGS_E2, WGS_E2 * WGS_E2, WGS_E2 * WGS_E2 * WGS_E2);
        WGS_A * ((1.0 - e2 / 4.0 - 3.0 * e4 / 64.0 - 5.0 * e6 / 256.0) * phi - (3.0 * e2 / 8.0 + 3.0 * e4 / 32.0 + 45.0 * e6 / 1024.0) * (2.0 * phi).sin() + (15.0 * e4 / 256.0 + 45.0 * e6 / 1024.0) * (4.0 * phi).sin() - (35.0 * e6 / 3072.0) * (6.0 * phi).sin())
    }
    /// (lat, lon) in degrees -> (northing, easting).
    fn forward(&self, lat: f64, lon: f64) -> (f64, f64) {
        let (phi, ep2) = (lat.to_radians(), WGS_E2 / (1.0 - WGS_E2));
        let n = WGS_A / (1.0 - WGS_E2 * phi.sin().powi(2)).sqrt();
        let (t, c) = (phi.tan().powi(2), ep2 * phi.cos().powi(2));
        let a = (lon.to_radians() - self.lon0) * phi.cos();
        let x = self.k0 * n * (a + (1.0 - t + c) * a.powi(3) / 6.0 + (5.0 - 18.0 * t + t * t + 72.0 * c - 58.0 * ep2) * a.powi(5) / 120.0);
        let y = self.k0 * (Self::m(phi) - Self::m(self.lat0) + n * phi.tan() * (a * a / 2.0 + (5.0 - t + 9.0 * c + 4.0 * c * c) * a.powi(4) / 24.0 + (61.0 - 58.0 * t + t * t + 600.0 * c - 330.0 * ep2) * a.powi(6) / 720.0));
        (y + self.fn_, x + self.fe)
    }
    /// (northing, easting) -> (lat, lon) in degrees.
    fn inverse(&self, north: f64, east: f64) -> (f64, f64) {
        let (e2, ep2) = (WGS_E2, WGS_E2 / (1.0 - WGS_E2));
        let m = Self::m(self.lat0) + (north - self.fn_) / self.k0;
        let mu = m / (WGS_A * (1.0 - e2 / 4.0 - 3.0 * e2 * e2 / 64.0 - 5.0 * e2.powi(3) / 256.0));
        let e1 = (1.0 - (1.0 - e2).sqrt()) / (1.0 + (1.0 - e2).sqrt());
        let p1 = mu + (1.5 * e1 - 27.0 * e1.powi(3) / 32.0) * (2.0 * mu).sin() + (21.0 * e1 * e1 / 16.0 - 55.0 * e1.powi(4) / 32.0) * (4.0 * mu).sin() + (151.0 * e1.powi(3) / 96.0) * (6.0 * mu).sin() + (1097.0 * e1.powi(4) / 512.0) * (8.0 * mu).sin();
        let (c1, t1) = (ep2 * p1.cos().powi(2), p1.tan().powi(2));
        let s = 1.0 - e2 * p1.sin().powi(2);
        let (n1, r1) = (WGS_A / s.sqrt(), WGS_A * (1.0 - e2) / s.powf(1.5));
        let d = (east - self.fe) / (n1 * self.k0);
        let lat = p1 - (n1 * p1.tan() / r1) * (d * d / 2.0 - (5.0 + 3.0 * t1 + 10.0 * c1 - 4.0 * c1 * c1 - 9.0 * ep2) * d.powi(4) / 24.0 + (61.0 + 90.0 * t1 + 298.0 * c1 + 45.0 * t1 * t1 - 252.0 * ep2 - 3.0 * c1 * c1) * d.powi(6) / 720.0);
        let lon = self.lon0 + (d - (1.0 + 2.0 * t1 + c1) * d.powi(3) / 6.0 + (5.0 - 2.0 * c1 + 28.0 * t1 - 3.0 * c1 * c1 + 8.0 * ep2 + 24.0 * t1 * t1) * d.powi(5) / 120.0) / p1.cos();
        (lat.to_degrees(), lon.to_degrees())
    }
}

fn nums(o: Option<&Object>, doc: &Document) -> Vec<f64> {
    match o.map(|o| deref(doc, o)) {
        Some(Object::Array(a)) => a.iter().filter_map(|v| deref(doc, v).as_float().ok().map(f64::from).or_else(|| deref(doc, v).as_i64().ok().map(|i| i as f64))).collect(),
        _ => vec![],
    }
}

/// Least-squares solution of lat/lon = affine(x, y) through the given points.
fn fit(pts: &[((f64, f64), (f64, f64))]) -> Option<[f64; 6]> {
    if pts.len() < 3 {
        return None;
    }
    // Normal equations: M · c = r for c = (p, q, s) in v = p·x + q·y + s.
    let mut m = [[0.0f64; 3]; 3];
    let (mut r1, mut r2) = ([0.0f64; 3], [0.0f64; 3]);
    for ((x, y), (lat, lon)) in pts {
        let v = [*x, *y, 1.0];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += v[i] * v[j];
            }
            r1[i] += v[i] * lat;
            r2[i] += v[i] * lon;
        }
    }
    let det = |m: &[[f64; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d = det(&m);
    if d.abs() < 1e-12 {
        return None;
    }
    let solve = |r: [f64; 3]| {
        let mut out = [0.0; 3];
        for (k, o) in out.iter_mut().enumerate() {
            let mut mk = m;
            for i in 0..3 {
                mk[i][k] = r[i];
            }
            *o = det(&mk) / d;
        }
        out
    };
    let (a, b) = (solve(r1), solve(r2));
    Some([a[0], a[1], a[2], b[0], b[1], b[2]])
}

/// Every geo-registered area in the document.
pub fn geo_maps(doc: &Document) -> Vec<GeoMap> {
    maps(doc, None)
}

/// The geo-registered areas of one page.
pub fn page_maps(doc: &Document, page: u32) -> Vec<GeoMap> {
    maps(doc, Some(page))
}

fn maps(doc: &Document, only: Option<u32>) -> Vec<GeoMap> {
    let mut out = Vec::new();
    for (page, id) in doc.get_pages() {
        if only.is_some_and(|p| p != page) {
            continue;
        }
        let Ok(pd) = doc.get_dictionary(id) else { continue };
        out.extend(lgi_maps(doc, page, id, pd));
        let Ok(Object::Array(vps)) = pd.get(b"VP").map(|o| deref(doc, o)) else { continue };
        for vp in vps {
            let Ok(vp) = deref(doc, vp).as_dict() else { continue };
            let Some(m) = vp.get(b"Measure").ok().and_then(|m| deref(doc, m).as_dict().ok()) else { continue };
            if m.get(b"Subtype").ok().and_then(|s| s.as_name().ok()) != Some(b"GEO") {
                continue;
            }
            let bb = nums(vp.get(b"BBox").ok(), doc);
            if bb.len() != 4 {
                continue;
            }
            let bbox = [bb[0].min(bb[2]), bb[1].min(bb[3]), bb[0].max(bb[2]), bb[1].max(bb[3])];
            let g = nums(m.get(b"GPTS").ok(), doc);
            let mut l = nums(m.get(b"LPTS").ok(), doc);
            if l.is_empty() {
                l = nums(m.get(b"Bounds").ok(), doc);
            }
            if l.is_empty() {
                l = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0];
            }
            // LPTS are in the unit square of the viewport's box.
            let pts: Vec<_> = g
                .as_chunks::<2>().0.iter()
                .zip(l.chunks_exact(2))
                .map(|(g, l)| ((bbox[0] + l[0] * (bbox[2] - bbox[0]), bbox[1] + l[1] * (bbox[3] - bbox[1])), (g[0], g[1])))
                .collect();
            let Some(a) = fit(&pts) else { continue };
            let name = vp.get(b"Name").ok().and_then(|n| n.as_str().ok()).map(crate::inspect::decode_text_string).unwrap_or_default();
            let gcs = m
                .get(b"GCS")
                .ok()
                .and_then(|g| deref(doc, g).as_dict().ok())
                .and_then(|g| g.get(b"WKT").ok().or_else(|| g.get(b"EPSG").ok()))
                .map(|o| match o {
                    Object::String(s, _) => String::from_utf8_lossy(s).into_owned(),
                    Object::Integer(i) => format!("EPSG:{i}"),
                    _ => String::new(),
                })
                .unwrap_or_default();
            out.push(GeoMap { page, name, bbox, a, gcs, proj: None });
        }
    }
    out
}

/// A number written as a number or (as LGIDict does) a string.
fn num(doc: &Document, o: &Object) -> Option<f64> {
    match deref(doc, o) {
        Object::String(s, _) => String::from_utf8_lossy(s).trim().parse().ok(),
        o => o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64)),
    }
}

/// The older OGC best-practice encoding (/LGIDict): a CTM or registration points from page
/// to map coordinates.
/// Geographic, UTM (UT) and Transverse Mercator (TC) projections; the datum is taken as WGS 84.
/// ponytail: other projections (Lambert, Albers…) are skipped; add them as `Tm` is added.
fn lgi_maps(doc: &Document, page: u32, id: lopdf::ObjectId, pd: &lopdf::Dictionary) -> Vec<GeoMap> {
    let dicts: Vec<&lopdf::Dictionary> = match pd.get(b"LGIDict").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => vec![d],
        Ok(Object::Array(a)) => a.iter().filter_map(|o| deref(doc, o).as_dict().ok()).collect(),
        _ => return vec![],
    };
    let mut out = Vec::new();
    for d in dicts {
        let proj = d.get(b"Projection").ok().and_then(|p| deref(doc, p).as_dict().ok());
        let ptype = proj.and_then(|p| p.get(b"ProjectionType").ok()).and_then(|t| t.as_str().ok()).map(|t| String::from_utf8_lossy(t).into_owned()).unwrap_or_default();
        let pnum = |k: &[u8], dflt: f64| proj.and_then(|p| p.get(k).ok()).and_then(|v| num(doc, v)).unwrap_or(dflt);
        let tm = match ptype.as_str() {
            "GEOGRAPHIC" => None,
            "UT" => {
                let south = proj.and_then(|p| p.get(b"Hemisphere").ok()).and_then(|h| h.as_str().ok()).is_some_and(|h| h.eq_ignore_ascii_case(b"S"));
                let zone = pnum(b"Zone", 0.0);
                if !(1.0..=60.0).contains(&zone) {
                    continue;
                }
                Some(Tm::utm(zone, south))
            }
            "TC" => Some(Tm { lon0: pnum(b"CentralMeridian", 0.0).to_radians(), lat0: pnum(b"OriginLatitude", 0.0).to_radians(), k0: pnum(b"ScaleFactor", 1.0), fe: pnum(b"FalseEasting", 0.0), fn_: pnum(b"FalseNorthing", 0.0) }),
            _ => continue,
        };
        let list = |k: &[u8]| -> Vec<f64> {
            match d.get(k).map(|o| deref(doc, o)) {
                Ok(Object::Array(a)) => a.iter().filter_map(|v| num(doc, v)).collect(),
                _ => vec![],
            }
        };
        // Page → (lon, lat) or (easting, northing): a CTM, or a fit through registration points [x y X Y].
        let a = match list(b"CTM").as_slice() {
            [a, b, c, dd, e, f] => Some([*b, *dd, *f, *a, *c, *e]),
            _ => {
                let pts: Vec<((f64, f64), (f64, f64))> = match d.get(b"Registration").map(|o| deref(doc, o)) {
                    Ok(Object::Array(r)) => r
                        .iter()
                        .filter_map(|p| match deref(doc, p) {
                            Object::Array(v) if v.len() >= 4 => Some(((num(doc, &v[0])?, num(doc, &v[1])?), (num(doc, &v[3])?, num(doc, &v[2])?))),
                            _ => None,
                        })
                        .collect(),
                    _ => vec![],
                };
                fit(&pts)
            }
        };
        let Some(a) = a else { continue };
        let n = list(b"Neatline");
        let bbox = if n.len() >= 4 {
            let xs = n.iter().step_by(2);
            let ys = n.iter().skip(1).step_by(2);
            [xs.clone().cloned().fold(f64::MAX, f64::min), ys.clone().cloned().fold(f64::MAX, f64::min), xs.cloned().fold(f64::MIN, f64::max), ys.cloned().fold(f64::MIN, f64::max)]
        } else {
            crate::inspect::page_box(doc, id, b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0])
        };
        let gcs = d.get(b"Description").ok().and_then(|t| t.as_str().ok()).map(|t| String::from_utf8_lossy(t).into_owned()).unwrap_or_default();
        out.push(GeoMap { page, name: "Map".into(), bbox, a, gcs, proj: tm });
    }
    out
}

impl GeoMap {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.bbox[0] && x <= self.bbox[2] && y >= self.bbox[1] && y <= self.bbox[3]
    }

    /// Latitude and longitude (degrees) of a page point.
    pub fn to_geo(&self, x: f64, y: f64) -> (f64, f64) {
        let a = &self.a;
        let (u, v) = (a[0] * x + a[1] * y + a[2], a[3] * x + a[4] * y + a[5]);
        match self.proj {
            Some(t) => t.inverse(u, v),
            None => (u, v),
        }
    }

    /// The page point of a latitude / longitude (for "find a location").
    pub fn to_page(&self, lat: f64, lon: f64) -> Option<(f64, f64)> {
        let a = &self.a;
        let det = a[0] * a[4] - a[1] * a[3];
        if det.abs() < 1e-15 {
            return None;
        }
        let (lat, lon) = match self.proj {
            Some(t) => t.forward(lat, lon),
            None => (lat, lon),
        };
        let (u, v) = (lat - a[2], lon - a[5]);
        Some(((u * a[4] - a[1] * v) / det, (a[0] * v - a[3] * u) / det))
    }
}

/// The map that holds a page point.
pub fn map_at(doc: &Document, page: u32, x: f64, y: f64) -> Option<GeoMap> {
    page_maps(doc, page).into_iter().find(|m| m.contains(x, y))
}

/// The WGS 84 ellipsoid: equatorial radius (m) and flattening.
const EARTH_A: f64 = 6_378_137.0;
const EARTH_F: f64 = 1.0 / 298.257_223_563;

/// Distance in metres on the WGS 84 ellipsoid (Vincenty's inverse formula, good to a
/// millimetre; the Earth taken as a sphere is off by up to 0.5 %).
pub fn geodesic_distance(p: (f64, f64), q: (f64, f64)) -> f64 {
    let (a, f) = (EARTH_A, EARTH_F);
    let b = a * (1.0 - f);
    let l = (q.1 - p.1).to_radians();
    let ((s1, c1), (s2, c2)) = (((1.0 - f) * p.0.to_radians().tan()).atan().sin_cos(), ((1.0 - f) * q.0.to_radians().tan()).atan().sin_cos());
    let mut lam = l;
    for _ in 0..200 {
        let (sl, cl) = lam.sin_cos();
        let sin = ((c2 * sl).powi(2) + (c1 * s2 - s1 * c2 * cl).powi(2)).sqrt();
        if sin == 0.0 {
            return 0.0;
        }
        let cos = s1 * s2 + c1 * c2 * cl;
        let sigma = sin.atan2(cos);
        let sin_al = c1 * c2 * sl / sin;
        let cos2 = 1.0 - sin_al * sin_al;
        let mid = if cos2 > 1e-12 { cos - 2.0 * s1 * s2 / cos2 } else { 0.0 };
        let c = f / 16.0 * cos2 * (4.0 + f * (4.0 - 3.0 * cos2));
        let next = l + (1.0 - c) * f * sin_al * (sigma + c * sin * (mid + c * cos * (2.0 * mid * mid - 1.0)));
        if (next - lam).abs() < 1e-12 {
            let u2 = cos2 * (a * a - b * b) / (b * b);
            let big_a = 1.0 + u2 / 16384.0 * (4096.0 + u2 * (u2 * (320.0 - 175.0 * u2) - 768.0));
            let big_b = u2 / 1024.0 * (256.0 + u2 * (u2 * (74.0 - 47.0 * u2) - 128.0));
            let d = big_b * sin * (mid + big_b / 4.0 * (cos * (2.0 * mid * mid - 1.0) - big_b / 6.0 * mid * (4.0 * sin * sin - 3.0) * (4.0 * mid * mid - 3.0)));
            return b * big_a * (sigma - d);
        }
        lam = next;
    }
    // Points almost opposite each other on the globe, where the formula does not settle.
    let (p1, p2) = (p.0.to_radians(), q.0.to_radians());
    let h = ((p2 - p1) / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (l / 2.0).sin().powi(2);
    2.0 * 6_371_008.8 * h.sqrt().min(1.0).asin()
}

/// Area in square metres of a polygon of (lat, lon) points on the WGS 84 ellipsoid (on the
/// sphere of the same area).
pub fn geodesic_area(pts: &[(f64, f64)]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let e2 = EARTH_F * (2.0 - EARTH_F);
    let e = e2.sqrt();
    let q = |s: f64| (1.0 - e2) * (s / (1.0 - e2 * s * s) + (e * s).atanh() / e);
    let pole = q(1.0);
    // The sine of each point's latitude on that sphere.
    let sin = |lat: f64| q(lat.to_radians().sin()) / pole;
    let mut s = 0.0;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        s += (b.1 - a.1).to_radians() * (2.0 + sin(a.0) + sin(b.0));
    }
    (s * EARTH_A * EARTH_A * pole / 2.0 / 2.0).abs()
}

/// "23.4567° N, 79.1234° E".
pub fn format_lat_lon(lat: f64, lon: f64) -> String {
    format!("{:.5}° {}, {:.5}° {}", lat.abs(), if lat >= 0.0 { 'N' } else { 'S' }, lon.abs(), if lon >= 0.0 { 'E' } else { 'W' })
}

/// Reads "23.45, 79.12", "23.45 N 79.12 E", "S 23.45 W 79.12" or "23°27'N 79°7'E" (also with
/// the longitude first, when N, S, E and W tell) as (lat, lon).
pub fn parse_lat_lon(s: &str) -> Option<(f64, f64)> {
    let mut up = s.to_uppercase().replace(['\u{2212}', '\u{2013}'], "-");
    let lon_first = matches!((up.find("LON"), up.find("LAT")), (Some(o), Some(a)) if o < a);
    for word in ["LATITUDE", "LONGITUDE", "LAT", "LONG", "LON", "DEGREES", "DEG", "AND"] {
        up = up.replace(word, ";");
    }
    // Each coordinate: degrees, minutes, seconds, and its letter.
    let mut vals: Vec<(f64, Option<char>)> = Vec::new();
    let (mut cur, mut num, mut before, mut marked): (Vec<f64>, String, Option<char>, bool) = (Vec::new(), String::new(), None, false);
    fn flush(num: &mut String, cur: &mut Vec<f64>) -> Option<()> {
        if !num.is_empty() {
            cur.push(std::mem::take(num).parse().ok()?);
        }
        Some(())
    }
    fn finish(cur: &mut Vec<f64>, vals: &mut Vec<(f64, Option<char>)>, letter: Option<char>) -> Option<()> {
        if cur.is_empty() {
            return Some(());
        }
        let (m, s) = (*cur.get(1).unwrap_or(&0.0), *cur.get(2).unwrap_or(&0.0));
        if cur.len() > 3 || !(0.0..60.0).contains(&m) || !(0.0..60.0).contains(&s) {
            return None;
        }
        let v = (cur[0].abs() + m / 60.0 + s / 3600.0) * if cur[0].is_sign_negative() { -1.0 } else { 1.0 };
        vals.push((if matches!(letter, Some('S' | 'W')) { -v } else { v }, letter));
        cur.clear();
        Some(())
    }
    let mut last = ' ';
    for c in up.chars() {
        // (A dash inside "23-27-12 N" is no minus.)
        let starts = !last.is_ascii_digit();
        last = c;
        match c {
            '0'..='9' | '.' => num.push(c),
            '-' if num.is_empty() && starts => num.push(c),
            '°' | 'º' | '˚' | '\'' | '"' | '′' | '″' | '’' | '”' => {
                marked = true;
                flush(&mut num, &mut cur)?;
            }
            ',' | ';' => {
                flush(&mut num, &mut cur)?;
                if !cur.is_empty() {
                    finish(&mut cur, &mut vals, before.take())?;
                }
            }
            'N' | 'E' | 'S' | 'W' => {
                flush(&mut num, &mut cur)?;
                if cur.is_empty() {
                    before = Some(c);
                } else if before.is_some() {
                    finish(&mut cur, &mut vals, before.replace(c))?;
                } else {
                    finish(&mut cur, &mut vals, Some(c))?;
                }
            }
            _ => flush(&mut num, &mut cur)?,
        }
    }
    flush(&mut num, &mut cur)?;
    // "23.45 79.12": two numbers, not degrees and minutes.
    if vals.is_empty() && cur.len() == 2 && !marked && before.is_none() {
        vals = cur.drain(..).map(|v| (v, None)).collect();
    }
    finish(&mut cur, &mut vals, before)?;
    let [mut a, mut b] = vals[..] else { return None };
    if lon_first || matches!(a.1, Some('E' | 'W')) || matches!(b.1, Some('N' | 'S')) {
        std::mem::swap(&mut a, &mut b);
    }
    let fits = !matches!(a.1, Some('E' | 'W')) && !matches!(b.1, Some('N' | 'S'));
    (fits && a.0.abs() <= 90.0 && b.0.abs() <= 180.0).then_some((a.0, b.0))
}

/// Geo-registers an area of a page from its corners' coordinates (top-left, top-right,
/// bottom-right, bottom-left, each (lat, lon)), as Acrobat's Geospatial Registration does.
pub fn register_map(doc: &mut Document, page: u32, rect: [f64; 4], corners: [(f64, f64); 4], name: &str) -> Result<()> {
    let id = *doc.get_pages().get(&page).ok_or_else(|| GlyphbindError::InvalidArgument(format!("No page {page}")))?;
    if (rect[2] - rect[0]).abs() < 1.0 || (rect[3] - rect[1]).abs() < 1.0 {
        return Err(GlyphbindError::InvalidArgument("Draw a larger map area".into()));
    }
    let r = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
    // Unit-square corners in the same order: TL (0,1), TR (1,1), BR (1,0), BL (0,0).
    let lpts = [0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    let gpts: Vec<f64> = corners.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let real = |v: &[f64]| Object::Array(v.iter().map(|x| Object::Real(*x as f32)).collect());
    let wgs84 = r#"GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]]"#;
    // ponytail: lopdf writes f32 reals, about 1 m at these degree values; enough for maps.
    let gpts_obj = real(&gpts);
    let vp = dictionary! {
        "Type" => "Viewport",
        "BBox" => real(&r),
        "Name" => Object::string_literal(if name.trim().is_empty() { "Map" } else { name.trim() }),
        "Measure" => dictionary! {
            "Type" => "Measure", "Subtype" => "GEO",
            "Bounds" => real(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0]),
            "GPTS" => gpts_obj,
            "LPTS" => real(&lpts),
            "GCS" => dictionary! { "Type" => "GEOGCS", "EPSG" => 4326, "WKT" => Object::string_literal(wgs84) },
        },
    };
    let mut vps = match doc.get_dictionary(id)?.get(b"VP").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    vps.push(Object::Dictionary(vp));
    doc.get_dictionary_mut(id)?.set("VP", Object::Array(vps));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_map_gives_coordinates_distances_and_round_trips() {
        let mut doc = crate::pages::blank_document(600.0, 400.0);
        // A 1° × 1° map near Katol (21.27 N, 78.58 E) drawn at 100..500 × 50..350.
        register_map(&mut doc, 1, [100.0, 50.0, 500.0, 350.0], [(22.0, 78.0), (22.0, 79.0), (21.0, 79.0), (21.0, 78.0)], "Katol").unwrap();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let doc = Document::load_mem(&bytes).unwrap();
        let maps = geo_maps(&doc);
        assert_eq!(maps.len(), 1);
        let m = &maps[0];
        assert_eq!((m.name.as_str(), m.gcs.contains("WGS 84")), ("Katol", true));
        let (lat, lon) = m.to_geo(300.0, 200.0);
        assert!((lat - 21.5).abs() < 1e-4 && (lon - 78.5).abs() < 1e-4, "{lat} {lon}");
        let (x, y) = m.to_page(21.27, 78.58).unwrap();
        let back = m.to_geo(x, y);
        assert!((back.0 - 21.27).abs() < 1e-6 && (back.1 - 78.58).abs() < 1e-6);
        assert!(map_at(&doc, 1, 50.0, 50.0).is_none());
        // One degree of latitude is about 111.2 km.
        // Against PROJ's geodesics on WGS 84.
        for (a, b, want) in [((22.3, 87.3), (28.6, 77.2), 1_231_584.033), ((0.0, 0.0), (0.0, 1.0), 111_319.491), ((0.0, 0.0), (1.0, 0.0), 110_574.389), ((-33.86, 151.21), (51.5, -0.12), 16_988_534.460), ((10.0, 20.0), (10.001, 20.002), 245.595)] {
            let d = geodesic_distance(a, b);
            assert!((d - want).abs() < 0.002, "{a:?} {b:?}: {d}");
        }
        assert_eq!(geodesic_distance((10.0, 20.0), (10.0, 20.0)), 0.0);
        assert!((geodesic_distance((0.0, 0.0), (0.3, 179.9)) / 1.997e7 - 1.0).abs() < 0.01, "almost opposite");
        let a = geodesic_area(&[(60.0, 10.0), (60.0, 10.1), (60.1, 10.1), (60.1, 10.0)]);
        assert!((a / 62_074_670.4 - 1.0).abs() < 2e-4, "{a}");
        let a = geodesic_area(&[(22.0, 78.0), (22.0, 79.0), (21.0, 79.0), (21.0, 78.0)]);
        assert!((a / 1e6 - 11_530.0).abs() < 100.0, "{}", a / 1e6);
        assert_eq!(format_lat_lon(21.27, -78.5), "21.27000° N, 78.50000° W");
        assert_eq!(parse_lat_lon("21.27, 78.58"), Some((21.27, 78.58)));
        let p = parse_lat_lon("21°16'12\"N 78°34'48\"E").unwrap();
        assert!((p.0 - 21.27).abs() < 1e-9 && (p.1 - 78.58).abs() < 1e-9);
        assert_eq!(parse_lat_lon("12 S, 45 W"), Some((-12.0, -45.0)));
        for t in ["S 12.5, W 45", "S12.5 W45", "\u{2212}12.5, \u{2212}45", "12°30'S 45°W", "45 W, 12.5 S", "lat -12.5 lon -45", "-12.5 -45"] {
            assert_eq!(parse_lat_lon(t), Some((-12.5, -45.0)), "{t}");
        }
        assert_eq!((parse_lat_lon("hello"), parse_lat_lon("12 N, 45 N"), parse_lat_lon("12°75'N 45°E"), parse_lat_lon("12")), (None, None, None, None));
    }

    #[test]
    fn utm_and_transverse_mercator_match_proj() {
        // Reference values from PROJ (pyproj 3.6): EPSG:326xx / 327xx -> EPSG:4326.
        for (zone, south, e, n, lat, lon) in [(31.0, false, 448_251.0, 5_411_932.0, 48.858_193_84, 2.294_489_25), (44.0, true, 700_000.0, 7_500_000.0, -22.595_067_60, 82.945_550_22), (44.0, false, 300_000.0, 2_350_000.0, 21.240_646_99, 79.072_769_33)] {
            let t = Tm::utm(zone, south);
            let (la, lo) = t.inverse(n, e);
            assert!((la - lat).abs() < 1e-7 && (lo - lon).abs() < 1e-7, "{la} {lo}");
            let (nn, ee) = t.forward(lat, lon);
            assert!((nn - n).abs() < 0.01 && (ee - e).abs() < 0.01, "{nn} {ee}");
        }
        // An OGC LGIDict UTM map: 16.6667 m per point from E 440000, N 5405000.
        let mut doc = crate::pages::blank_document(600.0, 600.0);
        let pid = doc.get_pages()[&1];
        let s = Object::string_literal;
        let ctm: Vec<Object> = ["16.6667", "0", "0", "16.6667", "440000", "5405000"].iter().map(|v| s(*v)).collect();
        let lgi = dictionary! { "Type" => "LGIDict", "Version" => s("2.1"), "CTM" => ctm,
            "Projection" => dictionary! { "Type" => "Projection", "ProjectionType" => s("UT"), "Datum" => s("WGE"), "Zone" => 31, "Hemisphere" => s("N") } };
        doc.get_dictionary_mut(pid).unwrap().set("LGIDict", lgi);
        let m = &geo_maps(&doc)[0];
        let (lat, lon) = m.to_geo((448_251.0 - 440_000.0) / 16.6667, (5_411_932.0 - 5_405_000.0) / 16.6667);
        assert!((lat - 48.858_19).abs() < 1e-4 && (lon - 2.294_49).abs() < 1e-4, "{lat} {lon}");
        let (x, y) = m.to_page(lat, lon).unwrap();
        assert!((x - 495.06).abs() < 0.1 && (y - 415.92).abs() < 0.1, "{x} {y}");
    }
}
