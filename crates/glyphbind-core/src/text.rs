//! Text geometry: where every glyph sits on a page, so text can be selected,
//! marked up, found on the page, and truly removed (redaction).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::HashMap;

use lopdf::content::{Content, Operation};
use lopdf::Encoding;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};

use crate::inspect::SearchOptions;
use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inherited_attr};

type Mat = [f64; 6];
const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mul(a: &Mat, b: &Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(m: &Mat, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

fn num(o: &Object) -> f64 {
    match o {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => *r as f64,
        _ => 0.0,
    }
}

fn mat(ops: &[Object]) -> Option<Mat> {
    (ops.len() == 6).then(|| [num(&ops[0]), num(&ops[1]), num(&ops[2]), num(&ops[3]), num(&ops[4]), num(&ops[5])])
}

/// One glyph on a page, in user space.
#[derive(Debug, Clone)]
pub struct Glyph {
    pub text: String,
    /// Axis-aligned box `[x0, y0, x1, y1]`.
    pub bbox: [f64; 4],
    /// Font size in user-space units (≈ line height).
    pub size: f64,
    /// Unit vector of the writing direction (1, 0 for ordinary upright text).
    pub dir: (f64, f64),
    /// Index of the page-level content operator that drew it (the `Do` for form XObjects).
    pub op: usize,
    /// The font object, its character code and advance width (1/1000 text space).
    pub font: Option<ObjectId>,
    pub code: Vec<u8>,
    pub width: f64,
    /// A space character comes right before this glyph in the file.
    pub space_before: bool,
    /// … or right after it.
    pub space_after: bool,
    /// Drawn in no colour (text mode 3): the hidden text layer over a scan.
    pub invisible: bool,
    /// Lies outside the frame of the figure it belongs to: a figure cut out of a whole page often
    /// brings the rest of that page along, unseen.
    pub cropped: bool,
}

impl Glyph {
    /// A word starts at this glyph, `gap` after `prev`, the glyph before it on its line: a
    /// visible gap (more than `visible` em, from [`word_gap`]), any gap at all where the file itself has a space (justified lines set tight
    /// have word gaps under 0.2 em), or no gap when the file has a space between just these two
    /// (the hidden text of a scan, whose letters are wider than the printed ones).
    pub fn starts_word(&self, prev: &Glyph, gap: f64, visible: f64) -> bool {
        gap > self.size * visible || (self.space_before && (gap > self.size * 0.05 || (prev.space_after)))
    }

    pub(crate) fn center(&self) -> (f64, f64) {
        ((self.bbox[0] + self.bbox[2]) / 2.0, (self.bbox[1] + self.bbox[3]) / 2.0)
    }
}

/// The gap before glyph `i` of a line, from the end of the glyph before it. Of a superscript and a
/// subscript set over one another, the one nearer to that side counts.
pub(crate) fn gap_before(line: &[&Glyph], i: usize) -> f64 {
    let (f, g, p) = (Frame::of(line), line[i], line[i - 1]);
    let (mut end, mut start) = (f.span(p).1, f.span(g).0);
    if g.size > p.size * 1.15 {
        end = line[..i].iter().rev().take(24).take_while(|q| (q.size - p.size).abs() < p.size * 0.1).map(|q| f.span(q).1).fold(end, f64::max);
    } else if p.size > g.size * 1.15 {
        start = line[i..].iter().take(24).take_while(|q| (q.size - g.size).abs() < g.size * 0.1).map(|q| f.span(q).0).fold(start, f64::min);
    }
    start - end
}

/// The smallest gap, in em, that parts two words on this line: 0.2, or less where the letters
/// stand close, since a justified line may be set with word gaps of 0.15 em and no spaces.
pub fn word_gap(line: &[&Glyph]) -> f64 {
    let f = Frame::of(line);
    let mut gaps: Vec<f64> = line.windows(2).map(|w| (f.span(w[1]).0 - f.span(w[0]).1) / w[1].size.max(0.01)).collect();
    if gaps.len() < 8 {
        return 0.2;
    }
    gaps.sort_by(f64::total_cmp);
    (gaps[gaps.len() / 2].max(0.0) + 0.12).min(0.2)
}

fn spread_ligatures(s: String) -> String {
    if !s.contains(|c| ('\u{fb00}'..='\u{fb06}').contains(&c)) {
        return s;
    }
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\u{fb00}' => out.push_str("ff"),
            '\u{fb01}' => out.push_str("fi"),
            '\u{fb02}' => out.push_str("fl"),
            '\u{fb03}' => out.push_str("ffi"),
            '\u{fb04}' => out.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => out.push_str("st"),
            c => out.push(c),
        }
    }
    out
}

/// The character of a WinAnsi code (None for control codes and unused slots).
pub(crate) fn win_ansi_char(b: u8) -> Option<char> {
    const HIGH: [u16; 32] = [
        0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
    ];
    match b {
        0x20..=0x7E | 0xA0..=0xFF => Some(b as char),
        0x80..=0x9F => char::from_u32(HIGH[(b - 0x80) as usize] as u32).filter(|c| *c != '\0'),
        _ => None,
    }
}

/// The names that a simple font's /Differences gives to its codes.
pub(crate) fn different_names(doc: &Document, dict: &Dictionary) -> HashMap<u8, Vec<u8>> {
    let mut names = HashMap::new();
    if let Ok(Ok(diffs)) = dict.get(b"Encoding").map(|e| deref(doc, e)).and_then(Object::as_dict).map(|e| e.get(b"Differences").map(|d| deref(doc, d))) {
        if let Ok(list) = diffs.as_array() {
            let mut code = 0i64;
            for item in list {
                match deref(doc, item) {
                    Object::Integer(c) => code = *c,
                    Object::Name(n) => {
                        // Matplotlib names its glyphs by number ("uni00000013"), which is no
                        // character; their codes are the characters.
                        let numbered = glyph_name_to_text(n).is_some_and(|t| t.chars().any(char::is_control));
                        if (0..256).contains(&code) && !numbered {
                            names.insert(code as u8, n.clone());
                        }
                        code += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    names
}

/// Unicode text for a glyph name (Adobe Glyph List conventions): uniXXXX, uXXXX[XX],
/// ligatures (fi, ffl, T_h, f_f_i), letters, digits, Greek and common punctuation;
/// suffixes such as ".sc" or ".alt" are ignored.
pub(crate) fn glyph_name_to_text(name: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(name).ok()?;
    let base = name.split('.').next().unwrap_or(name);
    if base.is_empty() {
        return None;
    }
    if base.contains('_') {
        return base.split('_').map(|p| glyph_name_to_text(p.as_bytes())).collect::<Option<String>>();
    }
    if let Some(hex) = base.strip_prefix("uni") {
        if hex.len() >= 4 && hex.len() % 4 == 0 {
            return (0..hex.len()).step_by(4).map(|i| u32::from_str_radix(&hex[i..i + 4], 16).ok().and_then(char::from_u32)).collect();
        }
    }
    if let Some(hex) = base.strip_prefix('u') {
        if (4..=6).contains(&hex.len()) {
            if let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                return Some(c.to_string());
            }
        }
    }
    if base.len() == 1 && base.chars().all(|c| c.is_ascii_alphabetic()) {
        return Some(base.to_string());
    }
    let s = match base {
        "ff" => "ff", "fi" => "fi", "fl" => "fl", "ffi" => "ffi", "ffl" => "ffl", "Th" => "Th", "st" => "st",
        "zero" => "0", "one" => "1", "two" => "2", "three" => "3", "four" => "4", "five" => "5", "six" => "6", "seven" => "7", "eight" => "8", "nine" => "9",
        "space" | "nbspace" | "nonbreakingspace" => " ", "period" => ".", "comma" => ",", "colon" => ":", "semicolon" => ";", "hyphen" | "minus" => "-", "endash" => "–", "emdash" => "—",
        "quoteright" => "’", "quoteleft" => "‘", "quotedblleft" => "“", "quotedblright" => "”", "quotesingle" => "'", "quotedbl" => "\"", "exclam" => "!", "question" => "?",
        "parenleft" => "(", "parenright" => ")", "bracketleft" => "[", "bracketright" => "]", "braceleft" => "{", "braceright" => "}", "slash" => "/", "backslash" => "\\",
        "percent" => "%", "ampersand" => "&", "asterisk" => "*", "plus" => "+", "equal" => "=", "less" => "<", "greater" => ">", "at" => "@", "numbersign" => "#", "dollar" => "$",
        "bullet" => "•", "periodcentered" | "middot" => "·", "ellipsis" => "…", "degree" => "°", "plusminus" => "±", "multiply" => "×", "divide" => "÷", "mu" | "micro" => "µ",
        "similar" => "∼", "simequal" => "≃", "openbullet" => "◦", "circleplus" => "⊕", "lessmuch" => "≪", "greatermuch" => "≫", "asteriskmath" => "∗", "square" => "□", "vextendsingle" | "bar" => "|",
        "greaterorequalslant" => "≥", "lessorequalslant" => "≤", "integraldisplay" | "integraltext" => "∫", "summationdisplay" | "summationtext" => "∑", "epsilon1" => "ε", "Gamma1" => "Γ", "Delta1" => "Δ", "Theta1" => "Θ", "Lambda1" => "Λ", "Xi1" => "Ξ", "Pi1" => "Π", "Sigma1" => "Σ", "Phi1" => "Φ", "Psi1" => "Ψ", "Omega1" => "Ω", "lessorsimilar" => "≲", "greaterorsimilar" => "≳", "triangleleftsld" => "◀", "trianglerightsld" => "▶", "star" => "⋆", "theta1" => "ϑ", "phi1" => "ϕ",
        "copyrightserif" | "circlecopyrt" => "©", "Euro" => "€", "dieresis" => "¨", "acute" => "´", "grave" => "`", "cedilla" => "¸", "ring" => "˚", "caron" => "ˇ", "macron" => "¯",
        "parenleftbig" | "parenleftBig" | "parenleftbigg" | "parenleftBigg" => "(", "parenrightbig" | "parenrightBig" | "parenrightbigg" | "parenrightBigg" => ")", "bracketleftbig" | "bracketleftBig" | "bracketleftbigg" | "bracketleftBigg" => "[",
        "bracketrightbig" | "bracketrightBig" | "bracketrightbigg" | "bracketrightBigg" => "]", "braceleftbig" | "braceleftBig" | "braceleftbigg" | "braceleftBigg" => "{", "bracerightbig" | "bracerightBig" | "bracerightbigg" | "bracerightBigg" => "}",
        "approxequal" => "≈", "lessequal" => "≤", "greaterequal" => "≥", "notequal" => "≠", "infinity" => "∞", "arrowright" => "→", "arrowleft" => "←", "dagger" => "†", "daggerdbl" => "‡",
        "section" => "§", "paragraph" => "¶", "copyright" => "©", "registered" => "®", "trademark" => "™", "angstrom" | "Aring" => "Å", "aring" => "å", "germandbls" => "ß",
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ", "epsilon" => "ε", "zeta" => "ζ", "eta" => "η", "theta" => "θ", "iota" => "ι", "kappa" => "κ", "lambda" => "λ",
        "nu" => "ν", "xi" => "ξ", "omicron" => "ο", "pi" => "π", "rho" => "ρ", "sigma" => "σ", "tau" => "τ", "upsilon" => "υ", "phi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        "Alpha" => "Α", "Beta" => "Β", "Gamma" => "Γ", "Delta" => "Δ", "Theta" => "Θ", "Lambda" => "Λ", "Pi" => "Π", "Sigma" => "Σ", "Phi" => "Φ", "Psi" => "Ψ", "Omega" => "Ω",
        "cent" => "¢", "sterling" => "£", "yen" => "¥", "currency" => "¤", "asciicircum" => "^", "asciitilde" => "~", "guillemotleft" => "«", "guillemotright" => "»", "guilsinglleft" => "‹", "guilsinglright" => "›",
        "fraction" => "⁄", "exclamdown" => "¡", "questiondown" => "¿", "ordfeminine" => "ª", "ordmasculine" => "º",
        "AE" => "Æ", "ae" => "æ", "OE" => "Œ", "oe" => "œ", "Oslash" => "Ø", "oslash" => "ø", "Lslash" => "Ł", "lslash" => "ł", "Eth" => "Ð", "eth" => "ð", "Thorn" => "Þ", "thorn" => "þ", "dotlessi" => "ı",
        "Aogonek" => "Ą", "aogonek" => "ą", "Eogonek" => "Ę", "eogonek" => "ę", "Dcroat" => "Đ", "dcroat" => "đ", "Scommaaccent" => "Ș", "scommaaccent" => "ș", "Tcommaaccent" => "Ț", "tcommaaccent" => "ț",
        "onesuperior" => "¹", "twosuperior" => "²", "threesuperior" => "³", "onequarter" => "¼", "onehalf" => "½", "threequarters" => "¾",
        "perthousand" => "‰", "florin" => "ƒ", "quotesinglbase" => "‚", "quotedblbase" => "„", "brokenbar" => "¦", "logicalnot" => "¬", "underscore" => "_",
        "circumflex" => "ˆ", "tilde" => "˜", "breve" => "˘", "dotaccent" => "˙", "hungarumlaut" => "˝", "ogonek" => "˛",
        "partialdiff" => "∂", "summation" => "∑", "product" => "∏", "radical" => "√", "integral" => "∫", "proportional" => "∝",
        // "odieresis": a letter and its accent.
        _ => {
            if let Some(s) = maths_name(base).or_else(|| cyrillic_name(base)) {
                return Some(s);
            }
            let (letter, accent) = base.split_at_checked(1)?;
            let sign = match accent {
                "dieresis" => '¨', "acute" => '´', "grave" => '`', "circumflex" => 'ˆ', "tilde" => '˜', "ring" => '˚',
                "cedilla" => '¸', "caron" => 'ˇ', "breve" => '˘', "macron" => '¯', "dotaccent" => '˙', "hungarumlaut" => '˝',
                _ => return None,
            };
            let (_, letters, joined) = ACCENTS.iter().find(|a| a.0 == sign)?;
            return joined.chars().nth(letters.chars().position(|c| letter.starts_with(c))?).map(String::from);
        }
    };
    Some(s.to_string())
}

/// The names of the signs in TeX's maths fonts (in all their sizes: "parenleftBigg") and of the
/// Greek letters, with their accents.
fn maths_name(name: &str) -> Option<String> {
    let plain = ["display", "text", "Bigg", "bigg", "Big", "big"].iter().find_map(|s| name.strip_suffix(s)).filter(|n| !n.is_empty()).unwrap_or(name);
    const NAMES: &str = "element ∈ owner ∋ suchthat ∋ notelement ∉ notsubset ⊄ prime ′ minute ′ second ″ mapsto ↦ equivalence ≡ congruent ≅ angbracketleft ⟨ angbracketright ⟩ universal ∀ existential ∃ union ∪ intersection ∩ \
        perpendicular ⊥ logicalor ∨ logicaland ∧ floorleft ⌊ floorright ⌋ ceilingleft ⌈ ceilingright ⌉ emptyset ∅ vector \u{20d7} triangle △ triangleinv ▽ trianglesolid ▲ triangleleft ◁ triangleright ▷ tildewide ˜ tildewider ˜ tildewidest ˜ \
        hatwide ˆ hatwider ˆ hatwidest ˆ similarequal ≃ reflexsubset ⊆ reflexsuperset ⊇ propersubset ⊂ propersuperset ⊃ subsetsqequal ⊑ supersetsqequal ⊒ radical √ product ∏ coproduct ∐ summation ∑ integral ∫ contintegral ∮ nabla ∇ gradient ∇ \
        lscript ℓ dotlessj ȷ circlemultiply ⊗ circleplus ⊕ circleminus ⊖ circledot ⊙ circledivide ⊘ circle ○ bardbl ∥ vextenddouble ∥ arrowup ↑ arrowdown ↓ arrowboth ↔ arrowdblright ⇒ arrowdblleft ⇐ arrowdblboth ⇔ arrowdblup ⇑ arrowdbldown ⇓ \
        arrowbothv ↕ arrowupdn ↕ arrowdblbothv ⇕ arrownortheast ↗ arrowsoutheast ↘ arrownorthwest ↖ arrowsouthwest ↙ wreathproduct ≀ unionsq ⊔ intersectionsq ⊓ unionmulti ⊎ turnstileleft ⊢ turnstileright ⊣ latticetop ⊤ spade ♠ heart ♡ club ♣ diamond ♢ \
        rho1 ϱ pi1 ϖ omega1 ϖ sigma1 ς sigmafinal ς precedes ≺ precedesequal ⪯ follows ≻ followsequal ⪰ planckover2pi1 ℏ planckover2pi ℏ minusplus ∓ lozenge ◊ equivasymptotic ≍ diamondmath ⋄ aleph ℵ Rfractur ℜ Ifractur ℑ weierstrass ℘ \
        negationslash \u{338} squaresolid ■ filledbox ■ dotmath ⋅ therefore ∴ angle ∠ parenlefttp ⎛ parenleftex ⎜ parenleftbt ⎝ parenrighttp ⎞ parenrightex ⎟ parenrightbt ⎠ bracketlefttp ⎡ bracketleftex ⎢ bracketleftbt ⎣ \
        bracketrighttp ⎤ bracketrightex ⎥ bracketrightbt ⎦ bracelefttp ⎧ braceleftmid ⎨ braceleftbt ⎩ braceex ⎪ bracerighttp ⎫ bracerightmid ⎬ bracerightbt ⎭ backslash \\ slash / sfthyphen - checkmark ✓ male ♂ female ♀ estimated ℮ \
        copyrightsans © registersans ® registerserif ® trademarksans ™ trademarkserif ™ Idot İ Idotaccent İ hbar ħ longs ſ \
        Epsilon Ε Zeta Ζ Eta Η Iota Ι Kappa Κ Mu Μ Nu Ν Xi Ξ Omicron Ο Rho Ρ Tau Τ Upsilon Υ Upsilon1 ϒ Chi Χ alphatonos ά epsilontonos έ etatonos ή iotatonos ί omicrontonos ό upsilontonos ύ omegatonos ώ \
        Alphatonos Ά Epsilontonos Έ Etatonos Ή Iotatonos Ί Omicrontonos Ό Upsilontonos Ύ Omegatonos Ώ iotadieresis ϊ upsilondieresis ϋ iotadieresistonos ΐ upsilondieresistonos ΰ Iotadieresis Ϊ Upsilondieresis Ϋ tonos ΄ dieresistonos ΅ anoteleia ·";
    static SIGNS: std::sync::LazyLock<HashMap<&str, &str>> = std::sync::LazyLock::new(|| NAMES.split_ascii_whitespace().collect::<Vec<_>>().chunks(2).map(|w| (w[0], w[1])).collect());
    SIGNS.get(name).or_else(|| SIGNS.get(plain)).map(|s| s.to_string())
}

/// Cyrillic letters by Adobe's numbers ("afii10065") and by LaTeX's names ("cyra", "CYRZH").
fn cyrillic_name(name: &str) -> Option<String> {
    if let Some(n) = name.strip_prefix("afii").and_then(|n| n.parse::<u32>().ok()) {
        let letter = |first: u32, n: u32| match n {
            6 => first - 0x10 + if first == 0x410 { 1 } else { 0x31 },
            0..=5 => first + n,
            _ => first + n - 1,
        };
        let more = |list: &str, n: u32| list.chars().nth(n as usize).map(String::from);
        return match n {
            10017..=10049 => char::from_u32(letter(0x410, n - 10017)).map(String::from),
            10065..=10097 => char::from_u32(letter(0x430, n - 10065)).map(String::from),
            10050..=10062 => more("ҐЂЃЄЅІЇЈЉЊЋЌЎ", n - 10050),
            10098..=10110 => more("ґђѓєѕіїјљњћќў", n - 10098),
            10145 => Some("Џ".into()),
            10193 => Some("џ".into()),
            61352 => Some("№".into()),
            208 => Some("―".into()),
            _ => None,
        };
    }
    let large = name.starts_with("CYR");
    let sound = name.strip_prefix(if large { "CYR" } else { "cyr" })?.to_ascii_lowercase();
    let n = "a b v g d e zh z i ishrt k l m n o p r s t u f h c ch sh shch hrdsn ery sftsn erev yu ya".split(' ').position(|s| s == sound)? as u32;
    char::from_u32(if large { 0x410 } else { 0x430 } + n).map(String::from)
}

#[derive(Default)]
struct ToUnicode {
    chars: HashMap<u32, String>,
    /// First code, last code and the text of the first. Kept as ranges: scans often map all
    /// 65,536 codes in one, and every page reads the map anew.
    ranges: Vec<(u32, u32, Vec<u8>)>,
}

impl ToUnicode {
    fn get(&self, code: u32) -> Option<String> {
        self.chars.get(&code).cloned().or_else(|| self.ranges.iter().rev().find(|(a, b, _)| (*a..=*b).contains(&code)).map(|(a, _, t)| utf16(t, code - a)))
    }

    fn is_empty(&self) -> bool {
        self.chars.is_empty() && self.ranges.is_empty()
    }
}

fn utf16(b: &[u8], add: u32) -> String {
    let mut u: Vec<u16> = b.chunks(2).map(|c| c.iter().fold(0u16, |v, x| (v << 8) | *x as u16)).collect();
    if let Some(last) = u.last_mut() {
        *last = last.wrapping_add(add as u16);
    }
    String::from_utf16_lossy(&u)
}

/// A font's /ToUnicode map, read leniently: every bfchar and bfrange entry in the stream,
/// whatever surrounds them. lopdf parses these maps strictly, rejects many that real files
/// carry (printer drivers, old distillers) and then answers with StandardEncoding.
// ponytail: keyed by code value alone; key by (length, value) if a file mixes 1- and 2-byte codes.
fn to_unicode_map(data: &[u8]) -> ToUnicode {
    let code = |b: &[u8]| b.iter().fold(0u32, |v, x| (v << 8) | *x as u32);
    let mut map = ToUnicode::default();
    // mode: 0 outside, 1 in a bfchar section, 2 in a bfrange section.
    let (mut mode, mut hexes, mut in_array) = (0u8, Vec::<Vec<u8>>::new(), false);
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'<' if mode != 0 => {
                let end = data[i..].iter().position(|b| *b == b'>').map_or(data.len(), |p| i + p);
                let digits: Vec<u8> = data[i + 1..end].iter().filter_map(|b| (*b as char).to_digit(16).map(|d| d as u8)).collect();
                hexes.push(digits.chunks(2).map(|p| (p[0] << 4) | p.get(1).copied().unwrap_or(0)).collect());
                i = end + 1;
                if mode == 1 && hexes.len() == 2 {
                    map.chars.insert(code(&hexes[0]), utf16(&hexes[1], 0));
                    hexes.clear();
                } else if mode == 2 && !in_array && hexes.len() == 3 {
                    map.ranges.push((code(&hexes[0]), code(&hexes[1]), hexes[2].clone()));
                    hexes.clear();
                }
            }
            b'[' if mode == 2 && hexes.len() == 2 => {
                in_array = true;
                i += 1;
            }
            b']' if in_array => {
                let lo = code(&hexes[0]);
                for (k, dst) in hexes[2..].iter().enumerate() {
                    map.chars.insert(lo + k as u32, utf16(dst, 0));
                }
                hexes.clear();
                in_array = false;
                i += 1;
            }
            b if b.is_ascii_alphabetic() => {
                let end = data[i..].iter().position(|b| !b.is_ascii_alphabetic()).map_or(data.len(), |p| i + p);
                mode = match &data[i..end] {
                    b"beginbfchar" => 1,
                    b"beginbfrange" => 2,
                    b"endbfchar" | b"endbfrange" => 0,
                    _ => mode,
                };
                if matches!(&data[i..end], b"beginbfchar" | b"beginbfrange" | b"endbfchar" | b"endbfrange") {
                    hexes.clear();
                    in_array = false;
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    map
}

/// A run of glyphs on one line.
#[derive(Debug, Clone)]
pub struct TextLine {
    pub text: String,
    pub bbox: [f64; 4],
    /// Largest font size on the line (user space).
    pub size: f64,
}

struct Font<'a> {
    two_byte: bool,
    widths: HashMap<u32, f64>,
    default_width: f64,
    /// Type 3 fonts use their own glyph space.
    scale: f64,
    /// How tall its letters are at size 1: not 1 for old TeX files, whose bitmap fonts are drawn in dots.
    tall: f64,
    encoding: Option<Encoding<'a>>,
    id: Option<ObjectId>,
    /// Glyph names from a simple font's /Differences, for codes its ToUnicode map
    /// leaves empty (publishers' fonts often do this for ligatures such as "fi").
    names: HashMap<u8, Vec<u8>>,
    /// The font's /ToUnicode map, by code.
    unicode: ToUnicode,
    /// lopdf gave up on the /Differences (one glyph name it does not know is enough) and
    /// answered with StandardEncoding: the names are read here instead.
    differences_lost: bool,
    /// What the codes of publishers' symbol fonts stand for, and of fonts that name their
    /// glyphs by number; empty for other fonts.
    symbols: HashMap<u8, String>,
    /// What the font's private codes stand for: those of Symbol, Wingdings and OpenSymbol differ.
    private: fn(char) -> Option<char>,
    /// Symbol has no Latin letters: a map that says "m" there means "μ".
    greek: bool,
    /// Word's SymbolMT by glyph number: 80 is "μ" (109 in Symbol's own codes).
    glyphs: bool,
}

impl Font<'_> {
    fn width(&self, code: u32) -> f64 {
        self.widths.get(&code).copied().unwrap_or(self.default_width) * self.scale
    }

    /// The text of a character code, with joined letters taken apart ("ﬁ" is read as "fi"), so
    /// that searching, copying and redacting "significant" works however the paper was set.
    fn decode(&self, bytes: &[u8]) -> String {
        if self.glyphs {
            let code = bytes.iter().fold(0u32, |c, b| (c << 8) | *b as u32);
            if (3..=176).contains(&code) && self.unicode.get(code).is_none_or(|s| s.chars().eq(char::from_u32(code))) {
                let n = (code + if code < 98 { 29 } else { 63 }) as u8;
                return adobe_symbol(n).or_else(|| n.is_ascii().then_some(n as char)).map(String::from).unwrap_or_default();
            }
        }
        let s = spread_ligatures(self.decode_as_written(bytes));
        if self.greek {
            return s.chars().map(|c| if c.is_ascii_alphabetic() { adobe_symbol(c as u8) } else { (self.private)(c) }.unwrap_or(c)).collect();
        }
        if !s.contains(|c| ('\u{e000}'..='\u{f8ff}').contains(&c)) {
            return s;
        }
        s.chars().map(|c| (self.private)(c).unwrap_or(c)).collect()
    }

    fn decode_as_written(&self, bytes: &[u8]) -> String {
        let blank = |s: &str| s.is_empty() || s.chars().all(|c| c.is_control() || c == '\u{fffd}');
        // The font's own ToUnicode map comes first (ISO 32000-2, 9.10.2).
        let symbol = if self.two_byte { None } else { bytes.first().and_then(|b| Some((*b, self.symbols.get(b)?))) };
        // (A map that only repeats the code, as "¼" for the "=" at 188, or the glyph's name, as "8"
        // for a "°" that is named "eight", says nothing.)
        let echo = |b: u8, s: &String| win_ansi_char(b).map(String::from).as_ref() == Some(s) || self.names.get(&b).and_then(|n| glyph_name_to_text(n)).as_ref() == Some(s);
        if let Some(s) = self.unicode.get(bytes.iter().fold(0u32, |c, b| (c << 8) | *b as u32)).filter(|s| !blank(s) && symbol.is_none_or(|(b, _)| !echo(b, s) && !matches!(s.as_str(), "¼" | "½" | "¾" | "ð" | "Þ" | "þ"))) {
            return s;
        }
        if let Some((_, s)) = symbol {
            return s.clone();
        }
        if self.differences_lost {
            if let Some(s) = bytes.first().and_then(|b| self.names.get(b)).and_then(|n| glyph_name_to_text(n)) {
                return s;
            }
        }
        let s = match &self.encoding {
            Some(e) => e.bytes_to_string(bytes).unwrap_or_default(),
            None if self.two_byte => String::new(),
            None => bytes.iter().map(|b| *b as char).collect(),
        };
        if !blank(&s) || self.two_byte {
            return s;
        }
        // Fall back to the glyph names, then to WinAnsi.
        let fixed: String = bytes
            .iter()
            .map(|b| match self.names.get(b) {
                Some(n) => glyph_name_to_text(n).unwrap_or_default(),
                None => win_ansi_char(*b).map(String::from).unwrap_or_default(),
            })
            .collect();
        if fixed.is_empty() { s } else { fixed }
    }
}

fn load_font<'a>(doc: &'a Document, dict: &'a Dictionary) -> Font<'a> {
    let subtype = dict.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
    let mut widths = HashMap::new();
    let mut default_width = 500.0;
    let mut scale = 1.0;
    let two_byte = subtype == b"Type0";
    if two_byte {
        default_width = 1000.0;
        let desc = dict
            .get(b"DescendantFonts")
            .ok()
            .and_then(|o| deref(doc, o).as_array().ok())
            .and_then(|a| a.first())
            .and_then(|o| deref(doc, o).as_dict().ok());
        if let Some(desc) = desc {
            if let Ok(dw) = desc.get(b"DW") {
                default_width = num(deref(doc, dw));
            }
            if let Ok(Object::Array(w)) = desc.get(b"W").map(|o| deref(doc, o)) {
                let mut i = 0;
                while i + 1 < w.len() {
                    let first = num(deref(doc, &w[i])) as u32;
                    match deref(doc, &w[i + 1]) {
                        Object::Array(list) => {
                            for (k, v) in list.iter().enumerate() {
                                widths.insert(first + k as u32, num(deref(doc, v)));
                            }
                            i += 2;
                        }
                        last if i + 2 < w.len() => {
                            let (last, wv) = (num(last) as u32, num(deref(doc, &w[i + 2])));
                            for c in first..=last.min(first + 65_535) {
                                widths.insert(c, wv);
                            }
                            i += 3;
                        }
                        _ => break,
                    }
                }
            }
        }
    } else {
        let first = dict.get(b"FirstChar").map(|o| num(deref(doc, o))).unwrap_or(0.0) as u32;
        if let Ok(Object::Array(w)) = dict.get(b"Widths").map(|o| deref(doc, o)) {
            for (k, v) in w.iter().enumerate() {
                widths.insert(first + k as u32, num(deref(doc, v)));
            }
            // Codes outside the list have no width unless the font says so (ISO 32000-2, table 120):
            // publishers leave accents out, "Sto¨ffler", and set them over the letter.
            if !w.is_empty() {
                default_width = 0.0;
            }
        }
        if let Some(d) = dict.get(b"FontDescriptor").ok().and_then(|o| deref(doc, o).as_dict().ok()) {
            if let Ok(mw) = d.get(b"MissingWidth") {
                default_width = num(deref(doc, mw));
            }
        }
        if subtype == b"Type3" {
            if let Ok(Object::Array(m)) = dict.get(b"FontMatrix").map(|o| deref(doc, o)) {
                scale = m.first().map(|v| num(deref(doc, v)) * 1000.0).unwrap_or(1.0);
            }
        }
    }
    let mut tall = 1.0;
    if subtype == b"Type3" {
        // (A digit is half as wide as the font is tall, and so are the small letters on average.)
        let mean = |codes: std::ops::RangeInclusive<u32>| {
            let w: Vec<f64> = codes.filter_map(|c| widths.get(&c).copied()).filter(|w| *w > 0.0).collect();
            (!w.is_empty()).then(|| 2.0 * w.iter().sum::<f64>() / w.len() as f64)
        };
        let boxed = || dict.get(b"FontBBox").ok().and_then(|b| deref(doc, b).as_array().ok()).filter(|b| b.len() == 4).map(|b| (num(deref(doc, &b[3])) - num(deref(doc, &b[1]))).abs());
        let em = mean(48..=57).or_else(|| mean(97..=122)).or_else(boxed).unwrap_or(0.0) * scale.abs() / 1000.0;
        if em > 2.5 {
            tall = em;
        }
    }
    let mut names = if two_byte { HashMap::new() } else { different_names(doc, dict) };
    let unicode = dict
        .get(b"ToUnicode")
        .ok()
        .and_then(|o| deref(doc, o).as_stream().ok())
        .and_then(|s| s.get_plain_content_with_limit(16 << 20).ok())
        .map(|d| to_unicode_map(&d))
        .unwrap_or_default();
    // (lopdf would read the same ToUnicode map again, slowly.)
    let encoding = if two_byte && !unicode.is_empty() { None } else { dict.get_font_encoding(doc).ok() };
    if !two_byte && subtype != b"Type3" {
        for (code, name) in built_in_names(doc, dict) {
            names.entry(code).or_insert(name);
        }
    }
    let differences_lost = !names.is_empty() && matches!(encoding, Some(Encoding::OneByteEncoding(_)));
    let win_ansi = dict.get(b"Encoding").ok().and_then(|e| deref(doc, e).as_dict().ok()).and_then(|e| e.get(b"BaseEncoding").ok()).is_some_and(|b| deref(doc, b).as_name().is_ok_and(|n| n == b"WinAnsiEncoding"));
    let mut symbols = HashMap::new();
    let base = String::from_utf8_lossy(dict.get(b"BaseFont").and_then(|o| deref(doc, o).as_name()).unwrap_or(b"")).into_owned();
    let base = base.split_once('+').map_or(base.as_str(), |b| b.1);
    let lower = base.to_ascii_lowercase();
    let private: fn(char) -> Option<char> = if matches!(lower.as_str(), "wingdings" | "wingdings-regular") {
        wingding
    } else if lower.contains("hwpeq") || base.strip_prefix("TT").and_then(|n| n.split_once('o')).is_some_and(|(n, face)| n.len() >= 4 && n.bytes().all(|b| b.is_ascii_hexdigit()) && face.bytes().all(|b| b"IB0".contains(&b))) {
        hangul_equation
    } else if lower.contains("-pk7") {
        |c| match c { '\u{e010}' => Some('.'), '\u{e011}' => Some('-'), '\u{e012}' => Some('*'), c => private_symbol(c) }
    } else if lower.contains("opensymbol") || lower.contains("starsymbol") {
        open_symbol
    } else if lower.contains("dings") || lower.contains("awesome") {
        |_| None
    } else {
        private_symbol
    };
    if !two_byte && subtype != b"Type3" {
        for code in 0..=255u8 {
            // Glyphs named by number, "C101", are that character wherever a subset has put them.
            let name = names.get(&code).and_then(|n| std::str::from_utf8(n).ok()).unwrap_or("");
            let number = |c: char| name.strip_prefix(c).filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).and_then(|d| d.parse::<u16>().ok());
            let named = number('C').filter(|n| *n < 256);
            // Printer drivers name them by their Windows code: "G96" in MSTT31c40e, "Char96".
            let coded = name.strip_prefix(if base.starts_with("MSTT") { "G" } else { "Char" }).filter(|h| h.len() == 2).and_then(|h| u8::from_str_radix(h, 16).ok()).and_then(win_ansi_char).map(String::from);
            // Arrows and frames are put together from the pieces in these fonts: no text.
            if ["XYATIP", "XYBTIP", "XYDASH", "XYCIRC", "XYLINE", "XYBSQL", "LINE10", "LINEW10", "LCIRCLE", "LCIRCLEW"].iter().any(|f| base.to_ascii_uppercase().starts_with(f)) {
                symbols.insert(code, String::new());
                continue;
            }
            // (These draw round brackets under the names of triangles.)
            let brackets = base.contains("LW-FINAL").then(|| match name { "triangleright" => Some("("), "triangleleft" => Some(")"), _ => None }).flatten().map(String::from);
            let text = number('H').and_then(math_pi_symbol).map(String::from).or_else(|| symbol_font_char(base, code, name)).or_else(|| {
                    let n = named? as u8;
                    if n.is_ascii_graphic() || n == b' ' { Some((n as char).to_string()) } else { encoding.as_ref().and_then(|e| e.bytes_to_string(&[n]).ok()).filter(|s| !s.is_empty() && !s.contains(char::is_control)).or_else(|| win_ansi_char(n).map(String::from)) }
            });
            // The codes that a lost /Differences does not name are those of its base encoding.
            let plain = || (differences_lost && win_ansi && !names.contains_key(&code)).then(|| win_ansi_char(code).map(String::from)).flatten();
            if let Some(t) = brackets.or(text).or(coded).or_else(plain) {
                symbols.insert(code, t);
            }
        }
    }
    for (code, name) in &names {
        if matches!(name.as_slice(), b"ff" | b"fi" | b"fl" | b"ffi" | b"ffl") {
            symbols.entry(*code).or_insert_with(|| String::from_utf8_lossy(name).into_owned());
        }
    }
    let mut font = Font { two_byte, widths, default_width, scale, tall, encoding, id: None, names, unicode, differences_lost, symbols, private, greek: base.starts_with("Symbol"), glyphs: two_byte && base == "SymbolMT" };
    if !two_byte && font.widths.is_empty() {
        // The standard fonts may come without /Widths.
        let base = dict.get(b"BaseFont").and_then(|o| deref(doc, o).as_name()).unwrap_or(b"");
        for c in 32..=255u8 {
            font.widths.insert(c as u32, crate::afm::standard_width(base, c, &font.decode(&[c])));
        }
    }
    font
}

/// Greek letters where the Greek alphabet follows the Latin keys (a, b, c → α, β, γ).
fn greek_in_order(n: u8) -> Option<char> {
    const SMALL: &str = "αβγδεζηθικλμνξοπρστυφχψω";
    const LARGE: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ";
    match n {
        b'a'..=b'x' => SMALL.chars().nth((n - b'a') as usize),
        b'A'..=b'X' => LARGE.chars().nth((n - b'A') as usize),
        _ => None,
    }
}

/// Adobe's Symbol encoding, but for the codes Word uses as in Latin fonts (µ at 181, × at 215).
fn adobe_symbol(n: u8) -> Option<char> {
    const SMALL: &str = "αβχδεφγηιϕκλμνοπθρστυϖωξψζ";
    const LARGE: &str = "ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ";
    Some(match n {
        b'a'..=b'z' => return SMALL.chars().nth((n - b'a') as usize),
        b'A'..=b'Z' => return LARGE.chars().nth((n - b'A') as usize),
        45 => '−', 64 => '≅', 94 => '⊥', 126 => '∼', 162 => '′', 163 => '≤', 165 => '∞', 171 => '↔', 172 => '←', 173 => '↑', 174 => '→', 175 => '↓', 176 => '°', 177 => '±', 178 => '″', 179 => '≥', 180 => '×',
        182 => '∂', 183 => '•', 184 => '÷', 185 => '≠', 186 => '≡', 187 => '≈', 188 => '…', 198 => '∅', 209 => '∇', 210 => '®', 211 => '©', 212 => '™', 213 => '∏', 214 => '√', 228 => '™', 229 => '∑', 242 => '∫',
        34 => '∀', 36 => '∃', 39 => '∋', 42 => '∗', 92 => '∴', 161 => 'ϒ', 164 => '⁄', 166 => 'ƒ', 167 => '♣', 168 => '♦', 169 => '♥', 170 => '♠', 191 => '↵', 192 => 'ℵ', 193 => 'ℑ', 194 => 'ℜ', 195 => '℘', 196 => '⊗', 197 => '⊕',
        199 => '∩', 200 => '∪', 201 => '⊃', 202 => '⊇', 203 => '⊄', 204 => '⊂', 205 => '⊆', 206 => '∈', 207 => '∉', 208 => '∠', 216 => '¬', 217 => '∧', 218 => '∨', 219 => '⇔', 220 => '⇐', 221 => '⇑', 222 => '⇒', 223 => '⇓', 224 => '◊',
        225 => '⟨', 241 => '⟩', 243 => '⌠', 245 => '⌡',
        _ => return None,
    })
}

/// What a code stands for in the symbol fonts of publishers' typesetting systems. Their files
/// carry no character map, or a wrong one, so minus signs, "±", "°" and Greek letters were lost
/// or read as other characters ("20.004" for "−0.004", "5 lm" for "5 μm"). Read off the printed
/// glyphs of many papers.
fn symbol_font_char(font: &str, code: u8, name: &str) -> Option<String> {
    // The number of the glyph: from its name where it has one, since subsets renumber codes.
    let by_name = match name {
        "eth" => Some(240), "thorn" => Some(254), "Thorn" => Some(222), "onequarter" => Some(188), "onehalf" => Some(189), "threequarters" => Some(190), "Euro" => Some(128),
        "NUL" => Some(0), "exclamdown" => Some(161), "cent" => Some(162), "sterling" => Some(163), "fraction" => Some(164), "yen" => Some(165), "currency" => Some(168), "guillemotleft" => Some(171), "guilsinglleft" => Some(172), "daggerdbl" => Some(179), "asciicircum" => Some(94),
        "quoteright" => Some(39), "quoteleft" => Some(96),
        _ if name.starts_with("uni") => return None,
        _ => match name.strip_prefix('C').and_then(|d| d.parse::<u8>().ok()) {
            Some(n) => Some(n),
            None => glyph_name_to_text(name.as_bytes()).filter(|t| t.is_ascii() && t.len() == 1).map(|t| t.as_bytes()[0]),
        },
    };
    let n = match by_name {
        Some(n) => n,
        None if name.is_empty() || code >= 32 => code,
        None => return None,
    };
    if matches!(font, "Wingdings" | "Wingdings-Regular") {
        return char::from_u32(0xf000 + code as u32).and_then(wingding).map(String::from);
    }
    let has = |parts: &[&str]| parts.iter().any(|p| font.contains(p));
    let pick = |t: &[(u8, &str)]| t.iter().find(|e| e.0 == n).map(|e| e.1.to_string());
    if matches!(font, "AdvPSMP10" | "AdvPSMP11" | "AdvPSMP12" | "AdvPSMP13") {
        return greek_in_order(n).map(String::from).or_else(|| pick(&[(47, "ϕ")]));
    }
    if matches!(font, "AdvPSSym" | "AdvPS_SSYR" | "AdvPS_SSYI" | "Advsymbol" | "AdvPS462D00" | "AdvP3EAA99" | "AdvPS3F4C13" | "AdvP43A417" | "AdvPS4721B4" | "AdvM-TG1" | "AdvM-TG1I") || (font.starts_with("Symbol") && by_name.is_none()) {
        return adobe_symbol(n).map(String::from);
    }
    // TeX's symbols, with the usual signs also at the places of "( ) + = [ ]" in other fonts.
    if has(&["AdvP4C4E74", "AdvP4C4E3A", "AdvMT_SY", "AdvMacMthSyN", "AdvMathSymb", "MathsSymbols", "Maths_Symbols", "Texmath", "AdvPS44447F"]) {
        return pick(&[
            (0, "−"), (1, "·"), (2, "×"), (3, "∗"), (6, "±"), (12, "⊙"), (14, "°"), (15, "•"), (17, "≡"), (20, "≤"), (21, "≥"), (24, "∼"), (25, "≈"), (28, "≪"), (29, "≫"), (33, "→"), (36, "↔"), (47, "∝"), (48, "′"), (49, "∞"), (50, "∈"), (63, "⊥"),
            (106, "|"), (107, "∥"), (112, "√"), (133, "("), (134, ")"), (135, "+"), (136, "="), (137, "["), (138, "]"), (188, "="), (189, "["), (190, "]"), (222, ")"), (240, "("), (254, "+"),
        ]);
    }
    // TeX's italic letters.
    if has(&["AdvP4C4E51", "AdvMT_MI", "AdvMacMthIt", "AdvPS4422D0", "MathsItalic", "Maths_Italic"]) {
        return pick(&[(58, "."), (59, ","), (60, "<"), (61, "/"), (62, ">"), (64, "∂")]).or_else(|| "αβγδεζηθικλμνξπρστυϕχ".chars().nth(n.checked_sub(11)? as usize).map(String::from));
    }
    // TeX's large brackets.
    if has(&["AdvP4C4E46", "AdvMT_EX", "MathsExtension", "Maths_Extension"]) {
        return pick(&[
            (0, "("), (1, ")"), (2, "["), (3, "]"), (8, "{"), (9, "}"), (14, "/"), (16, "("), (17, ")"), (18, "("), (19, ")"), (20, "["), (21, "]"), (30, "/"), (32, "("), (33, ")"), (34, "["), (35, "]"), (80, "∑"), (82, "∫"), (88, "∑"), (104, "["), (105, "]"),
            (110, "{"), (111, "}"),
        ]);
    }
    match font {
        "MathematicalPi-One" | "Universal-GreekwithMathPi" | "AdvPS7DA6" | "AdvP7DA6" | "AdvP7DED" | "AdvPS7DED" | "AdvP80675" | "AdvP414BFB" => pick(&[
            (35, "≤"), (36, "≥"), (38, "≲"), (44, "<"), (46, ">"), (49, "+"), (50, "−"), (51, "×"), (53, "="), (54, "±"), (56, "°"), (59, "∼"), (60, "≤"), (62, "≥"), (63, "·"), (126, "∝"), (68, "Δ"), (97, "α"), (98, "β"), (100, "δ"), (103, "γ"), (109, "μ"), (117, "θ"),
        ]),
        "AdvPS7DB7" | "AdvP7DB7" => pick(&[(44, "∼"), (60, "≈"), (107, "⟨"), (108, "⟩")]),
        "AdvPS7CFD" => pick(&[(33, "→"), (104, "⟨"), (105, "⟩"), (163, "×")]),
        "AdvP4C4E59" | "AdvP4C4E5E" => pick(&[(1, "Δ"), (18, "`"), (19, "´"), (22, "¯"), (23, "˚"), (58, ":"), (59, ";"), (94, "^"), (95, "˙"), (126, "˜"), (127, "¨"), (128, "¨")]),
        "AdvPSMP1" => pick(&[(160, "†"), (198, "·"), (213, "’"), (225, "·")]),
        "AdvPSMP4" => pick(&[(80, "≥"), (91, ">"), (92, "<")]),
        "AdvPSMPE2" => pick(&[(111, "∂")]),
        "AdvPSMPE7" => pick(&[(38, "‰")]),
        "AdvPSMPi1" => pick(&[(91, "∅")]),
        "AdvPSMPi5" => pick(&[(133, "≠")]),
        "AdvPSMPi6" => pick(&[(98, "◀"), (99, "▶"), (104, "□")]),
        "AdvPSMSAM10" => pick(&[(3, "□"), (54, "≤")]),
        "AdvPSSPS-AS" => pick(&[(38, "✉"), (41, "−")]),
        "AdvPS_ZD" => pick(&[(41, "✉")]),
        "AdvPS3F926E" => pick(&[(65, "□")]),
        "AdvP0004" => pick(&[(45, "°"), (84, "±")]),
        "AdvP80516" => pick(&[(86, "©")]),
        "AdvTA42" => pick(&[(38, "©")]),
        "AdvPi1" => pick(&[(42, "∼"), (52, ">"), (53, "<"), (101, "ε"), (115, "σ"), (123, "†"), (56, "°"), (68, "Δ"), (90, "η"), (97, "α"), (98, "β"), (100, "δ"), (103, "γ"), (105, "ι"), (109, "μ"), (111, "ω"), (121, "θ"), (122, "ζ")]),
        "AdvPi2" => pick(&[(37, "‰"), (38, "□"), (83, "Σ"), (97, "α"), (103, "γ"), (107, "κ"), (110, "ν"), (114, "ρ"), (116, "τ"), (63, "→"), (68, "Δ"), (100, "δ"), (101, "ε"), (108, "λ"), (109, "μ"), (115, "σ")]),
        "AdvPi3" => pick(&[(35, "©"), (62, "⇌")]),
        "AdvTpi1" => pick(&[(222, "≠")]),
        "AdvTir_symb" => pick(&[(45, "−"), (57, "×"), (61, "="), (63, "+"), (66, "≤"), (67, "≥"), (177, "±")]),
        "AdvEls-Ent1" => pick(&[(45, "→")]),
        "AdvEls-ent2" => pick(&[(119, "†"), (125, "◇")]),
        "AdvEls-ent3" => pick(&[(38, "□"), (74, "○")]),
        "AdvEls-ent4" => pick(&[(111, "<")]),
        "AdvEls-ent5" => pick(&[(49, "°"), (99, "≫")]),
        "AdvEls-ent8" => pick(&[(55, "±")]),
        "AdvPS3FDD77" => pick(&[(119, "∼")]),
        "AdvP44E6F4" => pick(&[(117, "°")]),
        "AdvPS483E12" => pick(&[(112, "≪")]),
        "AdvPS586B" => pick(&[(91, "≡")]),
        "AdvPS586D" => pick(&[(77, "□")]),
        "AdvPS697C" => pick(&[(45, "−")]),
        "AdvPS7DC6" => pick(&[(33, "⊕")]),
        "AdvPS44A44B" => pick(&[(101, "—")]),
        "AdvP0023" => pick(&[(92, "—")]),
        "AdvT001" => pick(&[(223, "©")]),
        // Elsevier (2005 on) and Science name these by a number that is the same in all papers: "b0.17 wt.%" was "<0.17 wt.%".
        "AdvTT454a7a89" => pick(&[(78, ">"), (98, "<"), (100, "·")]),
        "AdvTT52b432ec" | "AdvTTb19eb3c6" | "AdvTTcd7bcd39" | "AdvTTc581b0f9.I" | "AdvP3F4C13" | "AdvTTab7e17fd" | "RealpageSYM16" | "SymbolItalic" => adobe_symbol(n).map(String::from),
        "AdvTT2644a614" => pick(&[(67, "ƒ"), (122, "≥")]),
        // Elements: "mol¬1".
        "Whitney-Book" | "Whitney-Book4" => pick(&[(172, "−")]),
        "MTSY" => pick(&[(0, "−"), (67, "+"), (68, "="), (102, "{"), (103, "}"), (149, "∗"), (157, "±"), (179, "≈"), (190, "∼"), (240, "×")]),
        "ESSTIX-Ten" => pick(&[(109, "μ")]),
        "WASY10" | "WASY7" => pick(&[(104, "‰")]),
        "AdvTT32a07b98" => pick(&[(70, "±")]),
        "AdvTT1143c7e7" => pick(&[(84, "’"), (100, "‘")]),
        "AdvTTa420abf6" => pick(&[(68, "©")]),
        "AdvTT3f84ef53" => pick(&[(227, "©")]),
        "AdvPS48994E" => pick(&[(94, "±")]),
        "AdvSPSASORT" => pick(&[(223, "¸")]),
        _ if font.ends_with("CustomPi-No3T") => pick(&[(34, "±"), (41, ">"), (45, "<"), (59, "∼"), (61, "×"), (88, "′")]),
        _ if font.ends_with("CustomPi-No4T") => pick(&[(41, "∗")]),
        _ if font.ends_with("CustomPi-No5T") => pick(&[(70, "≤"), (71, "≥"), (113, "+"), (114, "/"), (115, "="), (119, "["), (120, "]"), (121, "−")]),
        "AdvEls-ent7" => pick(&[(66, "∼"), (69, "≈")]),
        "Universal-ChemicalPi" => pick(&[(51, "→")]),
        "Universal-NewswithCommPi" => pick(&[(113, "©")]),
        // Letters are where they belong; ligatures, accents and signs are not.
        _ if font.starts_with("Advm1046") => pick(&[
            (39, "’"), (94, "–"), (96, "‘"), (161, "ff"), (162, "fi"), (163, "fl"), (164, "ffi"), (165, "ffl"), (168, "´"), (170, "ˆ"), (171, "¨"), (172, "˜"), (176, "¸"), (179, "°"), (223, "©"), (238, "˚"), (254, "±"),
        ]),
        "AdvCMR10.f" => pick(&[(65, "ff"), (66, "fi"), (67, "fl")]),
        // The signs of the same papers (Elsevier, 2000 to 2004): "V100 Wm" was "∼100 μm".
        "Advcap001" => pick(&[(67, "→")]),
        "Advcap003" => pick(&[(69, "□"), (98, "●")]),
        "Advcap004" => pick(&[(48, "®"), (103, "Σ")]),
        "Advcap005" => pick(&[(54, "<"), (57, "≤"), (114, "∞"), (115, ">"), (118, "≥")]),
        "Advcap006" => pick(&[(80, "′")]),
        "Advcap007" => pick(&[(86, "∼"), (87, "≈"), (118, "≃"), (119, "≅")]),
        "Advcap008" => pick(&[(85, "×")]),
        "Advcap009" => pick(&[(51, "−")]),
        // Symbol's small Greek letters, a to p at K to Z and q to z at a to j.
        "Advcap010" => pick(&[(68, "∂"), (118, "Δ"), (120, "Φ")]).or_else(|| {
            let letter = match n {
                b'K'..=b'Z' => n - b'K' + b'a',
                b'a'..=b'j' => n - b'a' + b'q',
                _ => return None,
            };
            adobe_symbol(letter).map(String::from)
        }),
        "Advcap011" => pick(&[(52, "Σ"), (54, "Ω"), (77, "ß")]),
        "Advcap012" => pick(&[(103, "≠")]),
        "AdvPS_TIR" => pick(&[(23, "©"), (30, "°"), (31, "μ"), (127, "±"), (138, "Å"), (148, "×"), (159, "–"), (216, "é"), (228, "ä"), (244, "ô"), (246, "ö"), (252, "ü")]),
        "AdvTimes" | "AdvTimes-b" | "AdvTimes-i" | "AdvTimes-bi" if name.starts_with('C') => pick(&[(128, "ff"), (129, "ffi"), (139, "±"), (177, "–")]),
        _ => None,
    }
}

/// Private codes as characters: those of the Symbol font (U+F0xx, from Word) and Adobe's for
/// signs and the pieces of tall brackets.
fn private_symbol(c: char) -> Option<char> {
    const PIECES: &str = "⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪\u{f8f5}⎞⎟⎠⎤⎥⎦⎫⎬⎭";
    Some(match c as u32 {
        0xf6d9 | 0xf8e9 => '©',
        // The pieces of large brackets, by their places in Symbol.
        u @ 0xf0e6..=0xf0ef => return PIECES.chars().nth((u - 0xf0e6) as usize),
        u @ 0xf0f6..=0xf0fe => return PIECES.chars().nth((u - 0xf0f6 + 11) as usize),
        0xf8e8 => '®',
        0xf8ea => '™',
        u @ 0xf8eb..=0xf8fe => return PIECES.chars().nth((u - 0xf8eb) as usize).filter(|p| *p != c),
        u @ 0xf020..=0xf0ff => match (u - 0xf000) as u8 {
            0xb5 => 'µ',
            0xd7 => '⋅',
            n => return adobe_symbol(n).or_else(|| n.is_ascii().then_some(n as char)).filter(|c| !c.is_control()),
        },
        _ => return None,
    })
}

/// The font of Hangul Word Processor's equations (HyhwpEQ), as in most Korean papers: letters,
/// digits and signs one after the other in private codes. Read off the printed glyphs.
fn hangul_equation(c: char) -> Option<char> {
    let n = c as u32;
    let from = |first: u32, list: &str| list.chars().nth((n - first) as usize);
    match n {
        0xe000..=0xe019 => from(0xe000, "ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        0xe034..=0xe03d => from(0xe034, "1234567890"),
        0xe044..=0xe04a => from(0xe044, "()−=+[]"),
        0xe052..=0xe054 => from(0xe052, ",./"),
        0xe063 => Some('ˆ'),
        0xe067 => Some('∑'),
        0xe085..=0xe09c => from(0xe085, "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ"),
        0xe09d..=0xe0b4 => from(0xe09d, "αβγδεζηθικλμνξοπρστυφχψω"),
        0xe0c4 => Some('∂'),
        0xe0c8 => Some('°'),
        0xe0e5..=0xe0fe => from(0xe0e5, "abcdefghijklmnopqrstuvwxyz"),
        // (Pieces of tall brackets.)
        0xe100..=0xe105 => from(0xe100, "⎤⎥⎦⌊⌋|"),
        _ => private_symbol(c),
    }
}

/// The signs of Wingdings that texts use: bullets, boxes, ticks and arrows.
fn wingding(c: char) -> Option<char> {
    Some(match (c as u32).checked_sub(0xf000)? {
        0x28 => '☎', 0x2a => '✉', 0x46 => '☞', 0x4a => '☺', 0x4c => '☹', 0x6c => '●', 0x6d => '❍', 0x6e => '■', 0x6f | 0xa8 => '□', 0x71 => '❑', 0x72 => '❒', 0x75 => '◆', 0x76 => '❖', 0x77 => '⬥', 0x9e => '·', 0x9f => '•', 0xa1 => '○',
        0xa7 => '▪', 0xab => '★', 0xd8 => '➢', 0xdf | 0xe7 => '←', 0xe0 | 0xe8 => '→', 0xe1 | 0xe9 => '↑', 0xe2 | 0xea => '↓', 0xef => '⇦', 0xf0 => '⇨', 0xfb => '✗', 0xfc => '✓', 0xfd => '☒', 0xfe => '☑',
        _ => return None,
    })
}

/// The private codes of OpenOffice's formulas.
fn open_symbol(c: char) -> Option<char> {
    Some(match c as u32 {
        0xe083 => '+',
        0xe08d => '√',
        0xe09e => '(',
        0xe09f => ')',
        u @ 0xe0ac..=0xe0b6 => return "ΓΔΘΛΞΠΣΥΦΨΩ".chars().nth((u - 0xe0ac) as usize),
        u @ 0xe0b7..=0xe0ce => return "αβγδϵζηθικλμνξοπρστυϕχψω".chars().nth((u - 0xe0b7) as usize),
        _ => return None,
    })
}

/// The glyphs that Mathematical Pi, Universal Pi and their copies name by number.
fn math_pi_symbol(h: u16) -> Option<&'static str> {
    const GREEK: [&str; 18] = ["α", "β", "γ", "δ", "ε", "ζ", "η", "θ", "ι", "κ", "λ", "μ", "ν", "ξ", "ο", "π", "ρ", "σ"];
    Some(match h {
        9251..=9268 => GREEK[(h - 9251) as usize],
        9004 => "Δ", 9018 => "Σ", 9275 => "ω", 6126 => "¯", 11001 => "+", 11002 | 11546 => "−", 11003 => "×", 11005 | 11549 => "=", 11006 | 11506 => "±", 11011 => "∼", 11015 => "≈", 11021 => "<", 11022 => ">",
        11032 => "′", 11034 => "°", 11349 => "≤", 11350 => "≥", 11351 => "≲", 11407 => "≳", 11509 => "∂", 14060 => "_", 17015 => "©", 18528 => "•", 20841 => "|", 20862 => "/", 20857 | 20881 => "√", 5105 => "ℰ", 5112 => "ℒ", 9277 => "ϑ", 9278 => "ϕ", 11061 => "≅", 11545 => "+", 11013 => "≡", 11033 => "″", 17003 => "◇", 17004 => "◆", 17010 => "▼", 17005 => "△", 17009 => "▲", 17033 => "●", 17034 => "○", 17039 => "■", 17040 => "□", 20873 => "(", 20874 => ")", 20875 | 20900 => "[", 20876 | 20901 => "]", 20879 => "|", 20882 => "/", 20903 => "}",
        _ => return None,
    })
}

/// The glyph names an embedded Type 1 or CFF font gives its codes itself, when the PDF names no
/// base encoding. LaTeX fonts are like this: their "ff", "fi" and "ffi" are codes 11 to 15.
fn built_in_names(doc: &Document, dict: &Dictionary) -> Vec<(u8, Vec<u8>)> {
    let named = match dict.get(b"Encoding").map(|o| deref(doc, o)) {
        Ok(Object::Name(_)) => true,
        Ok(Object::Dictionary(d)) => d.has(b"BaseEncoding"),
        _ => false,
    };
    let Some(desc) = dict.get(b"FontDescriptor").ok().and_then(|o| deref(doc, o).as_dict().ok()).filter(|_| !named) else { return vec![] };
    let file = |k: &[u8]| desc.get(k).ok().and_then(|o| deref(doc, o).as_stream().ok()).and_then(|s| s.get_plain_content_with_limit(16 << 20).ok());
    if let Some(cff) = file(b"FontFile3") {
        let Some(t) = ttf_parser::cff::Table::parse(&cff) else { return vec![] };
        let own: Vec<_> = (0..=255u8).filter_map(|c| Some((c, t.glyph_name(t.glyph_index(c).filter(|g| g.0 != 0)?)?.as_bytes().to_vec()))).collect();
        if !own.is_empty() {
            return own;
        }
        // An "expert" font for the ligatures alone has them at V to Z: "eVect" is "effect".
        let has = |n: &str| (1..t.number_of_glyphs()).any(|g| t.glyph_name(ttf_parser::GlyphId(g)) == Some(n));
        return [(86, "ff"), (87, "fi"), (88, "fl"), (89, "ffi"), (90, "ffl")].into_iter().filter(|(_, n)| has(n)).map(|(c, n)| (c, n.as_bytes().to_vec())).collect();
    }
    let Some(font) = file(b"FontFile") else { return vec![] };
    // "dup 11 /ff put", in the part of the program that is plain text.
    let plain = &font[..font.windows(5).position(|w| w == b"eexec").unwrap_or(font.len())];
    let text = String::from_utf8_lossy(plain).replace('/', " /");
    let words: Vec<&str> = text.split_ascii_whitespace().collect();
    words.windows(4).filter(|w| w[0] == "dup" && w[3] == "put").filter_map(|w| Some((w[1].parse().ok()?, w[2].strip_prefix('/')?.as_bytes().to_vec()))).collect()
}

#[derive(Clone)]
struct TextState {
    ctm: Mat,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    rise: f64,
    size: f64,
    font: Vec<u8>,
    /// Text rendering mode.
    mode: i64,
    /// What is drawn shows only inside this box. (Rectangular clips; others are not followed.)
    clip: Option<[f64; 4]>,
    /// Drawn as it is: no transparency, blending or clip that is not followed.
    solid: bool,
}

/// What to remove while walking: glyphs and images touching any of these rects.
struct Redact<'r> {
    rects: &'r [[f64; 4]],
    glyphs: usize,
    images: usize,
    images_removed: usize,
    /// Remove text only (images stay), e.g. to correct an OCR text layer over a scan.
    text_only: bool,
    /// Only the invisible text of a scan.
    hidden_only: bool,
}

fn intersects(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The part of `b` inside the clip `a`. (Nothing of it: an empty box.)
fn within(a: Option<[f64; 4]>, b: [f64; 4]) -> [f64; 4] {
    a.map_or(b, |a| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])])
}

/// Whether a mark takes out a glyph drawn with matrix `m`: it touches it, and not only by the
/// edge of the line above or below. (Letters have room above and below them; in tight lines it
/// reaches into the next line, whose text must stay.)
fn covers(mark: &[f64; 4], glyph: &[f64; 4], m: &Mat) -> bool {
    let share = |i: usize| (mark[i + 2].min(glyph[i + 2]) - mark[i].max(glyph[i])) / (glyph[i + 2] - glyph[i]).min(mark[i + 2] - mark[i]).max(1e-6);
    let across = if m[1].abs() < 0.1 * m[0].abs() { 1 } else if m[0].abs() < 0.1 * m[1].abs() { 0 } else { return intersects(mark, glyph) };
    intersects(mark, glyph) && share(across) > 0.25
}

/// A redacted copy of a form or image. It gets its own name in the resources it is drawn
/// from, so the same drawing elsewhere (on this page or another) is left alone.
struct Changed {
    name: String,
    copy: Copy,
}

enum Copy {
    /// Dictionary, new content, the resources it uses and what changed inside it.
    Form(Dictionary, Vec<u8>, Dictionary, Vec<Changed>),
    Image(crate::media::Blanked),
}

/// Adds the redacted copies to `resources`, inner ones first.
fn add_changed(doc: &mut Document, resources: &mut Dictionary, changed: Vec<Changed>) {
    if changed.is_empty() {
        return;
    }
    let mut xobjects = match resources.get(b"XObject").map(|o| deref(doc, o)) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    for Changed { name, copy } in changed {
        let stream = match copy {
            Copy::Form(mut dict, content, mut inner, changed) => {
                add_changed(doc, &mut inner, changed);
                // PieceInfo holds an editor's private copy of the drawing.
                for k in [b"Filter".as_slice(), b"DecodeParms", b"PieceInfo", b"Metadata"] {
                    dict.remove(k);
                }
                dict.set("Resources", Object::Dictionary(inner));
                let mut s = Stream::new(dict, content);
                let _ = s.compress();
                s
            }
            Copy::Image(b) => {
                let mut s = b.image;
                for (key, mask) in b.masks {
                    let id = doc.add_object(mask);
                    s.dict.set(key, Object::Reference(id));
                }
                s
            }
        };
        let id = doc.add_object(stream);
        xobjects.set(name, Object::Reference(id));
    }
    resources.set("XObject", Object::Dictionary(xobjects));
}

struct Walker<'a, 'r> {
    doc: &'a Document,
    glyphs: Vec<Glyph>,
    redact: Option<Redact<'r>>,
    /// XObjects redaction rewrote in the content being walked.
    changed: Vec<Changed>,
    images: Vec<PlacedImage>,
    copies: usize,
    /// The forms and images those copies replace.
    originals: Vec<ObjectId>,
    /// Current page-level operator index.
    top: usize,
    /// The clip a form is drawn in.
    clip: Option<[f64; 4]>,
    /// Drawn as it is: no transparency, blending or clip that is not followed.
    solid: bool,
    /// The marked content of the page that redaction took something from.
    touched: std::collections::HashSet<i64>,
}

/// An image drawn on a page.
#[derive(Debug, Clone)]
pub struct PlacedImage {
    /// Its resource name and object.
    pub name: Vec<u8>,
    pub id: Option<ObjectId>,
    /// Axis-aligned box on the page (user space).
    pub bbox: [f64; 4],
    /// The part of the box that is not cropped away.
    pub shown: [f64; 4],
    /// Fills that part whole, whatever lies under it: upright, not see-through or blended, and
    /// not in a clip of another shape. (Its own mask is not looked at.)
    pub solid: bool,
    /// The transformation that maps the image's unit square onto the page.
    pub ctm: [f64; 6],
    /// Index of its `Do` in the page's own content; None inside a form XObject
    /// (listed, but not movable).
    pub op_index: Option<usize>,
    pub width: u32,
    pub height: u32,
}

fn resolve_dict<'a>(doc: &'a Document, res: &'a Dictionary, key: &[u8], name: &[u8]) -> Option<&'a Object> {
    let sub = deref(doc, res.get(key).ok()?).as_dict().ok()?;
    sub.get(name).ok().map(|o| deref(doc, o))
}

fn xobject_id(doc: &Document, res: &Dictionary, name: &[u8]) -> Option<ObjectId> {
    deref(doc, res.get(b"XObject").ok()?).as_dict().ok()?.get(name).ok()?.as_reference().ok()
}

/// Whether content `data`, with resources `res`, draws the form or image `target`.
fn draws(doc: &Document, res: &Dictionary, data: &dyn Fn() -> Vec<u8>, target: ObjectId, depth: usize) -> bool {
    let Some(x) = res.get(b"XObject").ok().and_then(|o| deref(doc, o).as_dict().ok()) else { return false };
    let form = |o: &Object| deref(doc, o).as_stream().ok().filter(|s| s.dict.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Form")).cloned();
    if depth > 8 || !x.iter().any(|(_, o)| o.as_reference().is_ok_and(|id| id == target) || form(o).is_some()) {
        return false;
    }
    let ops = crate::content::decode(&data()).map(|c| c.operations).unwrap_or_default();
    let names: std::collections::HashSet<&[u8]> = ops.iter().filter(|op| op.operator == "Do").filter_map(|op| op.operands.first()?.as_name().ok()).collect();
    x.iter().filter(|(n, _)| names.contains(n.as_slice())).any(|(_, o)| {
        o.as_reference().is_ok_and(|id| id == target)
            || form(o).is_some_and(|f| {
                let inner = f.dict.get(b"Resources").ok().and_then(|r| deref(doc, r).as_dict().ok()).unwrap_or(res);
                draws(doc, inner, &|| f.decompressed_content().unwrap_or_else(|_| f.content.clone()), target, depth + 1)
            })
    })
}

impl<'a> Walker<'a, '_> {
    /// Walks `ops`, collecting glyphs; returns the ops with redacted glyphs/images removed.
    fn run(&mut self, ops: Vec<Operation>, res: &'a Dictionary, ctm: Mat, depth: usize) -> Vec<Operation> {
        let mut fonts: HashMap<Vec<u8>, Font<'a>> = HashMap::new();
        let mut st = TextState { ctm, tc: 0.0, tw: 0.0, th: 1.0, tl: 0.0, rise: 0.0, size: 0.0, font: vec![], mode: 0, clip: self.clip, solid: self.solid };
        let mut stack: Vec<TextState> = Vec::new();
        let (mut tm, mut tlm) = (IDENTITY, IDENTITY);
        let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
        // The path being made, if it is one rectangle, and whether it is to clip.
        let (mut path, mut points, mut clips) = (None, 0, false);
        // Its corners, if it is made of lines ("Microsoft Print to PDF" makes its rectangles so).
        let mut corners: Vec<(f64, f64)> = Vec::new();
        // Open marked content: its "actual text" and where its glyphs start.
        let mut marked: Vec<(Option<&Dictionary>, usize)> = Vec::new();
        // For each: where it opens in `out`, and what had been redacted by then.
        let mut opened: Vec<(usize, usize)> = Vec::new();
        let props: Vec<Option<Dictionary>> = ops.iter().filter(|o| o.operator == "BDC").map(|o| o.operands.get(1).and_then(|p| marked_props(self.doc, res, p)).cloned()).collect();
        let mut props = props.iter();

        for (idx, op) in ops.into_iter().enumerate() {
            if depth == 0 {
                self.top = idx;
            }
            let a = &op.operands;
            match op.operator.as_str() {
                "re" if a.len() == 4 => {
                    let [x, y, w, h] = [0, 1, 2, 3].map(|i| num(&a[i]));
                    path = Some(bbox_of(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(x, y)| apply(&st.ctm, x, y))));
                    points += 1;
                }
                "m" | "l" if a.len() == 2 && (corners.is_empty() == (op.operator == "m")) => {
                    corners.push(apply(&st.ctm, num(&a[0]), num(&a[1])));
                    points += 2;
                }
                "m" | "l" | "c" | "v" | "y" => points += 3,
                "W" | "W*" => clips = true,
                "n" | "f" | "F" | "f*" | "S" | "s" | "B" | "B*" | "b" | "b*" => {
                    let closed = corners.len() == 4 || corners.len() == 5 && corners[0] == corners[4];
                    let square = |c: &[(f64, f64)]| (0..4).all(|i| ((c[i].0 - c[(i + 1) % 4].0).abs() < 0.01) != ((c[i].1 - c[(i + 1) % 4].1).abs() < 0.01));
                    if points == corners.len() * 2 && closed && square(&corners) {
                        (path, points) = (Some(bbox_of(&[corners[0], corners[1], corners[2], corners[3]])), 1);
                    }
                    corners.clear();
                    match (path, points, clips) {
                        (Some(p), 1, true) => st.clip = Some(within(st.clip, p)),
                        (_, _, true) => st.solid = false,
                        _ => {}
                    }
                    (path, points, clips) = (None, 0, false);
                }
                "gs" if !a.is_empty() => {
                    let state = a[0].as_name().ok().and_then(|n| resolve_dict(self.doc, res, b"ExtGState", n)).and_then(|o| o.as_dict().ok());
                    let plain = |k: &[u8], name: &[u8]| state.and_then(|d| d.get(k).ok()).map(|o| deref(self.doc, o)).is_none_or(|o| o.as_name().is_ok_and(|n| n == name));
                    let alpha = state.and_then(|d| d.get(b"ca").ok()).map_or(1.0, |o| num(deref(self.doc, o)));
                    // (Once see-through, taken for so until the "Q".)
                    st.solid &= alpha >= 1.0 && plain(b"BM", b"Normal") && plain(b"SMask", b"None");
                }
                "BMC" | "BDC" => {
                    marked.push((if op.operator == "BDC" { props.next().and_then(Option::as_ref) } else { None }, self.glyphs.len()));
                    opened.push((out.len(), self.removed()));
                }
                "EMC" => {
                    if let (Some((Some(d), from)), Some((at, before))) = (marked.pop(), opened.pop()) {
                        if self.removed() != before {
                            // The text the span stands for goes with its letters.
                            if depth == 0 {
                                self.touched.extend(d.get(b"MCID").and_then(Object::as_i64));
                            }
                            if [b"ActualText".as_slice(), b"Alt", b"E"].iter().any(|k| d.has(k)) {
                                let mut d = d.clone();
                                for k in [b"ActualText".as_slice(), b"Alt", b"E"] {
                                    d.remove(k);
                                }
                                out[at].operands[1] = Object::Dictionary(d);
                            }
                        } else if let Some(text) = d.get(b"ActualText").ok().and_then(|t| deref(self.doc, t).as_str().ok()) {
                            spell_out(&mut self.glyphs[from..], &crate::inspect::decode_text_string(text));
                        }
                    }
                }
                "q" => stack.push(st.clone()),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        st = s;
                    }
                }
                "cm" => {
                    if let Some(m) = mat(a) {
                        st.ctm = mul(&m, &st.ctm);
                    }
                }
                "BT" => {
                    tm = IDENTITY;
                    tlm = IDENTITY;
                }
                "Tc" if !a.is_empty() => st.tc = num(&a[0]),
                "Tw" if !a.is_empty() => st.tw = num(&a[0]),
                "Tz" if !a.is_empty() => st.th = num(&a[0]) / 100.0,
                "TL" if !a.is_empty() => st.tl = num(&a[0]),
                "Ts" if !a.is_empty() => st.rise = num(&a[0]),
                "Tr" if !a.is_empty() => st.mode = num(&a[0]) as i64,
                "Tf" if a.len() == 2 => {
                    st.font = a[0].as_name().map(<[u8]>::to_vec).unwrap_or_default();
                    st.size = num(&a[1]);
                }
                "Td" | "TD" if a.len() == 2 => {
                    if op.operator == "TD" {
                        st.tl = -num(&a[1]);
                    }
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, num(&a[0]), num(&a[1])], &tlm);
                    tm = tlm;
                }
                "Tm" => {
                    if let Some(m) = mat(a) {
                        tlm = m;
                        tm = m;
                    }
                }
                "T*" => {
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -st.tl], &tlm);
                    tm = tlm;
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let mut prefix = Vec::new();
                    if op.operator == "\"" && a.len() == 3 {
                        st.tw = num(&a[0]);
                        st.tc = num(&a[1]);
                        prefix.push(Operation::new("Tw", vec![a[0].clone()]));
                        prefix.push(Operation::new("Tc", vec![a[1].clone()]));
                    }
                    if op.operator == "'" || op.operator == "\"" {
                        tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -st.tl], &tlm);
                        tm = tlm;
                        prefix.push(Operation::new("T*", vec![]));
                    }
                    let items: Vec<Object> = match op.operator.as_str() {
                        "TJ" => a.first().and_then(|o| o.as_array().ok()).cloned().unwrap_or_default(),
                        _ => a.last().cloned().into_iter().collect(),
                    };
                    if !fonts.contains_key(&st.font) {
                        if let Some(Object::Dictionary(fd)) = resolve_dict(self.doc, res, b"Font", &st.font) {
                            let mut f = load_font(self.doc, fd);
                            f.id = res.get(b"Font").ok().and_then(|o| deref(self.doc, o).as_dict().ok()).and_then(|d| d.get(&st.font).ok()).and_then(|o| o.as_reference().ok());
                            fonts.insert(st.font.clone(), f);
                        }
                    }
                    let font = fonts.get(&st.font);
                    let (new_items, changed) = self.show(&items, font, &st, &mut tm);
                    if changed {
                        out.extend(prefix);
                        out.push(Operation::new("TJ", vec![Object::Array(new_items)]));
                    } else {
                        out.push(op);
                    }
                    continue;
                }
                "Do" if !a.is_empty() && depth < 8 => {
                    let name = a[0].as_name().map(<[u8]>::to_vec).unwrap_or_default();
                    if let Some(Object::Stream(xs)) = resolve_dict(self.doc, res, b"XObject", &name) {
                        match xs.dict.get(b"Subtype").and_then(Object::as_name) {
                            Ok(b"Form") => {
                                let m = xs.dict.get(b"Matrix").ok().and_then(|o| o.as_array().ok()).and_then(|v| mat(v)).unwrap_or(IDENTITY);
                                let inner_res = xs.dict.get(b"Resources").ok().and_then(|o| deref(self.doc, o).as_dict().ok()).unwrap_or(res);
                                let data = xs.decompressed_content().unwrap_or_else(|_| xs.content.clone());
                                if let Ok(c) = crate::content::decode(&data) {
                                    let before = self.removed();
                                    let outer = std::mem::take(&mut self.changed);
                                    let m = mul(&m, &st.ctm);
                                    let frame = xs.dict.get(b"BBox").ok().and_then(|o| deref(self.doc, o).as_array().ok()).filter(|v| v.len() == 4).map(|v| {
                                        let [a, b, c, d] = [0, 1, 2, 3].map(|i| num(deref(self.doc, &v[i])));
                                        bbox_of(&[(a, b), (c, b), (c, d), (a, d)].map(|(x, y)| apply(&m, x, y)))
                                    });
                                    let clip = frame.map(|f| within(st.clip, f)).or(st.clip);
                                    let around = (std::mem::replace(&mut self.clip, clip), std::mem::replace(&mut self.solid, st.solid));
                                    let new_ops = self.run(c.operations, inner_res, m, depth + 1);
                                    (self.clip, self.solid) = around;
                                    let inner = std::mem::replace(&mut self.changed, outer);
                                    if self.removed() != before {
                                        self.originals.extend(xobject_id(self.doc, res, &name));
                                        if let Ok(bytes) = (Content { operations: new_ops }).encode() {
                                            let copy = Copy::Form(xs.dict.clone(), bytes, inner_res.clone(), inner);
                                            out.push(self.draw_copy(copy, res));
                                        }
                                        continue; // unencodable: left out rather than kept unredacted
                                    }
                                }
                            }
                            Ok(b"Image") => {
                                let pts = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| apply(&st.ctm, x, y));
                                let bb = bbox_of(&pts);
                                let id = xobject_id(self.doc, res, &name);
                                let dim = |k: &[u8]| xs.dict.get(k).ok().map(|o| num(deref(self.doc, o)) as u32).unwrap_or(0);
                                self.images.push(PlacedImage {
                                    name: name.clone(),
                                    id,
                                    bbox: bb,
                                    shown: within(st.clip, bb),
                                    solid: st.solid && (st.ctm[1].abs() + st.ctm[2].abs() < 1e-3 || st.ctm[0].abs() + st.ctm[3].abs() < 1e-3),
                                    ctm: st.ctm,
                                    op_index: (depth == 0).then_some(idx),
                                    width: dim(b"Width"),
                                    height: dim(b"Height"),
                                });
                                if let Some(copy) = self.redact_image(xs, &st.ctm, &bb) {
                                    self.originals.extend(id);
                                    out.extend(copy.map(|b| self.draw_copy(Copy::Image(b), res)));
                                    continue;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "BI" => {
                    if let Some(Object::Stream(img)) = a.first() {
                        let bb = bbox_of(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| apply(&st.ctm, x, y)));
                        if let Some(copy) = self.redact_image(&crate::media::inline_to_xobject(self.doc, img, res), &st.ctm, &bb) {
                            out.extend(copy.map(|b| self.draw_copy(Copy::Image(b), res)));
                            continue;
                        }
                    }
                }
                _ => {}
            }
            out.push(op);
        }
        out
    }

    /// Some when the image lies under a redaction: its copy with those pixels blanked, or
    /// Some(None) when nothing of it is left or it cannot be read (it is then taken out whole,
    /// so nothing under a mark ever stays).
    fn redact_image(&mut self, image: &Stream, ctm: &Mat, bb: &[f64; 4]) -> Option<Option<crate::media::Blanked>> {
        let r = self.redact.as_mut()?;
        if r.text_only || !r.rects.iter().any(|rr| intersects(rr, bb)) {
            return None;
        }
        r.images += 1;
        let whole = r.rects.iter().any(|rr| rr[0] <= bb[0] && rr[1] <= bb[1] && rr[2] >= bb[2] && rr[3] >= bb[3]);
        let copy = if whole { None } else { crate::media::blank_areas(self.doc, image, ctm, r.rects) };
        r.images_removed += copy.is_none() as usize;
        Some(copy)
    }

    /// The operation that draws a redacted copy, under a name `res` does not use yet (an
    /// earlier redaction of the page left its own).
    fn draw_copy(&mut self, copy: Copy, res: &Dictionary) -> Operation {
        let name = loop {
            self.copies += 1;
            let name = format!("GbRedacted{}", self.copies);
            if resolve_dict(self.doc, res, b"XObject", name.as_bytes()).is_none() {
                break name;
            }
        };
        self.changed.push(Changed { name: name.clone(), copy });
        Operation::new("Do", vec![Object::Name(name.into_bytes())])
    }

    fn removed(&self) -> usize {
        self.redact.as_ref().map_or(0, |r| r.glyphs + r.images)
    }

    /// Lays out one text-showing operation. Returns the (possibly redacted) TJ array
    /// and whether anything was removed.
    fn show(&mut self, items: &[Object], font: Option<&Font>, st: &TextState, tm: &mut Mat) -> (Vec<Object>, bool) {
        let mut out = Vec::new();
        let mut changed = false;
        let fs = st.size;
        for item in items {
            match item {
                Object::String(bytes, _) => {
                    let step = if font.is_some_and(|f| f.two_byte) { 2 } else { 1 };
                    let mut kept = Vec::new();
                    let m = mul(tm, &st.ctm);
                    let mirrored = st.mode == 3 && m[0] * m[3] < m[1] * m[2] && m[0] < 0.7 * m[0].hypot(m[1]);
                    let mut moved = if mirrored { places_in_mirror(&bytes.chunks(step).map(|c| font.map_or_else(String::new, |f| f.decode(c))).collect::<Vec<_>>()) } else { Vec::new() }.into_iter();
                    for code_bytes in bytes.chunks(step) {
                        let code = code_bytes.iter().fold(0u32, |acc, b| acc * 256 + *b as u32);
                        let w0 = font.map_or(500.0, |f| f.width(code));
                        let text = font.map_or_else(|| (code as u8 as char).to_string(), |f| f.decode(code_bytes));
                        let trm = mul(&mul(&[fs * st.th, 0.0, 0.0, fs, 0.0, st.rise], tm), &st.ctm);
                        let tall = font.map_or(1.0, |f| f.tall);
                        let on = moved.next().unwrap_or(0) as f64 * w0 / 1000.0;
                        let pts = [(0.0, -0.2 * tall), (w0 / 1000.0, -0.2 * tall), (w0 / 1000.0, 0.8 * tall), (0.0, 0.8 * tall)].map(|(x, y)| apply(&trm, x + on, y));
                        let bb = bbox_of(&pts);
                        let scale = (trm[2] * trm[2] + trm[3] * trm[3]).sqrt() * tall;
                        let word_space = if step == 1 && code == 32 { st.tw } else { 0.0 };
                        let tx = (w0 / 1000.0 * fs + st.tc + word_space) * st.th;
                        let mut removed = false;
                        if let Some(r) = &mut self.redact {
                            if (!r.hidden_only || st.mode == 3) && r.rects.iter().any(|rr| covers(rr, &bb, &trm)) && !text.trim().is_empty() {
                                removed = true;
                                r.glyphs += 1;
                            }
                        }
                        if removed {
                            changed = true;
                            if !kept.is_empty() {
                                out.push(Object::String(std::mem::take(&mut kept), StringFormat::Hexadecimal));
                            }
                            if fs != 0.0 {
                                // Same advance as the removed glyph, so the rest of the line stays put.
                                out.push(Object::Real((-(w0 + (st.tc + word_space) * 1000.0 / fs)) as f32));
                            }
                        } else {
                            kept.extend_from_slice(code_bytes);
                            let len = (trm[0] * trm[0] + trm[1] * trm[1]).sqrt().max(1e-9);
                            let dir = if (fs * st.th < 0.0) != mirrored { (-trm[0] / len, -trm[1] / len) } else { (trm[0] / len, trm[1] / len) };
                            // (Letters that the frame's edge runs through count as seen.)
                            let cropped = st.clip.is_some_and(|c| !intersects(&c, &bb));
                            self.glyphs.push(Glyph { text, bbox: bb, size: scale, dir, op: self.top, font: font.and_then(|f| f.id), code: code_bytes.to_vec(), width: w0, space_before: false, space_after: false, invisible: st.mode == 3, cropped });
                        }
                        *tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], tm);
                    }
                    if !kept.is_empty() {
                        out.push(Object::String(kept, StringFormat::Hexadecimal));
                    }
                }
                other => {
                    let adj = num(other);
                    *tm = mul(&[1.0, 0.0, 0.0, 1.0, -adj / 1000.0 * fs * st.th, 0.0], tm);
                    out.push(other.clone());
                }
            }
        }
        (out, changed)
    }
}

/// Tesseract writes the hidden text of an Arabic, Persian or Hebrew scan as seen in a mirror: every
/// word from its right end on. So do the Latin words and numbers among them, which are printed from
/// the left: by how many letters each of theirs is moved to stand over its picture.
// ponytail: all letters of a word are taken as equally wide, as in Tesseract's font; and a page shown
// upside down (/Rotate 180) is not seen as a mirror.
fn places_in_mirror(word: &[String]) -> Vec<isize> {
    let mut out = vec![0; word.len()];
    let printed = |k: &usize| word[*k].contains(char::is_alphanumeric) && !word[*k].contains(is_rtl);
    let mut from = 0;
    while let Some(a) = (from..word.len()).find(printed) {
        let b = (a..word.len()).take_while(|k| !word[*k].contains(is_rtl)).filter(printed).last().unwrap_or(a);
        (a..=b).for_each(|k| out[k] = (a + b) as isize - 2 * k as isize);
        from = b + 1;
    }
    out
}

fn bbox_of(pts: &[(f64, f64); 4]) -> [f64; 4] {
    let xs = pts.map(|p| p.0);
    let ys = pts.map(|p| p.1);
    let min = |v: [f64; 4]| v.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = |v: [f64; 4]| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    [min(xs), min(ys), max(xs), max(ys)]
}

fn page_id(doc: &Document, page: u32) -> Result<ObjectId> {
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    pages.get(&page).copied().ok_or(GlyphbindError::InvalidPage { page, total })
}

fn page_ops(doc: &Document, id: ObjectId) -> Result<(Vec<Operation>, Dictionary)> {
    let content = doc.get_page_content(id);
    let ops = crate::content::decode(&content).map(|c| c.operations).unwrap_or_default();
    let res = match inherited_attr(doc, id, b"Resources") {
        Some(Object::Dictionary(d)) => d.clone(),
        Some(Object::Reference(r)) => doc.get_dictionary(*r).cloned().unwrap_or_default(),
        _ => Dictionary::new(),
    };
    Ok((ops, res))
}

/// Every image drawn on a page, in drawing order.
pub fn page_images(doc: &Document, page: u32) -> Result<Vec<PlacedImage>> {
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    let mut w = Walker { doc, glyphs: Vec::new(), redact: None, changed: Vec::new(), images: Vec::new(), copies: 0, originals: Vec::new(), top: 0, clip: None, solid: true, touched: Default::default() };
    w.run(ops, &res, IDENTITY, 0);
    Ok(w.images)
}

/// Where the pictures of a page are shown. A scan stored as many low strips, one under the
/// other, is one picture.
pub(crate) fn picture_areas(images: &[PlacedImage]) -> Vec<[f64; 4]> {
    let strip = |b: &[f64; 4]| b[3] - b[1] < (b[2] - b[0]) / 4.0;
    let (mut strips, mut out): (Vec<[f64; 4]>, Vec<_>) = images.iter().map(|i| i.shown).partition(strip);
    strips.sort_by(|a, b| b[3].total_cmp(&a[3]));
    let mut joined: Vec<[f64; 4]> = Vec::new();
    for s in strips {
        match joined.iter_mut().find(|j| (j[0] - s[0]).abs() < 1.0 && (j[2] - s[2]).abs() < 1.0 && (j[1] - s[3]).abs() < 1.0) {
            Some(j) => j[1] = s[1],
            None => joined.push(s),
        }
    }
    out.extend(joined);
    out
}

/// The page's content operations (all content streams, decoded) and resources.
pub(crate) fn page_content(doc: &Document, page: u32) -> Result<(ObjectId, Vec<Operation>, Dictionary)> {
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    Ok((id, ops, res))
}

/// Replaces a page's content with `ops` (one compressed stream).
pub(crate) fn set_page_content(doc: &mut Document, page_id: ObjectId, ops: Vec<Operation>) -> Result<()> {
    let mut stream = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
    let _ = stream.compress();
    let cid = doc.add_object(stream);
    doc.get_dictionary_mut(page_id)?.set("Contents", Object::Reference(cid));
    Ok(())
}

pub(crate) fn invert(m: &[f64; 6]) -> Option<[f64; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

pub(crate) fn mat_mul(a: &[f64; 6], b: &[f64; 6]) -> [f64; 6] {
    mul(a, b)
}

/// Every glyph on a page that is not cropped away, in content order.
pub fn page_glyphs(doc: &Document, page: u32) -> Result<Vec<Glyph>> {
    Ok(glyphs_and_cropped(doc, page)?.0)
}

/// The glyphs of a page, and apart from them those in the cropped-away part of a figure: nobody
/// sees these, but they are in the file, so a search for what to redact has to look there too.
pub fn glyphs_and_cropped(doc: &Document, page: u32) -> Result<(Vec<Glyph>, Vec<Glyph>)> {
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    let mut w = Walker { doc, glyphs: Vec::new(), redact: None, changed: Vec::new(), images: Vec::new(), copies: 0, originals: Vec::new(), top: 0, clip: None, solid: true, touched: Default::default() };
    w.run(ops, &res, IDENTITY, 0);
    let (mut cropped, mut seen): (Vec<Glyph>, Vec<Glyph>) = w.glyphs.into_iter().partition(|g| g.cropped);
    finish(&mut seen);
    finish(&mut cropped);
    Ok((seen, cropped))
}

/// Whether two glyphs stand on different lines.
fn off_line(a: &Glyph, b: &Glyph) -> bool {
    let (x, y) = (b.center().0 - a.center().0, b.center().1 - a.center().1);
    (y * a.dir.0 - x * a.dir.1).abs() > a.size * 0.5
}

/// Whether the writing goes on from `a` to `b` to the left, as Arabic and Hebrew do.
fn runs_left(a: &Glyph, b: &Glyph) -> bool {
    let (x, y) = (b.center().0 - a.center().0, b.center().1 - a.center().1);
    (a.text.contains(is_rtl) || b.text.contains(is_rtl)) && x * a.dir.0 + y * a.dir.1 < 0.0
}

/// Marks the spaces between glyphs, and makes maths letters and accents plain.
fn finish(glyphs: &mut Vec<Glyph>) {
    // American Mineralogist and the GSA's journals set a space of no width after a joined "fi" or
    // "fl": "fl ows".
    let false_space: Vec<bool> = (0..glyphs.len())
        .map(|i| {
            let (Some(a), Some(b)) = (i.checked_sub(1).map(|i| &glyphs[i]), glyphs.get(i + 1)) else { return false };
            let f = Frame::of(&[a]);
            glyphs[i].text == " " && matches!(a.text.as_str(), "fi" | "fl" | "ffi" | "ffl") && b.text.starts_with(char::is_lowercase) && (f.key(a).1 - f.key(b).1).abs() < a.size * 0.3 && (f.span(b).0 - f.span(a).1).abs() < a.size * 0.05
        })
        .collect();
    if false_space.contains(&true) {
        let mut drop = false_space.iter();
        glyphs.retain(|_| !drop.next().unwrap());
    }
    misread_cyrillic(glyphs);
    bitmap_ligatures(glyphs);
    let blank: Vec<bool> = glyphs.iter().map(|g| g.text.trim().is_empty()).collect();
    let strings = blank.iter().filter(|b| **b).count() * 50 < blank.len() && a_string_a_word(glyphs);
    // A space, or the end of a string that is a word, between a glyph and the next.
    let parted: Vec<bool> = (1..blank.len()).map(|i| blank[i - 1] || blank[i] || (strings && glyphs[i].op != glyphs[i - 1].op)).collect();
    for (i, g) in glyphs.iter_mut().enumerate() {
        g.space_before = i > 0 && parted[i - 1];
        g.space_after = parted.get(i).copied().unwrap_or(false);
    }
    // Arabic and Hebrew: what the file has before a letter may stand on its right. There the place
    // of the space counts.
    if glyphs.iter().any(|g| g.text.contains(is_rtl)) {
        // How far the space `k` is from the glyph `i`, when it stands on that side of it.
        let space_at = |i: usize, k: Option<usize>, right: bool| {
            let (g, b) = (&glyphs[i], &glyphs[k.filter(|k| blank.get(*k) == Some(&true))?]);
            let f = Frame::of(&[g]);
            let (at, of) = (f.span(b), f.span(g));
            (!off_line(g, b) && right == (at.0 + at.1 > of.0 + of.1)).then(|| if right { at.0 - of.1 } else { of.0 - at.1 })
        };
        let sides: Vec<(bool, bool)> = (0..glyphs.len())
            .map(|i| {
                let (g, last, next) = (&glyphs[i], space_at(i, i.checked_sub(1), true), space_at(i, Some(i + 1), false));
                let near = |d: Option<f64>| d.is_some_and(|d| d < g.size * 0.15);
                (g.space_before && last.is_none() || near(next), g.space_after && next.is_none() || near(last))
            })
            .collect();
        for (g, (before, after)) in glyphs.iter_mut().zip(sides) {
            (g.space_before, g.space_after) = (before, after);
        }
    }
    for g in glyphs.iter_mut() {
        if g.text.chars().any(|c| plain_letter(c) != c) {
            g.text = g.text.chars().map(plain_letter).collect();
            g.font = None; // its code is the maths letter's
        }
    }
    join_accents(glyphs);
    join_signs(glyphs);
}

/// The two glyphs stand in the same word: one straight after the other, in the same font.
fn in_a_word(a: &Glyph, b: &Glyph) -> bool {
    let f = Frame::of(&[a]);
    a.font == b.font && (f.key(a).1 - f.key(b).1).abs() < a.size * 0.1 && (f.span(b).0 - f.span(a).1).abs() < a.size * 0.15
}

/// Cyrillic text of older programs comes as the Latin letters with the same Windows code: "êîä" is
/// "код". No Western language sets three accented letters in a row all the time, so a font on a page
/// where most letters do is read with Windows' Cyrillic codes, if that makes a likely text.
fn misread_cyrillic(glyphs: &mut [Glyph]) {
    const CP1251: &str = "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—\u{98}™љ›њќћџ\u{a0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{ad}®Ї°±Ііґµ¶·ё№є»јЅѕї";
    // The Windows code of a glyph that may be misread.
    let code = |g: &Glyph| {
        let mut t = g.text.chars();
        match (t.next(), t.next()) {
            (Some(c @ '\u{a0}'..='\u{ff}'), None) => Some(c as u8),
            (Some('\u{100}'..='\u{2ff}' | '\u{2000}'..='\u{2044}' | '\u{20ac}' | '\u{2122}' | '\u{fffd}') | None, None) if g.code.len() == 1 && g.code[0] >= 0x80 => Some(g.code[0]),
            _ => None,
        }
    };
    let letter = |b: u8| match b {
        0xc0..=0xff => char::from_u32(0x410 + b as u32 - 0xc0),
        0x80..=0xbf => CP1251.chars().nth(b as usize - 0x80),
        _ => None,
    };
    let high = |g: &Glyph| code(g).is_some_and(|b| b >= 0xc0) || g.text.starts_with(|c| ('\u{400}'..='\u{4ff}').contains(&c));
    // By font: runs of three letters, those that are all accented or Cyrillic, and the letters.
    let mut fonts: HashMap<Option<ObjectId>, (usize, usize, [usize; 256])> = HashMap::new();
    for w in glyphs.windows(3) {
        if w.iter().all(|g| high(g) || g.text.starts_with(char::is_alphabetic)) && in_a_word(&w[0], &w[1]) && in_a_word(&w[1], &w[2]) {
            let f = fonts.entry(w[0].font).or_insert((0, 0, [0; 256]));
            f.0 += 1;
            f.1 += w.iter().all(high) as usize;
        }
    }
    fonts.retain(|_, f| f.1 >= 3 && f.1 * 5 > f.0 * 3);
    if fonts.is_empty() {
        return;
    }
    for g in glyphs.iter() {
        if let (Some(f), Some(b)) = (fonts.get_mut(&g.font), code(g)) {
            f.2[b as usize] += 1;
        }
    }
    // о, а, е and и are a third of any Cyrillic text; Greek has its own vowels elsewhere.
    fonts.retain(|_, f| {
        let of = |codes: &[u8]| codes.iter().map(|b| f.2[*b as usize] + f.2[*b as usize - 32]).sum::<usize>();
        let all: usize = f.2[0xc0..].iter().sum();
        let vowels = of(&[0xee, 0xe0, 0xe5, 0xe8]);
        vowels * 5 > all && vowels > of(&[0xe1, 0xef, 0xe9, 0xf4])
    });
    for g in glyphs.iter_mut().filter(|g| fonts.contains_key(&g.font)) {
        if let Some(c) = code(g).and_then(letter) {
            g.text = c.to_string();
        }
    }
}

/// The bitmap fonts of papers made with TeX in the 1990s say nothing about their characters, and
/// "different" was read "di erent": "ff", "fi", "fl", "ffi" and "ffl" are TeX's codes 11 to 15, in
/// a font whose other letters make words (in maths fonts these are Greek letters).
fn bitmap_ligatures(glyphs: &mut [Glyph]) {
    let joined = |g: &Glyph| g.code.len() == 1 && (11..=15).contains(&g.code[0]) && g.text.chars().all(|c| c.is_control() || c == '\u{fffd}');
    if !glyphs.iter().any(joined) {
        return;
    }
    let small = |g: &Glyph| g.text.len() == 1 && g.text.as_bytes()[0].is_ascii_lowercase();
    // By font: letters, and those with three more behind them.
    let mut fonts: HashMap<Option<ObjectId>, (usize, usize)> = HashMap::new();
    for i in 0..glyphs.len() {
        if small(&glyphs[i]) {
            let f = fonts.entry(glyphs[i].font).or_default();
            f.0 += 1;
            f.1 += glyphs.get(i..i + 4).is_some_and(|w| w.windows(2).all(|p| small(&p[1]) && in_a_word(&p[0], &p[1]))) as usize;
        }
    }
    for g in glyphs.iter_mut().filter(|g| g.code.len() == 1) {
        if fonts.get(&g.font).is_none_or(|f| f.1 * 5 < f.0) {
            continue;
        }
        if joined(g) {
            g.text = ["ff", "fi", "fl", "ffi", "ffl"][g.code[0] as usize - 11].into();
        }
    }
}

/// Signs that TeX puts together: a slash through the sign after it ("≠"), and the arrow whose bar
/// stands apart ("↦").
fn join_signs(glyphs: &mut [Glyph]) {
    for i in 1..glyphs.len() {
        let (a, b) = glyphs.split_at_mut(i);
        let (a, b) = (&mut a[i - 1], &mut b[0]);
        if !matches!(a.text.as_str(), "\u{338}" | "↦") || (a.bbox[0] - b.bbox[0]).abs() > a.size * 0.5 || (a.center().1 - b.center().1).abs() > a.size * 0.5 {
            continue;
        }
        let whole = match (a.text.as_str(), b.text.as_str()) {
            ("↦", "→") => "↦",
            ("\u{338}", "=") => "≠",
            ("\u{338}", "∈") => "∉",
            ("\u{338}", "≡") => "≢",
            ("\u{338}", "∼") => "≁",
            ("\u{338}", "≈") => "≉",
            ("\u{338}", "⊂") => "⊄",
            ("\u{338}", "⊆") => "⊈",
            ("\u{338}", "<") => "≮",
            ("\u{338}", ">") => "≯",
            ("\u{338}", "≤") => "≰",
            ("\u{338}", "≥") => "≱",
            ("\u{338}", "→") => "↛",
            ("\u{338}", "∃") => "∄",
            _ => continue,
        };
        b.text = whole.into();
        b.font = None;
        b.bbox[0] = b.bbox[0].min(a.bbox[0]);
        b.space_before |= a.space_before;
        a.text.clear();
    }
}

/// The accents drawn as signs of their own, the letters they go with and the two as one.
const ACCENTS: [(char, &str, &str); 13] = [
    ('\u{20d7}', "", ""),
    ('¨', "aeiouyAEIOUı", "äëïöüÿÄËÏÖÜï"),
    ('´', "aeiouycnszlrgøAEIOUYCNSZØı", "áéíóúýćńśźĺŕǵǿÁÉÍÓÚÝĆŃŚŹǾí"),
    ('`', "aeiouAEIOUı", "àèìòùÀÈÌÒÙì"),
    ('ˆ', "aeiouwyAEIOUı", "âêîôûŵŷÂÊÎÔÛî"),
    ('˜', "anoiuANO", "ãñõĩũÃÑÕ"),
    ('˚', "auAU", "åůÅŮ"),
    ('¸', "csteCST", "çşţȩÇŞŢ"),
    ('ˇ', "cszrenSCZRENDTga", "čšžřěňŠČŽŘĚŇĎŤǧǎ"),
    // (S, c, z, r and n take no breve: it stands for the caron there, "Štípská".)
    ('˘', "gaueoiGAıscznrSCZNR", "ğăŭĕŏĭĞĂĭščžňřŠČŽŇŘ"),
    ('¯', "aeiouAEOUı", "āēīōūĀĒŌŪī"),
    ('˙', "zgecZIGE", "żġėċŻİĠĖ"),
    ('˝', "ouOU", "őűŐŰ"),
];

/// The letter or digit that a sign of Unicode's maths alphabets stands for ("𝑇" is T, "𝜇" is μ):
/// what people type, search and expect in a table. Other characters as they are.
fn plain_letter(c: char) -> char {
    let n = c as u32;
    let at = |base: u8, k: u32| (base + k as u8) as char;
    match n {
        0x210E => 'h', // the gap in the italic alphabet
        0x1D400..=0x1D6A3 => match (n - 0x1D400) % 52 {
            k @ 0..=25 => at(b'A', k),
            k => at(b'a', k - 26),
        },
        0x1D6A8..=0x1D7C9 => "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΘΣΤΥΦΧΨΩ∇αβγδεζηθικλμνξοπρςστυφχψω∂εθκφρπ".chars().nth((n as usize - 0x1D6A8) % 58).unwrap_or(c),
        0x1D7CE..=0x1D7FF => at(b'0', (n - 0x1D7CE) % 10),
        _ => c,
    }
}

/// Joins the accents that many publishers' files draw over a letter as a sign of its own:
/// "Sto¨ffler" is read, found and copied as "Stöffler". The accent stays in the list, without
/// text. A ring over nothing is a degree sign ("1200 ˚C").
fn join_accents(glyphs: &mut [Glyph]) {
    for i in 0..glyphs.len() {
        let mut chars = glyphs[i].text.chars();
        let (Some(mark), None) = (chars.next(), chars.next()) else { continue };
        let mark = if mark == 'ˉ' { '¯' } else { mark };
        let Some((_, letters, joined)) = ACCENTS.iter().find(|a| a.0 == mark) else { continue };
        // How far the middle of the letter is from that of the accent, along the line.
        let off = |j: usize| {
            let (a, b, d) = (glyphs[i].center(), glyphs[j].center(), glyphs[i].dir);
            let (x, y) = (b.0 - a.0, b.1 - a.1);
            let (along, across) = ((x * d.0 + y * d.1).abs(), (y * d.0 - x * d.1).abs());
            (across < glyphs[i].size * 0.7).then_some(along)
        };
        // The bar of "R3̄c" and the dot of "ε̇" have no letters of their own: Unicode sets the sign after.
        let with = |j: usize| -> Option<String> {
            let mut t = glyphs[j].text.chars();
            let (Some(l), None) = (t.next(), t.next()) else { return None };
            let sign = match mark {
                '¯' if l.is_alphanumeric() => '\u{304}',
                '˙' if l.is_alphabetic() => '\u{307}',
                'ˆ' if l.is_alphabetic() => '\u{302}',
                '˜' if l.is_alphabetic() => '\u{303}',
                '\u{20d7}' if l.is_alphabetic() => '\u{20d7}',
                _ => '\0',
            };
            letters.chars().position(|c| c == l).and_then(|p| joined.chars().nth(p)).map(String::from).or_else(|| (sign != '\0').then(|| format!("{l}{sign}")))
        };
        let letter = [i.checked_sub(1), Some(i + 1)].into_iter().flatten().filter(|j| *j < glyphs.len()).filter_map(|j| Some((j, off(j)?, with(j)?)));
        match letter.min_by(|a, b| a.1.total_cmp(&b.1)).filter(|l| l.1 < glyphs[i].size * 0.25) {
            Some((j, _, c)) => {
                let (a, b) = (glyphs[i].bbox, glyphs[j].bbox);
                // The code of the font is the bare letter's: text set anew must not use it for "ö".
                glyphs[j].font = None;
                glyphs[j].text = c;
                // As wide as the two; as high as the letter, so that it stays on its line. (A wide bar
                // or dot of maths would close the space before "ẋ".)
                glyphs[j].bbox = if glyphs[j].text.contains(is_over) { b } else if glyphs[j].dir.1.abs() < 0.5 { [a[0].min(b[0]), b[1], a[2].max(b[2]), b[3]] } else { [b[0], a[1].min(b[1]), b[2], a[3].max(b[3])] };
                glyphs[i].text.clear();
                glyphs[j].space_before |= j > i && glyphs[i].space_before;
                glyphs[j].space_after |= j < i && glyphs[i].space_after;
            }
            None if mark == '˚' => glyphs[i].text = "°".into(),
            None => {}
        }
    }
}

/// A sign that Unicode sets over the character before it.
pub(crate) fn is_over(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{20d0}'..='\u{20ff}')
}

/// Characters that look alike are one for every search: nobody types the "−", "μ" or "’" of the
/// print, and "Stoffler" is to find "Stöffler". Always one character for one.
pub(crate) fn alike(c: char) -> char {
    match c {
        '−' | '–' | '‐' | '‑' | '⁻' => '-',
        '⁺' => '+',
        '¹' => '1',
        '²' | '³' => (c as u32 as u8 - 0xB2 + b'2') as char,
        '⁰' | '⁴'..='⁹' => (b'0' + (c as u32 - 0x2070) as u8) as char,
        'μ' => 'µ',
        '∼' | '˜' => '~',
        '’' | '‘' => '\'',
        '“' | '”' => '"',
        c if c.is_ascii() => c,
        // (Persian keyboards have their own kaf and yeh.)
        'ک' => 'ك',
        'ی' | 'ى' => 'ي',
        c if is_rtl(c) && arabic_letter(c) != c => alike(arabic_letter(c)),
        c => without_accent(c),
    }
}

/// A letter without its accent, and other characters as they are.
fn without_accent(c: char) -> char {
    ACCENTS.iter().find_map(|(_, letters, joined)| letters.chars().nth(joined.chars().position(|j| j == c)?)).unwrap_or(c)
}

/// Some text layers of scans have no spaces: they place every word as a string of its own. Then
/// strings are short and most of those that follow on a line stand apart from the one before,
/// but some overlap it, because the hidden font is wider than the printed one. (In a digital
/// paper without spaces, the parts of a word meet and nothing overlaps.)
fn a_string_a_word(glyphs: &[Glyph]) -> bool {
    let ends: Vec<&[Glyph]> = glyphs.windows(2).filter(|w| w[0].op != w[1].op).collect();
    let beside = ends.iter().filter(|w| (w[0].center().1 - w[1].center().1).abs() < w[0].size * 0.3 && w[1].bbox[0] > w[0].bbox[0]);
    let gaps: Vec<f64> = beside.map(|w| (w[1].bbox[0] - w[0].bbox[2]) / w[0].size.max(0.01)).collect();
    let letters = glyphs.len() as f64 / (ends.len() + 1) as f64;
    let count = |of: fn(f64) -> bool| gaps.iter().filter(|g| of(**g)).count();
    gaps.len() >= 20 && (2.5..9.0).contains(&letters) && count(|g| g > 0.1) * 2 > gaps.len() && count(|g| g < -0.1) * 40 > gaps.len()
}

/// The properties of marked content, written with it or named in the resources.
fn marked_props<'a>(doc: &'a Document, res: &'a Dictionary, props: &'a Object) -> Option<&'a Dictionary> {
    let props = match props {
        Object::Name(n) => deref(doc, deref(doc, res.get(b"Properties").ok()?).as_dict().ok()?.get(n).ok()?),
        o => o,
    };
    props.as_dict().ok()
}

/// Gives the one glyph of a marked span that has no character of its own (a joined "fi" in PDFs
/// from Google Docs) what is left of the span's text. Small capitals set with the codes of
/// capitals ("FIGURE" that stands for "Figure") get the letters meant.
fn spell_out(glyphs: &mut [Glyph], text: &str) {
    let drawn: String = glyphs.iter().map(|g| g.text.as_str()).collect();
    if drawn != text && drawn.chars().count() == text.chars().count() && drawn.to_lowercase() == text.to_lowercase() {
        let mut chars = text.chars();
        for g in glyphs.iter_mut() {
            g.text = chars.by_ref().take(g.text.chars().count()).collect();
        }
        return;
    }
    let unread = |g: &Glyph| g.text.chars().all(|c| c == '\0' || c == '\u{fffd}');
    let Some(i) = glyphs.iter().position(unread).filter(|i| !glyphs[i + 1..].iter().any(unread)) else { return };
    let join = |gs: &[Glyph]| gs.iter().map(|g| g.text.as_str()).collect::<String>();
    if let Some(t) = text.strip_prefix(&join(&glyphs[..i])).and_then(|t| t.strip_suffix(&join(&glyphs[i + 1..]))) {
        glyphs[i].text = spread_ligatures(t.to_string());
    }
}

/// What `read` gives for each of the pages, in their order, with several pages read at the same
/// time.
pub fn by_page<T: Send>(pages: impl IntoIterator<Item = u32>, read: impl Fn(u32) -> T + Sync) -> Vec<T> {
    let pages: Vec<u32> = pages.into_iter().collect();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(pages.len());
    if workers < 2 {
        return pages.into_iter().map(read).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Vec<std::sync::Mutex<Option<T>>> = pages.iter().map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                while let Some((i, p)) = Some(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).and_then(|i| Some((i, pages.get(i)?))) {
                    let t = read(*p);
                    *done[i].lock().unwrap() = Some(t);
                }
            });
        }
    });
    done.into_iter().filter_map(|t| t.into_inner().unwrap()).collect()
}

#[test]
fn by_page_keeps_the_order_of_the_pages() {
    assert_eq!(by_page(1..=100, |p| p * 2), (1..=100).map(|p| p * 2).collect::<Vec<_>>());
    assert!(by_page([], |p| p).is_empty());
}

/// A page's text in reading order (columns detected), with a blank line between
/// paragraphs. Falls back to lopdf's extractor when the glyph engine finds nothing.
pub fn page_text(doc: &Document, page: u32) -> String {
    match page_glyphs(doc, page) {
        Ok(g) if g.iter().any(|g| !g.text.trim().is_empty()) => {
            let mut out = String::new();
            let mut prev: Option<TextLine> = None;
            for l in reading_lines(&g) {
                if let Some(p) = &prev {
                    let h = (p.bbox[3] - p.bbox[1]).max(1.0);
                    // A clear vertical gap, or jumping back up (next column), starts a paragraph.
                    let gap = p.bbox[1] - l.bbox[3];
                    if gap > h * 0.8 || l.bbox[1] > p.bbox[3] {
                        out.push('\n');
                    }
                }
                out.push_str(&l.text);
                out.push('\n');
                prev = Some(l);
            }
            out
        }
        _ => doc.extract_text(&[page]).unwrap_or_default(),
    }
}

/// Writing-direction coordinates for a set of glyphs.
struct Frame {
    dx: f64,
    dy: f64,
}

impl Frame {
    fn of(glyphs: &[&Glyph]) -> Self {
        let (dx, dy) = glyphs.first().map_or((1.0, 0.0), |g| g.dir);
        Self { dx, dy }
    }
    fn along(&self, x: f64, y: f64) -> f64 {
        x * self.dx + y * self.dy
    }
    fn across(&self, x: f64, y: f64) -> f64 {
        -x * self.dy + y * self.dx
    }
    fn key(&self, g: &Glyph) -> (f64, f64) {
        let (x, y) = g.center();
        (self.along(x, y), self.across(x, y))
    }
    fn span(&self, g: &Glyph) -> (f64, f64) {
        let c = [(g.bbox[0], g.bbox[1]), (g.bbox[2], g.bbox[1]), (g.bbox[0], g.bbox[3]), (g.bbox[2], g.bbox[3])].map(|(x, y)| self.along(x, y));
        (c.iter().cloned().fold(f64::MAX, f64::min), c.iter().cloned().fold(f64::MIN, f64::max))
    }
}

/// Glyphs bucketed into lines, top to bottom, each left to right.
fn bucket_lines<'g>(glyphs: &[&'g Glyph], f: &Frame) -> Vec<Vec<&'g Glyph>> {
    let mut sorted: Vec<&Glyph> = glyphs.to_vec();
    // A plain top-to-bottom, left-to-right order (a tolerance inside the comparison would
    // not be a total order, which the standard sort may reject with a panic). Lines are
    // formed below by grouping glyphs whose heights are within half a size.
    sorted.sort_by(|a, b| {
        let ((aa, ac), (ba, bc)) = (f.key(a), f.key(b));
        bc.total_cmp(&ac).then(aa.total_cmp(&ba))
    });
    let mut lines: Vec<(Vec<&Glyph>, f64)> = Vec::new();
    for g in sorted {
        let c = f.key(g).1;
        match lines.last_mut() {
            Some((line, y)) if (c - *y).abs() <= g.size.max(1.0) * 0.5 => line.push(g),
            _ => lines.push((vec![g], c)),
        }
    }
    let mut lines: Vec<Vec<&Glyph>> = lines.into_iter().flat_map(|(l, _)| overprinted(l, f)).map(|l| in_order(l, f)).collect();
    indices_to_their_lines(&mut lines, f);
    strays_to_their_lines(&mut lines, f);
    lines
}

/// Two lines that a scan's text has almost on top of each other (2 pt apart, letters of 10 pt) are
/// two lines, not one with their letters mixed.
fn overprinted<'g>(mut line: Vec<&'g Glyph>, f: &Frame) -> Vec<Vec<&'g Glyph>> {
    const LEAST: usize = 6;
    if line.len() < LEAST * 2 {
        return vec![line];
    }
    line.sort_by(|a, b| f.key(b).1.total_cmp(&f.key(a).1));
    let gap = |i: usize| f.key(line[i - 1]).1 - f.key(line[i]).1;
    let Some(at) = (LEAST..=line.len() - LEAST).max_by(|a, b| gap(*a).total_cmp(&gap(*b))).filter(|i| gap(*i) > line[*i].size * 0.1) else { return vec![line] };
    let (a, b) = line.split_at(at);
    let (few, many) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let mut spans: Vec<(f64, f64, &str)> = many.iter().map(|g| (f.span(g).0, f.span(g).1, g.text.as_str())).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    // (Bars over the figures of an index, and the pieces of tall brackets, are no line.)
    if few.iter().filter(|g| g.text.chars().all(|c| c.is_alphanumeric() || ".,()".contains(c))).count() * 10 < few.len() * 6 {
        return vec![line];
    }
    // (The same letter there is one drawn twice, to look bold.)
    let over = few.iter().filter(|g| {
        let mid = f.key(g).0;
        spans[..spans.partition_point(|s| s.0 < mid)].iter().rev().take(3).any(|s| s.1 > mid && s.2 != g.text)
    });
    if over.count() * 10 < few.len() * 6 {
        return vec![line];
    }
    let (a, b) = (a.to_vec(), b.to_vec());
    let mut out = overprinted(a, f);
    out.extend(overprinted(b, f));
    out
}

/// A number set a little smaller in a scan's text ("Fig. 1 . Dependence") may miss its line when
/// the column beside stands a little higher: it goes into the gap of the line it fits in. So does
/// a sign of a larger font ("μ", "<") that went with the line of the column beside.
fn strays_to_their_lines(lines: &mut Vec<Vec<&Glyph>>, f: &Frame) {
    for i in 0..lines.len() {
        // The pieces of the line, more than two letters apart, and how far each short one is from the
        // height of the text beside it there (not of another stray, as in the "2 2" of two "H2O").
        let line = &lines[i];
        let cuts: Vec<usize> = (1..line.len()).filter(|k| f.span(line[*k]).0 - f.span(line[k - 1]).1 >= 2.0 * line[*k].size).chain([line.len()]).collect();
        let pieces: Vec<(usize, usize)> = cuts.iter().scan(0, |from, to| Some((std::mem::replace(from, *to), *to))).collect();
        let text = |k: Option<usize>| k.and_then(|k| pieces.get(k)).filter(|p| p.1 - p.0 > 3);
        let own: Vec<f64> = (0..pieces.len())
            .map(|k| {
                let beside = [text(k.checked_sub(1)).map(|p| line[p.1 - 1]), text(Some(k + 1)).map(|p| line[p.0])];
                beside.into_iter().flatten().map(|g| (f.key(g).1 - f.key(line[pieces[k].0]).1).abs()).fold(f64::MAX, f64::min)
            })
            .collect();
        let alone = pieces.len() == 1;
        for ((from, to_end), own) in pieces.into_iter().zip(own).rev() {
            if !(1..=3).contains(&(to_end - from)) || own < lines[i][from].size * 0.1 {
                continue;
            }
            let l = &lines[i][from..to_end];
            let (x0, x1, y, size) = (f.span(l[0]).0, f.span(l[l.len() - 1]).1, f.key(l[0]).1, l[0].size);
            let fits = |o: &[&Glyph]| {
                (0..=o.len()).position(|k| {
                    let (a, b) = (k.checked_sub(1).map(|k| o[k]), o.get(k).copied());
                    let near = |g: Option<&Glyph>, gap: fn(f64, f64, (f64, f64)) -> f64| g.is_none_or(|g| (0.0..size).contains(&(gap(x0, x1, f.span(g)) + size * 0.1)));
                    let level = |by: f64| [a, b].into_iter().flatten().filter(|g| (f.key(g).1 - y).abs() < size * by).count();
                    let sides = a.is_some() as usize + b.is_some() as usize;
                    near(a, |x0, _, s| x0 - s.1) && near(b, |_, x1, s| s.0 - x1) && if alone { sides == 2 && level(0.25) == 2 } else { level(0.25) > 0 && level(0.5) == sides }
                })
            };
            let to = (i.saturating_sub(2)..(i + 3).min(lines.len())).filter(|j| *j != i).find_map(|j| Some((j, fits(&lines[j])?)));
            if let Some((j, at)) = to {
                let l: Vec<&Glyph> = lines[i].drain(from..to_end).collect();
                lines[j].splice(at..at, l);
            }
        }
    }
    lines.retain(|l| !l.is_empty());
}

/// The small digits of a formula or power may lie so far below or above the middle of their line
/// that they make a line of their own ("KAlSi O" and then "3 8"), or go with a line of the next
/// column: each goes back to the line with a larger letter right beside it.
fn indices_to_their_lines<'g>(lines: &mut Vec<Vec<&'g Glyph>>, f: &Frame) {
    let mut moved = vec![false; lines.len()];
    for i in 0..lines.len() {
        let near = i.saturating_sub(4)..(i + 5).min(lines.len());
        let size = |l: &[&Glyph]| l.iter().map(|g| g.size).fold(0.0, f64::max);
        // Most lines have no letters smaller than those around them.
        let least = lines[i].iter().map(|g| g.size).fold(f64::MAX, f64::min);
        if !near.clone().any(|j| least < size(&lines[j]) * 0.85) {
            continue;
        }
        let line = std::mem::take(&mut lines[i]);
        let (mut left, mut a) = (Vec::new(), 0);
        for b in 1..=line.len() {
            if b < line.len() && f.span(line[b]).0 - f.span(line[b - 1]).1 < line[b].size * 0.3 {
                continue;
            }
            let run = &line[a..b];
            a = b;
            let (x0, x1, y, h) = (f.span(run[0]).0, f.span(run[run.len() - 1]).1, f.key(run[0]).1, size(run));
            // How far the run is from a larger letter that it touches; none if it lies under one.
            let beside = |l: &[&Glyph]| {
                // (More than twice as large is the first letter of a chapter.)
                let large = || l.iter().filter(|g| h < g.size * 0.85 && h > g.size * 0.45 && (f.key(g).1 - y).abs() < g.size * 0.75);
                let mid = (x0 + x1) / 2.0;
                if large().any(|g| f.span(g).0 < mid && mid < f.span(g).1) {
                    return None;
                }
                let touch = |g: &&&Glyph| (x0 - f.span(g).1).abs().min((f.span(g).0 - x1).abs()) < g.size * 0.25;
                large().filter(touch).map(|g| (f.key(g).1 - y).abs()).min_by(f64::total_cmp)
            };
            let to = if run.len() > 8 { None } else { near.clone().filter(|j| *j != i).filter_map(|j| Some((j, beside(&lines[j])?))).min_by(|a, b| a.1.total_cmp(&b.1)) };
            match to {
                Some((j, _)) => {
                    lines[j].extend_from_slice(run);
                    moved[j] = true;
                }
                None => left.extend_from_slice(run),
            }
        }
        lines[i] = left;
    }
    for i in (0..lines.len()).filter(|i| moved[*i]) {
        lines[i] = in_order(std::mem::take(&mut lines[i]), f);
    }
    lines.retain(|l| !l.is_empty());
}

/// Which glyphs of a line are the power, or the note mark, of the number before them: smaller
/// digits, or a sign and digits, raised after a digit. Read as plain digits they would change the
/// value ("10³" is not 103, nor "45.2¹" 45.21).
pub(crate) fn raised_digits(line: &[&Glyph]) -> Vec<bool> {
    let f = Frame::of(line);
    let digit = |g: &Glyph| g.text.ends_with(|c: char| c.is_ascii_digit());
    let mut out = vec![false; line.len()];
    let mut base: Option<&Glyph> = None;
    for i in 0..line.len() {
        let (g, before) = (line[i], i.checked_sub(1).map(|k| line[k]));
        let raised = |g: &Glyph| base.is_some_and(|b| digit(b) && g.size < b.size * 0.85 && f.key(g).1 > f.key(b).1 + b.size * 0.12);
        let sign = |g: &Glyph| matches!(g.text.as_str(), "-" | "−" | "–" | "+");
        let close = before.is_some_and(|p| f.span(g).0 - f.span(p).1 < g.size * 0.3);
        out[i] = close && raised(g) && {
            let follows = i > 0 && (out[i - 1] || base.is_some_and(|b| std::ptr::eq(b, line[i - 1])));
            let plain = !g.text.is_empty() && g.text.chars().all(|c| c.is_ascii_digit() || "-−–+".contains(c));
            // A sign only with its digits: "5+" is no power.
            // "+0.58" is an uncertainty, no power.
            let decimal = || g.text == "+" && line[i + 1..].iter().take_while(|n| raised(n)).any(|n| n.text == ".");
            follows && plain && (!sign(g) || line.get(i + 1).is_some_and(|n| digit(n) && raised(n))) && !decimal()
        };
        if !out[i] {
            base = Some(g);
        }
    }
    out
}

/// "-3" as "⁻³".
pub(crate) fn as_raised(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '0'..='9' => "⁰¹²³⁴⁵⁶⁷⁸⁹".chars().nth(c as usize - '0' as usize).unwrap_or(c),
            '-' | '−' | '–' => '⁻',
            '+' => '⁺',
            c => c,
        })
        .collect()
}

fn drawn_again(a: &Glyph, b: &Glyph, f: &Frame) -> bool {
    let near = (a.size * 0.15).min((f.span(a).1 - f.span(a).0) * 0.5);
    a.text == b.text && (f.span(a).0 - f.span(b).0).abs() < near && (f.key(a).1 - f.key(b).1).abs() < near
}

/// A line's glyphs left to right. Words of a scan's hidden text often overlap a little, because
/// its font is wider than the printed one: such words stay whole, one after the other, instead
/// of having their letters shuffled together.
fn in_order<'g>(mut line: Vec<&'g Glyph>, f: &Frame) -> Vec<&'g Glyph> {
    // Words as the file has them: it draws a word's letters one after the other and puts a space
    // behind it. The glyphs are borrowed from one list, so their addresses give its order.
    line.sort_by_key(|g| std::ptr::from_ref(*g));
    let mut words: Vec<(Vec<&Glyph>, f64, f64)> = Vec::new();
    for g in line {
        let (a, b) = f.span(g);
        match words.last_mut() {
            // A jump (back to add an accent or index, or on to another word) also ends a word.
            Some((w, s, e)) if !g.space_before && (a - *e).abs() < g.size * 0.3 => {
                w.push(g);
                (*s, *e) = (s.min(a), e.max(b));
            }
            _ => words.push((vec![g], a, b)),
        }
    }
    words.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut out: Vec<(Vec<&Glyph>, f64)> = Vec::new();
    for (w, a, b) in words {
        match out.last_mut() {
            // Bold made by drawing a word two or three times, a hair apart, is read once.
            Some((p, _)) if w.iter().all(|g| p.iter().any(|q| drawn_again(g, q, f))) => {}
            // Inside the word before (an index or accent drawn later), or overlapping it with no
            // space between: by position.
            Some((p, e)) if a < *e && !(w[0].space_before && p[p.len() - 1].space_after) => {
                // (A letter cut in two by the edge of a clip is drawn on both sides of it.)
                let same = |g: &Glyph, q: &Glyph| drawn_again(g, q, f) && (f.span(g).0 - f.span(q).0).abs() < g.size * 0.04;
                let new: Vec<&Glyph> = w.into_iter().filter(|g| !p.iter().any(|q| same(g, q))).collect();
                p.extend(new);
                p.sort_by(|a, b| f.key(a).0.total_cmp(&f.key(b).0));
                *e = e.max(b);
            }
            last => {
                let e = last.map_or(b, |l| l.1.max(b));
                out.push((w, e));
            }
        }
    }
    let mut line: Vec<&Glyph> = out.into_iter().flat_map(|(w, _)| w).collect();
    stacked_apart(&mut line, f);
    line
}

/// A superscript straight over a subscript ("+0.58" over "−0.43", "ex" over "amp") is read one
/// after the other, not with the letters of both mixed ("+–00..5483").
fn stacked_apart(line: &mut [&Glyph], f: &Frame) {
    let largest = line.iter().map(|g| g.size).fold(0.0, f64::max);
    if line.iter().all(|g| g.size >= largest * 0.85) {
        return;
    }
    let mut a = 0;
    while a < line.len() {
        // Letters of one small size that follow one another or overlap.
        let size = line[a].size;
        let mut b = a + 1;
        let mut end = f.span(line[a]).1;
        while b < line.len() && (line[b].size - size).abs() < size * 0.1 && f.span(line[b]).0 - end < size * 0.5 {
            end = end.max(f.span(line[b]).1);
            b += 1;
        }
        let (start, run) = (a, &mut line[a..b]);
        a = b;
        if size >= largest * 0.85 || run.len() < 2 {
            continue;
        }
        let mut ys: Vec<f64> = run.iter().map(|g| f.key(g).1).collect();
        ys.sort_by(f64::total_cmp);
        let Some(k) = (1..ys.len()).max_by(|i, j| (ys[*i] - ys[*i - 1]).total_cmp(&(ys[*j] - ys[*j - 1]))) else { continue };
        // (Two straight rows, half a letter apart or more.)
        if ys[k] - ys[k - 1] < size * 0.4 || ys[k - 1] - ys[0] > size * 0.25 || ys[ys.len() - 1] - ys[k] > size * 0.25 {
            continue;
        }
        let split = (ys[k] + ys[k - 1]) / 2.0;
        let (over, under): (Vec<&Glyph>, Vec<&Glyph>) = run.iter().partition(|g| f.key(g).1 > split);
        // One over the other, from the same place on or centred, not one after the other.
        let (o, u) = ((f.span(over[0]).0, f.span(over[over.len() - 1]).1), (f.span(under[0]).0, f.span(under[under.len() - 1]).1));
        if o.1.min(u.1) - o.0.max(u.0) < 0.5 * (o.1 - o.0).min(u.1 - u.0) || (o.0 - u.0).abs() > size * 1.5 && (o.0 + o.1 - u.0 - u.1).abs() > size * 1.5 {
            continue;
        }
        // "SO₄²⁻", "R_i³", "K_D of Fe–Mg" and "Σ i=1 to n" are read from below, all else from above.
        let all = |row: &[&Glyph], of: &str| row.iter().all(|g| g.text.chars().all(|c| c.is_ascii_digit() || of.contains(c)));
        let low_first = start > 0 && {
            let before = line[start - 1].text.chars().last().unwrap_or(' ');
            "Σ∑∏∫".contains(before) || (before.is_alphabetic() || ")]".contains(before) && !(all(&under, "") && all(&over, ""))) && (all(&under, "") || all(&over, "+-−–.*∗′'") || under.len() == 1 && over.len() > 1)
        };
        let (first, second) = if low_first { (under, over) } else { (over, under) };
        for (at, g) in first.into_iter().chain(second).enumerate() {
            line[start + at] = g;
        }
    }
}

/// Raised (1) and lowered (-1) parts of a text, as ranges of bytes.
pub(crate) type Scripts = Vec<(usize, usize, i8)>;

/// Which glyphs of a line are raised (1) or lowered (-1): smaller than most of the line, and off
/// its baseline (a glyph's box goes from 0.2 below that to 0.8 above). Not in a scan's hidden text.
fn scripts(line: &[&Glyph], f: &Frame) -> Vec<i8> {
    let like = |a: f64| line.iter().filter(|g| (g.size - a).abs() < a * 0.05).count();
    let size = line.iter().map(|g| g.size).max_by(|a, b| like(*a).cmp(&like(*b)).then(a.total_cmp(b))).unwrap_or(0.0);
    let foot = |g: &Glyph| f.key(g).1 - 0.3 * g.size;
    let mut feet: Vec<f64> = line.iter().filter(|g| (g.size - size).abs() < size * 0.15).map(|g| foot(g)).collect();
    feet.sort_by(f64::total_cmp);
    let base = feet.get(feet.len() / 2).copied().unwrap_or(0.0);
    line.iter()
        .map(|g| match (foot(g) - base) / size {
            _ if g.invisible || g.size >= size * 0.85 => 0,
            up if up > 0.12 => 1,
            up if up < -0.05 => -1,
            _ => 0,
        })
        .collect()
}

fn make_line(gs: &[&Glyph], f: &Frame) -> TextLine {
    line_with(gs, f, &[]).0
}

fn line_with(gs: &[&Glyph], f: &Frame, scripts: &[i8]) -> (TextLine, Scripts) {
    let mut text = String::new();
    let mut marks: Scripts = Vec::new();
    let mut bbox = gs[0].bbox;
    let mut prev: Option<&Glyph> = None;
    let visible = word_gap(gs);
    let mut starts = Vec::new();
    for (i, (g, raised)) in gs.iter().zip(raised_digits(gs)).enumerate() {
        if let Some(p) = prev {
            if g.starts_word(p, gap_before(gs, i), visible) && !text.ends_with(' ') && !g.text.starts_with(' ') {
                starts.push(text.len());
                text.push(' ');
            }
        }
        starts.push(text.len());
        if let Some(kind) = scripts.get(i).filter(|s| **s != 0 && !raised) {
            match marks.last_mut() {
                Some(m) if m.1 == text.len() && m.2 == *kind => m.1 += g.text.len(),
                _ => marks.push((text.len(), text.len() + g.text.len(), *kind)),
            }
        }
        if raised { text.push_str(&as_raised(&g.text)) } else { text.push_str(&g.text) }
        bbox = [bbox[0].min(g.bbox[0]), bbox[1].min(g.bbox[1]), bbox[2].max(g.bbox[2]), bbox[3].max(g.bbox[3])];
        prev = Some(g);
    }
    let size = gs.iter().map(|g| g.size).fold(0.0, f64::max);
    if text.contains(is_rtl) {
        let parts: Vec<&str> = starts.iter().zip(starts.iter().skip(1).chain([&text.len()])).map(|(a, b)| &text[*a..*b]).collect();
        return (TextLine { text: as_written(&parts).trim().to_string(), bbox, size }, Vec::new());
    }
    let (line, before) = (closed_up(text.trim(), gs, f, size), text.len() - text.trim_start().len());
    if before > 0 || line != text.trim() {
        marks.clear(); // (a line with letters set wide apart)
    }
    marks.retain(|m| m.1 <= line.len());
    (TextLine { text: line, bbox, size }, marks)
}

/// Letters of Hebrew and Arabic (Persian, Urdu …), which are written from right to left.
pub fn is_rtl(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{65f}' | '\u{66e}'..='\u{6ef}' | '\u{6fa}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// The order in which the parts of a line, given from left to right, are read when it has letters
/// written from right to left: those backwards, but Latin words and numbers among them forwards.
pub(crate) fn reading_order(parts: &[&str]) -> Vec<usize> {
    let rtl: Vec<bool> = parts.iter().map(|p| p.contains(is_rtl)).collect();
    let latin: Vec<bool> = parts.iter().zip(&rtl).map(|(p, r)| !r && p.contains(char::is_alphabetic)).collect();
    let number: Vec<bool> = parts.iter().map(|p| p.contains(char::is_numeric)).collect();
    let count = |v: &[bool]| v.iter().filter(|x| **x).count();
    let backwards = |from: usize, to: usize| {
        let mut out = Vec::new();
        let mut end = to;
        while end > from {
            let at = end - 1;
            if !(latin[at] || number[at]) {
                out.push(at);
                end = at;
                continue;
            }
            // Back over the words, and over the signs and spaces between two of them. (Two numbers
            // with a space between, as in "12 - 15", are read from the right as well.)
            let mut start = at;
            while let Some(next) = (from..start).rev().take_while(|k| !rtl[*k]).find(|k| latin[*k] || number[*k]) {
                let word = |k: usize, step: isize| std::iter::successors(Some(k), |k| k.checked_add_signed(step)).take_while(|k| *k >= from && *k < end && !parts[*k].starts_with(' ')).any(|k| latin[k]);
                if parts[next + 1..start].iter().any(|p| p.contains(' ')) && !(word(next, -1) || word(start, 1)) {
                    break;
                }
                start = next;
            }
            out.extend(start..end);
            end = start;
        }
        out
    };
    // (Names and terms in Latin letters are common in such papers.)
    if count(&rtl) * 3 >= count(&latin) {
        return backwards(0, parts.len());
    }
    // A few such words in a Latin line.
    let (mut out, mut k) = (Vec::new(), 0);
    while k < parts.len() {
        let end = if rtl[k] { (k..parts.len()).take_while(|j| !latin[*j]).filter(|j| rtl[*j]).last().map_or(k + 1, |j| j + 1) } else { k + 1 };
        out.extend(backwards(k, end));
        k = end;
    }
    out
}

/// The text of a line from its parts, given from left to right, as it is written and typed.
pub(crate) fn as_written(parts: &[&str]) -> String {
    let order = reading_order(parts);
    // (Brackets among Latin words, which are read forwards, stay.)
    let forwards = |i: usize| i > 0 && order[i - 1] + 1 == order[i] || order.get(i + 1).is_some_and(|k| *k == order[i] + 1);
    let mut out: Vec<(char, bool)> = (0..order.len()).flat_map(|i| parts[order[i]].chars().map(move |c| (i, c))).map(|(i, c)| (c, forwards(i))).collect();
    // Some files give the shape of a bracket: seen from the right, "(" is the closing one. Then
    // most open behind a word and close before one.
    let turn = |c: char| "()[]{}«»".chars().position(|b| b == c).and_then(|k| "()[]{}«»".chars().nth(k ^ 1));
    let word = |k: Option<usize>| k.and_then(|k| out.get(k)).is_some_and(|c| c.0.is_alphanumeric());
    let wrong = |k: usize| match (word(k.checked_sub(1)), word(Some(k + 1))) {
        (a, b) if a == b => 0,
        (_, opens) => if "([{«".contains(out[k].0) == opens { -1 } else { 1 },
    };
    if (0..out.len()).filter(|k| !out[*k].1 && turn(out[*k].0).is_some()).map(wrong).sum::<i32>() > 0 {
        out.iter_mut().filter(|c| !c.1).for_each(|c| c.0 = turn(c.0).unwrap_or(c.0));
    }
    // (Lam and alef joined are two letters in one.)
    let lam_alef = |c: char| ('\u{fef5}'..='\u{fefc}').contains(&c).then(|| "آأإا".chars().nth((c as usize - 0xfef5) / 2)).flatten();
    out.into_iter().flat_map(|(c, _)| [lam_alef(c).map(|_| 'ل'), Some(lam_alef(c).unwrap_or(arabic_letter(c)))]).flatten().collect()
}

/// The letter of one of Arabic's joined shapes (which some files name instead of the letter).
fn arabic_letter(c: char) -> char {
    // Each letter as often as it has shapes, from U+FE80 on; the Persian ones by themselves.
    const FORMS: [(&str, usize); 8] = [("ء", 1), ("آأؤإ", 2), ("ئ", 4), ("ا", 2), ("ب", 4), ("ة", 2), ("تثجحخ", 4), ("دذرز", 2)];
    let n = c as u32;
    match n {
        0xfe80..=0xfeb0 => {
            let mut at = 0xfe80;
            for (letters, shapes) in FORMS {
                for l in letters.chars() {
                    at += shapes as u32;
                    if n < at {
                        return l;
                    }
                }
            }
            c
        }
        0xfeb1..=0xfeec => "سشصضطظعغفقكلمنه".chars().nth((n - 0xfeb1) as usize / 4).unwrap_or(c),
        0xfeed..=0xfef0 => if n < 0xfeef { 'و' } else { 'ى' },
        0xfef1..=0xfef4 => 'ي',
        0xfb56..=0xfb59 => 'پ',
        0xfb7a..=0xfb7d => 'چ',
        0xfb8a..=0xfb8b => 'ژ',
        0xfb8e..=0xfb91 => 'ک',
        0xfb92..=0xfb95 => 'گ',
        0xfbfc..=0xfbff => 'ی',
        _ => c,
    }
}

/// "T A B L E 1", "a b s t r a c t": words set wide, letter by letter, put back together.
/// Letters further apart, or not evenly, are columns or symbols and stay as they are.
fn closed_up(text: &str, gs: &[&Glyph], f: &Frame, size: f64) -> String {
    let single = |t: &&str| t.chars().count() == 1 && t.chars().all(char::is_alphabetic);
    let tokens: Vec<&str> = text.split(' ').collect();
    if !tokens.windows(5).any(|w| w.iter().all(|t| single(&t))) {
        return text.to_string();
    }
    // Where each character stands that is no space.
    let at: Vec<(f64, f64)> = gs.iter().flat_map(|g| g.text.chars().filter(|c| *c != ' ').map(|_| f.span(g))).collect();
    if at.len() != text.chars().filter(|c| *c != ' ').count() {
        return text.to_string();
    }
    let mut first = vec![0; tokens.len()];
    for k in 1..tokens.len() {
        first[k] = first[k - 1] + tokens[k - 1].chars().count();
    }
    let gap = |k: usize| at[first[k]].0 - at[first[k] - 1].1; // before token k
    let run = |k: usize| {
        let more = (k + 1..tokens.len()).take_while(|j| single(&tokens[k]) && single(&tokens[*j]) && gap(*j) < size * 0.6 && (gap(*j) - gap(k + 1)).abs() < size * 0.12).count();
        more + 1
    };
    let Some(wide) = (0..tokens.len()).find(|k| run(*k) >= 5).map(|k| gap(k + 1)) else { return text.to_string() };
    let mut out = String::new();
    let mut k = 0;
    while k < tokens.len() {
        // Short words only beside a long one set the same way: "a r t i c l e i n f o".
        let m = run(k);
        let m = if m >= 5 || m >= 3 && (gap(k + 1) - wide).abs() < size * 0.12 { m } else { 1 };
        if k > 0 {
            out.push(' ');
        }
        out.push_str(&tokens[k..k + m].concat());
        k += m;
    }
    out
}

/// The page's main-direction glyphs grouped into lines (top to bottom, each left to
/// right), keeping the glyphs so callers can locate characters.
pub fn glyph_lines(glyphs: &[Glyph]) -> Vec<Vec<&Glyph>> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    let Some(main) = by_direction(&refs).into_iter().next() else { return vec![] };
    let f = Frame::of(&main);
    bucket_lines(&main, &f)
}

/// Upright glyphs grouped into lines, top to bottom, each left to right.
pub(crate) fn lines_of<'g>(glyphs: &[&'g Glyph]) -> Vec<Vec<&'g Glyph>> {
    if glyphs.is_empty() {
        return vec![];
    }
    bucket_lines(glyphs, &Frame { dx: 1.0, dy: 0.0 })
}

/// The glyphs of each line over the whole width of the page, the lines of one writing direction
/// after another.
pub(crate) fn all_glyph_lines<'g>(glyphs: &[&'g Glyph]) -> Vec<Vec<&'g Glyph>> {
    by_direction(glyphs).into_iter().flat_map(|group| bucket_lines(&group, &Frame::of(&group))).collect()
}

/// Groups glyphs into lines (same baseline band), each sorted left to right,
/// inserting spaces at visible gaps.
pub fn group_lines(glyphs: &[&Glyph]) -> Vec<TextLine> {
    by_direction(glyphs)
        .into_iter()
        .flat_map(|group| {
            let f = Frame::of(&group);
            bucket_lines(&group, &f).iter().map(|l| make_line(l, &f)).collect::<Vec<_>>()
        })
        .filter(|l| !l.text.is_empty())
        .collect()
}

/// Splits glyphs by writing direction (rotated watermarks, vertical labels…),
/// the most common direction first.
fn by_direction<'g>(glyphs: &[&'g Glyph]) -> Vec<Vec<&'g Glyph>> {
    let mut groups: Vec<((i32, i32), Vec<&Glyph>)> = Vec::new();
    for g in glyphs {
        let key = ((g.dir.0 * 50.0).round() as i32, (g.dir.1 * 50.0).round() as i32);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(g),
            None => groups.push((key, vec![g])),
        }
    }
    groups.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    groups.into_iter().map(|(_, v)| v).collect()
}

/// A page's text as paragraphs for reading on a narrow screen (Acrobat's Reflow view):
/// lines in reading order joined into paragraphs, words hyphenated at line ends put back
/// together. The flag marks headings (text clearly larger than the body).
pub fn reflow_paragraphs(doc: &Document, page: u32) -> Vec<(String, bool)> {
    let Ok(glyphs) = page_glyphs(doc, page) else { return vec![] };
    let lines = reading_lines(&glyphs);
    if lines.is_empty() {
        return vec![];
    }
    let mut sizes: Vec<f64> = lines.iter().map(|l| l.size).collect();
    sizes.sort_by(f64::total_cmp);
    let body = sizes[sizes.len() / 2].max(1.0);
    let mut widths: Vec<f64> = lines.iter().map(|l| l.bbox[2] - l.bbox[0]).collect();
    widths.sort_by(f64::total_cmp);
    let full = widths[widths.len() * 3 / 4].max(1.0);
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut prev: Option<&TextLine> = None;
    for l in &lines {
        let heading = l.size > body * 1.15;
        let new_para = match prev {
            None => true,
            Some(p) => {
                let gap = p.bbox[1] - l.bbox[3];
                let ended = p.text.trim_end().ends_with(['.', ':', '?', '!']) && (p.bbox[2] - p.bbox[0]) < full * 0.8;
                (p.size > body * 1.15) != heading || (p.size - l.size).abs() > body * 0.15 || gap > p.size.max(l.size) * 0.9 || gap < -p.size * 2.0 || ended
            }
        };
        let text = l.text.trim();
        match out.last_mut() {
            Some((para, _)) if !new_para => {
                join_line(para, text);
            }
            _ => out.push((text.to_string(), heading)),
        }
        prev = Some(l);
    }
    out.retain(|(t, _)| !t.is_empty());
    out
}

/// Whether the hyphen after `a` at the end of a line belongs to the word ("high-" "pressure",
/// "olivine-" "bearing", "partially-" "molten") and does not only divide it ("ringwood-" "ite").
/// Made from how 298 papers print the same words within their lines: 85 of 100 such hyphens are
/// known, and 1 of 1000 others is taken for one.
fn own_hyphen(a: &str, b: &str) -> bool {
    const FIRST: &str = "high higher low lower upper well self half full whole single double two three four five six seven eight \
        zero one first second third near late early mid long short large small fine coarse medium bulk core host \
        hot cold open closed solid liquid fluid melt vapor vapour water dust neutron proton laser light heat \
        shock impact pressure temperature stress strain shear tensile crush energy time field point curve grain \
        phase particle rock trace charge volume surface depth wave wavelength crust mantle plume plate ridge rift \
        subduction continent ocean metal iron nickel aluminum aluminium calcium magnesium sodium potassium \
        silicon oxygen hydrogen nitrogen sulfur silica alkali volatile vacancy diffusion reaction growth \
        nucleation cooling least less more left right cross calc trade quasi steady ultrahigh cation anion oxide \
        silicate sulfide carbonate phosphate quartz zircon basalt granite chondrite matrix micrometer micron \
        needle partial";
    const SECOND: &str = "rich poor bearing free like type types dependent independent induced derived driven related controlled \
        dominated depleted enriched saturated undersaturated supersaturated normalized corrected coated \
        crystallized grained size sized shaped based assisted quenched melted hosted dimensional dispersive \
        resolved resolution pressure temperature velocity density energy order state phase scale stage group \
        grade level member members metamorphosed shocked structure structured textured composition content \
        contents ratio ratios element elements earth wave depth axis balance spin suite peak surface shock impact \
        mantle crust core melt metal olivine pyroxene clinopyroxene orthopyroxene garnet spinel perovskite \
        plagioclase feldspar quartz ilmenite akimotoite bridgmanite ringwoodite wadsleyite stishovite sulfide \
        silicate oxide phosphate alkaline isotopic coupled resistant centered faced lived sensitive ordered \
        disordered";
    // Syllables, and ends of words that begin with one of the first: "high-" "lights", "metal-" "lurgy".
    const SYLLABLES: &str = "multi in de re sub inter intra meta para un under bi di tri en hyper out up down back ultra poly over \
        super pre mis dis synthe hypothe empha cor uncor intercor autocor equi per infra ferri hydr";
    const ENDS: &str = "able ages ally comings ened ening ered ering erly ermost form forms hood house iest ings ington ites itic \
        itics land lands length lengths less lets light lighted lighting lights mark marks ment ments most ness \
        night ning number numbers oids over quake quakes rally sale self some spot spots stone stones table \
        tables teen ward wards ways weight wise word words work";
    const ENDINGS: &str = "iz isch iqu if ation atin ated ates atit lic log lurg loid ul ical umin itud evit egativ eutral ceous \
        tric ograph oclast odul";
    let has = |list: &str, w: &str| list.split_ascii_whitespace().any(|x| x == w);
    let low = a.to_lowercase();
    if low == "in" && b == "situ" {
        return true;
    }
    if b.chars().count() < 4 || has(SYLLABLES, &low) || has(ENDS, b) || ENDINGS.split(' ').any(|e| b.starts_with(e)) {
        return false;
    }
    // ("Fe-" "rich", not "Hein-" "rich"; "alumino-" "silicate" is one word.)
    let second = has(SECOND, b) && !low.ends_with('o') && !(b == "rich" && low.len() > 2 && a.starts_with(char::is_uppercase));
    let adverb = low.len() > 5 && low.ends_with("ly") && !["analy", "cly", "poly"].iter().any(|e| low.ends_with(e)) && !b.starts_with("uk");
    has(FIRST, &low) || low.len() > 3 && !low.ends_with('o') && crate::spell::term(&low) || second || adverb
}

/// "NaAl-" "SiO4", "Mg3Al2-" "Si3O12": a formula divided between two of its elements (an oxide
/// ends with its oxygen: "Na2O-" "K2O").
fn formula_parted(before: &str, line: &str) -> bool {
    static RE: std::sync::OnceLock<[regex::Regex; 2]> = std::sync::OnceLock::new();
    let [a, b] = RE.get_or_init(|| [r"(?:^|[\s–-])[\p{Lu}(\[][^\s–-]*(?:[a-z\d)\]][^\s–-]*)?(?:[A-NP-Z]|[A-Z][a-z])[\d.]*$", r"^(?:[A-Z][a-z]?[\d.]*)+O\d"].map(|r| regex::Regex::new(r).unwrap()));
    let word = before.rsplit(|c: char| c.is_whitespace() || c == '–' || c == '-').next().unwrap_or_default();
    a.is_match(before) && b.is_match(line) && word.chars().filter(|c| c.is_uppercase()).count() > 1 && word.contains(|c: char| c.is_lowercase() || c.is_ascii_digit())
}

/// Adds a line to the text before it. A word broken at the line's end is joined again
/// ("ringwood-" "ite"); a hyphen of its own stays ("NWA-" "7034", "major-" "and minor-element").
pub fn join_line(text: &mut String, line: &str) {
    let hyphen = text.ends_with('-') && text.chars().rev().nth(1).is_some_and(char::is_alphanumeric);
    let mut start = line.chars();
    let (one, two) = (start.next(), start.next());
    // "J.-" "Y.", "β-" "(Mg,Fe)2SiO4", "Fe3+-" "rich"
    let tied = text.ends_with(".-") && one.is_some_and(char::is_uppercase) && two == Some('.') || hyphen && one == Some('(') && two.is_some_and(char::is_uppercase) || text.ends_with("+-") && one.is_some_and(char::is_lowercase);
    let first = line.split(|c: char| !c.is_alphabetic()).next().unwrap_or_default();
    if hyphen && line.starts_with(char::is_alphanumeric) && !["and", "or", "to"].contains(&first) {
        let before = text.trim_end_matches('-');
        let last = before.rsplit(|c: char| !c.is_alphabetic()).next().unwrap_or_default();
        if line.starts_with(char::is_lowercase) && before.ends_with(char::is_lowercase) && !own_hyphen(last, first) {
            text.pop();
        } else if last == "Mc" || formula_parted(before, line) {
            text.pop();
        }
    } else if !tied && !text.is_empty() && !text.ends_with(' ') {
        text.push(' ');
    }
    text.push_str(line);
}

/// Lines in reading order: on multi-column pages, each column top to bottom,
/// with lines that span the gutter (titles, full-width headings) kept in place.
pub fn reading_lines(glyphs: &[Glyph]) -> Vec<TextLine> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    by_direction(&refs).into_iter().flat_map(|group| reading_lines_one(&group)).collect()
}

/// [`reading_lines`], but a caption (`starts` tells its beginning, `is_caption` a whole line) is
/// parted from an axis label before it on its line and from the column beside it. So is every
/// other line that runs over the edge of that column.
pub(crate) fn lines_parted(glyphs: &[Glyph], starts: impl Fn(&str) -> bool, is_caption: impl Fn(&str) -> bool) -> Vec<TextLine> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    let mut out: Vec<TextLine> = Vec::new();
    for group in by_direction(&refs) {
        let f = Frame::of(&group);
        let lines = reading_groups(&group, &f);
        let starts_at = |l: &[&Glyph], x: f64| (f.span(l[0]).0 - x).abs() < 3.0;
        let gap = |l: &[&Glyph], k: usize| f.span(l[k]).0 - f.span(l[k - 1]).1;
        // Where a line of words begins, or goes on after a gap (not the numbers of an axis).
        let begin: Vec<f64> = lines.iter().flat_map(|l| (0..l.len()).filter(|k| (*k == 0 || gap(l, *k) > l[*k].size * 0.9) && l[*k..].iter().filter(|g| g.text.starts_with(char::is_alphabetic)).count() >= 10).map(|k| f.span(l[k]).0).collect::<Vec<_>>()).collect();
        // A column starts there.
        let edge = |x: f64| begin.iter().filter(|b| (**b - x).abs() < 3.0).count() >= 4;
        let inside = |l: &[&Glyph]| {
            (1..l.len()).find(|k| {
                let (size, gap, x) = (l[*k].size, gap(l, *k), f.span(l[*k]).0);
                l[*k].text.starts_with(|c: char| c.is_alphabetic() && !c.is_lowercase()) && gap > -0.3 * size && (gap > size * 0.9 || edge(x)) && starts(&make_line(&l[*k..], &f).text)
            })
        };
        // The space between two columns is wider than those between the words of the line.
        let gutter = |l: &[&Glyph], k: usize| {
            let mut spaces: Vec<f64> = (1..l.len()).filter(|o| *o != k).map(|o| gap(l, o)).filter(|g| *g > l[k].size * 0.15).collect();
            spaces.sort_by(f64::total_cmp);
            gap(l, k) > l[k].size * 0.9 && spaces.get(spaces.len() / 2).is_none_or(|m| gap(l, k) > 2.2 * m)
        };
        let words = |l: &[&Glyph]| make_line(l, &f).text.split_whitespace().count();
        // The label itself is not parted from its text ("Figure   10.   Schematic").
        let whole = |l: &[&Glyph], k: usize| !is_caption(&make_line(l, &f).text) || words(&l[..k]) > 3 || words(&l[k..]) <= 3 && is_caption(&make_line(&l[..k], &f).text);
        let mut columns: Vec<f64> = Vec::new();
        for (n, l) in lines.iter().enumerate() {
            // Two captions of a few lines side by side: where the next line goes on after a gap.
            if let Some(k) = inside(l).filter(|k| gap(l, *k) > l[*k].size * 0.9 && !edge(f.span(l[*k]).0) && is_caption(&make_line(&l[..*k], &f).text)) {
                let x = f.span(l[k]).0;
                columns.extend(lines.iter().skip(n + 1).take(3).find_map(|o| (1..o.len()).filter(|k| gap(o, *k) > o[*k].size * 0.9).map(|k| f.span(o[k]).0).find(|c| (c - x).abs() < 20.0)));
            }
            let found = inside(l).or_else(|| (1..l.len()).find(|k| edge(f.span(l[*k]).0) && gutter(l, *k) && whole(l, *k)).filter(|_| is_caption(&make_line(l, &f).text)));
            columns.extend(found.map(|k| f.span(l[k]).0).filter(|x| edge(*x)));
        }
        // Over a column's edge: with a wide gap, or beside lines that start there.
        let over = |l: &[&Glyph]| {
            (1..l.len()).find(|k| {
                let (size, gap, (x, y)) = (l[*k].size, gap(l, *k), (f.span(l[*k]).0, f.key(l[*k]).1));
                columns.iter().any(|c| (c - x).abs() < 3.0) && gap > -0.3 * size && (gap > size * 0.6 || lines.iter().any(|o| starts_at(o, x) && (f.key(o[0]).1 - y).abs() < size * 1.6))
            })
        };
        let mut beside = Vec::new();
        // Lines of a caption end where a gap follows that no text has: axis numbers come after it.
        let mut left: Option<(f64, f64)> = None;
        for l in &lines {
            // (After the letter of a panel at its left.)
            let from = left.and_then(|(x, _)| (1..l.len()).find(|k| gap(l, *k) > l[*k].size && (f.span(l[*k]).0 - x).abs() < 3.0)).unwrap_or(0);
            if from > 0 {
                beside.push(make_line(&l[..from], &f));
            }
            let l = &l[from..];
            let caption = inside(l);
            if caption.is_none() && left.is_some_and(|(_, x1)| f.span(l[0]).0 > x1) && words(l) <= 3 {
                // An axis number between two lines of the caption.
                beside.push(make_line(l, &f));
                continue;
            }
            left = if is_caption(&make_line(l, &f).text) { Some((f.span(l[0]).0, 0.0)) } else { left.filter(|(x, _)| starts_at(l, *x)) };
            let cut = over(l).filter(|k| whole(l, *k)).or_else(|| left.and_then(|_| (1..l.len()).find(|k| gap(l, *k) > l[*k].size * 2.0 && words(&l[*k..]) <= 3 && whole(l, *k))));
            // Labels of a figure, and the text beside it.
            let cut = cut.or_else(|| (1..l.len()).find(|k| edge(f.span(l[*k]).0) && gutter(l, *k) && whole(l, *k)));
            let cut = cut.or_else(|| (1..l.len()).find(|k| gap(l, *k) > l[*k].size * 2.5 && words(&l[..*k]) <= 3 && words(&l[*k..]) > 3 && whole(l, *k)));
            // Numbers along an axis after a line of the column beside it.
            let cut = cut.or_else(|| (1..l.len()).find(|k| gap(l, *k) > l[*k].size * 1.5 && words(&l[..*k]) > 3 && make_line(&l[*k..], &f).text.split_whitespace().all(|w| w.parse::<f64>().is_ok())));
            if let Some((_, x1)) = &mut left {
                *x1 = x1.max(f.span(l[cut.unwrap_or(l.len()) - 1]).1);
            }
            match caption.or(cut) {
                Some(k) => {
                    out.push(make_line(&l[..k], &f));
                    let right = make_line(&l[k..], &f);
                    if caption.is_some() { out.push(right) } else { beside.push(right) }
                }
                None => {
                    if left.is_none() {
                        out.append(&mut beside);
                    }
                    out.push(make_line(l, &f));
                }
            }
        }
        out.append(&mut beside);
    }
    // A caption's lines one after another, as they stand on the page.
    let mut i = 0;
    while i < out.len() {
        // (No wider than its first line, unless that is the label alone.)
        let (mut first, mut right) = (i, if out[i].text.split_whitespace().count() > 3 { out[i].bbox[2] } else { f64::MAX });
        while is_caption(&out[first].text) {
            let l = &out[i];
            let indent = if i == first { 15.0 } else { 4.0 };
            let under = |o: &TextLine| (o.bbox[0] - l.bbox[0]).abs() < indent && o.bbox[2] < right + 2.0 * l.size && (o.size - l.size).abs() < 0.6 && (-l.size * 0.5..l.size * 0.9).contains(&(l.bbox[1] - o.bbox[3])) && o.bbox[1] < l.bbox[1] - l.size * 0.5;
            let Some(next) = (0..out.len()).find(|n| !(first..=i).contains(n) && under(&out[*n]) && !is_caption(&out[*n].text)) else { break };
            let l = out.remove(next);
            right = if right == f64::MAX { l.bbox[2] } else { right.max(l.bbox[2]) };
            if next < first {
                first -= 1;
            } else {
                i += 1;
            }
            out.insert(i, l);
        }
        i += 1;
    }
    out.retain(|l| !l.text.is_empty());
    out
}

/// [`reading_lines`], with what is raised and lowered in each.
pub(crate) fn reading_lines_marked(glyphs: &[Glyph]) -> Vec<(TextLine, Scripts)> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    let marked = |group: Vec<&Glyph>| {
        let f = Frame::of(&group);
        reading_groups(&group, &f).iter().map(|l| line_with(l, &f, &scripts(l, &f))).filter(|l| !l.0.text.is_empty()).collect::<Vec<_>>()
    };
    by_direction(&refs).into_iter().flat_map(marked).collect()
}

fn reading_lines_one(refs: &[&Glyph]) -> Vec<TextLine> {
    if refs.is_empty() {
        return vec![];
    }
    let f = Frame::of(refs);
    reading_groups(refs, &f).iter().map(|l| make_line(l, &f)).filter(|l| !l.text.is_empty()).collect()
}

/// Glyph lines in reading order (columns one after another), each left to right.
pub fn reading_glyph_lines(glyphs: &[Glyph]) -> Vec<Vec<&Glyph>> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    by_direction(&refs)
        .into_iter()
        .flat_map(|group| {
            let f = Frame::of(&group);
            reading_groups(&group, &f)
        })
        .collect()
}

/// Glyphs grouped into lines in reading order (see [`reading_lines`]).
fn reading_groups<'g>(refs: &[&'g Glyph], f: &Frame) -> Vec<Vec<&'g Glyph>> {
    in_columns(bucket_lines(refs, f), f, false)
}

/// `lines` column after column. `part` is two of the three columns of a page, or lines over its gutter.
fn in_columns<'g>(lines: Vec<Vec<&'g Glyph>>, f: &Frame, part: bool) -> Vec<Vec<&'g Glyph>> {
    let span_of = |lines: &[Vec<&Glyph>]| lines.iter().flatten().map(|g| f.span(g)).fold((f64::MAX, f64::MIN), |a, s| (a.0.min(s.0), a.1.max(s.1)));
    let (lo, hi) = span_of(&lines);
    let width = hi - lo;

    // Gutter: the position in the middle of the page crossed by the fewest lines.
    let crosses = |x: f64, l: &[&Glyph]| l.iter().any(|g| {
        let s = f.span(g);
        s.0 < x && x < s.1
    }) || l.windows(2).any(|w| {
        let (a, b) = (f.span(w[0]), f.span(w[1]));
        a.1 <= x && x <= b.0 && b.0 - a.1 < w[1].size * 0.8 // a normal word gap still joins the line
    });
    // Running text on both sides of `x`, not the cells of a table.
    let prose = |x: f64| {
        let long = |right: bool| lines.iter().filter(|l| !crosses(x, l)).filter(|l| {
            let half: Vec<&&Glyph> = l.iter().filter(|g| (f.span(g).0 >= x) == right).collect();
            let whole = half.windows(2).all(|w| f.span(w[1]).0 - f.span(w[0]).1 < w[1].size * 1.2);
            whole && half.first().zip(half.last()).is_some_and(|(a, b)| f.span(b).1 - f.span(a).0 > width * 0.35)
        }).count();
        long(false) >= 6 && long(true) >= 6
    };
    // The fewest crossings, and the most column-width splits.
    let mut best: Option<(usize, f64)> = None;
    let mut best_split: Option<(usize, f64)> = None;
    // One point per step on any real page; a damaged file can put a glyph at 1e15, and a
    // scan of that width in points would never end.
    if width > 0.0 && width.is_finite() {
        let step = (width / 4000.0).max(1.0);
        let mut xs = Vec::new();
        let mut x = lo + width * 0.3;
        while x <= lo + width * 0.7 {
            xs.push(x);
            x += step;
        }
        // Per position: the lines that cross it (as `crosses` says), and the lines split there
        // into two halves of column-width text (not table cells, not a narrow sidebar beside an
        // abstract).
        let (mut crossed, mut splits) = (vec![0usize; xs.len()], vec![0usize; xs.len()]);
        for l in &lines {
            let spans: Vec<(f64, f64)> = l.iter().map(|g| f.span(g)).collect();
            let mut hit = vec![false; xs.len()];
            let mut mark = |from: usize, to: usize| hit[from.min(to)..to].fill(true);
            for s in &spans {
                mark(xs.partition_point(|x| *x <= s.0), xs.partition_point(|x| *x < s.1));
            }
            for (k, w) in spans.windows(2).enumerate() {
                if w[1].0 - w[0].1 < l[k + 1].size * 0.8 {
                    mark(xs.partition_point(|x| *x < w[0].1), xs.partition_point(|x| *x <= w[1].0));
                }
            }
            for (i, x) in xs.iter().enumerate() {
                if hit[i] {
                    crossed[i] += 1;
                    continue;
                }
                const NONE: (f64, f64) = (f64::MAX, f64::MIN);
                let (a, b) = spans.iter().fold((NONE, NONE), |(a, b), s| {
                    let with = |o: (f64, f64)| (o.0.min(s.0), o.1.max(s.1));
                    if s.1 <= *x { (with(a), b) } else { (a, with(b)) }
                });
                if a.1 - a.0 > width * 0.3 && b.1 - b.0 > width * 0.3 {
                    splits[i] += 1;
                }
            }
        }
        for (i, x) in xs.iter().enumerate() {
            if best.is_none_or(|(n, _)| crossed[i] < n) {
                best = Some((crossed[i], *x));
            }
            if best_split.is_none_or(|(n, _)| splits[i] > n) {
                best_split = Some((splits[i], *x));
            }
        }
    }
    let sides = |x: f64| {
        let left = lines.iter().filter(|l| !crosses(x, l) && l.iter().any(|g| f.span(g).1 < x)).count();
        let right = lines.iter().filter(|l| !crosses(x, l) && l.iter().any(|g| f.span(g).0 > x)).count();
        left >= 5 && right >= 5
    };
    // Two real columns: most lines avoid the gutter and both sides are populated. On a first
    // page the full-width title and abstract cross it too; there, many lines split at the
    // gutter into two column-width halves still mark the columns.
    let gutter = best
        .filter(|(n, x)| n * 4 < lines.len() && sides(*x))
        .map(|(_, x)| x)
        .or_else(|| best_split.filter(|(s, x)| *s >= 6 && sides(*x)).map(|(_, x)| x))
        .filter(|x| !part || prose(*x));
    let Some(gx) = gutter else {
        if part {
            return lines;
        }
        return short_columns(&lines, f, width, 0, &|_| true).or_else(|| side_column(&lines, f, lo, width)).unwrap_or(lines);
    };
    // (A gap inside a table over the page: the text under it has a gutter of its own. Unless more
    // lines of a caption beside a figure stand at this one.)
    let words = |half: &[&Glyph]| half.len() > 12 && one_run(half, f) && half.iter().filter(|g| g.text.chars().all(char::is_alphabetic)).count() * 10 > half.len() * 7;
    let captions = || lines.iter().filter(|l| !crosses(gx, l)).filter(|l| {
        let (a, b): (Vec<&Glyph>, Vec<&Glyph>) = l.iter().partition(|g| f.span(g).1 <= gx);
        !a.is_empty() && !b.is_empty() && (words(&a) || words(&b))
    }).count();
    if let Some(out) = Some(()).filter(|_| !part && !prose(gx)).and_then(|_| short_columns(&lines, f, width, captions(), &|l| crosses(gx, l))) {
        return out;
    }
    let lines = close_columns_apart(lines, f, gx, &crosses);

    let mut out = Vec::new();
    // Above the first two-column line (title, abstract), a sidebar beside the abstract.
    let mut lines = lines;
    let first = lines.iter().position(|l| !crosses(gx, l) && l.iter().any(|g| f.span(g).1 <= gx) && l.iter().any(|g| f.span(g).0 >= gx)).unwrap_or(0);
    let body = lines.split_off(first);
    match sidebar_apart(&lines, f, lo, width, false) {
        Some(mut head) => out.append(&mut head),
        None => lines.extend(body.iter().cloned()),
    }
    let lines = if out.is_empty() { lines } else { body };
    let (mut left, mut right): (Vec<Vec<&Glyph>>, Vec<Vec<&Glyph>>) = (vec![], vec![]);
    // Of a page of three columns, one side is two of them; of a page with text in two columns over
    // references in four, both are.
    let (a, b) = lines.iter().filter(|l| !crosses(gx, l)).flatten().map(|g| f.span(g)).fold((f64::MIN, f64::MAX), |(a, b), s| if s.1 <= gx { (a.max(s.1), b) } else { (a, b.min(s.0)) });
    let half = |right: bool| lines.iter().filter(|l| !crosses(gx, l)).map(|l| l.iter().copied().filter(|g| (f.span(g).0 >= gx) == right).collect::<Vec<_>>()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    let four = !part && (a - lo).max(hi - b) < 1.2 * (a - lo).min(hi - b) && halved(&half(false), f, a - lo) && halved(&half(true), f, hi - b);
    let (wide_left, wide_right) = (four || !part && a - lo > 1.6 * (hi - b), four || !part && hi - b > 1.6 * (a - lo));
    let flush = |out: &mut Vec<Vec<&'g Glyph>>, side: &mut Vec<Vec<&'g Glyph>>, wide: bool| {
        let side = std::mem::take(side);
        out.extend(if wide { in_columns(side, f, true) } else { side });
    };
    // (Lines over the gutter can be in columns of their own: text in two above references in three.)
    // Those between them that stand on one side only go with them: a line beside a heading's space.
    // ponytail: not the last lines of a right column that ends lower than the left one.
    let mut over: Vec<bool> = lines.iter().map(|l| crosses(gx, l)).collect();
    let mut i = 0;
    while i < lines.len() {
        let n = over[i..].iter().take_while(|o| !**o).count();
        let on = |right: bool| lines[i..i + n].iter().flatten().any(|g| (f.span(g).0 >= gx) == right);
        if i > 0 && i + n < lines.len() && !(on(true) && on(false)) {
            over[i..i + n].fill(true);
        }
        i += n + 1;
    }
    let mut across = vec![];
    // The running head and foot: no column goes on in them.
    let (head, foot) = if part { (f64::MAX, f64::MIN) } else { head_and_foot(&lines, f, gx, &|l| crosses(gx, l)) };
    let place = |y: f64| (y < head) as u8 + (y < foot) as u8;
    let mut was = 0;
    for (l, over) in lines.into_iter().zip(over) {
        let now = place(f.key(l[0]).1);
        if now > was {
            was = now;
            flush(&mut out, &mut left, wide_left);
            flush(&mut out, &mut right, wide_right);
        }
        if over {
            flush(&mut out, &mut left, wide_left);
            flush(&mut out, &mut right, wide_right);
            across.push(l);
        } else {
            flush(&mut out, &mut across, true);
            let (a, b): (Vec<&Glyph>, Vec<&Glyph>) = l.iter().partition(|g| f.span(g).1 <= gx);
            if !a.is_empty() {
                left.push(a);
            }
            if !b.is_empty() {
                right.push(b);
            }
        }
    }
    flush(&mut out, &mut left, wide_left);
    flush(&mut out, &mut right, wide_right);
    flush(&mut out, &mut across, true);
    out
}

/// The heights under the running head and over the running foot of a page in two columns: at most
/// three lines each, white space between them and the text, and none of them a line of the right
/// column (they end at the margin, or stand in the middle).
fn head_and_foot(lines: &[Vec<&Glyph>], f: &Frame, gx: f64, crosses: &dyn Fn(&[&Glyph]) -> bool) -> (f64, f64) {
    let mut sizes: Vec<f64> = lines.iter().flatten().map(|g| g.size).collect();
    sizes.sort_by(f64::total_cmp);
    let size = sizes[sizes.len() / 2];
    let right = |l: &[&Glyph]| l.iter().map(|g| f.span(g).0).find(|x| *x >= gx);
    let starts: Vec<f64> = lines.iter().filter(|l| !crosses(l)).filter_map(|l| right(l)).collect();
    let Some(column) = starts.iter().copied().max_by_key(|x| starts.iter().filter(|o| (*o - x).abs() < 1.0).count()) else { return (f64::MAX, f64::MIN) };
    let apart = |l: &[&Glyph], foot: bool| {
        crosses(l) || match right(l) {
            Some(x) => (x - column).abs() > 3.0,
            // (The left column can end lower than the right one; a footnote or a page number is not text.)
            None => !foot || l.iter().all(|g| g.size < size * 0.95) || l.iter().all(|g| g.text.chars().all(|c| c.is_ascii_digit())),
        }
    };
    let heights = |ls: &[Vec<&Glyph>]| ls.iter().flatten().flat_map(|g| [f.across(g.bbox[0], g.bbox[1]), f.across(g.bbox[2], g.bbox[3])]).fold((f64::MAX, f64::MIN), |a, y| (a.0.min(y), a.1.max(y)));
    let n = lines.len();
    // Between the lines over `k` and those under it.
    let white = |k: usize| {
        let (over, under) = (heights(&lines[..k]).0, heights(&lines[k..]).1);
        (over - under > size * 1.2).then_some((over + under) / 2.0)
    };
    let few = 1..=3.min(n / 2);
    let head = few.clone().rev().filter(|k| lines[..*k].iter().all(|l| apart(l, false))).find_map(white);
    let foot = few.rev().filter(|k| lines[n - k..].iter().all(|l| apart(l, true))).find_map(|k| white(n - k));
    (head.unwrap_or(f64::MAX), foot.unwrap_or(f64::MIN))
}

/// Whether at least twelve `lines` of a column `width` wide part into two pieces of running text, most
/// of the second ones starting at the same place: the wide spaces of justified text do not line up.
fn halved(lines: &[Vec<&Glyph>], f: &Frame, width: f64) -> bool {
    let long = |l: &[&Glyph]| f.span(l[l.len() - 1]).1 - f.span(l[0]).0 > width * 0.3 && one_run(l, f);
    let starts: Vec<f64> = lines.iter().filter_map(|l| (1..l.len()).find(|k| f.span(l[*k]).0 - f.span(l[k - 1]).1 > l[*k].size * 1.2 && long(&l[..*k]) && long(&l[*k..])).map(|k| f.span(l[k]).0)).collect();
    let most = starts.iter().map(|x| starts.iter().filter(|o| (*o - x).abs() < 1.0).count()).max().unwrap_or(0);
    starts.len() >= 12 && most * 5 >= starts.len() * 2
}

/// No space inside `l` is wider than those between words.
fn one_run(l: &[&Glyph], f: &Frame) -> bool {
    l.windows(2).all(|w| f.span(w[1]).0 - f.span(w[0]).1 < w[1].size * 1.2)
}

/// A few lines of text in two columns under a figure or table that fills the page: at least three
/// lines part into two pieces of running text, the second always starting at the same place. Only
/// those lines and the ones that go on with them are read column by column. Most of them must be
/// `wrong` as the page is read otherwise, and more than the `other` lines of text that are right so.
fn short_columns<'g>(lines: &[Vec<&'g Glyph>], f: &Frame, width: f64, other: usize, wrong: &dyn Fn(&[&Glyph]) -> bool) -> Option<Vec<Vec<&'g Glyph>>> {
    let prose = |l: &[&Glyph]| {
        let letters = l.iter().flat_map(|g| g.text.chars()).filter(|c| c.is_alphabetic()).count();
        f.span(l[l.len() - 1]).1 - f.span(l[0]).0 > width * 0.3 && letters * 10 > l.len() * 7 && one_run(l, f)
    };
    let gap = |l: &[&Glyph], k: usize| f.span(l[k]).0 - f.span(l[k - 1]).1;
    // (Left edge, start of the right half) of each line that parts so.
    let halves: Vec<Option<(f64, f64)>> = lines.iter().map(|l| (1..l.len()).find(|k| gap(l, *k) >= l[*k].size * 0.8 && prose(&l[..*k]) && prose(&l[*k..])).map(|k| (f.span(l[0]).0, f.span(l[k]).0))).collect();
    let near = |x: f64| halves.iter().flatten().filter(|h| (h.1 - x).abs() < 2.5).count();
    let x = halves.iter().flatten().map(|h| h.1).max_by_key(|x| near(*x)).filter(|x| near(*x) >= 3.max(other + 1))?;
    if lines.iter().zip(&halves).filter(|(l, h)| h.is_some_and(|h| (h.1 - x).abs() < 2.5) && wrong(l)).count() * 2 <= near(x) {
        return None;
    }
    let edge = halves.iter().flatten().filter(|h| (h.1 - x).abs() < 2.5).map(|h| h.0).fold(f64::MAX, f64::min);
    let gx = x - 2.5;
    let part = |l: &[&'g Glyph]| -> (Vec<&'g Glyph>, Vec<&'g Glyph>) { l.iter().partition(|g| f.span(g).0 < gx) };
    let fits = |l: &[&'g Glyph]| {
        let (a, b) = part(l);
        let starts = |half: &[&Glyph], x: f64| half.first().is_none_or(|g| (f.span(g).0 - x).abs() < g.size * 2.0 + 2.5 && one_run(half, f));
        starts(&a, edge) && starts(&b, x) && a.last().is_none_or(|g| f.span(g).1 <= x - g.size * 0.5)
    };
    let mut inside: Vec<bool> = lines.iter().zip(&halves).map(|(l, h)| h.is_some_and(|h| (h.1 - x).abs() < 2.5) && fits(l)).collect();
    let next = |i: usize, k: usize| (f.key(lines[i][0]).1 - f.key(lines[k][0]).1).abs() < lines[i][0].size * 1.8;
    for i in 1..lines.len() {
        inside[i] |= inside[i - 1] && next(i, i - 1) && fits(&lines[i]);
    }
    for i in (1..lines.len()).rev() {
        inside[i - 1] |= inside[i] && next(i, i - 1) && fits(&lines[i - 1]);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let to = i + inside[i..].iter().take_while(|x| **x).count();
        let (left, right): (Vec<_>, Vec<_>) = lines[i..to].iter().map(|l| part(l)).unzip();
        out.extend(left.into_iter().chain(right).filter(|l| !l.is_empty()));
        if to < lines.len() {
            out.push(lines[to].clone());
        }
        i = to + 1;
    }
    Some(out)
}

/// [`sidebar_apart`] for a page of one column with a narrow one beside it ("Key points", "Citation").
/// A list of symbols and their meanings looks alike, but there every entry stands on the line of its
/// meaning: a side column has a size of its own, or lines between those of the text, or is running
/// text itself (the acknowledgments beside the references in the journals of the AGU).
fn side_column<'g>(lines: &[Vec<&'g Glyph>], f: &Frame, lo: f64, width: f64) -> Option<Vec<Vec<&'g Glyph>>> {
    let out = sidebar_apart(lines, f, lo, width, true)?;
    let wide = |l: &[&Glyph]| f.span(l[l.len() - 1]).1 - f.span(l[0]).0 > width * 0.5 && one_run(l, f);
    let text: Vec<f64> = out.iter().filter(|l| wide(l)).map(|l| f.span(l[0]).0).collect();
    let edge = text.iter().copied().max_by_key(|x| text.iter().filter(|o| (*o - x).abs() < 2.0).count())?;
    // The side's lines, joined to one of the text before; and those between two of them.
    let mut sizes = (0, 0);
    let mut between = 0;
    for (i, l) in lines.iter().enumerate() {
        let k = l.iter().position(|g| (f.span(g).0 - edge).abs() < 2.0);
        match k {
            Some(k) if k > 0 && wide(&l[k..]) => {
                sizes.0 += 1;
                sizes.1 += usize::from((l[0].size - l[k].size).abs() > 0.4);
            }
            None if f.span(l[l.len() - 1]).1 < edge && i > 0 => between += usize::from([i - 1, i + 1].iter().all(|n| lines.get(*n).is_some_and(|o| f.span(o[o.len() - 1]).1 > edge + width * 0.4))),
            _ => {}
        }
    }
    // (Two words or more in small letters, unlike the reactions or symbols of a table.)
    let side: Vec<usize> = out
        .iter()
        .filter(|l| f.span(l[l.len() - 1]).1 < edge)
        .map(|l| crate::citations::line_string(l).0.split(' ').filter(|w| w.len() >= 3 && w.trim_end_matches([',', '.']).chars().all(char::is_lowercase)).count())
        .collect();
    let running = side.iter().filter(|words| **words >= 2).count();
    let prose = running >= 6 && running * 3 >= side.len();
    (text.len() >= 8 && sizes.0 >= 3 && (between >= 2 || sizes.1 * 3 > sizes.0 * 2 || prose)).then_some(out)
}

/// The columns of a scan may stand so close that the gap between them looks like a word's: such a
/// line is parted at the gutter `gx` when its right half starts where that column does, and no other
/// gap is as wide or the line above or below is parted there too.
fn close_columns_apart<'g>(lines: Vec<Vec<&'g Glyph>>, f: &Frame, gx: f64, crosses: &dyn Fn(f64, &[&Glyph]) -> bool) -> Vec<Vec<&'g Glyph>> {
    let at = |l: &[&Glyph]| l.windows(2).position(|w| f.span(w[0]).1 <= gx + 0.5 && f.span(w[1]).0 >= gx - 0.5);
    let both: Vec<(f64, f64)> = lines.iter().filter(|l| !crosses(gx, l)).filter_map(|l| at(l).map(|i| (f.span(l[i]).1, f.span(l[i + 1]).0))).collect();
    // Where most right halves start, and how close to it the longest left ones end.
    let near = |x: f64| both.iter().filter(|b| (b.1 - x).abs() <= 2.0).count();
    let Some(edge) = both.iter().map(|b| b.1).max_by_key(|x| near(*x)).filter(|x| near(*x) >= 5) else { return lines };
    let mut ends: Vec<f64> = both.iter().map(|b| b.0).collect();
    ends.sort_by(f64::total_cmp);
    if edge - ends[ends.len() * 4 / 5] > 11.0 {
        return lines;
    }
    let starts = |l: &[&Glyph]| at(l).filter(|i| (f.span(l[i + 1]).0 - edge).abs() < 2.5);
    let parted = |k: usize| lines.get(k).is_some_and(|l| !crosses(gx, l) && l.iter().map(|g| f.span(g).0).find(|x| *x >= gx - 0.5).is_some_and(|x| (x - edge).abs() < 2.5));
    let cut = |k: usize, l: &[&Glyph]| {
        let gap = |w: &[&Glyph]| f.span(w[1]).0 - f.span(w[0]).1;
        // (Running text, not the units over a wide table.)
        let letters = l.iter().flat_map(|g| g.text.chars()).filter(|c| c.is_alphabetic()).count() * 9 > l.len() * 5;
        starts(l).filter(|i| {
            let wide = gap(&l[*i..i + 2]);
            letters && crosses(gx, l) && wide > l[i + 1].size * 0.35 && (parted(k + 1) || k > 0 && parted(k - 1) || l.windows(2).enumerate().all(|(n, w)| n == *i || gap(w) < wide))
        })
    };
    lines.iter().enumerate().flat_map(|(k, l)| match cut(k, l) {
        Some(i) => vec![l[..=i].to_vec(), l[i + 1..].to_vec()],
        None => vec![l.clone()],
    }).collect()
}

/// Full-width lines of a first page where a narrow sidebar ("Article info", keywords)
/// stands beside the abstract: the sidebar is read first, then the abstract, instead of
/// line by line across both. The two are apart by more than two ems on at least three
/// lines; the sidebar is narrow and the abstract one run of text (not table cells).
fn sidebar_apart<'g>(lines: &[Vec<&'g Glyph>], f: &Frame, lo: f64, width: f64, late: bool) -> Option<Vec<Vec<&'g Glyph>>> {
    let gap = |w: &[&Glyph]| f.span(w[1]).0 - f.span(w[0]).1 >= 2.0 * w[1].size;
    let crosses = |x: f64, l: &[&Glyph]| l.iter().any(|g| f.span(g).0 < x && x < f.span(g).1) || l.windows(2).any(|w| f.span(w[0]).1 < x && x < f.span(w[1]).0 && !gap(w));
    let both = |x: f64, l: &[&Glyph]| {
        let (p, q): (Vec<&Glyph>, Vec<&Glyph>) = l.iter().partition(|g| f.span(g).1 <= x);
        let narrow = |v: &[&Glyph]| f.span(v[v.len() - 1]).1 - f.span(v[0]).0 < 0.3 * width;
        !crosses(x, l) && !p.is_empty() && !q.is_empty() && (narrow(&p) && !q.windows(2).any(gap) || narrow(&q) && !p.windows(2).any(gap))
    };
    // Of equal places the one that the fewest lines cross: "Available online 12 November 2016" is
    // longer than the lines above it, and may stand beside no line of the abstract.
    let mut best: Option<(usize, usize, f64)> = None;
    let step = (width / 4000.0).max(1.0);
    let mut x = lo + 0.1 * width;
    while x < lo + 0.9 * width {
        let n = lines.iter().filter(|l| both(x, l)).count();
        if n >= 3 && best.is_none_or(|(bn, _, _)| n >= bn) {
            let over = lines.iter().filter(|l| crosses(x, l)).count();
            if best.is_none_or(|(bn, bo, _)| n > bn || over < bo) {
                best = Some((n, over, x));
            }
        }
        x += step;
    }
    let (_, _, sx) = best?;
    let mut out = Vec::new();
    let (mut a, mut b): (Vec<Vec<&Glyph>>, Vec<Vec<&Glyph>>) = (vec![], vec![]);
    for l in lines {
        if crosses(sx, l) {
            out.append(&mut a);
            out.append(&mut b);
            out.push(l.clone());
        } else {
            let (p, q): (Vec<&Glyph>, Vec<&Glyph>) = l.iter().partition(|g| f.span(g).1 <= sx);
            // (`late`: where it begins, if the text beside it has a break there, not before all of the page.)
            if late && !p.is_empty() && a.is_empty() && b.last().is_some_and(|o| (f.key(o[0]).1 - f.key(l[0]).1).abs() > 2.2 * o[0].size) {
                out.append(&mut b);
            }
            if !p.is_empty() {
                a.push(p);
            }
            if !q.is_empty() {
                b.push(q);
            }
        }
    }
    out.append(&mut a);
    out.append(&mut b);
    Some(out)
}

/// A stretch of a page's text in reading order.
pub struct Stretch {
    pub lines: Vec<TextLine>,
    /// Boxes of its first and its last glyph.
    pub ends: [[f64; 4]; 2],
}

/// A line's glyphs, given from left to right, as they are read.
fn as_read<'g>(line: Vec<&'g Glyph>) -> Vec<&'g Glyph> {
    if !line.iter().any(|g| g.text.contains(is_rtl)) {
        return line;
    }
    reading_order(&line.iter().map(|g| g.text.as_str()).collect::<Vec<_>>()).into_iter().map(|k| line[k]).collect()
}

/// The page's text that runs the way the text nearest to `at` does, glyph after glyph in reading
/// order, each with the number of its line.
fn in_reading_order(glyphs: &[Glyph], at: (f64, f64)) -> Option<(Vec<(usize, &Glyph)>, Frame)> {
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    let near = |v: &[&Glyph]| v.iter().map(|g| beside(g, at)).fold(f64::MAX, f64::min);
    let main = by_direction(&refs).into_iter().min_by(|a, b| near(a).total_cmp(&near(b)))?;
    let f = Frame::of(&main);
    let flat = reading_groups(&main, &f).into_iter().enumerate().flat_map(|(i, l)| as_read(l).into_iter().map(move |g| (i, g))).collect();
    Some((flat, f))
}

/// How far `p` is from a glyph (squared); being on the right line matters more.
fn beside(g: &Glyph, p: (f64, f64)) -> f64 {
    let dx = (g.bbox[0] - p.0).max(p.0 - g.bbox[2]).max(0.0);
    let dy = (g.bbox[1] - p.1).max(p.1 - g.bbox[3]).max(0.0);
    if g.dir.0.abs() >= g.dir.1.abs() { dx * dx + dy * dy * 4.0 } else { dx * dx * 4.0 + dy * dy }
}

fn nearest(flat: &[(usize, &Glyph)], p: (f64, f64)) -> Option<usize> {
    (0..flat.len()).min_by(|a, b| beside(flat[*a].1, p).total_cmp(&beside(flat[*b].1, p)))
}

/// Text selected by dragging from `from` to `to` (user space), the way readers do:
/// every glyph between the one nearest the start and the one nearest the end, in
/// reading order (so a drag across a column break continues in the next column).
pub fn select_between(glyphs: &[Glyph], from: (f64, f64), to: (f64, f64)) -> Vec<TextLine> {
    select_over(glyphs, &[from, to]).map(|s| s.lines).unwrap_or_default()
}

/// The shortest stretch of text that has the glyphs nearest to all of `points` in it.
pub fn select_over(glyphs: &[Glyph], points: &[(f64, f64)]) -> Option<Stretch> {
    let (flat, f) = in_reading_order(glyphs, *points.first()?)?;
    let at: Vec<usize> = points.iter().filter_map(|p| nearest(&flat, *p)).collect();
    let (a, b) = (*at.iter().min()?, *at.iter().max()?);
    let lines: Vec<TextLine> = flat[a..=b].chunk_by(|x, y| x.0 == y.0).map(|l| make_line(&from_left(l.iter().map(|g| g.1).collect(), &f), &f)).filter(|l| !l.text.is_empty()).collect();
    (!lines.is_empty()).then_some(Stretch { lines, ends: [flat[a].1.bbox, flat[b].1.bbox] })
}

/// [`as_read`] undone.
fn from_left<'g>(mut line: Vec<&'g Glyph>, f: &Frame) -> Vec<&'g Glyph> {
    if line.iter().any(|g| g.text.contains(is_rtl)) {
        line.sort_by(|a, b| f.span(a).0.total_cmp(&f.span(b).0));
    }
    line
}

/// The glyph of `flat` at `p`; none where there is no text (further than a line away).
fn under(flat: &[(usize, &Glyph)], p: (f64, f64)) -> Option<usize> {
    nearest(flat, p).filter(|i| beside(flat[*i].1, p).sqrt() <= flat[*i].1.size.max(6.0))
}

/// The line at `p`, in its column: the middles of its first and last glyph, for [`select_over`].
pub fn line_at(glyphs: &[Glyph], p: (f64, f64)) -> Option<[(f64, f64); 2]> {
    let (flat, _) = in_reading_order(glyphs, p)?;
    let n = flat[under(&flat, p)?].0;
    let mut line = flat.iter().filter(|g| g.0 == n).map(|g| g.1.center());
    let first = line.next()?;
    Some([first, line.last().unwrap_or(first)])
}

/// The word at `p`: the middles of its first and last glyph, for [`select_over`]. The brackets
/// and stops around it are left out. None where there is no text (further than a line away).
pub fn word_at(glyphs: &[Glyph], p: (f64, f64)) -> Option<[(f64, f64); 2]> {
    let (flat, f) = in_reading_order(glyphs, p)?;
    let (n, g) = flat[under(&flat, p)?];
    let line = from_left(flat.iter().filter(|g| g.0 == n).map(|g| g.1).collect(), &f);
    let i = line.iter().position(|o| std::ptr::eq(*o, g))?;
    let visible = word_gap(&line);
    let starts = |k: usize| line[k].starts_word(line[k - 1], gap_before(&line, k), visible);
    let mut a = (1..=i).rev().find(|k| starts(*k)).unwrap_or(0);
    let mut b = (i + 1..line.len()).find(|k| starts(*k)).unwrap_or(line.len()) - 1;
    let plain = |k: usize| line[k].text.contains(char::is_alphanumeric);
    if (a..=b).any(plain) {
        while !plain(a) {
            a += 1;
        }
        while !plain(b) {
            b -= 1;
        }
    }
    Some([line[a].center(), line[b].center()])
}

/// Words and characters of a text, counted as Word does: a word is what stands between two spaces,
/// and each Chinese or Japanese character is one. A word parted by a hyphen at the end of a line
/// is one word.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Counts {
    pub words: usize,
    /// Characters with the spaces, and without them.
    pub chars: usize,
    pub letters: usize,
}

impl Counts {
    pub fn of<'t>(lines: impl IntoIterator<Item = &'t str>) -> Self {
        let mut text = String::new();
        for l in lines {
            // (Two lines of one word: only the hyphen tells, and a line may end in a space.)
            join_line(&mut text, l.trim());
        }
        let sign = |c: char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}');
        let words = text.split_whitespace().map(|w| w.chars().filter(|c| sign(*c)).count() + w.split(sign).filter(|r| r.contains(char::is_alphanumeric) || !w.contains(sign) && !r.is_empty()).count()).sum();
        let chars = text.chars().count();
        Self { words, chars, letters: chars - text.chars().filter(|c| c.is_whitespace()).count() }
    }
}

impl std::ops::AddAssign for Counts {
    fn add_assign(&mut self, o: Self) {
        self.words += o.words;
        self.chars += o.chars;
        self.letters += o.letters;
    }
}

impl std::iter::Sum for Counts {
    fn sum<I: Iterator<Item = Self>>(counts: I) -> Self {
        counts.fold(Self::default(), |mut a, c| {
            a += c;
            a
        })
    }
}

/// The words of each page. `known` has the pages counted before: a page is read again only when
/// what is drawn on it has changed. `go_on` is asked before each page.
pub fn count_pages(doc: &Document, known: &mut HashMap<u64, Counts>, go_on: impl Fn() -> bool) -> Option<Vec<Counts>> {
    use std::hash::{Hash, Hasher};
    let streams = |id: ObjectId| {
        let forms = doc.get_page_resources(id).ok().into_iter().flat_map(|(own, up)| own.into_iter().cloned().chain(up.into_iter().filter_map(|r| doc.get_dictionary(r).ok().cloned())));
        let forms = forms.filter_map(|r| doc.dereference(r.get(b"XObject").ok()?).ok()?.1.as_dict().ok().cloned()).flat_map(|x| x.iter().filter_map(|(_, o)| o.as_reference().ok()).collect::<Vec<_>>());
        doc.get_page_contents(id).into_iter().chain(forms).collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    for (n, id) in doc.get_pages() {
        if !go_on() {
            return None;
        }
        let mut h = std::hash::DefaultHasher::new();
        for s in streams(id) {
            s.hash(&mut h);
            let Ok(s) = doc.get_object(s).and_then(|o| o.as_stream()) else { continue };
            // (Pictures have no words; reading each of them through takes longer than the text.)
            if s.dict.get(b"Subtype").and_then(|t| t.as_name()).is_ok_and(|t| t == b"Image") {
                continue;
            }
            s.content.hash(&mut h);
        }
        out.push(*known.entry(h.finish()).or_insert_with(|| Counts::of(page_text(doc, n).lines())));
    }
    Some(out)
}

/// Lines of the glyphs whose centres fall inside `rect` (user space).
pub fn text_in_rect(glyphs: &[Glyph], rect: [f64; 4]) -> Vec<TextLine> {
    let inside: Vec<&Glyph> = glyphs
        .iter()
        .filter(|g| {
            let (x, y) = g.center();
            x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
        })
        .collect();
    group_lines(&inside)
}

/// Boxes (one per line touched) of every case-insensitive occurrence of `query`.
pub fn find_on_page(glyphs: &[Glyph], query: &str) -> Vec<[f64; 4]> {
    find_matches(glyphs, query, SearchOptions::default())
}

/// [`find_on_page`] with the search's options (whole words, match case).
pub fn find_matches(glyphs: &[Glyph], query: &str, opts: SearchOptions) -> Vec<[f64; 4]> {
    let (flat, found) = matches(glyphs, query, opts);
    found.into_iter().flat_map(|m| match_boxes(glyphs, &flat, m)).collect()
}

/// The boxes of one hit of [`crate::inspect::search_with`], told from the page's other hits by
/// the words around it (the search reads a page column by column, the glyphs come as drawn).
pub fn locate_hit(glyphs: &[Glyph], query: &str, opts: SearchOptions, hit: &crate::inspect::SearchHit) -> Vec<[f64; 4]> {
    let Some((from, to)) = hit.at else { return vec![] };
    let (flat, found) = matches(glyphs, query, opts);
    let around: Vec<char> = hit.snippet.chars().collect();
    let plain = |s: &[char]| s.iter().filter(|c| !c.is_whitespace() && **c != '…').flat_map(|c| c.to_lowercase()).map(alike).collect::<Vec<char>>();
    let (before, after) = (plain(&around[..from.min(around.len())]), plain(&around[to.min(around.len())..]));
    let low = |c: &(char, usize)| c.0.to_lowercase().next().unwrap_or(c.0);
    let agree = |m: &(usize, usize)| {
        let left = flat[..m.0].iter().rev().map(low).zip(before.iter().rev()).take_while(|(a, b)| a == *b).count();
        left + flat[m.1..].iter().map(low).zip(&after).take_while(|(a, b)| a == *b).count()
    };
    // (`max_by_key` takes the last of equals; the first is as likely as any and easier to follow.)
    found.into_iter().rev().max_by_key(agree).map(|m| match_boxes(glyphs, &flat, m)).unwrap_or_default()
}

/// The boxes, one per line, of the characters `m` of the page's text without its spaces.
fn match_boxes(glyphs: &[Glyph], flat: &[(char, usize)], m: (usize, usize)) -> Vec<[f64; 4]> {
    let mut at: Vec<usize> = flat[m.0..m.1].iter().map(|c| c.1).collect();
    at.dedup();
    // With the signs passed over between two of them (the bar of "R3̄c"). Hebrew and Arabic letters
    // stand in the file in any order.
    let passed = at.windows(2).filter(|w| w[0] < w[1]).map(|w| w[0] + 1..w[1]).filter(|r| glyphs[r.clone()].iter().all(|g| g.text.chars().all(|c| c.is_whitespace() || is_over(c))));
    let hit: Vec<&Glyph> = at.iter().copied().chain(passed.flatten()).map(|i| &glyphs[i]).collect();
    group_lines(&hit).into_iter().map(|l| l.bbox).collect()
}

/// The page's characters without spaces, each with its glyph, and where `query` stands in them.
fn matches(glyphs: &[Glyph], query: &str, opts: SearchOptions) -> (Vec<(char, usize)>, Vec<(usize, usize)>) {
    let read = |s: &str| if opts.match_case { s.to_string() } else { s.to_lowercase() };
    // (The bar of "R3̄c" need not be typed.)
    let mute = |c: &char| c.is_whitespace() || is_over(*c);
    let needle: Vec<char> = read(query).chars().filter(|c| !mute(c)).map(alike).collect();
    // How many characters stand before each space of the query.
    let spaces: Vec<usize> = read(query).trim().chars().scan(0, |n, c| { *n += !c.is_whitespace() as usize; Some((c.is_whitespace(), *n)) }).filter(|c| c.0).map(|c| c.1).collect();
    // Match on the glyph stream with whitespace ignored, so line breaks and spacing don't matter.
    // (Hebrew and Arabic: line by line, as they are read; files have them in any order.)
    let read_from_right = |lines: Vec<Vec<&Glyph>>| {
        let place: HashMap<*const Glyph, usize> = glyphs.iter().enumerate().map(|(i, g)| (std::ptr::from_ref(g), i)).collect();
        lines.into_iter().flat_map(as_read).map(|g| place[&std::ptr::from_ref(g)]).collect::<Vec<usize>>()
    };
    let order: Vec<usize> = if needle.iter().any(|c| is_rtl(*c)) { read_from_right(reading_glyph_lines(glyphs)) } else { (0..glyphs.len()).collect() };
    let flat: Vec<(char, usize)> = order
        .into_iter()
        .map(|i| (i, &glyphs[i]))
        .flat_map(|(i, g)| read(&g.text).chars().filter(|c| !mute(c)).map(|c| (alike(c), i)).collect::<Vec<_>>())
        .collect();
    let mut out = Vec::new();
    if needle.is_empty() {
        return (flat, out);
    }
    // From the end of one glyph to the start of the other, along the line.
    let between = |a: &Glyph, b: &Glyph| {
        let along = |g: &Glyph, end: bool| {
            let half = ((g.bbox[2] - g.bbox[0]) * a.dir.0.abs() + (g.bbox[3] - g.bbox[1]) * a.dir.1.abs()) / 2.0;
            g.center().0 * a.dir.0 + g.center().1 * a.dir.1 + if end { half } else { -half }
        };
        if runs_left(a, b) { along(a, false) - along(b, true) } else { along(b, false) - along(a, true) }
    };
    let space_between = |a: &Glyph, b: &Glyph| if runs_left(a, b) { a.space_before || b.space_after } else { a.space_after || b.space_before };
    // The hyphen of a word broken at a line end ("ringwood-" / "ite") may be passed over.
    let breaks = |k: usize| k > 0 && k + 1 < flat.len() && flat[k].0 == '-' && flat[k - 1].0.is_alphabetic() && flat[k + 1].0.is_alphabetic() && off_line(&glyphs[flat[k].1], &glyphs[flat[k + 1].1]);
    let ends_at = |i: usize| {
        let (mut k, mut n) = (i, 0);
        while n < needle.len() {
            if flat.get(k)?.0 == needle[n] {
                n += 1;
            } else if n == 0 || !breaks(k) {
                return None;
            }
            k += 1;
        }
        Some(k)
    };
    // Whether the word goes on from character k - 1 to k.
    let joined = |k: usize| {
        if k == 0 || k >= flat.len() || ![flat[k - 1].0, flat[k].0].iter().all(|c| c.is_alphanumeric() || *c == '_') {
            return false;
        }
        let (i, j) = (flat[k - 1].1, flat[k].1);
        let (a, b) = (&glyphs[i], &glyphs[j]);
        i == j || ((j == i + 1 || i == j + 1 && runs_left(a, b)) && !space_between(a, b) && !off_line(a, b) && between(a, b) < a.size * 0.15)
    };
    // "crystals" is not in "crystal structure": a hit that goes over a space the query does not
    // have, and starts or ends inside a word, is none. (In "speci fi c" and "A B S T R A C T" the
    // spaces are the page's, and both ends are those of a word.)
    let across = |i: usize, end: usize| {
        let space = |k: &usize| {
            let (a, b) = (&glyphs[flat[k - 1].1], &glyphs[flat[*k].1]);
            flat[k - 1].0.is_alphanumeric() && flat[*k].0.is_alphanumeric() && flat[k - 1].1 != flat[*k].1 && !off_line(a, b) && (space_between(a, b) || between(a, b) > a.size * 0.2)
        };
        end - i == needle.len() && (joined(i) || joined(end)) && (i + 1..end).any(|k| space(&k) && !spaces.contains(&(k - i)))
    };
    let mut i = 0;
    while i < flat.len() {
        match ends_at(i).filter(|end| (!opts.whole_words || !(joined(i) || joined(*end))) && !across(i, *end)) {
            Some(end) => {
                out.push((i, end));
                i = end;
            }
            None => i += 1,
        }
    }
    (flat, out)
}

/// Redaction result.
#[derive(Debug, Clone, Default)]
pub struct RedactReport {
    pub glyphs: usize,
    /// Images with something under a mark: those pixels are blanked.
    pub images: usize,
    /// Of these, the ones taken out whole (fully covered, or in a format that cannot be edited).
    pub images_removed: usize,
    pub annotations: usize,
}

/// Permanently removes text and images under `rects` (user space) from a page —
/// the content itself, not just a cover (in a picture, such as a scanned page, the pixels
/// there) — removes annotations there, and paints
/// the areas with `fill` (None = leave them blank).
pub fn redact(doc: &mut Document, page: u32, rects: &[[f64; 4]], fill: Option<[f32; 3]>) -> Result<RedactReport> {
    redact_with(doc, page, rects, fill, Extent::Everything)
}

/// Removes only the text under `rects` (images and comments stay). Returns the
/// characters removed.
pub fn remove_text(doc: &mut Document, page: u32, rects: &[[f64; 4]]) -> Result<usize> {
    Ok(redact_with(doc, page, rects, None, Extent::Text)?.glyphs)
}

/// Removes the invisible text that lies over a scan; all that can be seen stays.
pub fn remove_hidden_text(doc: &mut Document, page: u32) -> Result<usize> {
    Ok(redact_with(doc, page, &[[-1e6, -1e6, 1e6, 1e6]], None, Extent::Hidden)?.glyphs)
}

#[derive(Clone, Copy, PartialEq)]
enum Extent {
    Text,
    /// Only text that cannot be seen.
    Hidden,
    /// Text and picture: the words of a scan are in both. Highlights and notes stay.
    Words,
    Everything,
}

fn redact_with(doc: &mut Document, page: u32, rects: &[[f64; 4]], fill: Option<[f32; 3]>, extent: Extent) -> Result<RedactReport> {
    let hidden_only = extent == Extent::Hidden;
    let text_only = hidden_only || extent == Extent::Text;
    let id = page_id(doc, page)?;
    let (ops, res) = page_ops(doc, id)?;
    let (new_ops, changed, glyphs, images, images_removed, originals, touched) = {
        let mut w = Walker { doc, glyphs: Vec::new(), redact: Some(Redact { rects, glyphs: 0, images: 0, images_removed: 0, text_only, hidden_only }), changed: Vec::new(), images: Vec::new(), copies: 0, originals: Vec::new(), top: 0, clip: None, solid: true, touched: Default::default() };
        let new_ops = w.run(ops, &res, IDENTITY, 0);
        let r = w.redact.take().unwrap();
        (new_ops, w.changed, r.glyphs, r.images, r.images_removed, w.originals, w.touched)
    };

    let mut operations = vec![Operation::new("q", vec![])];
    operations.extend(new_ops);
    operations.push(Operation::new("Q", vec![]));
    if let Some([r, g, b]) = fill {
        operations.push(Operation::new("q", vec![]));
        operations.push(Operation::new("rg", vec![Object::Real(r), Object::Real(g), Object::Real(b)]));
        for rc in rects {
            let v = [rc[0], rc[1], rc[2] - rc[0], rc[3] - rc[1]].map(|x| Object::Real(x as f32)).to_vec();
            operations.push(Operation::new("re", v));
        }
        operations.push(Operation::new("f", vec![]));
        operations.push(Operation::new("Q", vec![]));
    }
    let mut stream = Stream::new(Dictionary::new(), Content { operations }.encode()?);
    let _ = stream.compress();
    let content_id = doc.add_object(stream);

    let mut resources = res.clone();
    add_changed(doc, &mut resources, changed);

    // Annotations over the area go too (their text would survive otherwise).
    let mut annotations = 0;
    let annots: Vec<Object> = match doc.get_dictionary(id)?.get(b"Annots").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    let kept: Vec<Object> = annots
        .into_iter()
        .filter(|a| {
            let nums = |key: &[u8]| deref(doc, a).as_dict().ok().and_then(|d| d.get(key).ok()).and_then(|r| deref(doc, r).as_array().ok()).map(|r| r.iter().map(num).collect::<Vec<_>>());
            // `trim`: neighbouring lines' marks overlap a little.
            let touched = |xy: &[f64], trim: f64| {
                let ends = |k: usize| xy.iter().skip(k).step_by(2).fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
                let ((x0, x1), (y0, y1)) = (ends(0), ends(1));
                rects.iter().any(|r| intersects(r, &[x0, y0 + trim * (y1 - y0), x1, y1 - trim * (y1 - y0)]))
            };
            // A highlight of several lines goes when one of its lines is touched, not for a word
            // that its box reaches over but that is not highlighted.
            let hit = extent == Extent::Everything
                && nums(b"Rect").is_some_and(|r| r.len() == 4 && touched(&r, 0.0))
                && nums(b"QuadPoints").filter(|q| q.len() >= 8).is_none_or(|q| q.chunks(8).any(|q| touched(q, 0.2)));
            if hit {
                annotations += 1;
            }
            !hit
        })
        .collect();

    crate::hidden::silence_tags(doc, id, &touched);
    let page = doc.get_dictionary_mut(id)?;
    page.set("Contents", Object::Reference(content_id));
    page.set("Resources", Object::Dictionary(resources));
    page.set("Annots", Object::Array(kept));
    if !text_only {
        // The page's thumbnail and an editor's private copy of it would still show the content.
        page.remove(b"Thumb");
        page.remove(b"PieceInfo");
    }
    // The unredacted original must not stay in the file just because some page's resources still
    // list it (often one list serves the whole document): it goes unless a page really draws it.
    for original in originals {
        let used = doc.get_pages().into_values().any(|p| {
            let res = inherited_attr(doc, p, b"Resources").and_then(|r| deref(doc, r).as_dict().ok());
            res.is_some_and(|r| draws(doc, r, &|| doc.get_page_content(p), original, 0))
        });
        if !used {
            doc.objects.remove(&original);
        }
    }
    doc.prune_objects();
    Ok(RedactReport { glyphs, images, images_removed, annotations })
}

/// The document's own font for a replacement: the font most used in the selection,
/// with a character → (code, width) table built from text already shown in it.
// ponytail: only characters the document already uses in that font can be written (subset fonts hold nothing else); otherwise Helvetica is used.
struct OriginalFont {
    id: ObjectId,
    map: HashMap<char, (Vec<u8>, f64)>,
}

impl OriginalFont {
    fn pick(doc: &Document, page_glyphs: &[Glyph], inside: &[&Glyph], text: &str) -> Option<Self> {
        let mut counts: HashMap<ObjectId, usize> = HashMap::new();
        for g in inside {
            if let Some(f) = g.font {
                *counts.entry(f).or_default() += 1;
            }
        }
        // A scan's hidden text layer uses a font without shapes: new text set in it would not show.
        if inside.iter().any(|g| g.invisible) {
            return None;
        }
        let id = counts.into_iter().max_by_key(|(_, n)| *n)?.0;
        let mut font = OriginalFont { id, map: HashMap::new() };
        font.learn(page_glyphs);
        if !font.covers(text) {
            for p in 1..=doc.get_pages().len() as u32 {
                font.learn(&page_glyphs_of(doc, p));
                if font.covers(text) {
                    break;
                }
            }
        }
        font.covers(text).then_some(font)
    }

    fn learn(&mut self, glyphs: &[Glyph]) {
        for g in glyphs.iter().filter(|g| g.font == Some(self.id)) {
            let mut chars = g.text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                self.map.entry(c).or_insert_with(|| (g.code.clone(), g.width));
            }
        }
    }

    fn covers(&self, text: &str) -> bool {
        text.chars().all(|c| c == ' ' || c == '\n' || self.map.contains_key(&c))
    }

    /// Advance of `text` in points at `size`; a missing space is 250 units.
    fn width(&self, text: &str, size: f64) -> f64 {
        text.chars().map(|c| self.map.get(&c).map_or(250.0, |m| m.1)).sum::<f64>() * size / 1000.0
    }

    fn tj(&self, text: &str) -> Vec<Object> {
        let mut out = Vec::new();
        let mut run = Vec::new();
        for c in text.chars() {
            match self.map.get(&c) {
                Some((code, _)) => run.extend_from_slice(code),
                None => {
                    if !run.is_empty() {
                        out.push(Object::String(std::mem::take(&mut run), StringFormat::Hexadecimal));
                    }
                    out.push(Object::Real(-250.0));
                }
            }
        }
        if !run.is_empty() {
            out.push(Object::String(run, StringFormat::Hexadecimal));
        }
        out
    }
}

fn page_glyphs_of(doc: &Document, page: u32) -> Vec<Glyph> {
    page_glyphs(doc, page).unwrap_or_default()
}

/// Replaces the text inside `rect` (user space) with `new_text`, set in Helvetica
/// at the original size and starting where the original text started.
/// Returns how many glyphs were replaced.
pub fn replace_text(doc: &mut Document, page: u32, rect: [f64; 4], new_text: &str) -> Result<usize> {
    let glyphs = page_glyphs(doc, page)?;
    let inside: Vec<&Glyph> = glyphs
        .iter()
        .filter(|g| {
            let (x, y) = g.center();
            x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3] && !g.text.trim().is_empty()
        })
        .collect();
    // Where the text starts as the page is shown: tables are often on pages turned sideways.
    let (boxes, w, h) = crate::stamp::shown_boxes(doc, page, inside.iter().map(|g| g.bbox))?;
    let Some((top, b)) = inside.iter().zip(&boxes).max_by(|(_, a), (_, b)| (a[1] + a[3]).total_cmp(&(b[1] + b[3]))) else {
        return Err(GlyphbindError::InvalidArgument("No text in the selected area".into()));
    };
    let size = top.size;
    let x = boxes.iter().filter(|o| (o[1] + o[3] - b[1] - b[3]).abs() < size).map(|o| o[0]).fold(f64::MAX, f64::min);
    let original = OriginalFont::pick(doc, &glyphs, &inside, new_text);
    // A longer text is set smaller (down to 60 %) rather than over the word after it.
    let long = new_text.lines().map(|l| match &original {
        Some(f) => f.width(l, size),
        None => crate::stamp::helvetica_width(&crate::stamp::win_ansi(l), size),
    }).fold(0.0, f64::max);
    let end = boxes.iter().filter(|o| (o[1] + o[3] - b[1] - b[3]).abs() < size).map(|o| o[2]).fold(x, f64::max);
    let (all, _, _) = crate::stamp::shown_boxes(doc, page, glyphs.iter().filter(|g| !g.text.trim().is_empty()).map(|g| g.bbox))?;
    let next = all.iter().filter(|o| (o[1] + o[3] - b[1] - b[3]).abs() < size && (o[0] + o[2]) / 2.0 > end).map(|o| o[0]).fold(f64::MAX, f64::min);
    let size = if long > 0.0 { size * ((next - 0.2 * size - x) / long).clamp(0.6, 1.0) } else { size };
    let (fx, fy) = (x / w, 1.0 - (b[1] + size) / h);
    let removed = redact_with(doc, page, &[rect], None, Extent::Words)?.glyphs;
    if !new_text.trim().is_empty() {
        match original {
            Some(f) => crate::stamp::add_runs_with_font(doc, page, fx, fy, f.id, size, size * 1.2, new_text.lines().map(|l| f.tj(l)).collect())?,
            None => crate::stamp::add_text_at(doc, page, fx, fy, new_text, &crate::stamp::TextStyle { size, margin: 0.0, ..Default::default() })?,
        }
    }
    Ok(removed)
}

/// Replaces a whole paragraph (the text inside `rect`) with `new_text`, wrapped
/// to the paragraph's width at its original size and line spacing, in the document's
/// own font when it already contains every character (else Helvetica). Longer text is
/// set smaller (down to 60 %) so it stays inside the paragraph's original space instead
/// of running into the text below. Returns the lines written and the size used
/// (1.0 = original size).
pub fn replace_paragraph(doc: &mut Document, page: u32, rect: [f64; 4], new_text: &str) -> Result<(usize, f64)> {
    let glyphs = page_glyphs(doc, page)?;
    let mut lines = text_in_rect(&glyphs, rect);
    // From here on as the page is shown: it may be turned sideways.
    let (boxes, page_w, page_h) = crate::stamp::shown_boxes(doc, page, lines.iter().map(|l| l.bbox).chain([rect]))?;
    for (l, b) in lines.iter_mut().zip(&boxes) {
        l.bbox = *b;
    }
    let Some(first) = lines.first() else {
        return Err(GlyphbindError::InvalidArgument("No text in the selected area".into()));
    };
    let size = first.size.max(1.0);
    let left = lines.iter().map(|l| l.bbox[0]).fold(f64::MAX, f64::min);
    let right = lines.iter().map(|l| l.bbox[2]).fold(f64::MIN, f64::max).max(boxes[lines.len()][2].min(left + 2000.0));
    let width = (right - left).max(size * 4.0);
    // Line pitch from the original lines (tops), else 1.2 × size.
    let leading = if lines.len() > 1 {
        let mut gaps: Vec<f64> = lines.windows(2).map(|w| (w[0].bbox[3] - w[1].bbox[3]).abs()).filter(|g| *g > size * 0.5).collect();
        gaps.sort_by(|a, b| a.total_cmp(b));
        gaps.get(gaps.len() / 2).copied().unwrap_or(size * 1.2)
    } else {
        size * 1.2
    };
    // Greedy word wrap with the document's font widths when it has every character, else Helvetica.
    let inside: Vec<&Glyph> = glyphs.iter().filter(|g| { let (x, y) = g.center(); x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3] }).collect();
    let original = OriginalFont::pick(doc, &glyphs, &inside, new_text);
    let wrap = |size: f64| {
        let measure = |t: &str| match &original {
            Some(f) => f.width(t, size),
            None => crate::stamp::helvetica_width(&crate::stamp::win_ansi(t), size),
        };
        let mut wrapped: Vec<String> = Vec::new();
        for para in new_text.split('\n') {
            let mut cur = String::new();
            for word in para.split_whitespace() {
                let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if measure(&candidate) > width && !cur.is_empty() {
                    wrapped.push(std::mem::replace(&mut cur, word.to_string()));
                } else {
                    cur = candidate;
                }
            }
            wrapped.push(cur);
        }
        wrapped
    };
    // Fit into the original block: from the first line's top to the last line's bottom.
    let height = (first.bbox[3] - lines.last().map_or(first.bbox[1], |l| l.bbox[1])).max(size);
    let mut scale = 1.0;
    let mut wrapped = wrap(size);
    while scale > 0.6 && (wrapped.len() as f64 - 1.0) * leading * scale + size * scale > height + size * 0.3 {
        scale *= 0.95;
        wrapped = wrap(size * scale);
    }
    let (size_used, leading) = (size * scale, leading * scale);
    // The first line's top stays where the paragraph started.
    let (fx, fy) = (left / page_w, 1.0 - first.bbox[3] / page_h);
    redact_with(doc, page, &[rect], None, Extent::Words)?;
    match &original {
        Some(f) => crate::stamp::add_runs_with_font(doc, page, fx, fy, f.id, size_used, leading, wrapped.iter().map(|l| f.tj(l)).collect())?,
        None => crate::stamp::add_text_block(doc, page, fx, fy, &wrapped, &crate::stamp::TextStyle { size: size_used, margin: 0.0, ..Default::default() }, leading)?,
    }
    Ok((wrapped.len(), scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    fn doc() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let c = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 20 Tf 100 700 Td (Secret olivine) Tj 0 -30 Td [(Public) -250 (data)] TJ ET".to_vec(),
        ));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => c,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", cat);
        doc
    }

    fn page(content: &str, font: Dictionary) -> Document {
        let mut d = doc();
        let pid = d.get_pages()[&1];
        let font = d.add_object(font);
        let c = d.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
        let p = d.get_object_mut(pid).unwrap().as_dict_mut().unwrap();
        p.set("Contents", c);
        p.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
        d
    }

    fn courier() -> Dictionary {
        dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier" }
    }

    /// Word gaps as old scans and tight digital papers have them (all Courier, 6 pt a letter).
    #[test]
    fn words_are_counted_as_word_does() {
        let n = |t: &str| Counts::of(t.lines()).words;
        assert_eq!(n("Olivine turns into ring-\nwoodite at 20 GPa.\n\nThe end"), 9);
        assert_eq!(n("a \u{2013} b, well-known"), 4);
        assert_eq!(n("\u{9ad8}\u{538b} minerals \u{77ff}\u{7269}\u{3002}"), 5);
        assert_eq!(Counts::of([""]), Counts::default());
        assert_eq!(Counts::of(["two words"]), Counts { words: 2, chars: 9, letters: 8 });

        // Only a page that changed is read again.
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::pages::insert_blank_page(&mut doc, 1, 300.0, 300.0).unwrap();
        let write = |doc: &mut Document, page, t: &str| crate::stamp::add_text_block(doc, page, 0.1, if t == "six" { 0.5 } else { 0.1 }, &[t.to_string()], &crate::stamp::TextStyle::default(), 20.0).map(|_| ()).unwrap();
        write(&mut doc, 1, "one two three");
        write(&mut doc, 2, "four five");
        let mut known = HashMap::new();
        let words = |c: Option<Vec<Counts>>| c.unwrap().iter().map(|c| c.words).collect::<Vec<_>>();
        assert_eq!(words(count_pages(&doc, &mut known, || true)), [3, 2]);
        assert_eq!(known.len(), 2);
        write(&mut doc, 2, "six");
        assert_eq!(words(count_pages(&doc, &mut known, || true)), [3, 3]);
        assert_eq!(known.len(), 3);
        assert!(count_pages(&doc, &mut known, || false).is_none());
    }

    #[test]
    fn a_word_is_found_under_a_finger() {
        let mut doc = crate::pages::blank_document(400.0, 400.0);
        let lines = ["Shocked (olivine), here".to_string(), "Fe-rich ringwoodite".to_string()];
        crate::stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &lines, &crate::stamp::TextStyle { size: 14.0, ..Default::default() }, 24.0).unwrap();
        let g = page_glyphs(&doc, 1).unwrap();
        let on = |t: &str, nth: usize| g.iter().filter(|g| g.text == t).nth(nth).unwrap().center();
        let word = |p| word_at(&g, p).and_then(|w| select_over(&g, &w)).map(|s| s.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("|"));
        assert_eq!(word(on("v", 0)).as_deref(), Some("olivine"));
        assert_eq!(word(on("(", 0)).as_deref(), Some("olivine"));
        assert_eq!(word(on("F", 0)).as_deref(), Some("Fe-rich"));
        assert_eq!(word((300.0, 100.0)), None);
        // From one word to another, whichever comes first.
        let (a, b) = (word_at(&g, on("w", 0)).unwrap(), word_at(&g, on("v", 0)).unwrap());
        let s = select_over(&g, &[a[0], a[1], b[0], b[1]]).unwrap();
        assert_eq!(s.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["olivine), here", "Fe-rich ringwoodite"]);
        assert!(s.ends[0][1] > s.ends[1][1]);
        // A line of one column, not of the page.
        let column = |x: u32| (0..12).map(|k| format!("1 0 0 1 {x} {} Tm (Ringwoodite formed in the melt {k}) Tj ", 700 - 12 * k)).collect::<String>();
        let g = page_glyphs(&page(&format!("BT /F1 8 Tf {}{}ET", column(60), column(330)), courier()), 1).unwrap();
        let line = |p| line_at(&g, p).and_then(|w| select_over(&g, &w)).map(|s| s.lines.iter().map(|l| (l.text.clone(), l.bbox[0].round())).collect::<Vec<_>>());
        assert_eq!(line((100.0, 678.0)), Some(vec![("Ringwoodite formed in the melt 2".to_string(), 60.0)]));
        assert_eq!(line((400.0, 678.0)), Some(vec![("Ringwoodite formed in the melt 2".to_string(), 330.0)]));
    }

    #[test]
    fn a_scan_in_strips_is_one_picture() {
        let at = |b: [f64; 4]| PlacedImage { name: vec![], id: None, bbox: b, shown: b, solid: true, ctm: IDENTITY, op_index: None, width: 100, height: 100 };
        // Out of order, as they are stored; and a figure on its own.
        let page = [at([0.0, 766.0, 576.0, 792.0]), at([0.0, 0.0, 576.0, 26.0]), at([50.0, 100.0, 150.0, 200.0]), at([0.0, 26.0, 576.0, 766.0 - 700.0]), at([0.0, 66.0, 576.0, 166.0]), at([0.0, 166.0, 576.0, 266.0])];
        let areas = picture_areas(&page);
        assert_eq!(areas, vec![[50.0, 100.0, 150.0, 200.0], [0.0, 766.0, 576.0, 792.0], [0.0, 0.0, 576.0, 266.0]]);
    }

    #[test]
    fn words_stay_apart_in_scans_and_tight_lines() {
        let read = |c: &str| page_text(&page(c, courier()), 1);
        // Hidden words wider than the printed ones: each overlaps the next, with its own space.
        assert_eq!(read("BT 3 Tr /F1 10 Tf 100 700 Td (JOURNAL ) Tj 40 0 Td (OF ) Tj 11 0 Td (RESEARCH) Tj ET").trim(), "JOURNAL OF RESEARCH");
        // No spaces in the file at all: every word is a string, some overlapping.
        let gaps = [3, -2, 4, 3, 2];
        let (mut c, mut want, mut y) = (String::from("BT 3 Tr /F1 10 Tf 1 0 0 1 100 700 Tm "), String::new(), 700);
        for line in 0..8 {
            let mut x = 100;
            for (i, w) in ["olivine", "melts", "at", "high", "pressure"].iter().enumerate() {
                c += &format!("1 0 0 1 {x} {y} Tm ({w}) Tj ");
                x += 6 * w.len() as i32 + gaps[(i + line) % 5];
            }
            want += "olivine melts at high pressure\n";
            y -= 14;
        }
        assert_eq!(read(&(c + "ET")).trim(), want.trim());
        // Word gaps of 0.15 em and no spaces; the parts of a kerned word stay together.
        assert_eq!(read("BT /F1 10 Tf 100 700 Td [(natural) -150 (ring) 20 (woodite) -150 (veins)] TJ ET").trim(), "natural ringwoodite veins");
        // Bold made by drawing the word twice.
        assert_eq!(read("BT /F1 10 Tf 100 700 Td (Abstract) Tj 0.3 0 Td (Abstract) Tj ET").trim(), "Abstract");
    }

    /// What papers from other fields and countries brought: Cyrillic read as Latin letters, the glyph
    /// names of TeX, Greek and Cyrillic fonts, bitmap fonts, Hangul's equations, clips made of lines.
    #[test]
    fn old_and_foreign_fonts_are_read() {
        let f = |enc: Object| dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier", "Encoding" => enc };
        let read = |c: &str, font: Dictionary| page_text(&page(c, font), 1).trim().to_string();
        let win = || f("WinAnsiEncoding".into());
        // "Рентгеновская фаза" and "Мікробіологія" (Ukrainian), next to a word in Latin letters.
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 72 700 Tm (\\320\\345\\355\\362\\343\\345\\355\\356\\342\\361\\352\\340\\377 \\364\\340\\347\\340 SiO) Tj ET", win()), "Рентгеновская фаза SiO");
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 72 700 Tm (\\314\\263\\352\\360\\356\\341\\263\\356\\353\\356\\343\\263\\377) Tj ET", win()), "Мікробіологія");
        // Western words with accents stay.
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 72 700 Tm (cr\\351\\351e \\340 l'\\350re na\\357ve) Tj ET", win()), "créée à l'ère naïve");
        for (name, want) in [("afii10065", "а"), ("afii10071", "ё"), ("afii10023", "Ё"), ("afii10072", "ж"), ("afii10049", "Я"), ("afii10103", "і"), ("cyrzh", "ж"), ("CYRYA", "Я"), ("alphatonos", "ά"), ("sigma1", "ς"), ("rho1", "ϱ"), ("parenleftBigg", "("), ("ceilingleftbigg", "⌈"), ("uniontext", "∪"), ("element", "∈"), ("mapsto", "↦")] {
            assert_eq!(glyph_name_to_text(name.as_bytes()).as_deref(), Some(want), "{name}");
        }
        let maths = f(dictionary! { "Type" => "Encoding", "Differences" => vec![1.into(), "negationslash".into(), "equal".into(), "mapsto".into(), "arrowright".into()] }.into());
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 72 700 Tm [(x \\001) 600 (\\002 y \\003) 600 (\\004 z)] TJ ET", maths), "x ≠ y ↦ z");
        // (A bitmap font has the bare codes.)
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 72 700 Tm (the di\\013erent \\014elds) Tj ET", win()), "the different fields");
        assert_eq!("\u{e0e5}\u{e044}\u{e013}\u{e045}\u{e047}\u{e03d}\u{e053}\u{e037}\u{e0ad}".chars().filter_map(hangul_equation).collect::<String>(), "a(T)=0.4ρ");
        // One line drawn twice, each time cut to one side of x = 100 ("Microsoft Print to PDF").
        let half = |a: i32, b: i32| format!("q {a} 690 m {b} 690 l {b} 720 l {a} 720 l h W* n BT /F1 10 Tf 1 0 0 1 72 700 Tm (olivine melts) Tj ET Q ");
        assert_eq!(read(&(half(60, 101) + &half(101, 200)), win()), "olivine melts");
    }

    /// Arabic, Persian and Hebrew stand in a file from left to right as they are seen; they are
    /// read, copied and searched as they are written.
    #[test]
    fn text_from_right_to_left_is_read_as_written() {
        // What is seen from the left, letter by letter.
        let seen = |s: &str| as_written(&s.split_inclusive(|_| true).collect::<Vec<_>>());
        assert_eq!(seen("بادک"), "کداب");
        assert_eq!(seen("لاس 12.5 رد"), "در 12.5 سال");
        assert_eq!(seen("15 - 12 نیب"), "بین 12 - 15");
        assert_eq!(seen(".(Smith et al. 2004) تسا"), "است (Smith et al. 2004).");
        assert_eq!(seen("(یسراف) نابز"), "زبان (فارسی)");
// (The end of a bracket opened on the line before.)
        assert_eq!(seen("ود (رفص هب"), "به صفر) دو");
        assert_eq!(seen("the word نابز means tongue"), "the word زبان means tongue");
        // Joined shapes, and one glyph for two letters.
        assert_eq!(as_written(&["\u{fee1}", "لا", "\u{feb3}"]), "سلام");
        assert_eq!(as_written(&["\u{fee1}", "\u{fefc}", "\u{feb3}"]), "سلام");
        assert_eq!("\u{fe8d}\u{fea9}\u{feb0}\u{fee9}\u{feed}\u{fef2}\u{fe91}".chars().map(arabic_letter).collect::<String>(), "ادزهويب");
    }

    /// Files draw Arabic words from either end, and the words of a line in any order.
    #[test]
    fn right_to_left_words_are_marked_however_they_are_drawn() {
        let mut ops = String::new();
        // "مقاله پژوهشی" and "صفر": the letters of each word from the left, the right word first.
        for (w, x, y) in [("هلاقم", 300.0, 700), ("یشهوژپ", 262.0, 700), ("رفص", 240.0, 700), ("هاگشناد", 290.0, 688), ("یروش", 262.0, 688)] {
            let hex: String = w.encode_utf16().map(|u| format!("{u:04X}")).collect();
            ops += &format!("1 0 0 1 {x} {y} Tm <{hex}> Tj ");
        }
        let mut d = page("", dictionary! { "Type" => "Font", "Subtype" => "Type0" });
        let map = d.add_object(Stream::new(dictionary! {}, b"1 beginbfrange <0000> <FFFF> <0000> endbfrange".to_vec()));
        let wide = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "CIDFontType2", "DW" => 500 });
        let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Lotus", "Encoding" => "Identity-H", "ToUnicode" => map, "DescendantFonts" => vec![wide.into()] });
        let pid = d.get_pages()[&1];
        let c = d.add_object(Stream::new(dictionary! {}, format!("BT /F1 10 Tf {ops}ET").into_bytes()));
        let p = d.get_object_mut(pid).unwrap().as_dict_mut().unwrap();
        p.set("Contents", c);
        p.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
        assert_eq!(page_text(&d, 1).trim(), "مقاله پژوهشی صفر\nدانشگاه شوری");
        let g = page_glyphs(&d, 1).unwrap();
        for (w, from, to) in [("پژوهشی", 262.0, 292.0), ("صفر", 240.0, 255.0), ("مقاله پژوهشی", 262.0, 325.0), ("وهش", 267.0, 282.0)] {
            let b = find_on_page(&g, w);
            assert!(b.len() == 1 && (b[0][0] - from).abs() < 0.1 && (b[0][2] - to).abs() < 0.1, "{w}: {b:?}");
        }
        // Selected from one word to another: to the left end of the first line, and on from the
        // right end of the next.
        let over = |p: &[(f64, f64)]| select_over(&g, p).unwrap().lines.into_iter().map(|l| l.text).collect::<Vec<_>>();
        assert_eq!(over(&[(274.5, 703.0), (307.0, 691.0)]), ["هشی صفر", "دانش"]);
        assert_eq!(over(&word_at(&g, (277.0, 703.0)).unwrap()), ["پژوهشی"]);
        assert_eq!(over(&line_at(&g, (277.0, 703.0)).unwrap()), ["مقاله پژوهشی صفر"]);
    }

    /// The hidden text of a scan, as Tesseract writes it: word after word from the right, in a mirror.
    #[test]
    fn mirrored_text_of_a_scan_is_read_as_written() {
        let map = Stream::new(dictionary! {}, b"1 beginbfrange <0000> <FFFF> <0000> endbfrange".to_vec());
        let mut words = String::new();
        let mut x = 500.0;
        for w in ["توجد", "olivine", "المعادن", "2024", "في", "(Fe-Mg)", "الصدمة."] {
            let hex: String = w.encode_utf16().map(|u| format!("{u:04X}")).collect();
            words += &format!("-1 0.004 0.004 1 {x} 700 Tm <{hex}0020> Tj ");
            x -= (w.chars().count() + 1) as f64 * 5.0;
        }
        let mut d = page("", dictionary! { "Type" => "Font", "Subtype" => "Type0" });
        let map = d.add_object(map);
        let wide = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "CIDFontType2", "DW" => 500 });
        let font = dictionary! { "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "GlyphLessFont", "Encoding" => "Identity-H", "ToUnicode" => map, "DescendantFonts" => vec![wide.into()] };
        let font = d.add_object(font);
        let pid = d.get_pages()[&1];
        let c = d.add_object(Stream::new(dictionary! {}, format!("BT 3 Tr /F1 10 Tf {words}ET").into_bytes()));
        let p = d.get_object_mut(pid).unwrap().as_dict_mut().unwrap();
        p.set("Contents", c);
        p.set("Resources", dictionary! { "Font" => dictionary! { "F1" => font } });
        assert_eq!(page_text(&d, 1).trim(), "توجد olivine المعادن 2024 في (Fe-Mg) الصدمة.");
        for w in ["المعادن", "olivine", "2024", "Fe-Mg", "الصدمة"] {
            assert_eq!(crate::inspect::search_text(&d, w, 5).len(), 1, "{w}");
        }
        let g = page_glyphs(&d, 1).unwrap();
        let whole = |w: &str| matches(&g, w, SearchOptions { whole_words: true, ..Default::default() }).1.len();
        assert_eq!((whole("المعادن"), whole("معادن"), whole("في"), whole("olivine"), whole("vine")), (1, 0, 1, 1, 0));
        // "oli" stands at the left of "olivine", as in the picture, and is taken out there.
        let (word, part) = (find_on_page(&g, "olivine")[0], find_on_page(&g, "oli")[0]);
        assert!((word[0] - part[0]).abs() < 0.1 && part[2] < word[2] - 15.0, "{word:?} {part:?}");
        remove_text(&mut d, 1, &[[part[0] + 0.5, part[1] + 0.5, part[2] - 0.5, part[3] - 0.5]]).unwrap();
        let left = page_text(&d, 1);
        assert!(left.contains("vine") && !left.contains("oli"), "{left}");
    }

    /// Joined letters and glyph names that other readers take apart.
    #[test]
    fn accents_drawn_apart_join_their_letters() {
        // Courier is 600 wide: the accent goes back over the letter before, or stands before it.
        let d = page("BT /F1 10 Tf 1 0 0 1 72 700 Tm [(Sto) 600 (\\310ffler and Gr\\310) 600 (uneisen at 1200 \\312C)] TJ ET", courier());
        let g = page_glyphs(&d, 1).unwrap();
        let lines = reading_lines(&g);
        assert!(lines[0].text.starts_with("Stöffler and Grüneisen at 1200 °C"), "{}", lines[0].text);
        assert_eq!((find_on_page(&g, "Stöffler").len(), find_on_page(&g, "gruneisen").len()), (1, 1));
        let hits = crate::inspect::search_text(&d, "stoffler", 10);
        assert!(hits.len() == 1 && hits[0].snippet.contains("Stöffler"), "{hits:?}");
        assert!(ACCENTS.iter().all(|a| a.1.chars().count() == a.2.chars().count()));
        assert_eq!(page_text(&page("BT /F1 10 Tf 1 0 0 1 72 700 Tm [(Nesvorny) 600 (\\302 D.)] TJ ET", courier()), 1).trim(), "Nesvorný D.");
        // A bar over a digit or a dot over any letter: found with and without it.
        let bar = page("BT /F1 10 Tf 1 0 0 1 100 700 Tm (R3) Tj 1 0 0 1 106.2 700.3 Tm (\\305) Tj 1 0 0 1 112 700 Tm (c) Tj ET", courier());
        let r = page_glyphs(&bar, 1).unwrap();
        assert_eq!((page_text(&bar, 1).trim(), find_on_page(&r, "R3c").len(), find_on_page(&r, "3\u{304}c").len()), ("R3\u{304}c", 1, 1));
        assert_eq!(crate::inspect::search_text(&bar, "r3c", 10).len(), 1);
        // The new word is not set with the code of the bare "o".
        let mut d = d;
        let hit = find_on_page(&g, "Stöffler")[0];
        replace_text(&mut d, 1, hit, "Hörz").unwrap();
        let text = page_text(&d, 1);
        assert!(text.contains("Hörz and Grüneisen") && !text.contains('¨'), "{text}");
    }

    #[test]
    fn a_superscript_over_a_subscript_is_not_mixed_with_it() {
        let read = |c: &str| page_text(&page(c, courier()), 1).trim().to_string();
        // Courier is 0.6 of its size wide: 4 letters of 10 pt end at 124.
        let two = |base: &str, x: f64, up: &str, low: &str| read(&format!("BT /F1 10 Tf 1 0 0 1 100 700 Tm ({base}) Tj /F1 6 Tf 1 0 0 1 {x} 704 Tm ({up}) Tj 1 0 0 1 {x} 698 Tm ({low}) Tj ET"));
        assert_eq!(two("0.56", 124.0, "+0.58", "-0.43"), "0.56+0.58-0.43");
        assert_eq!(two("dG", 112.0, "ex", "amp"), "dGexamp");
        assert_eq!(two("R", 106.0, "3", "ij"), "Rij3");
        assert_eq!(two("K", 106.0, "Fe-Mg", "D"), "KDFe-Mg");
        assert_eq!(two("(x)", 118.0, "7", "3"), "(x)73");
        // No space after the shorter one.
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 100 700 Tm (A) Tj /F1 6 Tf 1 0 0 1 106 704 Tm (-1) Tj 1 0 0 1 106 698 Tm (diff) Tj /F1 10 Tf 1 0 0 1 120.5 700 Tm (d) Tj ET"), "Adiff-1d");
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 100 700 Tm (A) Tj /F1 6 Tf 1 0 0 1 106 704 Tm (diff) Tj 1 0 0 1 106 698 Tm (i) Tj /F1 10 Tf 1 0 0 1 120.5 700 Tm (d) Tj ET"), "Aidiffd");
        assert_eq!(two("SO", 112.0, "2-", "4"), "SO42-");
        // One after the other they keep their places.
        assert_eq!(read("BT /F1 10 Tf 1 0 0 1 100 700 Tm (H) Tj /F1 6 Tf 1 0 0 1 106 698 Tm (2) Tj 1 0 0 1 109.6 704 Tm (a) Tj ET"), "H2a");
    }

    #[test]
    fn small_digits_stay_with_their_line() {
        // "KAlSi3O8 at 10⁻⁶ or 45.2¹ of 3He" (Courier: 6 a letter at 10 pt, 3.6 at 6 pt), with
        // the lowered digits so low, and the raised so high, that they make lines of their own.
        let at = |t: &str, x: f64, up: f64, size: f64| format!("1 0 0 1 {x} {} Tm /F1 {size} Tf ({t}) Tj ", 700.0 + up);
        let s = [
            at("KAlSi", 72.0, 0.0, 10.0), at("3", 102.0, -4.0, 6.0), at("O", 105.6, 0.0, 10.0), at("8", 111.6, -4.0, 6.0), at("at 10", 121.2, 0.0, 10.0), at("-6", 151.2, 5.5, 6.0),
            at("or 45.2", 164.4, 0.0, 10.0), at("1", 206.4, 5.5, 6.0), at("of", 216.0, 0.0, 10.0), at("3", 234.0, 5.5, 6.0), at("He", 237.6, 0.0, 10.0),
        ];
        let d = page(&format!("BT {} ET", s.concat()), courier());
        assert_eq!(page_text(&d, 1).trim(), "KAlSi3O8 at 10⁻⁶ or 45.2¹ of 3He");
        let g = page_glyphs(&d, 1).unwrap();
        assert_eq!(find_on_page(&g, "KAlSi3O8").len(), 1);
        for q in ["10-6", "10⁻⁶"] {
            assert_eq!(crate::inspect::search_text(&d, q, 5).len(), 1, "{q}");
            assert_eq!(find_on_page(&g, q).len(), 1, "{q}");
        }
    }

    #[test]
    fn two_columns_under_a_wide_table_are_read_one_after_another() {
        let line = "the olivine grains in this vein are small here and in";
        let mut c = String::from("BT /F1 10 Tf 0 0 0 rg ");
        // Fourteen rows of a table over the whole page, then four lines in two columns.
        for row in 0..14 {
            for col in 0..9 {
                c += &format!("1 0 0 1 {} {} Tm (12.34 wt) Tj ", 40 + col * 55, 740 - row * 12);
            }
        }
        for row in 0..4 {
            for (x, side) in [(40, "left"), (288, "right")] {
                c += &format!("1 0 0 1 {x} {} Tm ({side} {line}) Tj ", 540 - row * 12);
            }
        }
        let doc = page(&(c + "ET"), dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let text: Vec<String> = reading_lines(&page_glyphs(&doc, 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(text.len(), 14 + 8, "{text:?}");
        assert!(text[14..18].iter().all(|l| l.starts_with("left") && !l.contains("right")) && text[18..].iter().all(|l| l.starts_with("right")), "{text:?}");
    }

    #[test]
    fn lines_are_joined_at_hyphens() {
        let join = |a: &str, b: &str| {
            let mut t = a.to_string();
            join_line(&mut t, b);
            t
        };
        assert_eq!(join("the ringwood-", "ite grains"), "the ringwoodite grains");
        for (a, b) in [("at high-", "pressure"), ("Fe-", "rich"), ("olivine-", "bearing rocks"), ("partially-", "melted"), ("in-", "situ analyses"), ("post-", "perovskite")] {
            assert_eq!(join(a, b), format!("{a}{b}"));
        }
        for (a, b) in [("the high-", "lights"), ("metal-", "lurgy"), ("crystal-", "lization"), ("synthe-", "sized"), ("Hein-", "rich"), ("alumino-", "silicate"), ("quartz-", "ite"), ("cor-", "related")] {
            assert_eq!(join(a, b), format!("{}{b}", a.trim_end_matches('-')));
        }
        for (a, b) in [("Wang, J.-", "Y., Li"), ("of β-", "(Mg,Fe)2SiO4"), ("Fe3+-", "rich"), ("Na2O-", "K2O"), ("in the CaO-", "MgO-Al2O3"), ("MgSiO3-", "Mg3Al2Si3O12"), ("Fe-", "Ni metal")] {
            assert_eq!(join(a, b), format!("{a}{b}"));
        }
        for (a, b) in [("of NaAl-", "SiO4"), ("MgSiO3–Mg3Al2-", "Si3O12"), ("(Ca,Na,□)Al-", "Si2O6"), ("Mc-", "Sween, H.")] {
            assert_eq!(join(a, b), format!("{}{b}", a.trim_end_matches('-')));
        }
        assert_eq!(join("analyzed major-", "and minor-element"), "analyzed major- and minor-element");
        assert_eq!(join("in NWA-", "7034"), "in NWA-7034");
        assert_eq!(join("the Fe-", "Ni metal"), "the Fe-Ni metal");
        assert_eq!(join("synthetic E-", "chondrites"), "synthetic E-chondrites");
        assert_eq!(join("not measured -", "see text"), "not measured - see text");
        assert_eq!(join("the vein", "is thin"), "the vein is thin");
        assert_eq!(join("", "The vein"), "The vein");
    }

    /// The acknowledgments beside the references, in letters of the same size on the same lines.
    #[test]
    fn acknowledgments_beside_the_references_are_read_apart() {
        let mut lines: Vec<(f64, f64, String)> = (0..10).map(|i| (190.0, 740.0 - 12.0 * i as f64, format!("text of the page that goes on from the one before it, and that fills the whole line {i}"))).collect();
        for i in 0..12 {
            let y = 580.0 - 10.0 * i as f64;
            if i < 8 {
                lines.push((40.0, y, format!("we thank them all {i}")));
            }
            lines.push((if i % 2 == 0 { 190.0 } else { 200.0 }, y, format!("Author, A. B., and Other, C. ({}). Title of a paper in the list of them", 1990 + i)));
        }
        let mut doc = crate::pages::blank_document(612.0, 792.0);
        let c: String = lines.iter().map(|(x, y, t)| format!("BT /F1 10 Tf {x} {y} Td ({}) Tj ET ", t.replace('(', "\\(").replace(')', "\\)"))).collect();
        let pid = doc.get_pages()[&1];
        doc.add_page_contents(pid, c.into_bytes()).unwrap();
        let font = doc.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        doc.get_dictionary_mut(pid).unwrap().set("Resources", lopdf::dictionary! { "Font" => lopdf::dictionary! { "F1" => font } });
        let g = page_glyphs(&doc, 1).unwrap();
        let read: Vec<String> = reading_lines(&g).into_iter().map(|l| l.text).collect();
        assert!(read[9].ends_with("line 9"), "{read:?}");
        assert_eq!(read[10..18], (0..8).map(|i| format!("we thank them all {i}")).collect::<Vec<_>>());
        assert!(read[18].starts_with("Author, A. B., and Other, C. (1990)"));
    }

    #[test]
    fn two_columns_above_references_in_three_are_read_apart() {
        let mut doc = crate::pages::blank_document(612.0, 792.0);
        let mut c = String::new();
        for i in 0..16 {
            let y = 740 - i * 12;
            // (A heading's space puts the lines of the right column between those of the left one.)
            let low = if (8..14).contains(&i) { y - 6 } else { y };
            c.push_str(&format!("BT /F1 10 Tf 50 {y} Td (upper left text of the paper that runs on, {i}) Tj ET BT /F1 10 Tf 315 {low} Td (upper right text of the paper that runs on, {i}) Tj ET "));
        }
        for i in 0..40 {
            let y = 520 - i * 10;
            for (k, x) in [50, 230, 410].into_iter().enumerate() {
                c.push_str(&format!("BT /F1 8 Tf {x} {y} Td (Author {i}, a paper of {} about rocks in list {k}) Tj ET ", 1950 + i));
            }
        }
        let pid = doc.get_pages()[&1];
        doc.add_page_contents(pid, c.into_bytes()).unwrap();
        let font = doc.add_object(lopdf::dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        doc.get_dictionary_mut(pid).unwrap().set("Resources", lopdf::dictionary! { "Font" => lopdf::dictionary! { "F1" => font } });
        let g = page_glyphs(&doc, 1).unwrap();
        let lines: Vec<String> = reading_lines(&g).into_iter().map(|l| l.text).collect();
        assert_eq!(lines[15], "upper left text of the paper that runs on, 15", "{lines:?}");
        assert_eq!(lines[16], "upper right text of the paper that runs on, 0");
        assert_eq!(lines[32], "Author 0, a paper of 1950 about rocks in list 0");
        assert_eq!(lines[72], "Author 0, a paper of 1950 about rocks in list 1");
    }

    #[test]
    fn three_columns_are_read_one_after_another() {
        // The words of the last two columns start `step` apart: cells of a table when it is wide.
        let read = |step: f64| {
            let mut c = String::from("BT /F1 10 Tf 0 0 0 rg ");
            for row in 0..12 {
                for (col, name) in ["one", "two", "six"].iter().enumerate() {
                    for (k, word) in ["alpha", "bravo", "delta"].iter().enumerate() {
                        let x = 20.0 + col as f64 * 190.0 + k as f64 * if col == 0 { 45.0 } else { step };
                        c += &format!("1 0 0 1 {x} {} Tm ({word}{name}) Tj ", 700 - row * 12);
                    }
                }
            }
            let doc = page(&(c + "ET"), dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
            reading_lines(&page_glyphs(&doc, 1).unwrap()).into_iter().map(|l| l.text).collect::<Vec<_>>()
        };
        let text = read(45.0);
        assert_eq!(text.len(), 36, "{text:?}");
        assert!(text[..12].iter().all(|l| l.contains("one") && !l.contains("two")) && text[12..24].iter().all(|l| l.contains("two") && !l.contains("six")), "{text:?}");
        assert_eq!(read(60.0).len(), 24, "a table beside a column stays in rows");
    }

    #[test]
    fn lines_almost_on_top_of_each_other_are_not_mixed() {
        let d = page("BT 1 0 0 1 72 700 Tm /F1 10 Tf (Here we adopt the gradient) Tj 1 0 0 1 72 698 Tm (estimated by Brown and all) Tj ET", courier());
        assert_eq!(page_text(&d, 1).split_whitespace().collect::<Vec<_>>().join(" "), "Here we adopt the gradient estimated by Brown and all");
        // The bars over a crystal's indices stay with them.
        let d = page("BT 1 0 0 1 72 700 Tm /F1 10 Tf (1013 1012 1011 1120) Tj 1 0 0 1 72 702 Tm (--- --- --- ---) Tj ET", courier());
        assert_eq!(page_text(&d, 1).lines().filter(|l| !l.trim().is_empty()).count(), 1);
        // Drawn twice to look bold: one line.
        let d = page("BT 1 0 0 1 72 700 Tm /F1 10 Tf (Results and discussion) Tj 1 0 0 1 72.3 698.8 Tm (Results and discussion) Tj ET", courier());
        assert_eq!(page_text(&d, 1).lines().filter(|l| !l.trim().is_empty()).count(), 1);
    }

    #[test]
    fn a_smaller_number_stays_in_its_line() {
        // The left column stands 3 pt higher; the "1." of the caption is set smaller than its words.
        let at = |t: &str, x: f64, y: f64, size: f64| format!("1 0 0 1 {x} {y} Tm /F1 {size} Tf ({t}) Tj ");
        let s = [at("in the melt.", 72.0, 703.5, 10.0), at("Fig.", 200.0, 700.0, 10.0), at("1.", 226.0, 699.5, 8.0), at("Dependence", 240.0, 700.0, 10.0)];
        let d = page(&format!("BT {} ET", s.concat()), courier());
        assert!(page_text(&d, 1).contains("Fig. 1. Dependence"), "{}", page_text(&d, 1));
    }

    #[test]
    fn maths_letters_are_plain_letters() {
        let plain = |s: &str| s.chars().map(plain_letter).collect::<String>();
        assert_eq!(plain("𝑇 𝑎𝑧 𝐀𝐙 ℎ 𝜇m 𝛼𝜔 𝛀 𝜕 𝟎𝟗 𝝈"), "T az AZ h μm αω Ω ∂ 09 σ");
        assert_eq!(plain("T µ ∑ é"), "T µ ∑ é");
    }

    #[test]
    fn accented_letters_by_their_glyph_names() {
        let read = |n: &str| glyph_name_to_text(n.as_bytes());
        assert_eq!(["odieresis", "Eacute", "scaron", "Oslash", "udieresis", "aring"].map(|n| read(n).unwrap()).concat(), "öÉšØüå");
        assert_eq!((read("dieresis").as_deref(), read("c173"), read("xacute")), (Some("¨"), None, None));
        // Small capitals drawn with capitals' codes.
        let d = page("BT /F1 10 Tf 72 700 Td (F) Tj /Span << /ActualText (igure) >> BDC (IGURE) Tj EMC ET", courier());
        assert_eq!(page_text(&d, 1).trim(), "Figure");
    }

    #[test]
    fn a_word_broken_at_a_line_end_is_found() {
        let d = page("BT /F1 10 Tf 72 700 Td (veins of ringwood-) Tj 0 -12 Td (ite and Fe-) Tj 0 -12 Td (rich olivine, well-known) Tj ET", courier());
        let g = page_glyphs(&d, 1).unwrap();
        // Marked on both lines; a hyphen of its own is still one.
        assert_eq!((find_on_page(&g, "ringwoodite").len(), find_on_page(&g, "Fe-rich").len(), find_on_page(&g, "wellknown").len()), (2, 2, 0));
        let count = |q: &str| crate::inspect::search_text(&d, q, 10).len();
        assert_eq!((count("ringwoodite"), count("Fe-rich"), count("wellknown"), count("olivine")), (1, 1, 0, 1));
    }

    #[test]
    fn a_word_is_not_found_across_a_space() {
        let d = page("BT /F1 10 Tf 72 700 Td (crystal structure of crystals, speci fi c) Tj 0 -12 Td (A B S T R A C T sample sizes) Tj ET", courier());
        let g = page_glyphs(&d, 1).unwrap();
        let n = |q: &str| find_on_page(&g, q).len();
        // (A space of the query need not be on the page: some files leave them out.)
        assert_eq!((n("crystals"), n("samples"), n("crystal structure"), n("crystal s")), (1, 0, 1, 2));
        // Spaces that only the page has inside a word do not hide it.
        assert_eq!((n("specific"), n("abstract")), (1, 1));
    }

    #[test]
    fn ligatures_read_as_letters() {
        let named = |names: Vec<Object>| {
            let mut f = courier();
            f.set("Encoding", dictionary! { "Type" => "Encoding", "Differences" => names });
            f
        };
        let d = page("BT /F1 10 Tf 100 700 Td (signi\\002cant) Tj ET", named(vec![2.into(), "fi".into()]));
        assert_eq!(page_text(&d, 1).trim(), "significant");
        assert_eq!(find_on_page(&page_glyphs(&d, 1).unwrap(), "significant").len(), 1);
        let d = page("BT /F1 10 Tf 100 700 Td (signi\\002cant) Tj ET", named(vec![2.into(), "uniFB01".into()]));
        assert_eq!(page_text(&d, 1).trim(), "significant");
        // A space that takes no room after it is none ("signifi cant"); a real one stays.
        for (back, read) in [(600, "significant"), (0, "signifi cant")] {
            let d = page(&format!("BT /F1 10 Tf 100 700 Td [(signi\\002 ) {back} (cant)] TJ ET"), named(vec![2.into(), "fi".into()]));
            assert_eq!(page_text(&d, 1).trim(), read);
        }
        // Matplotlib numbers its glyphs; that is no text.
        let d = page("BT /F1 10 Tf 100 700 Td (10) Tj ET", named(vec![48.into(), "uni00000013".into(), "uni00000014".into()]));
        assert_eq!(page_text(&d, 1).trim(), "10");
        // LaTeX fonts name their codes in the font program.
        let mut d = page("BT /F1 10 Tf 100 700 Td (di\\013erent) Tj ET", courier());
        let file = d.add_object(Stream::new(dictionary! {}, b"%!PS\n/Encoding 256 array\ndup 11/ff put\nreadonly def\ncurrentfile eexec".to_vec()));
        let desc = d.add_object(dictionary! { "Type" => "FontDescriptor", "FontFile" => file });
        for o in d.objects.values_mut() {
            if let Object::Dictionary(f) = o {
                if f.get(b"BaseFont").is_ok_and(|b| b.as_name().is_ok_and(|n| n == b"Courier")) {
                    f.set("FontDescriptor", desc);
                }
            }
        }
        assert_eq!(page_text(&d, 1).trim(), "different");
        // Google Docs: the character is only in the marked text around it.
        let d = page("BT /F1 10 Tf 100 700 Td (speci) Tj /Span << /ActualText (fi) >> BDC (\\000) Tj EMC (c) Tj ET", courier());
        assert_eq!(page_text(&d, 1).trim(), "specific");
    }

    /// A landscape table: the text runs up the page, and the page is turned to read it.
    #[test]
    fn replacing_on_a_page_turned_sideways() {
        let mut d = page("BT /F1 10 Tf 0 1 -1 0 300 100 Tm (sorted by increasing weight) Tj ET", courier());
        let pid = d.get_pages()[&1];
        d.get_object_mut(pid).unwrap().as_dict_mut().unwrap().set("Rotate", 90);
        let at = |d: &Document, w: &str| find_on_page(&page_glyphs(d, 1).unwrap(), w)[0];
        let old = at(&d, "increasing");
        let mut e = d.clone();
        replace_text(&mut d, 1, old, "falling").unwrap();
        replace_paragraph(&mut e, 1, old, "falling").unwrap();
        for d in [d, e] {
            let new = at(&d, "falling");
            assert!((new[1] - old[1]).abs() < 0.5 && (new[0] - old[0]).abs() < 3.0, "{old:?} {new:?}");
            assert_eq!(page_text(&d, 1).trim(), "sorted by falling weight");
        }
    }

    #[test]
    fn replacing_a_word_keeps_the_highlight_on_it() {
        let mut d = page("BT /F1 10 Tf 100 700 Td (melts incongruently) Tj ET", courier());
        let hit = find_on_page(&page_glyphs(&d, 1).unwrap(), "incongruently")[0];
        let pid = d.get_pages()[&1];
        let note = d.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Highlight", "Rect" => hit.map(|v| Object::Real(v as f32)).to_vec() });
        d.get_object_mut(pid).unwrap().as_dict_mut().unwrap().set("Annots", vec![note.into()]);
        let notes = |d: &Document| d.get_dictionary(pid).unwrap().get(b"Annots").and_then(Object::as_array).map_or(0, Vec::len);
        replace_text(&mut d, 1, hit, "congruently").unwrap();
        assert!(page_text(&d, 1).contains("congruently") && notes(&d) == 1);
        let hit = find_on_page(&page_glyphs(&d, 1).unwrap(), "congruently");
        redact(&mut d, 1, &hit, None).unwrap();
        assert_eq!(notes(&d), 0);
        // Two highlighted lines whose box reaches over a word that is not highlighted.
        let mut d = page("BT /F1 10 Tf 100 700 Td (first line) Tj 0 -14 Td (second line) Tj ET", courier());
        let pid = d.get_pages()[&1];
        let line = |y: i64, x0: i64, x1: i64| [x0, y + 9, x1, y + 9, x0, y - 2, x1, y - 2].map(Object::from);
        let quads: Vec<Object> = line(700, 100, 160).into_iter().chain(line(686, 142, 166)).collect();
        let note = d.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Highlight", "Rect" => vec![100.into(), 684.into(), 166.into(), 709.into()], "QuadPoints" => quads });
        d.get_object_mut(pid).unwrap().as_dict_mut().unwrap().set("Annots", vec![note.into()]);
        for (word, left) in [("second", 1), ("first", 0)] {
            let hit = find_on_page(&page_glyphs(&d, 1).unwrap(), word);
            redact(&mut d, 1, &hit, None).unwrap();
            assert_eq!(notes(&d), left, "{word}");
        }
    }

    /// Longer words do not run over the next one.
    #[test]
    fn a_longer_replacement_fits_before_the_next_word() {
        let mut d = page("BT /F1 10 Tf 100 700 Td (shock ice melts) Tj ET", courier());
        let hit = find_on_page(&page_glyphs(&d, 1).unwrap(), "ice")[0];
        replace_text(&mut d, 1, hit, "WATER").unwrap();
        assert_eq!(page_text(&d, 1).trim(), "shock WATER melts");
    }

    /// Tight lines: the space above a letter reaches into the line above, which must stay.
    #[test]
    fn redacting_leaves_the_neighbouring_lines() {
        let mut d = page("BT /F1 10 Tf 100 700 Td (above) Tj 0 -8.5 Td (secret) Tj 0 -8.5 Td (below) Tj ET", courier());
        let hit = find_on_page(&page_glyphs(&d, 1).unwrap(), "secret");
        redact(&mut d, 1, &hit, None).unwrap();
        let t = page_text(&d, 1);
        assert!(t.contains("above") && t.contains("below") && !t.contains("secret"), "{t}");
    }

    /// Redacting a word on a scanned page blanks that word's pixels and nothing else. (The
    /// whole page picture used to be taken out.)
    #[test]
    fn redacting_part_of_a_scan_keeps_the_rest() {
        // 64 x 64 pixels drawn at 640 x 640 pt: dark squares at pixels 10..20 and 40..50.
        let (w, h) = (64usize, 64usize);
        let dark = |x: usize, y: usize| (10..20).contains(&y) && ((10..20).contains(&x) || (40..50).contains(&x));
        let gray: Vec<u8> = (0..w * h).map(|i| if dark(i % w, i / w) { 0 } else { 255 }).collect();
        let bits = |one: u8| gray.chunks(8).map(|c| c.iter().fold(0u8, |a, v| a << 1 | (*v == one) as u8)).collect::<Vec<u8>>();
        let mut enc = fax::encoder::Encoder::new(fax::VecWriter::new());
        for r in gray.chunks(w) {
            enc.encode_line(r.iter().map(|v| if *v == 0 { fax::Color::Black } else { fax::Color::White }), w as u16).unwrap();
        }
        let g4 = enc.finish().unwrap().finish();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95).encode(&gray, 64, 64, image::ExtendedColorType::L8).unwrap();
        let base = || dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 64, "Height" => 64 };
        let with = |mut d: Dictionary, more: Dictionary, data: &[u8]| {
            d.extend(&more);
            Stream::new(d, data.to_vec())
        };
        let hex = |b: &[u8]| (b.iter().map(|v| format!("{v:02x}")).collect::<String>() + ">").into_bytes();
        let g4_parms = dictionary! { "K" => -1, "Columns" => 64 };
        let images = [
            ("G4", with(base(), dictionary! { "BitsPerComponent" => 1, "ColorSpace" => "DeviceGray", "Filter" => "CCITTFaxDecode", "DecodeParms" => g4_parms.clone() }, &g4)),
            ("G4 as text", with(base(), dictionary! { "BitsPerComponent" => 1, "ColorSpace" => "DeviceGray", "Filter" => vec!["ASCIIHexDecode".into(), "CCITTFaxDecode".into()], "DecodeParms" => vec![Object::Null, g4_parms.clone().into()] }, &hex(&g4))),
            ("JPEG as text", with(base(), dictionary! { "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray", "Filter" => vec!["ASCIIHexDecode".into(), "DCTDecode".into()] }, &hex(&jpeg))),
            ("G4 mask", with(base(), dictionary! { "BitsPerComponent" => 1, "ImageMask" => true, "Filter" => "CCITTFaxDecode", "DecodeParms" => g4_parms }, &g4)),
            ("JPEG", with(base(), dictionary! { "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray", "Filter" => "DCTDecode" }, &jpeg)),
            ("gray", with(base(), dictionary! { "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray" }, &gray)),
            ("bits", with(base(), dictionary! { "BitsPerComponent" => 1, "ColorSpace" => "DeviceGray" }, &bits(255))),
            ("bits turned round", with(base(), dictionary! { "BitsPerComponent" => 1, "ColorSpace" => "DeviceGray", "Decode" => vec![1.into(), 0.into()] }, &bits(0))),
            ("mask turned round", with(base(), dictionary! { "ImageMask" => true, "Decode" => vec![1.into(), 0.into()] }, &bits(0))),
            ("palette", with(base(), dictionary! { "BitsPerComponent" => 1, "ColorSpace" => vec!["Indexed".into(), "DeviceGray".into(), 1.into(), Object::string_literal(vec![255u8, 0])] }, &bits(0))),
        ];
        for (what, image) in images {
            // Drawn directly, inside two forms, and written into the page itself.
            for place in ["page", "form", "inline"] {
                let mut d = doc();
                let pid = d.get_pages()[&1];
                let (mut ops, mut res) = (b"640 0 0 640 0 0 cm /Im Do".to_vec(), dictionary! {});
                if place == "inline" {
                    ops = Content { operations: vec![Operation::new("cm", [640, 0, 0, 640, 0, 0].map(Object::from).to_vec()), Operation::new("BI", vec![Object::Stream(image.clone())])] }.encode().unwrap();
                } else {
                    let id = d.add_object(image.clone());
                    res.set("XObject", dictionary! { "Im" => id });
                }
                if place == "form" {
                    for _ in 0..2 {
                        let f = d.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 640.into(), 640.into()], "Resources" => res.clone() }, ops));
                        (ops, res) = (b"/Im Do".to_vec(), dictionary! { "XObject" => dictionary! { "Im" => f } });
                    }
                }
                let c = d.add_object(Stream::new(dictionary! {}, ops));
                let page = d.get_dictionary_mut(pid).unwrap();
                page.set("Contents", c);
                page.set("Resources", res);
                let shot = |d: &Document| crate::render::RenderSnapshot::from_document(d).unwrap().render_page(1, 1.0).unwrap();
                let at = |p: &crate::render::RenderedPage, x: usize, y: usize| p.rgba[(y * p.width as usize + x) * 4];
                // The page is 792 pt high, so pixel row 15 of the picture is at 792 - 640 + 150.
                let (left, right, y) = (150, 450, 302);
                let before = shot(&d);
                assert!(at(&before, left, y) < 60 && at(&before, right, y) < 60, "{what} in {place}: {} {}", at(&before, left, y), at(&before, right, y));
                for (n, (area, l, r)) in [([95.0, 430.0, 205.0, 545.0], 255, 0), ([395.0, 430.0, 505.0, 545.0], 255, 255)].into_iter().enumerate() {
                    let rep = redact(&mut d, 1, &[area], None).unwrap();
                    assert_eq!((rep.images, rep.images_removed), (1, 0), "{what} in {place}, area {n}");
                    let after = shot(&d);
                    assert!(at(&after, left, y).abs_diff(l) < 12 && at(&after, right, y).abs_diff(r) < 12, "{what} in {place}, area {n}");
                    assert!(at(&after, 300, y) > 240, "{what} in {place}, area {n}");
                }
                // Nothing of the old picture stays in the file.
                let old = &image.content;
                assert!(!d.objects.values().any(|o| o.as_stream().is_ok_and(|s| s.content == *old)), "{what} in {place}");
            }
        }
    }

    #[test]
    fn text_inside_nested_forms_is_redacted_too() {
        let mut d = doc();
        let pid = d.get_pages()[&1];
        let page = d.get_dictionary(pid).unwrap().clone();
        let mut inner = page.get(b"Contents").unwrap().as_reference().unwrap();
        let mut res = page.get(b"Resources").unwrap().as_dict().unwrap().clone();
        for _ in 0..2 {
            let mut s = d.get_object(inner).unwrap().as_stream().unwrap().clone();
            s.dict.extend(&dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Resources" => res.clone() });
            let f = d.add_object(s);
            res = dictionary! { "XObject" => dictionary! { "F" => f } };
            inner = d.add_object(Stream::new(dictionary! {}, b"/F Do".to_vec()));
        }
        let p = d.get_dictionary_mut(pid).unwrap();
        p.set("Contents", inner);
        p.set("Resources", res);
        assert!(page_text(&d, 1).contains("Secret olivine"));
        redact(&mut d, 1, &[[90.0, 690.0, 160.0, 720.0]], None).unwrap();
        let t = page_text(&d, 1);
        assert!(!t.contains("Secret") && t.contains("olivine") && t.contains("data"), "{t}");
    }

    /// A figure cut out of a whole page: the rest of that page is not read, but redaction finds it.
    #[test]
    fn text_cropped_away_from_a_figure_is_not_read() {
        let mut d = doc();
        let pid = d.get_pages()[&1];
        let res = d.get_dictionary(pid).unwrap().get(b"Resources").unwrap().as_dict().unwrap().clone();
        let text = b"BT /F1 10 Tf 100 700 Td (Fig label) Tj 0 -300 Td (mail a.b@example.org) Tj ET".to_vec();
        let form = |b: [i64; 4]| dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => b.map(Object::from).to_vec(), "Resources" => res.clone() };
        for (frame, content) in [([90, 690, 200, 720], "/F Do"), ([0, 0, 612, 792], "q 90 690 110 30 re W n /F Do Q")] {
            let f = d.add_object(Stream::new(form(frame), text.clone()));
            let c = d.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
            let p = d.get_dictionary_mut(pid).unwrap();
            p.set("Contents", c);
            p.set("Resources", dictionary! { "XObject" => dictionary! { "F" => f } });
            assert_eq!(page_text(&d, 1).trim(), "Fig label", "{content}");
            let hits = crate::patterns::find_pattern(&d, crate::patterns::Pattern::Email);
            assert_eq!(hits.len(), 1, "{content}");
            redact(&mut d, 1, &hits[0].rects, None).unwrap();
            assert!(crate::patterns::find_pattern(&d, crate::patterns::Pattern::Email).is_empty(), "{content}");
            assert_eq!(page_text(&d, 1).trim(), "Fig label", "{content}");
        }
        // A clip ends with its "Q", and one that is no rectangle is not followed.
        for content in ["q 0 0 9 9 re W n Q BT /F1 10 Tf 100 700 Td (seen) Tj ET", "0 0 m 9 0 l 9 9 l h W n BT /F1 10 Tf 100 700 Td (seen) Tj ET"] {
            let c = d.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
            let p = d.get_dictionary_mut(pid).unwrap();
            p.set("Contents", c);
            p.set("Resources", res.clone());
            assert_eq!(page_text(&d, 1).trim(), "seen", "{content}");
        }
    }

    /// Replacing a word of a scan's hidden text layer writes text that can be seen.
    #[test]
    fn replacing_hidden_text_shows_the_new_word() {
        let mut d = doc();
        let pid = d.get_pages()[&1];
        let c = d.add_object(Stream::new(dictionary! {}, b"BT 3 Tr /F1 20 Tf 100 700 Td (Secret olivine) Tj ET".to_vec()));
        d.get_dictionary_mut(pid).unwrap().set("Contents", c);
        replace_text(&mut d, 1, [90.0, 690.0, 160.0, 720.0], "Secrets").unwrap();
        let shown: String = page_glyphs(&d, 1).unwrap().iter().filter(|g| !g.invisible).map(|g| g.text.as_str()).collect();
        assert_eq!(shown, "Secrets");
    }

    #[test]
    fn glyph_positions_follow_text_state() {
        let d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        assert_eq!(g.iter().map(|g| g.text.as_str()).collect::<String>(), "Secret olivinePublicdata");
        // "S" starts at x=100, baseline 700; Helvetica S is 667/1000 em wide.
        assert!((g[0].bbox[0] - 100.0).abs() < 0.01 && (g[0].bbox[2] - 113.34).abs() < 0.01);
        assert!(g[0].bbox[1] < 700.0 && g[0].bbox[3] > 710.0);
        // TJ adjustment of -250 moves "data" right by 5 pt.
        let p_end = g[19].bbox[2]; // last glyph of "Public"
        assert!((g[20].bbox[0] - p_end - 5.0).abs() < 0.01, "{} vs {}", g[20].bbox[0], p_end);

        let lines = text_in_rect(&g, [0.0, 660.0, 612.0, 720.0]);
        assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Secret olivine", "Public data"]);
        assert_eq!(find_on_page(&g, "OLIVINE").len(), 1);
        assert_eq!(find_on_page(&g, "public data").len(), 1);
    }

    #[test]
    fn tounicode_maps_are_read_leniently() {
        // Sections on one line, a range with an array, a pair of surrogates, text around them.
        let m = to_unicode_map(b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /x def\n1 begincodespacerange <01> <5b> endcodespacerange\n2 beginbfrange\n<01> <02> <0041>\n<10> <11> [<0066 0069> <D835 DC00>]\nendbfrange 1 beginbfchar <0003> <0020> endbfchar endcmap");
        let at = |c: u32| m.get(c).unwrap_or_default();
        assert_eq!((at(1).as_str(), at(2).as_str(), at(0x10).as_str(), at(0x11).as_str(), at(3).as_str()), ("A", "B", "fi", "\u{1D400}", " "));
        assert_eq!(m.get(9), None);
    }

    #[test]
    fn tounicode_and_glyph_names_win_over_a_lost_encoding() {
        // One glyph name lopdf does not know (/C223) costs it the whole /Differences.
        let mut d = doc();
        let cmap = d.add_object(Stream::new(dictionary! {}, b"1 beginbfchar <01> <0066> endbfchar".to_vec()));
        let font = d.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "ToUnicode" => cmap,
            "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => vec![1.into(), "C223".into(), "r".into(), "o".into(), "m".into()] },
        });
        let f = load_font(&d, d.get_dictionary(font).unwrap());
        assert_eq!([1u8, 2, 3, 4].iter().map(|b| f.decode(&[*b])).collect::<String>(), "from");
    }

    #[test]
    fn a_glyph_far_off_the_page_does_not_stall_the_column_scan() {
        // From a damaged paper: one coordinate of 1e15 made the search for the gutter run
        // for ever (it stepped across the text width one point at a time).
        let mut d = doc();
        let c = d.add_object(Stream::new(dictionary! {}, b"BT /F1 20 Tf 100 700 Td (near) Tj 1000000000000000 0 Td (far) Tj ET".to_vec()));
        let page = d.page_iter().next().unwrap();
        d.get_dictionary_mut(page).unwrap().set("Contents", c);
        assert!(page_text(&d, 1).contains("near"));
    }

    #[test]
    fn a_tight_justified_line_keeps_its_spaces() {
        // Word spacing of -2.4 pt at 20 pt leaves a word gap of 0.16 em: under the visible-gap
        // limit, but the file has a space there.
        let mut d = doc();
        let c = d.add_object(Stream::new(dictionary! {}, b"BT /F1 20 Tf -2.4 Tw 100 700 Td (site population and the unit) Tj ET".to_vec()));
        let page = d.page_iter().next().unwrap();
        d.get_dictionary_mut(page).unwrap().set("Contents", c);
        assert_eq!(page_text(&d, 1).trim(), "site population and the unit");
    }

    #[test]
    fn two_columns_read_left_then_right() {
        let mut d = Document::with_version("1.7");
        let pages_id = d.new_object_id();
        let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let mut c = String::from("BT /F1 16 Tf 72 740 Td (A full width title across the page) Tj ET ");
        for i in 0..6 {
            let y = 700 - i * 14;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (left{i} words) Tj ET BT /F1 10 Tf 320 {y} Td (right{i} words) Tj ET "));
        }
        let cs = d.add_object(Stream::new(dictionary! {}, c.into_bytes()));
        let page = d.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => cs,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        d.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        d.trailer.set("Root", cat);
        let lines: Vec<String> = reading_lines(&page_glyphs(&d, 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(lines[0], "A full width title across the page");
        assert_eq!(&lines[1..4], ["left0 words", "left1 words", "left2 words"]);
        assert_eq!(lines[7], "right0 words");
        // Dragging from "words" on left4 to "right0" continues down the left column, then into the right one.
        let g = page_glyphs(&d, 1).unwrap();
        let sel: Vec<String> = {
            let at = |t: &str, y: f64| g.iter().find(|x| x.text == t && (x.bbox[1] - y).abs() < 4.0 && (x.bbox[0] < 300.0) == (t != "i")).map(|x| ((x.bbox[0] + x.bbox[2]) / 2.0, (x.bbox[1] + x.bbox[3]) / 2.0)).unwrap();
            select_between(&g, at("w", 644.0), at("i", 698.0))
        }.into_iter().map(|l| l.text).collect();
        assert_eq!(sel, ["words", "left5 words", "ri"], "{sel:?}");
        // A drag within one line selects just that part.
        let sel: Vec<String> = select_between(&g, (72.0, 703.0), (88.0, 703.0)).into_iter().map(|l| l.text).collect();
        assert_eq!(sel, ["left0"]);
    }

    #[test]
    fn running_heads_and_feet_stay_out_of_the_columns() {
        let put = |x: i32, y: i32, t: &str| format!("BT /F1 10 Tf {x} {y} Td ({t}) Tj ET ");
        let mut c = put(72, 760, "Rade et al") + &put(430, 760, "Fibrinogen in serum");
        for i in 0..8 {
            let y = 720 - i * 14;
            c += &(put(72, y, &format!("left{i} words")) + &put(320, y, &format!("right{i} words")));
        }
        // The left column one line longer: that line is text.
        let text = |c: &str| reading_lines(&page_glyphs(&page_of(c.to_string()), 1).unwrap()).into_iter().map(|l| l.text).collect::<Vec<_>>();
        let whole = text(&(c.clone() + &put(72, 40, "https://doi.org/10.1000/1") + &put(460, 40, "Vol 30")));
        assert_eq!(whole[..3], ["Rade et al", "Fibrinogen in serum", "left0 words"], "{whole:?}");
        assert_eq!(whole[9..11], ["left7 words", "right0 words"]);
        assert_eq!(whole[18..], ["https://doi.org/10.1000/1", "Vol 30"]);
        let longer = text(&(c.clone() + &put(72, 594, "where x is the")));
        assert_eq!(longer[10..12], ["where x is the", "right0 words"], "{longer:?}");
        let numbered = text(&(c + &put(72, 40, "118")));
        assert_eq!(numbered.last().unwrap(), "118");
    }

    fn page_of(content: String) -> Document {
        let mut d = Document::with_version("1.7");
        let pages_id = d.new_object_id();
        let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let cs = d.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page = d.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => cs,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        d.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        d.trailer.set("Root", cat);
        d
    }

    #[test]
    fn first_page_columns_under_a_long_abstract() {
        // 20 full-width abstract lines over 12 two-column lines: the columns are still read one after the other.
        let mut c = String::new();
        for i in 0..20 {
            c.push_str(&format!("BT /F1 10 Tf 72 {} Td (abstract line {i} runs all the way across the page from margin to margin) Tj ET ", 760 - i * 12));
        }
        for i in 0..12 {
            let y = 480 - i * 12;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (left column body text line {i} here) Tj ET BT /F1 10 Tf 320 {y} Td (right column text line {i} here too) Tj ET "));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(lines[20], "left column body text line 0 here", "{lines:?}");
        assert_eq!(lines[32], "right column text line 0 here too");
    }

    #[test]
    fn columns_of_a_scan_set_close_together_are_read_apart() {
        let mut c = String::new();
        for i in 0..14 {
            let y = 700 - i * 12;
            // (Two lines of the left column reach nearly to the right one.)
            let x = if i == 5 || i == 9 { 175 } else { 165 };
            c.push_str(&format!("BT /F1 10 Tf {x} {y} Td (left body text line {i:02} here) Tj ET BT /F1 10 Tf 300 {y} Td (right body text line {i:02} here) Tj ET "));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!((lines.len(), lines[5].as_str(), lines[23].as_str()), (28, "left body text line 05 here", "right body text line 09 here"), "{lines:?}");
    }

    #[test]
    fn references_in_four_columns_stand_under_text_in_two() {
        let mut c = String::new();
        for i in 0..8 {
            let y = 740 - i * 12;
            c.push_str(&format!("BT /F1 10 Tf 40 {y} Td (left body text line {i:02} that is as wide as its column) Tj ET BT /F1 10 Tf 310 {y} Td (right body text line {i:02} that is as wide as its column) Tj ET "));
        }
        for i in 0..14 {
            let y = 620 - i * 10;
            for (k, x) in [40, 175, 310, 445].iter().enumerate() {
                c.push_str(&format!("BT /F1 7 Tf {x} {y} Td (part {k} reference line {i:02} is here now) Tj ET "));
            }
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!((lines.len(), &lines[7][..22], &lines[8][..24], &lines[22][..24], &lines[36][..23], &lines[44][..24]), (72, "left body text line 07", "part 0 reference line 00", "part 1 reference line 00", "right body text line 00", "part 2 reference line 00"), "{lines:#?}");
    }

    #[test]
    fn article_info_sidebar_is_read_apart_from_the_abstract() {
        let mut c = String::from("BT /F1 14 Tf 72 760 Td (A title that runs across the whole width of the first page) Tj ET ");
        for i in 0..8 {
            let y = 720 - i * 12;
            if i < 5 {
                c.push_str(&format!("BT /F1 8 Tf 72 {y} Td (Keyword {i}) Tj ET "));
            }
            c.push_str(&format!("BT /F1 10 Tf 200 {y} Td (abstract line {i} runs on to the right margin of the page) Tj ET "));
        }
        // A sign of a larger font, level with the keyword beside it rather than with its own line.
        c.push_str("BT /F1 10 Tf 200 640 Td (the shock pressure was low ) Tj /F1 14 Tf (<) Tj /F1 10 Tf ( 20 GPa in all of these) Tj ET BT /F1 8 Tf 72 643 Td (Editor) Tj ET ");
        for i in 0..12 {
            let y = 580 - i * 12;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (left column body text line {i} here) Tj ET BT /F1 10 Tf 320 {y} Td (right column text line {i} here too) Tj ET "));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(&lines[1..8], ["Keyword 0", "Keyword 1", "Keyword 2", "Keyword 3", "Keyword 4", "Editor", "abstract line 0 runs on to the right margin of the page"], "{lines:?}");
        assert!(lines.iter().any(|l| l == "the shock pressure was low < 20 GPa in all of these"), "{lines:?}");
        assert_eq!(lines[16], "left column body text line 0 here");
    }

    #[test]
    fn words_set_letter_by_letter_are_put_together() {
        let mut c = String::from("BT /F1 10 Tf 3 Tc 72 700 Td (TABLE) Tj 0 Tc 48 0 Td (1 Olivine) Tj ET ");
        c.push_str("BT /F1 10 Tf 3 Tc 72 680 Td (article) Tj 55 0 Td (info) Tj ET ");
        // The heads of columns stay apart.
        for (i, h) in ["A", "B", "C", "D", "E", "F"].iter().enumerate() {
            c.push_str(&format!("BT /F1 10 Tf {} 660 Td ({h}) Tj ET ", 72 + i * 40));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(lines, ["TABLE 1 Olivine", "article info", "A B C D E F"]);
    }

    #[test]
    fn table_rows_on_a_single_column_page_stay_rows() {
        let mut c = String::new();
        for i in 0..10 {
            c.push_str(&format!("BT /F1 10 Tf 72 {} Td (paragraph line {i} runs all the way across the page from margin to margin) Tj ET ", 760 - i * 12));
        }
        for i in 0..10 {
            let y = 600 - i * 12;
            c.push_str(&format!("BT /F1 10 Tf 72 {y} Td (Sample{i}) Tj ET BT /F1 10 Tf 330 {y} Td (12.{i}) Tj ET "));
        }
        let lines: Vec<String> = reading_lines(&page_glyphs(&page_of(c), 1).unwrap()).into_iter().map(|l| l.text).collect();
        assert_eq!(lines[10], "Sample0 12.0", "{lines:?}");
    }

    #[test]
    fn replace_text_swaps_words() {
        let mut d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        let word = [g[0].bbox[0] - 1.0, g[0].bbox[1], g[5].bbox[2] + 1.0, g[0].bbox[3]];
        assert_eq!(replace_text(&mut d, 1, word, "Public").unwrap(), 6);
        let lines = text_in_rect(&page_glyphs(&d, 1).unwrap(), [0.0, 690.0, 612.0, 720.0]);
        assert_eq!(lines[0].text, "Public olivine");
    }

    #[test]
    fn replacement_reuses_the_documents_font_when_it_can() {
        let original = page_glyphs(&doc(), 1).unwrap()[0].font.unwrap();
        let font_of = |d: &Document, word: &str| {
            let g = page_glyphs(d, 1).unwrap();
            let first = word.chars().next().unwrap().to_string();
            g.iter().filter(|g| g.text == first && g.bbox[1] > 690.0 && g.bbox[0] < 120.0).map(|g| g.font).next().flatten()
        };
        // Every letter of "live oil" is already shown in the page's font.
        let mut d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        let word = [g[0].bbox[0] - 1.0, g[0].bbox[1], g[5].bbox[2] + 1.0, g[0].bbox[3]];
        replace_text(&mut d, 1, word, "live oil").unwrap();
        assert_eq!(font_of(&d, "live"), Some(original));
        assert!(text_in_rect(&page_glyphs(&d, 1).unwrap(), [0.0, 690.0, 612.0, 720.0])[0].text.starts_with("live oil"));
        // "Zebra": no Z in the document, so Helvetica is used.
        let mut d = doc();
        replace_text(&mut d, 1, word, "Zebra").unwrap();
        assert_ne!(font_of(&d, "Zebra"), Some(original));
        // Paragraph replacement too.
        let mut d = doc();
        replace_paragraph(&mut d, 1, [0.0, 660.0, 612.0, 720.0], "data in olivine").unwrap();
        assert_eq!(font_of(&d, "data"), Some(original));
        crate::render::RenderSnapshot::from_document(&d).unwrap().render_page(1, 1.0).unwrap();
    }

    #[test]
    fn redaction_removes_text_but_keeps_layout() {
        let mut d = doc();
        let g = page_glyphs(&d, 1).unwrap();
        let secret = [g[0].bbox[0] - 1.0, g[0].bbox[1], g[5].bbox[2] + 1.0, g[0].bbox[3]];
        let r = redact(&mut d, 1, &[secret], Some([0.0, 0.0, 0.0])).unwrap();
        assert_eq!(r.glyphs, 6);
        let text = d.extract_text(&[1]).unwrap();
        assert!(!text.contains("Secret") && text.contains("olivine") && text.contains("Public"), "{text:?}");
        // "olivine" did not move.
        let after = page_glyphs(&d, 1).unwrap();
        let o_before = g.iter().find(|x| x.text == "o").unwrap().bbox;
        let o_after = after.iter().find(|x| x.text == "o").unwrap().bbox;
        assert!((o_before[0] - o_after[0]).abs() < 0.01);
    }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    #[test]
    fn longer_paragraph_shrinks_to_stay_in_its_space() {
        let mut d = crate::pages::blank_document(400.0, 500.0);
        let st = crate::stamp::TextStyle { size: 10.0, margin: 0.0, ..Default::default() };
        crate::stamp::add_text_block(&mut d, 1, 0.1, 0.1, &["Shock veins in the Tenham chondrite".into(), "contain ringwoodite and majorite.".into()], &st, 12.0).unwrap();
        crate::stamp::add_text_at(&mut d, 1, 0.1, 0.3, "Next paragraph stays put.", &st).unwrap();
        let g = page_glyphs(&d, 1).unwrap();
        let para: Vec<&Glyph> = g.iter().filter(|g| g.bbox[1] > 400.0).collect();
        let (top, bottom) = (para.iter().map(|g| g.bbox[3]).fold(f64::MIN, f64::max), para.iter().map(|g| g.bbox[1]).fold(f64::MAX, f64::min));
        let next_before: Vec<[f64; 4]> = g.iter().filter(|g| g.bbox[1] < 400.0).map(|g| g.bbox).collect();
        let long = "Shock veins in the Tenham L6 chondrite contain ringwoodite, majorite, akimotoite and bridgmanite-derived glass, recording peak pressures above 23 GPa during the impact.";
        let (lines, scale) = replace_paragraph(&mut d, 1, [30.0, bottom - 1.0, 390.0, top + 1.0], long).unwrap();
        assert!(scale < 1.0 && scale >= 0.6 && lines >= 2, "{lines} lines at {scale}");
        let after = page_glyphs(&d, 1).unwrap();
        let new: Vec<&Glyph> = after.iter().filter(|g| g.bbox[1] > 400.0 - 20.0).collect();
        let new_bottom = new.iter().map(|g| g.bbox[1]).fold(f64::MAX, f64::min);
        assert!(new_bottom >= bottom - 10.0 * 0.3 - 0.5, "ran below the paragraph: {new_bottom} < {bottom}");
        let next_after: Vec<[f64; 4]> = after.iter().filter(|g| g.bbox[1] < 400.0 - 20.0).map(|g| g.bbox).collect();
        assert_eq!(next_after, next_before, "the next paragraph changed");
        // Short text keeps the original size.
        let mut d2 = crate::pages::blank_document(400.0, 500.0);
        crate::stamp::add_text_at(&mut d2, 1, 0.1, 0.1, "Original words here", &st).unwrap();
        assert_eq!(replace_paragraph(&mut d2, 1, [0.0, 400.0, 400.0, 500.0], "New words").unwrap().1, 1.0);
    }
}

#[cfg(test)]
mod glyph_name_tests {
    use super::*;

    #[test]
    fn glyph_names_give_text_when_tounicode_is_empty() {
        assert_eq!(glyph_name_to_text(b"T_h").as_deref(), Some("Th"));
        assert_eq!(glyph_name_to_text(b"ffi").as_deref(), Some("ffi"));
        assert_eq!(glyph_name_to_text(b"uni03BC").as_deref(), Some("μ"));
        assert_eq!(glyph_name_to_text(b"f_f_i.alt").as_deref(), Some("ffi"));
        assert_eq!(glyph_name_to_text(b"endash").as_deref(), Some("–"));
        assert_eq!(glyph_name_to_text(b"xyzzy"), None);
        assert_eq!(win_ansi_char(0x96), Some('–'));
        assert_eq!(win_ansi_char(0x81), None);
    }

    #[test]
    fn symbol_fonts_without_a_character_map() {
        use lopdf::dictionary;
        // The text of `codes` in a font called `base` whose glyphs from code 1 on are `names`.
        let read = |base: &str, names: &[&str], codes: &[u8]| {
            let doc = Document::with_version("1.4");
            let mut diffs: Vec<Object> = vec![1.into()];
            diffs.extend(names.iter().map(|n| Object::Name(n.as_bytes().to_vec())));
            let mut font = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => Object::Name(base.as_bytes().to_vec()) };
            if names.is_empty() {
                font.set("Encoding", "WinAnsiEncoding");
            } else {
                font.set("Encoding", dictionary! { "Type" => "Encoding", "Differences" => diffs });
            }
            let f = load_font(&doc, &font);
            codes.iter().map(|c| f.decode(&[*c])).collect::<String>()
        };
        // Minus, ±, ° and ∼ of Springer and Elsevier; wherever a subset has put them.
        assert_eq!(read("ABCDEF+AdvP4C4E74", &["C0", "C6", "C14", "C24", "onequarter", "eth"], &[1, 2, 3, 4, 5, 6]), "−±°∼=(");
        assert_eq!(read("ABCDEF+AdvPSMP13", &[], b"lars"), "μασ".to_string() + "τ");
        assert_eq!(read("ABCDEF+AdvTT454a7a89", &[], b"bN") + &read("ABCDEF+AdvTT52b432ec", &[], b"DQL") + &read("ABCDEF+AdvTTcd7bcd39", &[], b"mdDers"), "<>ΔΘΛμδΔερσ");
        // Science: "−0.0041" was "20.0041".
        assert_eq!(read("Universal-GreekwithMathPi", &[], b"2516"), "−=+±");
        assert_eq!(read("ABCDEF+MathematicalPi-One", &["H11002", "H9262", "H11006", "H11546", "H17010"], &[1, 2, 3, 4, 5]), "−μ±−▼");
        // Nature: a map that only repeats the glyph's name ("1,600 8C" for "1,600 °C") gives way.
        let doc = Document::with_version("1.4");
        let map = lopdf::Stream::new(dictionary! {}, b"2 beginbfchar <01> <0038> <02> <2212> endbfchar".to_vec());
        let diffs: Vec<Object> = vec![1.into(), "eight".into(), "two".into()];
        let font = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "ABCDEF+AdvPS7DA6", "ToUnicode" => map, "Encoding" => dictionary! { "Differences" => diffs } };
        let f = load_font(&doc, &font);
        assert_eq!(f.decode(&[1]) + &f.decode(&[2]), "°−");
        // Word's Symbol, whose map says "m" for "μ".
        let map = lopdf::Stream::new(dictionary! {}, b"2 beginbfchar <0050> <006D> <0072> <00B1> endbfchar".to_vec());
        let f = dictionary! { "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "ABCDEF+SymbolMT", "Encoding" => "Identity-H", "ToUnicode" => map };
        assert_eq!(load_font(&doc, &f).decode(&[0, 0x50]) + &load_font(&doc, &f).decode(&[0, 0x72]), "μ±");
        // The same font without a map.
        let f = dictionary! { "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "ABCDEF+SymbolMT", "Encoding" => "Identity-H" };
        assert_eq!([0x50, 0x45, 0x10, 0x72].map(|c| load_font(&doc, &f).decode(&[0, c])).concat(), "μβ−±");
        assert_eq!(read("ABCDEF+MTSY", &["NUL", "C", "threequarters"], &[1, 2, 3]), "−+∼");
        // Letters named by number.
        assert_eq!(read("ABCDEF+AdvTimes", &["C84", "C104", "C101"], &[1, 2, 3]), "The");
        // Word's private codes; pictures are left alone.
        assert_eq!((private_symbol('\u{f0e6}'), private_symbol('\u{f0fb}'), private_symbol('\u{f0fe}')), (Some('⎛'), Some('⎦'), Some('⎭')));
        assert_eq!(read("ABCDEF+Wingdings-Regular", &[], b"n\xfc\xd8"), "■✓➢");
        assert_eq!((wingding('\u{f0e0}'), open_symbol('\u{e0b7}'), open_symbol('\u{e0ce}')), (Some('→'), Some('α'), Some('ω')));
        assert_eq!((private_symbol('\u{f06d}'), private_symbol('\u{f0b1}'), private_symbol('\u{f8eb}'), private_symbol('\u{e840}')), (Some('μ'), Some('±'), Some('⎛'), None));
        assert_eq!(read("ABCDEF+Advcap007", &["V", "W"], &[1, 2]) + &read("ABCDEF+Advcap010", &["W", "K", "b", "h"], &[1, 2, 3, 4]), "∼≈μαρξ");
        assert_eq!(read("ABCDEF+Advm1046c", &["cent", "asciicircum"], &[1, 2]), "fi–");
        // An ordinary font is read as before.
        assert_eq!(read("ABCDEF+TimesNewRoman", &[], b"20.1 lm"), "20.1 lm");
    }
}
