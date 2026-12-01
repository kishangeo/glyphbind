//! Evaluating PDF functions (ISO 32000-1, 7.10): sampled (type 0), exponential (2),
//! stitching (3) and PostScript calculator (4). Used to turn spot-colour tints into
//! process colours.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Document, Object};

use crate::inspect::deref;

fn num(o: &Object) -> Option<f64> {
    o.as_float().map(f64::from).or_else(|_| o.as_i64().map(|i| i as f64)).ok()
}

fn nums(doc: &Document, o: Option<&Object>) -> Option<Vec<f64>> {
    deref(doc, o?).as_array().ok()?.iter().map(|x| num(deref(doc, x))).collect()
}

fn clip_to(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo.min(hi)).min(hi.max(lo))
}

/// The outputs of function `f` for `input`, or None if it cannot be evaluated.
pub fn eval(doc: &Document, f: &Object, input: &[f64]) -> Option<Vec<f64>> {
    eval_depth(doc, f, input, 0)
}

fn eval_depth(doc: &Document, f: &Object, input: &[f64], depth: usize) -> Option<Vec<f64>> {
    if depth > 8 {
        return None;
    }
    // An array of 1-output functions (allowed for shadings and tints).
    if let Object::Array(fs) = deref(doc, f) {
        return fs.iter().map(|g| eval_depth(doc, g, input, depth + 1).and_then(|v| v.first().copied())).collect();
    }
    let (dict, stream) = match deref(doc, f) {
        Object::Dictionary(d) => (d, None),
        Object::Stream(s) => (&s.dict, Some(s)),
        _ => return None,
    };
    let domain = nums(doc, dict.get(b"Domain").ok()).unwrap_or_else(|| vec![0.0, 1.0]);
    let x: Vec<f64> = input.iter().enumerate().map(|(i, v)| clip_to(*v, *domain.get(2 * i).unwrap_or(&0.0), *domain.get(2 * i + 1).unwrap_or(&1.0))).collect();
    let mut out = match dict.get(b"FunctionType").ok().and_then(num)? as i64 {
        2 => {
            let c0 = nums(doc, dict.get(b"C0").ok()).unwrap_or_else(|| vec![0.0]);
            let c1 = nums(doc, dict.get(b"C1").ok()).unwrap_or_else(|| vec![1.0]);
            let n = dict.get(b"N").ok().and_then(num).unwrap_or(1.0);
            let t = x.first().copied().unwrap_or(0.0).powf(n);
            c0.iter().zip(&c1).map(|(a, b)| a + t * (b - a)).collect()
        }
        3 => {
            let fns = deref(doc, dict.get(b"Functions").ok()?).as_array().ok()?;
            let bounds = nums(doc, dict.get(b"Bounds").ok()).unwrap_or_default();
            let encode = nums(doc, dict.get(b"Encode").ok())?;
            let t = *x.first()?;
            let k = bounds.iter().take_while(|b| t >= **b).count().min(fns.len() - 1);
            let lo = if k == 0 { domain[0] } else { bounds[k - 1] };
            let hi = if k == bounds.len() { domain[1] } else { bounds[k] };
            let (e0, e1) = (encode[2 * k], encode[2 * k + 1]);
            let u = if (hi - lo).abs() < 1e-12 { e0 } else { e0 + (t - lo) / (hi - lo) * (e1 - e0) };
            eval_depth(doc, &fns[k], &[u], depth + 1)?
        }
        0 => sampled(doc, dict, stream?, &x, &domain)?,
        4 => {
            let data = stream?.decompressed_content().unwrap_or_else(|_| stream.map(|s| s.content.clone()).unwrap_or_default());
            calculator(&String::from_utf8_lossy(&data), &x)?
        }
        _ => return None,
    };
    if let Some(range) = nums(doc, dict.get(b"Range").ok()) {
        for (i, v) in out.iter_mut().enumerate() {
            if let (Some(lo), Some(hi)) = (range.get(2 * i), range.get(2 * i + 1)) {
                *v = clip_to(*v, *lo, *hi);
            }
        }
    }
    Some(out)
}

/// Type 0: a sample table, linearly interpolated in the first input (nearest sample
/// in any others).
fn sampled(doc: &Document, d: &lopdf::Dictionary, s: &lopdf::Stream, x: &[f64], domain: &[f64]) -> Option<Vec<f64>> {
    let size: Vec<usize> = nums(doc, d.get(b"Size").ok())?.into_iter().map(|v| v as usize).collect();
    let bps = d.get(b"BitsPerSample").ok().and_then(num)? as usize;
    let range = nums(doc, d.get(b"Range").ok())?;
    let n = range.len() / 2;
    let encode = nums(doc, d.get(b"Encode").ok()).unwrap_or_else(|| size.iter().flat_map(|s| [0.0, (*s as f64 - 1.0).max(0.0)]).collect());
    let decode = nums(doc, d.get(b"Decode").ok()).unwrap_or_else(|| range.clone());
    let data = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
    let max = ((1u64 << bps) - 1) as f64;
    let sample = |index: usize, j: usize| -> Option<f64> {
        let bit = (index * n + j) * bps;
        let mut v: u64 = 0;
        for b in 0..bps {
            let byte = *data.get((bit + b) / 8)?;
            v = (v << 1) | ((byte >> (7 - (bit + b) % 8)) & 1) as u64;
        }
        Some(v as f64)
    };
    // Position in the table for each input.
    let pos: Vec<f64> = x.iter().enumerate().map(|(i, v)| {
        let (d0, d1) = (domain[2 * i], domain[2 * i + 1]);
        let e = encode[2 * i] + (v - d0) / (d1 - d0).max(1e-12) * (encode[2 * i + 1] - encode[2 * i]);
        e.clamp(0.0, size[i] as f64 - 1.0)
    }).collect();
    let mut stride = 1;
    let mut base = 0;
    for (i, p) in pos.iter().enumerate().skip(1) {
        stride *= size[i - 1];
        base += p.round() as usize * stride;
    }
    let (p0, frac) = (pos[0].floor() as usize, pos[0] - pos[0].floor());
    let p1 = (p0 + 1).min(size[0] - 1);
    (0..n)
        .map(|j| {
            let a = sample(base + p0, j)?;
            let b = sample(base + p1, j)?;
            let v = a + frac * (b - a);
            Some(decode[2 * j] + v / max * (decode[2 * j + 1] - decode[2 * j]))
        })
        .collect()
}

#[derive(Debug, Clone)]
enum Tok {
    Num(f64),
    Op(String),
    Block(Vec<Tok>),
}

fn parse(src: &str) -> Option<Vec<Tok>> {
    fn block(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<Vec<Tok>> {
        let mut out = Vec::new();
        let mut word = String::new();
        let flush = |w: &mut String, out: &mut Vec<Tok>| {
            if !w.is_empty() {
                out.push(match w.parse::<f64>() {
                    Ok(v) => Tok::Num(v),
                    Err(_) => Tok::Op(std::mem::take(w)),
                });
                w.clear();
            }
        };
        while let Some(c) = chars.next() {
            match c {
                '{' => {
                    flush(&mut word, &mut out);
                    out.push(Tok::Block(block(chars)?));
                }
                '}' => {
                    flush(&mut word, &mut out);
                    return Some(out);
                }
                c if c.is_whitespace() => flush(&mut word, &mut out),
                c => word.push(c),
            }
        }
        flush(&mut word, &mut out);
        Some(out)
    }
    let mut chars = src.trim().chars().peekable();
    // The program is one outer { … } block.
    while chars.peek().is_some_and(|c| *c != '{') {
        chars.next();
    }
    chars.next()?;
    block(&mut chars)
}

/// Type 4: runs the PostScript calculator program on the inputs.
pub fn calculator(src: &str, input: &[f64]) -> Option<Vec<f64>> {
    let prog = parse(src)?;
    let mut st: Vec<f64> = input.to_vec();
    run(&prog, &mut st, 0)?;
    Some(st)
}

fn run(prog: &[Tok], st: &mut Vec<f64>, depth: usize) -> Option<()> {
    if depth > 32 {
        return None;
    }
    let mut i = 0;
    while i < prog.len() {
        match &prog[i] {
            Tok::Num(v) => st.push(*v),
            Tok::Block(_) => {
                // `bool {…} if` or `bool {…} {…} ifelse`
                let (a, b) = (&prog[i], prog.get(i + 1));
                match (a, b, prog.get(i + 2)) {
                    (Tok::Block(t), Some(Tok::Op(op)), _) if op == "if" => {
                        if st.pop()? != 0.0 {
                            run(t, st, depth + 1)?;
                        }
                        i += 1;
                    }
                    (Tok::Block(t), Some(Tok::Block(f)), Some(Tok::Op(op))) if op == "ifelse" => {
                        if st.pop()? != 0.0 { run(t, st, depth + 1)? } else { run(f, st, depth + 1)? }
                        i += 2;
                    }
                    _ => return None,
                }
            }
            Tok::Op(op) => {
                let b = |v: bool| if v { 1.0 } else { 0.0 };
                macro_rules! two {
                    ($f:expr) => {{
                        let y = st.pop()?;
                        let x = st.pop()?;
                        st.push($f(x, y));
                    }};
                }
                macro_rules! one {
                    ($f:expr) => {{
                        let x = st.pop()?;
                        st.push($f(x));
                    }};
                }
                match op.as_str() {
                    "add" => two!(|x, y| x + y),
                    "sub" => two!(|x, y| x - y),
                    "mul" => two!(|x, y| x * y),
                    "div" => two!(|x: f64, y: f64| if y == 0.0 { 0.0 } else { x / y }),
                    "idiv" => two!(|x: f64, y: f64| if y == 0.0 { 0.0 } else { (x.trunc() / y.trunc()).trunc() }),
                    "mod" => two!(|x: f64, y: f64| if y == 0.0 { 0.0 } else { x.trunc() % y.trunc() }),
                    "exp" => two!(|x: f64, y: f64| x.powf(y)),
                    "atan" => two!(|x: f64, y: f64| { let a = x.atan2(y).to_degrees(); if a < 0.0 { a + 360.0 } else { a } }),
                    "eq" => two!(|x, y| b(x == y)),
                    "ne" => two!(|x, y| b(x != y)),
                    "gt" => two!(|x, y| b(x > y)),
                    "ge" => two!(|x, y| b(x >= y)),
                    "lt" => two!(|x, y| b(x < y)),
                    "le" => two!(|x, y| b(x <= y)),
                    "and" => two!(|x: f64, y: f64| ((x as i64) & (y as i64)) as f64),
                    "or" => two!(|x: f64, y: f64| ((x as i64) | (y as i64)) as f64),
                    "xor" => two!(|x: f64, y: f64| ((x as i64) ^ (y as i64)) as f64),
                    "bitshift" => two!(|x: f64, y: f64| if y >= 0.0 { ((x as i64) << (y as i64)) as f64 } else { ((x as i64) >> (-y as i64)) as f64 }),
                    "neg" => one!(|x: f64| -x),
                    "abs" => one!(f64::abs),
                    "ceiling" => one!(f64::ceil),
                    "floor" => one!(f64::floor),
                    "round" => one!(|x: f64| (x + 0.5).floor()),
                    "truncate" | "cvi" => one!(f64::trunc),
                    "cvr" => one!(|x| x),
                    "sqrt" => one!(|x: f64| x.max(0.0).sqrt()),
                    "sin" => one!(|x: f64| x.to_radians().sin()),
                    "cos" => one!(|x: f64| x.to_radians().cos()),
                    "ln" => one!(|x: f64| x.max(1e-300).ln()),
                    "log" => one!(|x: f64| x.max(1e-300).log10()),
                    "not" => one!(|x: f64| if x == 0.0 || x == 1.0 { b(x == 0.0) } else { !(x as i64) as f64 }),
                    "true" => st.push(1.0),
                    "false" => st.push(0.0),
                    "pop" => {
                        st.pop()?;
                    }
                    "dup" => st.push(*st.last()?),
                    "exch" => {
                        let n = st.len();
                        if n < 2 {
                            return None;
                        }
                        st.swap(n - 1, n - 2);
                    }
                    "copy" => {
                        let n = st.pop()? as usize;
                        let len = st.len();
                        if n > len {
                            return None;
                        }
                        let top: Vec<f64> = st[len - n..].to_vec();
                        st.extend(top);
                    }
                    "index" => {
                        let n = st.pop()? as usize;
                        let v = *st.get(st.len().checked_sub(n + 1)?)?;
                        st.push(v);
                    }
                    "roll" => {
                        let j = st.pop()? as i64;
                        let n = st.pop()? as usize;
                        let len = st.len();
                        if n > len {
                            return None;
                        }
                        if n > 0 {
                            let part = &mut st[len - n..];
                            let k = j.rem_euclid(n as i64) as usize;
                            part.rotate_right(k);
                        }
                    }
                    _ => return None,
                }
            }
        }
        i += 1;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator_programs() {
        // A typical spot tint transform: tint → C M Y K.
        let p = "{dup 0 mul exch dup 0.6 mul exch dup 1 mul exch 0 mul}";
        assert_eq!(calculator(p, &[0.5]).unwrap(), vec![0.0, 0.3, 0.5, 0.0]);
        assert_eq!(calculator("{2 index 1 roll pop}", &[1.0, 2.0, 3.0]).unwrap(), vec![1.0, 2.0]);
        assert_eq!(calculator("{dup 0.5 gt {1} {0} ifelse}", &[0.7]).unwrap(), vec![0.7, 1.0]);
        assert_eq!(calculator("{1 2 3 3 1 roll}", &[]).unwrap(), vec![3.0, 1.0, 2.0]);
        assert!(calculator("{frobnicate}", &[1.0]).is_none());
    }

    #[test]
    fn exponential_stitching_and_sampled() {
        let doc = Document::new();
        let exp = Object::Dictionary(lopdf::dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "C0" => vec![0.into(), 0.into()], "C1" => vec![1.into(), Object::Real(0.5)], "N" => 1 });
        assert_eq!(eval(&doc, &exp, &[0.5]).unwrap(), vec![0.5, 0.25]);
        let stitch = Object::Dictionary(lopdf::dictionary! { "FunctionType" => 3, "Domain" => vec![0.into(), 1.into()], "Functions" => vec![exp.clone(), exp.clone()], "Bounds" => vec![Object::Real(0.5)], "Encode" => vec![0.into(), 1.into(), 1.into(), 0.into()] });
        assert_eq!(eval(&doc, &stitch, &[0.25]).unwrap(), vec![0.5, 0.25]);
        assert_eq!(eval(&doc, &stitch, &[1.0]).unwrap(), vec![0.0, 0.0]);
        let table = lopdf::Stream::new(lopdf::dictionary! { "FunctionType" => 0, "Domain" => vec![0.into(), 1.into()], "Range" => vec![0.into(), 1.into()], "Size" => vec![2.into()], "BitsPerSample" => 8 }, vec![0, 255]);
        let v = eval(&doc, &Object::Stream(table), &[0.25]).unwrap();
        assert!((v[0] - 0.25).abs() < 1e-9, "{v:?}");
    }
}
