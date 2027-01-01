//! Export to Word (.docx) and Excel (.xlsx), written directly as Office Open XML.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::io::Write;

use lopdf::Document;

use crate::tables::{Align, Run, Table};
use crate::error::{GlyphbindError, Result};
use crate::text::{page_glyphs, reading_lines, Glyph, TextLine};

/// A minimal ZIP writer (Deflate), enough for Office files.
pub(crate) struct Zip {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl Zip {
    pub(crate) fn new() -> Self {
        Self { out: Vec::new(), central: Vec::new(), count: 0 }
    }

    pub(crate) fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.add_with(name, data, false)
    }

    /// Stored, not compressed (an EPUB's `mimetype` must be).
    pub(crate) fn add_stored(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.add_with(name, data, true)
    }

    fn add_with(&mut self, name: &str, data: &[u8], stored: bool) -> Result<()> {
        let method: u16 = if stored { 0 } else { 8 };
        let packed = if stored {
            data.to_vec()
        } else {
            let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(data)?;
            enc.finish()?
        };
        let crc = crc32fast::hash(data);
        let offset = self.out.len() as u32;
        let le16 = |v: u16| v.to_le_bytes();
        let le32 = |v: u32| v.to_le_bytes();
        // Local file header.
        self.out.extend_from_slice(&le32(0x0403_4b50));
        for v in [20u16, 0, method, 0, 0x21] {
            self.out.extend_from_slice(&le16(v)); // version, flags, deflate, time, date (1980-01-01)
        }
        for v in [crc, packed.len() as u32, data.len() as u32] {
            self.out.extend_from_slice(&le32(v));
        }
        self.out.extend_from_slice(&le16(name.len() as u16));
        self.out.extend_from_slice(&le16(0));
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(&packed);
        // Central directory entry.
        self.central.extend_from_slice(&le32(0x0201_4b50));
        for v in [20u16, 20, 0, method, 0, 0x21] {
            self.central.extend_from_slice(&le16(v));
        }
        for v in [crc, packed.len() as u32, data.len() as u32] {
            self.central.extend_from_slice(&le32(v));
        }
        for v in [name.len() as u16, 0, 0, 0, 0] {
            self.central.extend_from_slice(&le16(v));
        }
        self.central.extend_from_slice(&le32(0));
        self.central.extend_from_slice(&le32(offset));
        self.central.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        let cd_offset = self.out.len() as u32;
        let cd_len = self.central.len() as u32;
        self.out.extend_from_slice(&self.central);
        self.out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        for v in [0u16, 0, self.count, self.count] {
            self.out.extend_from_slice(&v.to_le_bytes());
        }
        self.out.extend_from_slice(&cd_len.to_le_bytes());
        self.out.extend_from_slice(&cd_offset.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out
    }
}

fn xml(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0..=8 | 11 | 12 | 14..=31))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The label of a displayed equation among the figures.
const EQUATION: &str = "Equation";

/// What a page of a Word document is made of.
pub(crate) enum Block {
    Text(Prose, Para),
    Table(Box<Table>),
    /// The number of the figure, in [`Flow::figures`].
    Picture(usize),
    /// Here this page begins.
    Page(u32),
}

/// Text with its raised and lowered parts; to all rules it is the plain text.
#[derive(Debug, Clone, Default)]
pub(crate) struct Prose {
    text: String,
    marks: crate::text::Scripts,
}

impl std::ops::Deref for Prose {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl From<&str> for Prose {
    fn from(text: &str) -> Self {
        Self { text: text.into(), marks: vec![] }
    }
}

impl Prose {
    /// Adds the next line, as [`crate::text::join_line`] does.
    fn join(&mut self, next: &Prose) {
        crate::text::join_line(&mut self.text, &next.text);
        let at = self.text.len() - next.text.len();
        self.marks.iter_mut().for_each(|m| m.1 = m.1.min(at)); // (of a hyphen that was left out)
        self.marks.retain(|m| m.0 < m.1);
        self.marks.extend(next.marks.iter().map(|m| (m.0 + at, m.1 + at, m.2)));
    }

    /// Its parts, each on the line (0), raised (1) or lowered (-1). "10⁻³" becomes "10" and "-3" raised.
    pub(crate) fn runs(&self) -> Vec<(String, i8)> {
        let mut out: Vec<(String, i8)> = Vec::new();
        for (i, c) in self.text.char_indices() {
            let (c, kind) = match "⁰¹²³⁴⁵⁶⁷⁸⁹⁻⁺".chars().position(|r| r == c) {
                Some(n) => ("0123456789−+".chars().nth(n).unwrap_or(c), 1),
                None => (c, self.marks.iter().find(|m| m.0 <= i && i < m.1).map_or(0, |m| m.2)),
            };
            match out.last_mut() {
                Some(r) if r.1 == kind => r.0.push(c),
                _ => out.push((c.to_string(), kind)),
            }
        }
        out
    }
}

/// A document as Word, web page, RTF and e-book export read it.
pub(crate) struct Flow {
    pub blocks: Vec<Block>,
    pub figures: Vec<crate::figures::Figure>,
    /// The pictures of the figures: "png" or "jpeg", and the file.
    pub drawn: Vec<Option<(&'static str, Vec<u8>)>>,
}

/// Where the dots begin in a line of a contents list, "2. History . . . . . 128".
fn leader(line: &str) -> Option<usize> {
    let name = line.trim_end().trim_end_matches(|c: char| c.is_ascii_digit());
    let start = name.trim_end_matches(['.', ' ']).len();
    (name.len() < line.trim_end().len() && name[start..].matches('.').count() > 5).then_some(start)
}

/// The heads of a paper's sections, which many journals print no larger than the text.
fn is_section(line: &str) -> bool {
    const NAMES: [&str; 18] = [
        "abstract", "introduction", "methods", "method", "materials and methods", "methods and materials", "experimental methods", "experimental procedure", "analytical methods",
        "samples and methods", "results", "discussion", "results and discussion", "conclusion", "conclusions", "acknowledgements", "acknowledgments", "references",
    ];
    // ("discussion." ends a sentence.)
    if line.starts_with(char::is_lowercase) && line.trim_end().ends_with('.') || line.chars().count() > 60 {
        return false;
    }
    // Also behind "IV." or "A."
    let name = line.trim().split_once(". ").filter(|(n, _)| roman(n).is_some() || matches!(n.as_bytes(), [b'A'..=b'H'])).map_or(line, |n| n.1);
    let name = name.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c.is_whitespace()).trim_end_matches(['.', ':', '：', ' ']).to_lowercase();
    if NAMES.contains(&name.as_str()) {
        return true;
    }
    let joined: String = name.chars().filter(|c| !c.is_whitespace() && *c != '\u{200c}').collect();
    !joined.is_empty() && (INTRODUCTIONS.split(' ').chain(SECTIONS.split(' ')).any(|n| n == joined) || name != "reference" && crate::citations::is_foreign_heading(&name))
}

/// "Introduction" in the languages papers are written in, without spaces.
const INTRODUCTIONS: &str = "introduction introducción introduccion introdução introduzione einleitung einführung pendahuluan введение вступ увод wstęp wprowadzenie giriş introducere úvod uvod bevezetés \
    įvadas ievads inledning innledning indledning johdanto inleiding εισαγωγή 引言 绪论 前言 はじめに 緒言 序論 서론 مقدمه المقدمة مقدمة";

/// The other sections of a paper.
const SECTIONS: &str = "resumen metodología metodologia métodos método materialesymétodos materialymétodos materialymétodo marcoteórico resultados resultadosydiscusión discusión conclusiones conclusión agradecimientos \
    resumo materialemétodos materiaisemétodos resultadosediscussão discussão conclusão conclusões consideraçõesfinais agradecimentos referencialteórico \
    résumé méthodes méthodologie matérieletméthodes matérielsetméthodes résultats résultatsetdiscussion remerciements \
    zusammenfassung methoden methodik materialundmethoden ergebnisse ergebnisseunddiskussion diskussion fazit schlussfolgerung schlussfolgerungen danksagung \
    riassunto sommario metodi materialiemetodi risultati risultatiediscussione discussione conclusioni ringraziamenti \
    аннотация методы методика материалыиметоды материалиметоды материалыиметодыисследования методыисследования результаты результатыиобсуждение результатыиихобсуждение результатыисследования обсуждение обсуждениерезультатов выводы заключение благодарности \
    анотація методи матеріалиіметоди матеріалитаметоди результати результатитаобговорення обговорення висновки висновок подяки закључак \
    streszczenie metody metodyka materiałimetody materiałyimetody wyniki wynikiidyskusja dyskusja wnioski podsumowanie zakończenie podziękowania \
    abstrak tinjauanpustaka kajianpustaka landasanteori metode metodepenelitian metodologipenelitian bahandanmetode hasil hasildanpembahasan hasilpenelitian pembahasan kesimpulan simpulan kesimpulandansaran penutup ucapanterimakasih \
    özet öz yöntem gereçveyöntem materyalvemetot materyalveyöntem bulgular bulgularvetartışma tartışma tartışmavesonuç sonuç sonuçlar sonuçveöneriler teşekkür \
    rezumat materialşimetodă materialșimetodă rezultate rezultateșidiscuții discuţii discuții concluzii \
    abstrakt metodika výsledky výsledkyadiskuse diskuse závěr závěry záver poděkování sažetak materijalimetode rezultati rezultatiirasprava rasprava diskusija zaključak povzetek sklep \
    összefoglalás anyagésmódszer eredmények megbeszélés következtetések santrauka rezultatai išvados secinājumi \
    sammanfattning metod resultat slutsats slutsatser konklusjon sammendrag tiivistelmä tulokset johtopäätökset samenvatting methode resultaten discussie conclusie conclusies \
    περίληψη μέθοδοι αποτελέσματα συζήτηση συμπεράσματα 摘要 材料与方法 方法 结果 结果与讨论 结果与分析 讨论 结论 结语 致谢 要旨 結果 考察 結論 おわりに まとめ 謝辞 요약 초록 이론적배경 연구방법 결과 연구결과 논의 고찰 결론 결론및제언 \
    چکیده موادوروشها روشها نتایج نتایجوبحث بحث نتیجهگیری ملخص المنهجية النتائج المناقشة الخاتمة الاستنتاجات";

/// 4 for "IV", up to 15.
fn roman(n: &str) -> Option<u32> {
    ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII", "XIII", "XIV", "XV"].iter().position(|r| *r == n).map(|i| i as u32 + 1)
}

/// The number before a head: "2.1" of "2.1. Samples", 2 of "II. DESIGN". The rest must read as a head.
fn head_number(line: &str) -> Option<Vec<u32>> {
    let (number, name) = line.trim().split_once(char::is_whitespace)?;
    let name = name.trim();
    // (Not the author "V. Petrov, M.")
    let latin = number.strip_suffix('.').and_then(roman).filter(|_| !name.contains(['.', ',']));
    let number: Vec<u32> = match latin {
        Some(n) => vec![n],
        None => number.trim_end_matches('.').split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?,
    };
    let words = name.split_whitespace().count();
    let reads = name.starts_with(char::is_uppercase) && words <= 14 && !name.ends_with(['.', ',', ';', ':']) && !name.contains(['=', ';']) && name.chars().filter(|c| c.is_alphabetic()).count() * 2 > name.len();
    reads.then_some(number)
}

/// The numbered heads of a paper that begins with "1 Introduction" or "I. PENDAHULUAN", as (page, line): the longest
/// run of numbers that follow from each other, which tells them from lists and quantities.
fn numbered_heads(pages: &[(u32, Vec<TextLine>)]) -> std::collections::HashSet<(u32, String)> {
    // 2.1 → 2.1.1, 2.2 or 3.
    let follows = |last: &[u32], n: &[u32]| {
        let (end, start) = n.split_last().unwrap();
        start == last && *end == 1 || n.len() <= last.len() && *start == last[..start.len()] && *end == last[start.len()] + 1
    };
    let dotted = |l: &str| l.split_whitespace().next().is_some_and(|n| n.ends_with('.'));
    let lines: Vec<(u32, &TextLine)> = pages.iter().flat_map(|(p, lines)| lines.iter().map(move |l| (*p, l))).collect();
    let text = |i: usize| lines[i].1.text.as_str();
    let latin = |i: usize| text(i).starts_with(['I', 'V', 'X']);
    let opens = |t: &str| t.to_lowercase().split_whitespace().last().is_some_and(|w| INTRODUCTIONS.split(' ').any(|n| n == w));
    let Some(first) = (0..lines.len()).find(|i| head_number(text(*i)) == Some(vec![1]) && opens(text(*i))) else { return Default::default() };
    // The first line of a paragraph: as wide as the next one, which goes on in
    // mid-sentence, as does the text below that.
    let opens_text = |i: usize| {
        let (Some((_, next)), l) = (lines.get(i + 1), lines[i].1) else { return false };
        let (gap, wide) = (l.bbox[1] - next.bbox[3], ((l.bbox[2] - l.bbox[0]) / (next.bbox[2] - next.bbox[0]).max(1.0) - 1.0).abs() < 0.18);
        let goes_on = next.text.ends_with('.') || lines.get(i + 2).is_some_and(|(_, after)| (next.bbox[1] - after.bbox[3]).abs() <= gap.abs() + 1.5);
        wide && gap.abs() < l.size * 0.6 && goes_on && next.text.starts_with(char::is_lowercase)
    };
    // Each head with the length of the best run up to it, and the one before it in that run.
    let mut heads = vec![(first, vec![1], 1, 0)];
    for l in first + 1..lines.len() {
        let Some(n) = head_number(text(l)).filter(|n| n.len() > 1 || dotted(text(l)) == dotted(text(first)) && latin(l) == latin(first)) else { continue };
        if let Some((before, len)) = heads.iter().enumerate().filter(|(_, h)| follows(&h.1, &n)).map(|(i, h)| (i, h.2)).max_by_key(|b| b.1) {
            heads.push((l, n, len + 1, before));
        }
    }
    let mut at = (0..heads.len()).max_by_key(|i| heads[*i].2).unwrap_or(0);
    let mut out = std::collections::HashSet::new();
    loop {
        let (l, _, len, before) = &heads[at];
        // ("2.2.1. Matrix. The matrix of" opens a paragraph.)
        let name = text(*l).split_once(char::is_whitespace).map_or("", |n| n.1);
        if !name.split_once(". ").is_some_and(|(head, _)| head.split_whitespace().last().is_some_and(|w| w.chars().count() > 3)) && !opens_text(*l) {
            out.insert((lines[*l].0, text(*l).to_string()));
        }
        if *len == 1 {
            return out;
        }
        at = *before;
    }
}

/// Heads without a number, printed no larger than the text but in a font of their own (bold or
/// italic): a short line in that font alone, set apart from the text above, with a paragraph in
/// the font of the text below it. `fonts` has the font of each line, None where it changes. Lines
/// all in capitals count as a font of their own.
fn font_heads(pages: &[(u32, Vec<TextLine>)], fonts: &[Vec<Option<lopdf::ObjectId>>], body: f64) -> std::collections::HashSet<(u32, String)> {
    let mut count: std::collections::HashMap<lopdf::ObjectId, usize> = Default::default();
    for (l, font) in pages.iter().zip(fonts).flat_map(|((_, lines), fonts)| lines.iter().zip(fonts)) {
        if let (Some(font), true) = (font, is_sentence(&l.text) && (l.size - body).abs() < body * 0.08) {
            *count.entry(*font).or_default() += 1;
        }
    }
    let Some(text_font) = count.iter().max_by_key(|c| (c.1, c.0)).map(|c| *c.0) else { return Default::default() };
    let capitals = |t: &str| t.chars().filter(|c| c.is_uppercase()).count() >= 6 && !t.chars().any(char::is_lowercase);
    let mut found: Vec<(lopdf::ObjectId, u32, String)> = Vec::new();
    for ((page, lines), fonts) in pages.iter().zip(fonts) {
        for (i, l) in lines.iter().enumerate() {
            let t = l.text.trim();
            let Some(font) = fonts[i].filter(|f| *f != text_font || capitals(t)) else { continue };
            let letters = t.chars().filter(|c| c.is_alphabetic()).count();
            let looks = (4..=90).contains(&t.chars().count()) && letters * 10 > t.chars().filter(|c| !c.is_whitespace()).count() * 8 && t.starts_with(char::is_uppercase) && !t.ends_with(['.', ',', ';', ':', '-']);
            if !looks || is_note(t) || l.size < body * 0.85 || l.size > body * 1.25 {
                continue;
            }
            // The paragraph below, maybe after a second line of the head.
            let same_column = |a: &TextLine, b: &TextLine| b.bbox[0] < a.bbox[2] && a.bbox[0] < b.bbox[2] && a.bbox[1] > b.bbox[3] - a.size * 0.4 && a.bbox[1] - b.bbox[3] < body * 2.5;
            let mut last = i;
            if lines.get(i + 1).is_some_and(|n| fonts[i + 1] == Some(font) && (font != text_font || capitals(&n.text)) && same_column(l, n) && n.text.chars().count() < 70) {
                last += 1;
            }
            let Some(next) = lines.get(last + 1).filter(|n| same_column(&lines[last], n)) else { continue };
            let opens = fonts[last + 1].is_none_or(|f| f == text_font) && is_sentence(&next.text) && next.text.starts_with(char::is_uppercase) && (next.size - body).abs() < body * 0.08;
            // More room above than between the lines of the text, or the top of a column.
            let apart = i == 0 || lines[i - 1].bbox[1] < l.bbox[1] || lines[i - 1].bbox[1] - l.bbox[3] > body * 0.5;
            if opens && apart {
                found.push((font, *page, l.text.clone()));
            }
        }
    }
    // One line in another font may be anything; heads come in numbers.
    let often = |f: &lopdf::ObjectId| found.iter().filter(|o| o.0 == *f).count() >= 2;
    found.iter().filter(|h| often(&h.0)).map(|h| (h.1, h.2.clone())).collect()
}

/// The font nearly all letters of a line are set in.
fn line_font(line: &[&Glyph]) -> Option<lopdf::ObjectId> {
    let letters: Vec<_> = line.iter().filter(|g| g.text.chars().any(char::is_alphabetic)).map(|g| g.font).collect();
    let font = (*letters.get(letters.len() / 2)?)?;
    (letters.iter().filter(|f| **f == Some(font)).count() * 20 >= letters.len() * 19).then_some(font)
}

/// The displayed equations of a page as pictures, since a line of text cannot hold their
/// fractions, roots and small letters: each with its box and what could be read of it. `taken` are
/// the boxes of the page's figures and tables.
fn equations(lines: &[TextLine], body: f64, taken: &[[f64; 4]]) -> Vec<([f64; 4], String)> {
    let inside = |b: &[f64; 4], a: &[f64; 4]| (b[0] + b[2]) / 2.0 > a[0] && (b[0] + b[2]) / 2.0 < a[2] && (b[1] + b[3]) / 2.0 > a[1] && (b[1] + b[3]) / 2.0 < a[3];
    let words = |l: &TextLine| l.text.split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() >= 4 && w.chars().skip(1).all(char::is_lowercase)).count();
    let numbered = |l: &TextLine| {
        let last = l.text.trim_end_matches('.').rsplit(char::is_whitespace).next().unwrap_or_default();
        last.strip_prefix(['(', '[']).and_then(|n| n.strip_suffix([')', ']'])).is_some_and(|n| n.len() <= 5 && n.starts_with(|c: char| c.is_ascii_digit() || c == 'A') && n.contains(|c: char| c.is_ascii_digit()))
    };
    let mut out: Vec<([f64; 4], String)> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let seed = l.text.contains(['=', '≈', '≤', '≥', '∝', '⇌', '≅']) && !is_sentence(&l.text) && words(l) <= 2 && l.size > body * 0.7 && l.size < body * 1.3;
        if !seed || is_note(&l.text) || taken.iter().any(|a| inside(&l.bbox, a)) || out.iter().any(|(a, _)| inside(&l.bbox, a)) {
            continue;
        }
        // The column it stands in, from the nearest text above and below.
        let over = |o: &&TextLine| is_sentence(&o.text) && o.bbox[0] < l.bbox[2] && l.bbox[0] < o.bbox[2];
        let above = lines.iter().filter(over).filter(|o| o.bbox[1] >= l.bbox[3] - 2.0).min_by(|a, b| a.bbox[1].total_cmp(&b.bbox[1]));
        let below = lines.iter().filter(over).filter(|o| o.bbox[3] <= l.bbox[1] + 2.0).max_by(|a, b| a.bbox[3].total_cmp(&b.bbox[3]));
        let (Some(left), Some(right)) = ([above, below].iter().flatten().map(|o| o.bbox[0]).reduce(f64::min), [above, below].iter().flatten().map(|o| o.bbox[2]).reduce(f64::max)) else { continue };
        // Its pieces: numerators, limits, the number at the margin.
        let mut parts = vec![i];
        let mut area = l.bbox;
        loop {
            let near = |o: &TextLine| o.bbox[1] - area[3] < body * 0.6 && area[1] - o.bbox[3] < body * 0.6 && o.bbox[0] > left - body * 1.6 && o.bbox[2] < right + body;
            let Some(j) = (0..lines.len()).find(|j| !parts.contains(j) && near(&lines[*j]) && words(&lines[*j]) <= if lines[*j].text.contains(|c: char| "([/+=−".contains(c) || matches!(c, 'Α'..='ω' | '\u{2200}'..='\u{22FF}')) && lines[*j].bbox[1] < area[3] - 0.5 && lines[*j].bbox[3] > area[1] + 0.5 { 3 } else { 0 } && !is_sentence(&lines[*j].text) && !taken.iter().any(|a| inside(&lines[*j].bbox, a))) else { break };
            let b = lines[j].bbox;
            area = [area[0].min(b[0]), area[1].min(b[1]), area[2].max(b[2]), area[3].max(b[3])];
            parts.push(j);
        }
        // The last line of a paragraph ("n = 12.") starts at its left edge and has no number.
        let displayed = parts.iter().any(|p| numbered(&lines[*p])) || (l.bbox[0] > left + body * 1.5 && words(l) == 0 && !l.text.contains(" and ") && !parts.iter().any(|p| lines[*p].text.trim_end().ends_with(';')));
        if !displayed || area[3] - area[1] > 160.0 || area[2] - area[0] < body * 3.0 {
            continue;
        }
        // Room for the strokes and brackets around the letters, but not for the text around it.
        let own = area;
        area = [own[0] - 3.0, own[1] - body * 0.7, own[2] + 3.0, own[3] + body * 0.7];
        for (_, o) in lines.iter().enumerate().filter(|(k, o)| !parts.contains(k) && o.bbox[0] < own[2] && own[0] < o.bbox[2]) {
            let middle = (o.bbox[1] + o.bbox[3]) / 2.0;
            if middle > own[3] {
                area[3] = area[3].min((o.bbox[1] - body * 0.15).max(own[3]));
            } else if middle < own[1] {
                area[1] = area[1].max((o.bbox[3] + body * 0.15).min(own[1]));
            }
        }
        parts.sort_unstable();
        out.push((area, parts.iter().map(|p| lines[*p].text.trim()).collect::<Vec<_>>().join(" ")));
    }
    out
}

/// More than five words: a line of running text, not a label.
fn is_sentence(line: &str) -> bool {
    line.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count() > 5
}

/// Whether a paragraph cut off at the foot of a column or a page goes on in `next`.
fn goes_on(text: &str, next: &str) -> bool {
    const OPEN: &[&str] = &[
        "a", "an", "the", "of", "in", "on", "at", "by", "to", "for", "from", "with", "and", "or", "as", "is", "are", "was", "were", "be", "been", "that", "which", "than", "between", "into", "both", "these", "this", "their", "its",
        "during", "within", "after", "using", "because", "see",
    ];
    // What stands inside a sentence: "(Chen et al., 1998)", "217 grains", "M-shaped", "EPMA", "Fe3+", "Ohashi and Sekita",
    // not "The sample", "(A) A map", "2 Now at Kyoto" or "1. M. E. Lipschutz".
    static INSIDE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:\([^()]{2}|\d[\d.,–-]*(?:[^\s\d.,–A-Z-]| [^A-Z\s])|[A-Z][\w+]*[-–—+\dA-Z]|[A-Z][\w'’]+(?:,| (?:et al|(?:and|&) [A-Z]|\(?\d{4})))").unwrap());
    let long = text.chars().count();
    // ("... to weld the foil onto an" "M-shaped copper grid", "... based on experimental data" "(Chen et al., 1998)".)
    let open = || long >= 120 && INSIDE.is_match(next) && !is_note(next) && (next.starts_with('(') || (text.ends_with(',') || text.split_whitespace().last().is_some_and(|w| OPEN.contains(&w))));
    long >= 60 && !text.ends_with(['.', '?', '!', ':', ';']) && !is_note(text) && (next.starts_with(char::is_lowercase) || open())
}

/// Captions, and the notes at the foot of a page (its last word is often an address).
fn is_note(text: &str) -> bool {
    let last = text.split_whitespace().last().unwrap_or_default();
    let address = ["http", "www.", ".com", ".edu", ".org", ".gov", "doi", "@"].iter().any(|w| last.contains(w)) || last.contains('/') && last.chars().filter(char::is_ascii_digit).count() >= 8;
    address
        || text.contains('©') && text.chars().count() < 300
        || crate::figures::caption_label(text).is_some() || text.starts_with(['*', '†', '‡', '⁎', '∗']) || ["table ", "e-mail", "corresponding"].iter().any(|w| text.to_lowercase().starts_with(w))
}

/// The page numbers, as (page, line): the numbers at the top or the foot of the pages that count
/// along with them.
pub(crate) fn page_numbers(pages: &[(u32, Vec<TextLine>)]) -> std::collections::HashSet<(u32, String)> {
    let mut found: std::collections::HashMap<i64, std::collections::HashSet<(u32, String)>> = Default::default();
    for (page, lines) in pages {
        let top = lines.iter().map(|l| l.bbox[3]).fold(f64::MIN, f64::max);
        let bottom = lines.iter().map(|l| l.bbox[1]).fold(f64::MAX, f64::min);
        for l in lines.iter().filter(|l| l.bbox[1] > top - 30.0 || l.bbox[3] < bottom + 30.0) {
            if let Ok(n) = l.text.trim_matches(|c: char| !c.is_alphanumeric()).parse::<i64>() {
                found.entry(n - *page as i64).or_default().insert((*page, l.text.clone()));
            }
        }
    }
    found.into_values().filter(|places| places.iter().any(|a| places.iter().any(|b| a.0 != b.0))).flatten().collect()
}

/// Large print that stands at the same place on three pages or more, as (page, line): a stamp
/// such as "Accepted manuscript", not a head. So is what stands sideways there: "Downloaded from".
fn stamps(pages: &[(u32, Vec<TextLine>)], body: f64) -> std::collections::HashSet<(u32, String)> {
    let mut found: std::collections::HashMap<(&str, i64, i64), std::collections::HashSet<(u32, String)>> = Default::default();
    for (page, l) in pages.iter().flat_map(|(p, lines)| lines.iter().map(move |l| (*p, l))).filter(|(_, l)| l.size > body * 1.25 || l.bbox[3] - l.bbox[1] > 5.0 * l.size.max(8.0)) {
        found.entry((&l.text, (l.bbox[0] / 3.0).round() as i64, (l.bbox[1] / 3.0).round() as i64)).or_default().insert((page, l.text.clone()));
    }
    found.into_values().filter(|places| places.len() >= 3).flatten().collect()
}

/// A page in reading order. Lines are joined until a vertical gap, a jump to the next column,
/// or a change to/from heading size; hyphenated line breaks are re-joined. `body` is the size of
/// the document's text, `head` where the page's running head ends, `keep` tells the lines that are
/// not left out, `numbered` the heads known by their number, `figures` those on this page that have a picture. What a table or a picture shows is not repeated as text.
fn blocks(glyphs: &[Glyph], body: f64, head: Option<f64>, keep: impl Fn(&TextLine) -> bool, numbered: impl Fn(&TextLine) -> bool, mut tables: Vec<Table>, figures: &[(usize, &crate::figures::Figure)]) -> Vec<Block> {
    let equation = |l: &TextLine| {
        let (x, y) = ((l.bbox[0] + l.bbox[2]) / 2.0, (l.bbox[1] + l.bbox[3]) / 2.0);
        figures.iter().find(|f| f.1.label == EQUATION && f.1.area.is_some_and(|a| x > a[0] && x < a[2] && y > a[1] && y < a[3])).map(|f| f.0)
    };
    let used: std::collections::HashSet<usize> = tables.iter().flat_map(|t| t.members.iter().copied()).collect();
    let rest: Vec<Glyph> = glyphs.iter().enumerate().filter(|(i, _)| !used.contains(i)).map(|(_, g)| g.clone()).collect();
    let (lines, marks): (Vec<TextLine>, Vec<crate::text::Scripts>) = crate::text::reading_lines_marked(&rest)
        .into_iter()
        .filter(|(l, _)| {
            let (x, y) = ((l.bbox[0] + l.bbox[2]) / 2.0, (l.bbox[1] + l.bbox[3]) / 2.0);
            keep(l) && (is_sentence(&l.text) || !figures.iter().filter(|f| f.1.label != EQUATION).filter_map(|f| f.1.area).any(|a| x > a[0] && x < a[2] && y > a[1] && y < a[3]))
        })
        .unzip();
    // Each table follows the last line above it, else it opens the page.
    let mut after: Vec<(Option<usize>, Table)> = tables
        .drain(..)
        .map(|t| {
            let b = t.area;
            (lines.iter().rposition(|l| l.bbox[1] >= b[3] - 3.0 && l.bbox[0] < b[2] && b[0] < l.bbox[2]), t)
        })
        .collect();
    let style = |l: &TextLine| {
        let (letters, signs) = l.text.chars().filter(|c| !c.is_whitespace()).fold((0, 0), |n, c| if c.is_alphabetic() { (n.0 + 1, n.1) } else { (n.0, n.1 + 1) });
        if is_section(&l.text) || numbered(l) {
            Para::Heading2
        } else if l.size > body * 1.25 && letters >= 4 && letters > signs * 3 && head.is_none_or(|h| l.bbox[1] < h - 1.0) {
            // Clearly larger than the text, and made of words (not a page mark like "123").
            Para::Heading1
        } else {
            Para::Normal
        }
    };
    let mut out = Vec::new();
    let mut waiting: Vec<Block> = Vec::new();
    let mut place = |at: Option<usize>, to: &mut Vec<Block>| {
        let (now, later) = std::mem::take(&mut after).into_iter().partition(|t| t.0 == at);
        after = later;
        let now: Vec<(Option<usize>, Table)> = now;
        to.extend(now.into_iter().map(|t| Block::Table(Box::new(t.1))));
    };
    place(None, &mut out);
    let mut shown = std::collections::HashSet::new();
    let mut cur = (Prose::default(), Para::Normal);
    for (i, l) in lines.iter().enumerate() {
        if let Some(n) = equation(l) {
            if shown.insert(n) {
                let (text, kind) = std::mem::replace(&mut cur, (Prose::default(), Para::Normal));
                if !text.is_empty() {
                    push_text(&mut out, text, kind);
                }
                out.append(&mut waiting);
                out.push(Block::Picture(n));
            }
            place(Some(i), &mut waiting);
            continue;
        }
        // The second line of a numbered head: in capitals like the first, or set apart from the text below.
        let gap = |a: &TextLine, b: &TextLine| a.bbox[1] - b.bbox[3];
        let capitals = |l: &TextLine| l.text.chars().any(char::is_alphabetic) && !l.text.chars().any(char::is_lowercase);
        let wrapped = i > 0 && numbered(&lines[i - 1]) && !numbered(l) && {
            let (p, above) = (&lines[i - 1], gap(&lines[i - 1], l));
            let near = above < p.size * 0.6 && above > -p.size && l.text.chars().count() < 70 && (p.size - l.size).abs() < 0.5;
            // ("Neon" over "The measured ratios in the samples vary" has its paragraph there.)
            let text_starts = is_sentence(&l.text) && l.text.starts_with(char::is_uppercase) && !capitals(l);
            near && !text_starts && (capitals(p) && capitals(l) || lines.get(i + 1).is_some_and(|n| gap(l, n) > above + 1.5) && !l.text.ends_with('.'))
        };
        let kind = if wrapped { Para::Heading2 } else { style(l) };
        let caption = figures.iter().find(|f| crate::figures::caption_label(&l.text).is_some_and(|c| c == f.1.label) && f.1.caption.starts_with(&l.text) && !shown.contains(&f.0));
        let new_para = i == 0 || caption.is_some() || kind != cur.1 || numbered(l) || l.text.starts_with(['*', '†', '‡', '⁎', '∗']) || !wrapped && {
            let p = &lines[i - 1];
            let h = (p.bbox[3] - p.bbox[1]).max(1.0);
            // (A title and its authors differ in size.)
            leader(&p.text).is_some() || p.bbox[1] - l.bbox[3] > h * 0.8 || l.bbox[1] > p.bbox[3] && !goes_on(&cur.0, &l.text) || kind == Para::Heading1 && (p.size - l.size).abs() > body * 0.15
        };
        if new_para {
            let (text, kind) = std::mem::replace(&mut cur, (Prose::default(), kind));
            if !text.is_empty() {
                push_text(&mut out, text, kind);
            }
            out.append(&mut waiting);
        }
        if let Some((n, _)) = caption {
            shown.insert(*n);
            out.push(Block::Picture(*n));
        }
        let mut line = Prose { text: l.text.clone(), marks: marks[i].clone() };
        if let Some(at) = leader(&line.text) {
            // (As many dots as fit the printed column are too many or too few elsewhere.)
            line.text = format!("{} … {}", &l.text[..at], l.text[at..].trim_start_matches(['.', ' ']));
            line.marks.retain(|m| m.1 <= at);
        }
        cur.0.join(&line);
        place(Some(i), &mut waiting);
    }
    if !cur.0.is_empty() {
        push_text(&mut out, cur.0, cur.1);
    }
    out.append(&mut waiting);
    // (A caption that was not found again.)
    out.extend(figures.iter().filter(|f| !shown.contains(&f.0)).map(|f| Block::Picture(f.0)));
    out
}

/// Adds a paragraph. Large print that is no heading (a quotation or a summary, a line out of a
/// sentence) is text; the second line of a title goes with the first.
fn push_text(out: &mut Vec<Block>, text: impl Into<Prose>, mut kind: Para) {
    let text = text.into();
    if kind == Para::Heading1 {
        let long = text.chars().count();
        let mid_sentence = text.starts_with('(') || text.chars().find(|c| c.is_alphanumeric()).is_some_and(char::is_lowercase);
        let sentences = long > 60 && text.ends_with('.') || long > 80 && text.matches(". ").count() >= 2;
        if let (true, Some(Block::Text(title, Para::Heading1))) = (mid_sentence && long < 120, out.last_mut()) {
            return title.join(&text);
        }
        if mid_sentence || sentences || text.ends_with('-') || long > 250 || text.starts_with(['*', '†', '‡', '⁎', '∗']) || crate::figures::caption_label(&text).is_some() {
            kind = Para::Normal;
        }
    }
    out.push(Block::Text(text, kind));
}

/// Joins the paragraphs from block `from` on that go on with one before them, which the foot of a
/// column or a page, a table or a figure has cut off. An `equation` is not moved.
fn mend(all: &mut Vec<Block>, from: usize, equation: &dyn Fn(usize) -> bool) {
    let mut i = from.max(1);
    while i < all.len() {
        let part = match &all[i] {
            // ("Note. All values are" under a table is no text either.)
            Block::Text(rest, Para::Normal) if !rest.starts_with(char::is_lowercase) && !is_note(rest) && !matches!(all[i - 1], Block::Table(_)) => rest.clone(),
            // (Not "a Pressure was calculated", "aSizes are from" or "a) Average of 4", the notes of a table, nor "gt = garnet" or an address.)
            Block::Text(rest, Para::Normal) if rest.starts_with(char::is_lowercase) && !rest[rest.chars().next().map_or(0, char::len_utf8)..].trim_start().starts_with(|c: char| c.is_uppercase() || c == ')') && !rest.starts_with("http") && !rest.chars().take(8).any(|c| c == '=') && !is_note(rest) => rest.clone(),
            _ => {
                i += 1;
                continue;
            }
        };
        let (mut whole, mut place) = (true, None);
        for j in (i.saturating_sub(10)..i).rev() {
            match &all[j] {
                Block::Picture(n) if equation(*n) => break,
                Block::Text(t, k) if *k != Para::Normal && *k != Para::PageBreak => break,
                Block::Text(t, _) if t.ends_with('-') && goes_on(t, &part) || whole && goes_on(t, &part) && is_sentence(&part) => {
                    place = Some(j);
                    break;
                }
                // Only a divided word goes on beyond another paragraph.
                Block::Text(t, Para::Normal) if !is_note(t) => whole = false,
                _ => {}
            }
        }
        if let Some(Block::Text(text, _)) = place.map(|j| &mut all[j]) {
            text.join(&part);
            all.remove(i);
        } else {
            i += 1;
        }
    }
}

/// Adds a page: a paragraph cut off by the page's end is joined again.
fn add_page(all: &mut Vec<Block>, mut page: Vec<Block>, equation: &dyn Fn(usize) -> bool) {
    // (Slides and chapters start on a page of their own.)
    if !matches!(all.as_slice(), [] | [Block::Page(_)]) && matches!(page.first(), Some(Block::Text(_, Para::Heading1))) {
        all.push(Block::Text(Prose::default(), Para::PageBreak));
    }
    let from = all.len();
    all.append(&mut page);
    mend(all, from, equation);
}

/// Paragraph styles for [`docx_from_paragraphs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Para {
    Normal,
    Heading1,
    Heading2,
    /// Indented italic quotation (e.g. highlighted text).
    Quote,
    PageBreak,
}

fn para_xml(text: &Prose, style: Para) -> String {
    let run = |(t, script): (String, i8)| {
        let place = match script {
            1 => r#"<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#,
            -1 => r#"<w:rPr><w:vertAlign w:val="subscript"/></w:rPr>"#,
            _ => "",
        };
        format!(r#"<w:r>{place}<w:t xml:space="preserve">{}</w:t></w:r>"#, xml(&t))
    };
    let runs = || text.runs().into_iter().map(run).collect::<String>();
    let p = |id: &str| format!("<w:pPr><w:pStyle w:val=\"{id}\"/></w:pPr>");
    match style {
        Para::PageBreak => "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>".into(),
        Para::Normal => format!("<w:p>{}</w:p>", runs()),
        Para::Heading1 => format!("<w:p>{}{}</w:p>", p("Heading1"), runs()),
        Para::Heading2 => format!("<w:p>{}{}</w:p>", p("Heading2"), runs()),
        Para::Quote => format!("<w:p>{}{}</w:p>", p("Quote"), runs()),
    }
}

/// A Word document from styled paragraphs.
pub fn docx_from_paragraphs(paras: &[(String, Para)]) -> Result<Vec<u8>> {
    docx_package(&paras.iter().map(|(t, s)| para_xml(&t.as_str().into(), *s)).collect::<String>(), &[])
}

/// The document as a Word document: paragraphs, headings, tables, and the figures as pictures
/// over their captions. The text runs on from page to page, without the page numbers and, after
/// the first page, the running heads and feet.
pub fn to_docx(doc: &Document) -> Result<Vec<u8>> {
    let Flow { blocks, figures, mut drawn } = flow(doc);
    let mut xml_body = String::new();
    let mut pictures: Vec<(&'static str, Vec<u8>)> = Vec::new();
    for block in blocks {
        match block {
            Block::Text(text, style) => xml_body.push_str(&para_xml(&text, style)),
            Block::Table(table) => xml_body.push_str(&table_xml(&table)),
            Block::Picture(i) => {
                let (Some(picture), Some(a)) = (drawn[i].take(), figures[i].area) else { continue };
                pictures.push(picture);
                xml_body.push_str(&picture_xml(pictures.len(), figures[i].name(), a[2] - a[0], a[3] - a[1]));
            }
            Block::Page(_) => {}
        }
    }
    docx_package(&xml_body, &pictures)
}

/// The paragraphs, headings, tables and figures of the document in reading order.
pub(crate) fn flow(doc: &Document) -> Flow {
    let n = doc.get_pages().len() as u32;
    let pages: Vec<(u32, Vec<Glyph>)> = crate::text::by_page(1..=n, |p| (p, page_glyphs(doc, p).unwrap_or_default()));
    let lines: Vec<(u32, Vec<TextLine>)> = crate::text::by_page(1..=n, |p| (p, reading_lines(&pages[p as usize - 1].1)));
    // The size of the text: of lines of words, not of long tables in small print.
    let mut sizes: Vec<f64> = lines.iter().flat_map(|(_, l)| l).filter(|l| is_sentence(&l.text)).map(|l| l.size).collect();
    if sizes.is_empty() {
        sizes = lines.iter().flat_map(|(_, l)| l).map(|l| l.size).collect();
    }
    sizes.sort_by(f64::total_cmp);
    let body = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    let heads = crate::figures::running_heads(&lines);
    let feet = crate::figures::running_feet(&lines);
    // (On the first page only what stands there word for word on others: "letters to nature".)
    let letters = |l: &TextLine| l.text.chars().filter(|c| c.is_alphabetic()).collect::<String>();
    let repeated = |l: &TextLine| lines.iter().skip(1).flat_map(|(_, o)| o).any(|o| (o.bbox[1] - l.bbox[1]).abs() < 2.0 && letters(o) == letters(l));
    let mut left_out = page_numbers(&lines);
    left_out.extend(stamps(&lines, body));
    let mut sections = numbered_heads(&lines);
    let fonts: Vec<Vec<Option<lopdf::ObjectId>>> = crate::text::by_page(1..=n, |p| {
        let (g, lines) = (&pages[p as usize - 1].1, lines[p as usize - 1].1.len());
        let fonts: Vec<_> = crate::text::reading_glyph_lines(g).iter().map(|l| line_font(l)).collect();
        if fonts.len() == lines { fonts } else { vec![None; lines] }
    });
    sections.extend(font_heads(&lines, &fonts, body));

    let mut figures = crate::figures::find_figures(doc);
    let mut tables = Vec::new();
    let on_pages = crate::text::by_page(1..=n, |p| crate::tables::page_tables(doc, p, &pages[p as usize - 1].1, false));
    for ((p, lines), found) in lines.iter().zip(on_pages) {
        let mut taken: Vec<[f64; 4]> = figures.iter().filter(|f| f.page == *p).filter_map(|f| f.area).collect();
        taken.extend(found.iter().map(|t| t.area));
        figures.extend(equations(lines, body, &taken).into_iter().map(|(area, text)| crate::figures::Figure { label: EQUATION.into(), caption: text, page: *p, area: Some(area) }));
        tables.push(found);
    }
    let mut drawn: Vec<Option<(&'static str, Vec<u8>)>> = figures.iter().map(|_| None).collect();
    if figures.iter().any(|f| f.area.is_some()) {
        if let Ok(snapshot) = crate::render::RenderSnapshot::from_document(doc) {
            drawn = crate::figures::render_figures(doc, &snapshot, &figures, 200.0, |_, img| small_picture(&img)).into_iter().map(Option::flatten).collect();
        }
    }
    let mut all: Vec<Block> = Vec::new();
    for ((p, glyphs), tables) in pages.iter().zip(tables) {
        let here: Vec<_> = figures.iter().enumerate().filter(|(i, f)| f.page == *p && drawn[*i].is_some()).collect();
        let keep = |l: &TextLine| {
            let running = heads.get(p).is_some_and(|h| l.bbox[1] >= h - 1.0) || feet.get(p).is_some_and(|f| l.bbox[3] <= f + 1.0);
            !(running && (*p > 1 || repeated(l)) || left_out.contains(&(*p, l.text.clone())))
        };
        all.push(Block::Page(*p));
        add_page(&mut all, blocks(glyphs, body, heads.get(p).copied(), keep, |l| sections.contains(&(*p, l.text.clone())), tables, &here), &|n| figures[n].label == EQUATION);
    }
    Flow { blocks: all, figures, drawn }
}

impl crate::figures::Figure {
    /// What a picture is called for those who cannot see it: "Fig. 3", or the text of an equation.
    pub(crate) fn name(&self) -> &str {
        if self.label == EQUATION { &self.caption } else { &self.label }
    }
}

/// A picture as PNG, or as JPEG where that is much smaller (photographs).
fn small_picture(img: &crate::render::RenderedPage) -> Option<(&'static str, Vec<u8>)> {
    let png = img.to_png().ok()?;
    if png.len() > 300_000 {
        let rgb: Vec<u8> = img.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut jpg = Vec::new();
        let done = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90).encode(&rgb, img.width, img.height, image::ExtendedColorType::Rgb8);
        if done.is_ok() && jpg.len() * 2 < png.len() {
            return Some(("jpeg", jpg));
        }
    }
    Some(("png", png))
}

/// A picture in a line of its own, `w` × `h` points or what fits the page.
fn picture_xml(n: usize, name: &str, w: f64, h: f64) -> String {
    let s = (480.0 / w).min(640.0 / h).min(1.0) * 12700.0;
    let (w, h, name) = ((w * s) as u64, (h * s) as u64, xml(name));
    format!(
        r#"<w:p><w:pPr><w:keepNext/><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline><wp:extent cx="{w}" cy="{h}"/><wp:docPr id="{n}" name="{name}" descr="{name}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{n}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId{}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        n + 1
    )
}

/// The runs of a caption, note or cell in Word's terms, `size` in half points.
fn runs_xml(runs: &[Run], size: u32) -> String {
    runs.iter()
        .map(|r| {
            let on = |yes: bool, tag: &'static str| if yes { tag } else { "" };
            let script = match r.script {
                1 => r#"<w:vertAlign w:val="superscript"/>"#,
                -1 => r#"<w:vertAlign w:val="subscript"/>"#,
                _ => "",
            };
            format!(r#"<w:r><w:rPr>{}{}<w:sz w:val="{size}"/>{script}</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#, on(r.bold, "<w:b/>"), on(r.italic, "<w:i/>"), xml(&r.text))
        })
        .collect()
}

/// A table as wide as the page, in smaller type, ruled as in print: over and under the head and
/// at the end. The head is repeated on every page.
fn table_xml(t: &Table) -> String {
    let size = if t.columns > 12 { 12 } else if t.columns > 9 { 14 } else { 18 };
    let all: f64 = t.widths.iter().sum::<f64>().max(1.0);
    let width = |c: usize, n: usize| (t.widths[c..c + n].iter().sum::<f64>() / all * 5000.0).round() as u32;
    let grid: String = (0..t.columns).map(|c| format!(r#"<w:gridCol w:w="{}"/>"#, (t.widths[c] / all * 9638.0).round())).collect();
    let mut out = format!(r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblCellMar><w:left w:w="50" w:type="dxa"/><w:right w:w="50" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>{grid}</w:tblGrid>"#);
    let last = t.rows.len() - 1;
    for (k, row) in t.rows.iter().enumerate() {
        out.push_str(if k < t.header { r#"<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>"# } else { r#"<w:tr><w:trPr><w:cantSplit/></w:trPr>"# });
        let mut c = 0;
        while c < t.columns {
            let cell = row.iter().find(|x| x.col == c);
            let span = cell.map_or(1, |x| x.span);
            let line = |side: &str, yes: bool| if yes { format!(r#"<w:{side} w:val="single" w:sz="6" w:space="0" w:color="000000"/>"#) } else { String::new() };
            let borders = line("top", k == 0) + &line("bottom", k == last || k + 1 == t.header || k < t.header && span > 1);
            let side = match cell.map(|x| x.align) {
                Some(Align::Center) => "center",
                Some(Align::Right) => "right",
                _ => "left",
            };
            out.push_str(&format!(
                r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="pct"/>{}{}</w:tcPr><w:p><w:pPr><w:spacing w:after="0"/><w:jc w:val="{side}"/></w:pPr>{}</w:p></w:tc>"#,
                width(c, span),
                if span > 1 { format!(r#"<w:gridSpan w:val="{span}"/>"#) } else { String::new() },
                if borders.is_empty() { borders } else { format!("<w:tcBorders>{borders}</w:tcBorders>") },
                cell.map_or(String::new(), |x| runs_xml(&x.runs, size)),
            ));
            c += span;
        }
        out.push_str("</w:tr>");
    }
    // (Word joins two tables with nothing between them.)
    out + r#"</w:tbl><w:p><w:pPr><w:spacing w:after="0"/></w:pPr></w:p>"#
}

/// The tables of a paper as a Word document, each with its caption and notes.
pub fn tables_docx(tables: &[Table]) -> Result<Vec<u8>> {
    if tables.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Nothing to export".into()));
    }
    let mut body = String::new();
    for (i, t) in tables.iter().enumerate() {
        let caption = if t.caption.is_empty() { runs_xml(&[Run { text: t.name(), bold: true, ..Run::default() }], 20) } else { runs_xml(&t.caption, 20) };
        body.push_str(&format!(r#"<w:p><w:pPr><w:keepNext/>{}<w:spacing w:before="240"/><w:jc w:val="left"/></w:pPr>{caption}</w:p>"#, if i > 0 && t.rows.len() > 15 { "<w:pageBreakBefore/>" } else { "" }));
        body.push_str(&table_xml(t));
        for n in &t.notes {
            body.push_str(&format!(r#"<w:p><w:pPr><w:spacing w:after="40"/><w:jc w:val="left"/></w:pPr>{}</w:p>"#, runs_xml(n, 16)));
        }
    }
    // Wide tables on pages set sideways.
    docx_package_on(&body, &[], tables.iter().any(|t| t.columns > 9))
}

fn docx_package(body: &str, pictures: &[(&str, Vec<u8>)]) -> Result<Vec<u8>> {
    docx_package_on(body, pictures, false)
}

fn docx_package_on(body: &str, pictures: &[(&str, Vec<u8>)], sideways: bool) -> Result<Vec<u8>> {
    let page = if sideways { r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/>"# } else { r#"<w:pgSz w:w="11906" w:h="16838"/>"# };
    let mut z = Zip::new();
    let mut links = String::new();
    for (i, (ext, data)) in pictures.iter().enumerate() {
        let k = i + 1;
        z.add(&format!("word/media/image{k}.{ext}"), data)?;
        links.push_str(&format!(r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image{k}.{ext}"/>"#, k + 1));
    }
    z.add(
        "[Content_Types].xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpeg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#,
    )?;
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
    )?;
    z.add(
        "word/_rels/document.xml.rels",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>{links}</Relationships>"#).as_bytes(),
    )?;
    z.add(
        "word/styles.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120"/><w:jc w:val="both"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="240"/><w:jc w:val="left"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="200"/><w:jc w:val="left"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="24"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="567"/><w:jc w:val="left"/></w:pPr><w:rPr><w:i/><w:color w:val="404040"/></w:rPr></w:style></w:styles>"#,
    )?;
    // File properties: author "kishan tiwari", title left empty.
    z.add(
        "docProps/core.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title></dc:title><dc:creator>kishan tiwari</dc:creator><cp:lastModifiedBy>kishan tiwari</cp:lastModifiedBy></cp:coreProperties>"#,
    )?;
    let body = right_to_left(body);
    z.add(
        "word/document.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>{body}<w:sectPr>{page}<w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/></w:sectPr></w:body></w:document>"#
        )
        .as_bytes(),
    )?;
    Ok(z.finish())
}

/// Tells Word which paragraphs and runs are Arabic, Persian or Hebrew: set from the right.
fn right_to_left(body: &str) -> std::borrow::Cow<'_, str> {
    static PARAGRAPH: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?s)<w:p>(.*?)</w:p>").unwrap());
    static RUN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"<w:r>(?:<w:rPr>(.*?)</w:rPr>)?(<w:t[^>]*>([^<]*)</w:t>)").unwrap());
    if !body.contains(crate::text::is_rtl) {
        return body.into();
    }
    PARAGRAPH.replace_all(body, |p: &regex::Captures| {
        let count = |f: fn(char) -> bool| RUN.captures_iter(&p[1]).map(|r| r[3].chars().filter(|c| f(*c)).count()).sum::<usize>();
        if count(crate::text::is_rtl) * 2 < count(char::is_alphabetic) {
            return p[0].to_string();
        }
        let runs = RUN.replace_all(&p[1], |r: &regex::Captures| if r[2].contains(crate::text::is_rtl) { format!("<w:r><w:rPr>{}<w:rtl/></w:rPr>{}", r.get(1).map_or("", |m| m.as_str()), &r[2]) } else { r[0].to_string() });
        // (Its place among the settings is after the style and those of page breaks.)
        let at = runs.strip_prefix("<w:pPr>").map(|rest| {
            let first = ["<w:pStyle", "<w:keepNext/>", "<w:pageBreakBefore/>"].iter().filter_map(|t| rest.find(t).and_then(|i| rest[i..].find("/>").map(|e| i + e + 2))).max().unwrap_or(0);
            "<w:pPr>".len() + first
        });
        match at {
            Some(at) => format!("<w:p>{}<w:bidi/>{}</w:p>", &runs[..at], &runs[at..]),
            None => format!("<w:p><w:pPr><w:bidi/></w:pPr>{runs}</w:p>"),
        }
    })
}

fn col_name(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s
}

/// Rows of cells on a page: its tables as they are read, and every other line, split where there
/// is a wide gap.
fn table_rows(doc: &Document, page: u32) -> Vec<Vec<String>> {
    let glyphs = page_glyphs(doc, page).unwrap_or_default();
    let tables = crate::tables::page_tables(doc, page, &glyphs, false);
    let in_table: std::collections::HashSet<usize> = tables.iter().flat_map(|t| t.members.iter().copied()).collect();
    let refs: Vec<&Glyph> = glyphs.iter().enumerate().filter(|(i, g)| !in_table.contains(i) && !g.text.trim().is_empty()).map(|(_, g)| g).collect();
    // How far up a glyph stands, for one who reads along `dir`.
    let up = |g: &Glyph, dir: (f64, f64)| {
        let c = g.center();
        c.1 * dir.0 - c.0 * dir.1
    };
    let mut waiting: Vec<(&Glyph, Vec<Vec<String>>)> = tables.iter().filter_map(|t| Some((&glyphs[*t.members.first()?], t.grid()))).collect();
    let mut rows = Vec::new();
    for members in crate::text::all_glyph_lines(&refs) {
        let first = members[0];
        // A table goes before the first line under its top.
        waiting.retain_mut(|(top, grid)| {
            let same = (top.dir.0 - first.dir.0).abs() + (top.dir.1 - first.dir.1).abs() < 0.05;
            let now = same && up(first, first.dir) < up(top, first.dir);
            if now {
                rows.append(grid);
            }
            !now
        });
        let visible = crate::text::word_gap(&members);
        let raised = crate::text::raised_digits(&members);
        let mut cells: Vec<String> = vec![String::new()];
        let mut prev: Option<&Glyph> = None;
        for (i, (g, raised)) in members.iter().copied().zip(raised).enumerate() {
            if let Some(p) = prev {
                let gap = crate::text::gap_before(&members, i);
                if gap > g.size * 1.5 {
                    cells.push(String::new());
                } else if g.starts_word(p, gap, visible) {
                    cells.last_mut().unwrap().push(' ');
                }
            }
            let cur = cells.last_mut().unwrap();
            if raised { cur.push_str(&crate::text::as_raised(&g.text)) } else { cur.push_str(&g.text) }
            prev = Some(g);
        }
        rows.push(cells.into_iter().map(|c| c.trim().to_string()).collect());
    }
    rows.extend(waiting.into_iter().flat_map(|(_, grid)| grid));
    rows
}

/// Text laid out as spreadsheet rows and columns, one worksheet per page.
pub fn to_xlsx(doc: &Document) -> Result<Vec<u8>> {
    let n = doc.get_pages().len() as u32;
    if n == 0 {
        return Err(GlyphbindError::InvalidArgument("Empty document".into()));
    }
    let sheets: Vec<(String, Vec<Vec<String>>)> = crate::text::by_page(1..=n, |p| (format!("Page {p}"), table_rows(doc, p)));
    xlsx_from_sheets(&sheets)
}

/// An Excel workbook with one worksheet per (name, rows). Numbers become numeric cells.
pub fn xlsx_from_sheets(input: &[(String, Vec<Vec<String>>)]) -> Result<Vec<u8>> {
    // Styles: 0 plain, 1 with commas, 2.. with that many decimals less one.
    const MOST: usize = 9;
    let mut sheets = Vec::new();
    let mut written = crate::tables::Written::default();
    input.iter().flat_map(|s| s.1.iter().flatten()).for_each(|c| written.add(c));
    for (name, rows) in input {
        let mut data = String::new();
        for (r, row) in rows.iter().enumerate() {
            data.push_str(&format!(r#"<row r="{}">"#, r + 1));
            for (c, cell) in row.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                let at = format!("{}{}", col_name(c), r + 1);
                // With the decimals printed; "14,15", "007" and long numbers are names, not numbers.
                if let Some((v, decimals, grouped)) = crate::tables::number_in(cell, written.commas()) {
                    let s = if grouped && decimals == 0 { 1 } else if decimals == 0 { 0 } else { decimals.min(MOST) + 1 };
                    data.push_str(&format!(r#"<c r="{at}" s="{s}"><v>{v}</v></c>"#));
                } else {
                    data.push_str(&format!(r#"<c r="{at}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, xml(cell)));
                }
            }
            data.push_str("</row>");
        }
        sheets.push((name.clone(), format!("<sheetData>{data}</sheetData>")));
    }
    let formats: String = (1..=MOST).map(|d| format!(r#"<numFmt numFmtId="{}" formatCode="0.{}"/>"#, 163 + d, "0".repeat(d))).collect();
    let xfs: String = (1..=MOST).map(|d| format!(r#"<xf numFmtId="{}" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#, 163 + d)).collect();
    workbook(&sheets, &format!(r#"<numFmts count="{MOST}">{formats}</numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="{}"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="3" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>{xfs}</cellXfs>"#, MOST + 2))
}

/// The tables of a paper as an Excel workbook, one worksheet each, as printed: caption, merged
/// heads, bold, italic, raised and lowered letters, lines, notes, and numbers with their decimals.
pub fn tables_xlsx(tables: &[Table]) -> Result<Vec<u8>> {
    const FACES: [&str; 4] = ["", "<b/>", "<i/>", "<b/><i/>"];
    let face = |r: &Run| usize::from(r.bold) + 2 * usize::from(r.italic);
    let rich = |runs: &[Run]| -> String {
        runs.iter()
            .map(|r| {
                let script = match r.script {
                    1 => r#"<vertAlign val="superscript"/>"#,
                    -1 => r#"<vertAlign val="subscript"/>"#,
                    _ => "",
                };
                format!(r#"<r><rPr>{}{script}<sz val="11"/><rFont val="Times New Roman"/></rPr><t xml:space="preserve">{}</t></r>"#, FACES[face(r)], xml(&r.text))
            })
            .collect()
    };
    // A style is a face, a number format, lines (1 above, 2 below) and an alignment.
    let mut styles: Vec<(usize, u32, usize, &str)> = vec![(0, 0, 0, "")];
    let mut style = |s: (usize, u32, usize, &'static str)| styles.iter().position(|x| *x == s).unwrap_or_else(|| {
        styles.push(s);
        styles.len() - 1
    });
    let mut most = 0;
    let mut sheets: Vec<(String, String)> = Vec::new();
    for t in tables {
        let mut name = t.name();
        let mut n = 1;
        while sheets.iter().any(|s| s.0 == name) {
            n += 1;
            name = format!("{} ({n})", t.name());
        }
        // As wide as their text, but long texts on several lines.
        let mut wide = vec![6.0f64; t.columns];
        for c in t.rows.iter().flatten().filter(|c| c.span == 1) {
            wide[c.col] = wide[c.col].max(c.text().chars().count() as f64 * 1.05 + 2.0).min(42.0);
        }
        let total: f64 = wide.iter().sum::<f64>().max(1.0);
        let cols: String = wide.iter().enumerate().map(|(i, w)| format!(r#"<col min="{0}" max="{0}" width="{w:.1}" customWidth="1"/>"#, i + 1)).collect();
        let mut data = String::new();
        let mut merged: Vec<String> = Vec::new();
        let mut at = 0;
        let long = |runs: &[Run], at: &mut usize, data: &mut String, merged: &mut Vec<String>, s: usize| {
            *at += 1;
            let lines = (crate::tables::plain(runs).chars().count() as f64 / total).ceil().max(1.0);
            data.push_str(&format!(r#"<row r="{at}" ht="{}" customHeight="1"><c r="A{at}" s="{s}" t="inlineStr"><is>{}</is></c></row>"#, lines * 15.0, rich(runs)));
            merged.push(format!("A{at}:{}{at}", col_name(t.columns - 1)));
        };
        let wrapped = style((0, 0, 0, "wrap"));
        let caption = if t.caption.is_empty() { vec![Run { text: t.name(), bold: true, ..Run::default() }] } else { t.caption.clone() };
        long(&caption, &mut at, &mut data, &mut merged, wrapped);
        let last = t.rows.len() - 1;
        for (k, row) in t.rows.iter().enumerate() {
            at += 1;
            data.push_str(&format!(r#"<row r="{at}">"#));
            let lines = usize::from(k == 0) + 2 * usize::from(k == last || k + 1 == t.header);
            for col in 0..t.columns {
                let place = format!("{}{at}", col_name(col));
                let Some(c) = row.iter().find(|c| c.col <= col && col < c.col + c.span) else {
                    if lines > 0 {
                        data.push_str(&format!(r#"<c r="{place}" s="{}"/>"#, style((0, 0, lines, ""))));
                    }
                    continue;
                };
                let lines = lines | if k < t.header && c.span > 1 { 2 } else { 0 };
                let side = match c.align {
                    Align::Left => "left",
                    Align::Center => "center",
                    Align::Right => "right",
                };
                if col > c.col {
                    data.push_str(&format!(r#"<c r="{place}" s="{}"/>"#, style((0, 0, lines, side))));
                    continue;
                }
                if c.span > 1 {
                    merged.push(format!("{place}:{}{at}", col_name(col + c.span - 1)));
                }
                match t.number(c) {
                    // "12.5%" is 0.125 shown as a percentage.
                    None if t.percent(c).is_some() => {
                        let (v, decimals) = t.percent(c).unwrap_or_default();
                        most = most.max(decimals);
                        let format = if decimals == 0 { 9 } else { 203 + decimals as u32 };
                        data.push_str(&format!(r#"<c r="{place}" s="{}"><v>{:.*}</v></c>"#, style((c.runs.first().map_or(0, face), format, lines, side)), decimals + 2, v / 100.0));
                    }
                    Some((v, decimals, grouped)) => {
                        most = most.max(decimals);
                        let format = match (grouped, decimals as u32) {
                            (true, 0) => 3,
                            (false, 0) => 1,
                            (true, d) => 183 + d,
                            (false, d) => 163 + d,
                        };
                        data.push_str(&format!(r#"<c r="{place}" s="{}"><v>{v}</v></c>"#, style((c.runs.first().map_or(0, face), format, lines, side))));
                    }
                    None => data.push_str(&format!(r#"<c r="{place}" s="{}" t="inlineStr"><is>{}</is></c>"#, style((0, 0, lines, side)), rich(&c.runs))),
                }
            }
            data.push_str("</row>");
        }
        let frozen = 1 + t.header;
        for n in &t.notes {
            long(n, &mut at, &mut data, &mut merged, wrapped);
        }
        let merges: String = merged.iter().filter(|_| t.columns > 1).map(|m| format!(r#"<mergeCell ref="{m}"/>"#)).collect();
        sheets.push((
            name,
            format!(
                r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr><sheetViews><sheetView showGridLines="0" workbookViewId="0"><pane ySplit="{frozen}" topLeftCell="A{}" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols>{cols}</cols><sheetData>{data}</sheetData><mergeCells count="{}">{merges}</mergeCells><pageSetup paperSize="9" orientation="{}" fitToHeight="0"/>"#,
                frozen + 1,
                merged.len(),
                if t.columns > 8 { "landscape" } else { "portrait" }
            ),
        ));
    }
    let formats: String = (1..=most).map(|d| format!(r##"<numFmt numFmtId="{}" formatCode="0.{3}"/><numFmt numFmtId="{}" formatCode="#,##0.{3}"/><numFmt numFmtId="{}" formatCode="0.{3}%"/>"##, 163 + d, 183 + d, 203 + d, "0".repeat(d))).collect();
    let formats = if most > 0 { format!(r#"<numFmts count="{}">{formats}</numFmts>"#, most * 3) } else { formats };
    let fonts: String = FACES.iter().map(|f| format!(r#"<font>{f}<sz val="11"/><name val="Times New Roman"/></font>"#)).collect();
    let line = |side: &str, yes: bool| if yes { format!(r#"<{side} style="thin"><color auto="1"/></{side}>"#) } else { format!("<{side}/>") };
    let borders: String = (0..4).map(|b| format!("<border><left/><right/>{}{}</border>", line("top", b & 1 > 0), line("bottom", b & 2 > 0))).collect();
    let xfs: String = styles
        .iter()
        .map(|(font, format, lines, side)| {
            let align = match *side {
                "" => String::new(),
                "wrap" => r#"<alignment vertical="top" wrapText="1"/>"#.into(),
                side => format!(r#"<alignment horizontal="{side}" vertical="top" wrapText="1"/>"#),
            };
            format!(r#"<xf numFmtId="{format}" fontId="{font}" fillId="0" borderId="{lines}" xfId="0" applyNumberFormat="1" applyFont="1" applyBorder="1" applyAlignment="1">{align}</xf>"#)
        })
        .collect();
    workbook(&sheets, &format!(r#"{formats}<fonts count="4">{fonts}</fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="4">{borders}</borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="{}">{xfs}</cellXfs>"#, styles.len()))
}

/// The tables as one CSV text, each under its caption.
pub fn tables_csv(tables: &[Table]) -> String {
    let cell = |c: &str| if c.contains([',', '"', '\n']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c.to_string() };
    // (The mark Excel knows UTF-8 by.)
    let mut out = String::from("\u{feff}");
    for t in tables {
        out.push_str(&cell(&crate::tables::title(t)));
        out.push('\n');
        for r in t.grid() {
            out.push_str(&r.iter().map(|c| cell(c)).collect::<Vec<_>>().join(","));
            out.push('\n');
        }
        for n in &t.notes {
            out.push_str(&cell(&crate::tables::plain(n)));
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// A workbook of (name, contents of the worksheet) with these styles.
fn workbook(input: &[(String, String)], styles: &str) -> Result<Vec<u8>> {
    if input.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Nothing to export".into()));
    }
    let mut z = Zip::new();
    let mut overrides = String::new();
    let mut sheets = String::new();
    let mut rels = String::new();
    for (i, (name, inner)) in input.iter().enumerate() {
        let p = i + 1;
        // Sheet names: at most 31 characters, without []:*?/\
        let name: String = name.chars().filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\')).take(31).collect();
        overrides.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{p}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
        sheets.push_str(&format!(r#"<sheet name="{}" sheetId="{p}" r:id="rId{p}"/>"#, xml(&name)));
        rels.push_str(&format!(r#"<Relationship Id="rId{p}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{p}.xml"/>"#));
        z.add(
            &format!("xl/worksheets/sheet{p}.xml"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{inner}</worksheet>"#)
            .as_bytes(),
        )?;
    }
    rels.push_str(r#"<Relationship Id="rIdS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#);
    z.add(
        "[Content_Types].xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{overrides}</Types>"#)
        .as_bytes(),
    )?;
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
    )?;
    z.add(
        "docProps/core.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title></dc:title><dc:creator>kishan tiwari</dc:creator><cp:lastModifiedBy>kishan tiwari</cp:lastModifiedBy></cp:coreProperties>"#,
    )?;
    z.add("xl/_rels/workbook.xml.rels", format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#).as_bytes())?;
    z.add(
        "xl/workbook.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{sheets}</sheets></workbook>"#)
        .as_bytes(),
    )?;
    z.add(
        "xl/styles.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{styles}<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#)
        .as_bytes(),
    )?;
    Ok(z.finish())
}


const P_NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;

const THEME: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Glyphbind"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2><a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2><a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4><a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6><a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="25400"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="38100"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#;

/// A PowerPoint file with one slide per page, each slide showing the page as a
/// picture (`pngs` = rendered pages, with their pixel sizes). Slide size follows
/// the first page.
pub fn to_pptx(pngs: &[(Vec<u8>, u32, u32)]) -> Result<Vec<u8>> {
    let (_, w0, h0) = pngs.first().ok_or_else(|| GlyphbindError::InvalidArgument("No pages".into()))?;
    // 10 inches wide; EMU = 914400 per inch.
    let cx: u64 = 9_144_000;
    let cy: u64 = cx * *h0 as u64 / (*w0).max(1) as u64;
    let mut z = Zip::new();
    let mut overrides = String::new();
    let mut slide_ids = String::new();
    let mut pres_rels = String::from(r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rIdT" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#);
    for (i, (png, w, h)) in pngs.iter().enumerate() {
        let k = i + 1;
        overrides.push_str(&format!(r#"<Override PartName="/ppt/slides/slide{k}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#));
        slide_ids.push_str(&format!(r#"<p:sldId id="{}" r:id="rId{}"/>"#, 255 + k, k + 1));
        pres_rels.push_str(&format!(r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{k}.xml"/>"#, k + 1));
        // Fit the page into the slide, centred.
        let s = (cx as f64 / *w as f64).min(cy as f64 / *h as f64);
        let (pw, ph) = ((*w as f64 * s) as u64, (*h as f64 * s) as u64);
        let (x, y) = ((cx - pw) / 2, (cy - ph) / 2);
        z.add(&format!("ppt/media/page{k}.png"), png)?;
        z.add(
            &format!("ppt/slides/_rels/slide{k}.xml.rels"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/page{k}.png"/></Relationships>"#)
            .as_bytes(),
        )?;
        z.add(
            &format!("ppt/slides/slide{k}.xml"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld {P_NS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr><p:pic><p:nvPicPr><p:cNvPr id="2" name="Page {k}" descr="Page {k}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{pw}" cy="{ph}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#)
            .as_bytes(),
        )?;
    }
    z.add(
        "[Content_Types].xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{overrides}</Types>"#)
        .as_bytes(),
    )?;
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
    )?;
    z.add(
        "docProps/core.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title></dc:title><dc:creator>kishan tiwari</dc:creator><cp:lastModifiedBy>kishan tiwari</cp:lastModifiedBy></cp:coreProperties>"#,
    )?;
    z.add(
        "ppt/presentation.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation {P_NS}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{slide_ids}</p:sldIdLst><p:sldSz cx="{cx}" cy="{cy}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#)
        .as_bytes(),
    )?;
    z.add("ppt/_rels/presentation.xml.rels", format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{pres_rels}</Relationships>"#).as_bytes())?;
    let empty_tree = r#"<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld>"#;
    z.add(
        "ppt/slideMasters/slideMaster1.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster {P_NS}>{empty_tree}<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#)
        .as_bytes(),
    )?;
    z.add(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
    )?;
    z.add(
        "ppt/slideLayouts/slideLayout1.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout {P_NS} type="blank">{empty_tree}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#)
        .as_bytes(),
    )?;
    z.add(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
    )?;
    z.add("ppt/theme/theme1.xml", THEME.as_bytes())?;
    Ok(z.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Object, Stream};

    fn table_doc() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let c = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 18 Tf 72 740 Td (Shocked chondrites) Tj ET BT /F1 10 Tf 72 700 Td (Sample) Tj 120 0 Td (Pressure) Tj ET BT /F1 10 Tf 72 686 Td (NWA 7031) Tj 120 0 Td (23.5) Tj ET".to_vec(),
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

    /// Reads one entry back out of our ZIP (all entries are Deflate).
    fn unzip(zip: &[u8], name: &str) -> String {
        let pos = zip.windows(name.len()).position(|w| w == name.as_bytes()).unwrap_or_else(|| panic!("{name} missing"));
        let hdr = pos - 30;
        let csize = u32::from_le_bytes(zip[hdr + 18..hdr + 22].try_into().unwrap()) as usize;
        let data = &zip[pos + name.len()..pos + name.len() + csize];
        let mut out = String::new();
        std::io::Read::read_to_string(&mut flate2::read::DeflateDecoder::new(data), &mut out).unwrap();
        out
    }

    #[test]
    fn docx_has_heading_and_text() {
        let z = to_docx(&table_doc()).unwrap();
        assert_eq!(&z[..2], b"PK");
        let body = unzip(&z, "word/document.xml");
        assert!(body.contains(r#"<w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t xml:space="preserve">Shocked chondrites</w:t>"#), "{body}");
        assert!(body.contains("NWA 7031"));
        assert!(unzip(&z, "docProps/core.xml").contains("<dc:creator>kishan tiwari</dc:creator>"));
    }

    /// Arabic and Hebrew paragraphs are set from the right in Word, the others as before.
    #[test]
    fn right_to_left_paragraphs_say_so() {
        let run = |t: &str| format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#);
        let plain = format!("<w:p>{}</w:p>", run("Shocked chondrites"));
        assert_eq!(right_to_left(&plain), plain);
        let head = format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="left"/></w:pPr>{}{}</w:p>"#, run("مقدمه"), run(" CK"));
        let got = right_to_left(&(plain.clone() + &head + &format!("<w:p>{}</w:p>", run("זבל")))).into_owned();
        assert_eq!(got, plain + &format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:bidi/><w:jc w:val="left"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">مقدمه</w:t></w:r>{}</w:p><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">זבל</w:t></w:r></w:p>"#, run(" CK")));
    }

    #[test]
    fn contents_lists_keep_their_lines() {
        assert_eq!(leader("2. History . . . . . . . . 128"), Some(10));
        assert_eq!(leader("the pressure was 12.5"), None);
        assert_eq!(leader("and so on ... 12"), None);
    }

    #[test]
    fn pages_join_into_one_text() {
        let text = |t: &str, k| Block::Text(t.into(), k);
        let long = "The melt veins hold ringwoodite and majorite, which shows that the pres-";
        let mut all = Vec::new();
        push_text(&mut all, "The role of water", Para::Heading1);
        push_text(&mut all, "in subduction zones", Para::Heading1);
        push_text(&mut all, long, Para::Normal);
        push_text(&mut all, "* Corresponding author", Para::Normal);
        add_page(&mut all, vec![Block::Table(Box::default()), text("Table 2 Olivine", Para::Normal), text("sure was high.", Para::Normal)], &|_| false);
        add_page(&mut all, vec![text("where P is the pressure", Para::Normal)], &|_| false);
        let got: Vec<String> = all.iter().map(|b| if let Block::Text(t, _) = b { t.text.clone() } else { "-".into() }).collect();
        let whole = long.replace("pres-", "pressure was high.");
        assert_eq!(got, ["The role of water in subduction zones", &whole, "* Corresponding author", "-", "Table 2 Olivine", "where P is the pressure"]);

        // Raised and lowered letters keep their places, "10⁻³" is raised as well.
        let part = |t: &str, marks: &[(usize, usize, i8)]| Prose { text: t.into(), marks: marks.to_vec() };
        let mut p = part("MgSiO3 at 10⁻³ bar, with 24Mg2+ and pres-", &[(5, 6, -1), (28, 30, 1), (32, 34, 1)]);
        p.join(&part("sure of H2O", &[(9, 10, -1)]));
        let runs: Vec<String> = p.runs().into_iter().map(|(t, k)| format!("{k}{t}")).collect();
        assert_eq!(runs, ["0MgSiO", "-13", "0 at 10", "1−3", "0 bar, with ", "124", "0Mg", "12+", "0 and pressure of H", "-12", "0O"]);

        // Within a page: over a figure, not over an equation, and a table's note is none.
        let (open, rest) = ("The profile that was measured across the shear vein of the sample shows", "how much iron the grains near the wall have lost since then.");
        let count = |blocks: Vec<Block>| {
            let mut all = Vec::new();
            add_page(&mut all, blocks, &|n| n == 1);
            all.len()
        };
        assert_eq!(count(vec![text(open, Para::Normal), Block::Picture(0), text("Fig. 3. The profile.", Para::Normal), text(rest, Para::Normal)]), 3);
        assert_eq!(count(vec![text(open, Para::Normal), Block::Picture(1), text(rest, Para::Normal)]), 3);
        assert_eq!(count(vec![text(open, Para::Normal), text("Another paragraph ends here.", Para::Normal), text(rest, Para::Normal)]), 3);
        assert_eq!(count(vec![text(open, Para::Normal), text("a Pressure was calculated from the unit cell of gold.", Para::Normal)]), 2);

        // At a capital or a bracket only where the first part is open.
        let start = "Focused ion beam sections were prepared from the thin sections, and a micromanipulator was then used to lift each of them and to weld the foil onto an";
        assert!(goes_on(start, "M-shaped copper grid.") && goes_on(start.trim_end_matches(" onto an"), "(Chen et al., 1998) in the end."));
        for t in ["The sample", "(A) A map", "2 Now at Kyoto", "1. M. E. Lipschutz", "Fig. 6. X-ray maps", "1Department of Geology", "Depth (km)", "Reprints and permissions"] {
            assert!(!goes_on(start, t), "{t}");
        }
        assert!(["EPMA.", "217 grains", "Fe3+–O2− bonds", "Ohashi and Sekita, 1982", "Hirose (2002)"].iter().all(|t| goes_on(start, t)));
        assert!(!goes_on(start.trim_end_matches(" onto an"), "Raman spectra were taken") && !goes_on("Department of Geology and Geophysics of the University of the", "Second paragraph"));
        assert_eq!(count(vec![text(start, Para::Normal), Block::Table(Box::default()), text("Note. All values in the table are given in weight percent.", Para::Normal)]), 3);

        assert!(!goes_on("Copyright 2002 by the American Geophysical Union, all rights reserved. 0094-8276/02/2002GL015627", "loading is a tool"));

        let mut print = Vec::new();
        for t in ["• and are expressed as", "Fig. 5. The system at 16.5 GPa", "Several studies followed the first one, and all of them agree with it."] {
            push_text(&mut print, t, Para::Heading1);
        }
        assert!(print.iter().all(|b| matches!(b, Block::Text(_, Para::Normal))));

        let line = |text: &str, y: f64| TextLine { text: text.into(), bbox: [50.0, y, 90.0, y + 10.0], size: 10.0 };
        let paper = ["1 Department of Geology", "1. Introduction", "2. Methods", "2.1. Samples and starting materials", "3 GPa was reached", "2.2. Raman spectroscopy", "4 Wang J", "3. Results", "1 Olivine"];
        let mut found: Vec<String> = numbered_heads(&[(1, paper.iter().map(|t| line(t, 0.0)).collect())]).into_iter().map(|h| h.1).collect();
        found.sort();
        assert_eq!(found, ["1. Introduction", "2. Methods", "2.1. Samples and starting materials", "2.2. Raman spectroscopy", "3. Results"]);
        let runs_in = ["1. Introduction", "2. Results", "2.1. Matrix. The matrix is fine", "2.2. Melt vs. Solid"].map(|t| line(t, 0.0)).to_vec();
        assert!(numbered_heads(&[(1, runs_in)]).iter().all(|h| !h.1.contains("Matrix")));
        let wide = |text: &str, y: f64| TextLine { bbox: [50.0, y, 300.0, y + 10.0], ..line(text, y) };
        let list = vec![line("1. Introduction", 100.0), line("2. Results", 80.0), wide("3. The diagrams work well for", 60.0), wide("many of the younger and also Proterozoic", 48.0), wide("ophiolites, as shown above", 36.0)];
        assert!(!numbered_heads(&[(1, list)]).contains(&(1, "3. The diagrams work well for".to_string())));
        assert!(is_section("Discussion") && !is_section("discussion."));

        let numbers = page_numbers(&[(1, vec![line("320", 800.0), line("7", 40.0)]), (2, vec![line("321", 800.0), line("40", 40.0)])]);
        assert_eq!(numbers.len(), 2);
        assert!(numbers.contains(&(1, "320".into())) && numbers.contains(&(2, "321".into())));
    }

    #[test]
    fn docx_keeps_tables_and_figures() {
        let mut doc = table_doc();
        let mut text = String::from("BT /F1 10 Tf 72 740 Td (The table lists the composition of the olivine grains measured here.) Tj ET ");
        for (r, row) in [["Oxide", "Core", "Rim"], ["SiO2", "38.2", "39.1"], ["FeO", "21.7", "18.3"], ["MgO", "39.9", "42.5"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                text.push_str(&format!("BT /F1 10 Tf {} {} Td ({cell}) Tj ET ", 72 + c * 90, 700 - r * 14));
            }
        }
        text.push_str("BT /F1 10 Tf 72 620 Td (Discussion) Tj ET BT /F1 10 Tf 72 300 Td (Fig. 1. A grain of olivine beside the melt vein.) Tj ET");
        let id = doc.get_pages()[&1];
        doc.change_page_content(id, text.into_bytes()).unwrap();
        let mut png = Vec::new();
        image::RgbImage::from_pixel(4, 4, image::Rgb([9, 90, 9])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        crate::media::add_image(&mut doc, 1, (0.2, 0.3), (0.6, 0.6), &png).unwrap();
        let z = to_docx(&doc).unwrap();
        let body = unzip(&z, "word/document.xml");
        let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s} missing: {body}"));
        assert!(at("The table lists") < at("<w:tbl>") && at("</w:tbl>") < at("Discussion") && at("Discussion") < at("<w:drawing>") && at("<w:drawing>") < at("Fig. 1. A grain"));
        assert!(body.contains(r#"<w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t xml:space="preserve">Discussion"#));
        assert_eq!((body.matches("<w:tr>").count(), body.matches("<w:tc>").count(), body.matches("38.2").count()), (4, 12, 1));
        // The same table in Excel and Word files of its own.
        let tables = crate::tables::find_tables(&doc, &[1], false);
        assert_eq!(tables.len(), 1);
        let book = tables_xlsx(&tables).unwrap();
        let sheet = unzip(&book, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains("<v>38.2</v>") && sheet.contains(r#"t="inlineStr"><is><r><rPr>"#) && sheet.contains(r#"<mergeCell ref="A1:C1"/>"#), "{sheet}");
        assert!(unzip(&book, "xl/styles.xml").contains(r#"formatCode="0.0""#));
        assert!(unzip(&tables_docx(&tables).unwrap(), "word/document.xml").contains("<w:tblHeader/>"));
        assert!(tables_csv(&tables).contains("SiO2,38.2,39.1\n"));
        assert!(unzip(&z, "word/_rels/document.xml.rels").contains("media/image1.png"));
    }

    #[test]
    fn pptx_has_one_picture_slide_per_page() {
        let snap = crate::render::RenderSnapshot::from_document(&table_doc()).unwrap();
        let img = snap.render_page(1, 1.0).unwrap();
        let page = (img.to_png().unwrap(), img.width, img.height);
        let z = to_pptx(&[page.clone(), page]).unwrap();
        assert!(unzip(&z, "ppt/slides/slide2.xml").contains(r#"r:embed="rId2""#));
        assert!(unzip(&z, "ppt/presentation.xml").contains(r#"<p:sldSz cx="9144000" cy="11833411"/>"#), "{}", unzip(&z, "ppt/presentation.xml"));
    }

    #[test]
    fn percentages_are_numbers_in_excel() {
        let cell = |(col, t): (usize, &str)| crate::tables::Cell { col, span: 1, runs: vec![Run { text: t.into(), ..Run::default() }], ..Default::default() };
        let rows = [["Share", "Error"], ["12.5%", "7 %"], ["−0.07%", "5–7%"]].map(|r| r.into_iter().enumerate().map(cell).collect()).to_vec();
        let book = tables_xlsx(&[Table { rows, columns: 2, header: 1, ..Table::default() }]).unwrap();
        let (sheet, styles) = (unzip(&book, "xl/worksheets/sheet1.xml"), unzip(&book, "xl/styles.xml"));
        assert!(["<v>0.125</v>", "<v>0.07</v>", "<v>-0.0007</v>", "5–7%"].iter().all(|v| sheet.contains(v)), "{sheet}");
        assert!(styles.contains(r#"numFmtId="204" formatCode="0.0%""#) && styles.contains(r#"<xf numFmtId="9""#), "{styles}");
    }

    #[test]
    fn xlsx_splits_columns_and_numbers() {
        let z = to_xlsx(&table_doc()).unwrap();
        let sheet = unzip(&z, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(r#"<c r="A3" t="inlineStr"><is><t xml:space="preserve">NWA 7031</t>"#), "{sheet}");
        assert!(sheet.contains(r#"<c r="B3" s="2"><v>23.5</v></c>"#), "{sheet}");
        // A list of references, a sample's name and a long number stay as they are printed.
        let row = ["14,15", "0012", "12345678901234567890", "1,234", "20.0", "−3.50"].map(String::from).to_vec();
        let sheet = unzip(&xlsx_from_sheets(&[("A".into(), vec![row])]).unwrap(), "xl/worksheets/sheet1.xml");
        for has in ["14,15</t>", "0012</t>", "12345678901234567890</t>", r#"s="1"><v>1234</v>"#, r#"s="2"><v>20</v>"#, r#"s="3"><v>-3.5</v>"#] {
            assert!(sheet.contains(has), "{has} {sheet}");
        }
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(27), "AB");
    }

    #[test]
    fn xlsx_keeps_sideways_and_close_lines_apart() {
        let mut doc = table_doc();
        let page = doc.get_pages()[&1];
        // Two lines read upwards, and two columns whose lines are not quite level.
        doc.add_page_contents(
            page,
            b"BT /F1 10 Tf 0 1 -1 0 300 100 Tm (Olivine) Tj ET BT /F1 10 Tf 0 1 -1 0 300 220 Tm (12.5) Tj ET BT /F1 10 Tf 0 1 -1 0 314 100 Tm (Pyroxene) Tj ET \
              BT /F1 10 Tf 72 500 Td (left one) Tj ET BT /F1 10 Tf 72 488 Td (left two) Tj ET BT /F1 10 Tf 90 494 Td (between) Tj ET"
                .to_vec(),
        )
        .unwrap();
        let rows = table_rows(&doc, 1);
        let has = |r: &[&str]| assert!(rows.iter().any(|x| x == r), "{r:?} {rows:?}");
        has(&["Olivine", "12.5"]);
        has(&["Pyroxene"]);
        // Every letter once.
        let all: usize = rows.iter().flatten().map(|c| c.chars().filter(|c| *c != ' ').count()).sum();
        let page: usize = page_glyphs(&doc, 1).unwrap().iter().map(|g| g.text.trim().chars().count()).sum();
        assert_eq!(all, page, "{rows:?}");
    }

    #[test]
    fn heads_in_other_languages_and_with_roman_numbers() {
        for t in ["Introducción", "II. METODE PENELITIAN", "3. Результаты и обсуждение", "C. SIMPULAN", "Bibliografía", "Wnioski", "结论", "نتیجه‌گیری", "RESULTADOS Y DISCUSIÓN:"] {
            assert!(is_section(t), "{t}");
        }
        assert!(!["resultados.", "Los resultados de la muestra", "V. Hasil, M. Ivanov", "Table", "reference"].iter().any(|t| is_section(t)));
        let line = |t: &str, y: f64| TextLine { text: t.into(), bbox: [50.0, y, 290.0, y + 10.0], size: 10.0 };
        let paper = ["I. PENDAHULUAN", "Inflasi adalah kenaikan harga barang", "II. TINJAUAN PUSTAKA", "2.1 Inflasi", "III. DATA", "1. Harga beras", "IV. PENUTUP AKHIR", "V. Petrov, M. Ivanov"];
        let lines: Vec<TextLine> = paper.iter().enumerate().map(|(i, t)| line(t, 700.0 - 30.0 * i as f64)).collect();
        let mut found: Vec<String> = numbered_heads(&[(1, lines)]).into_iter().map(|h| h.1).collect();
        found.sort();
        assert_eq!(found, ["2.1 Inflasi", "I. PENDAHULUAN", "II. TINJAUAN PUSTAKA", "III. DATA", "IV. PENUTUP AKHIR"]);
    }

    #[test]
    fn displayed_equations_and_heads_in_bold_are_found() {
        let at = |t: &str, x0: f64, y: f64, x1: f64| TextLine { text: t.into(), bbox: [x0, y, x1, y + 10.0], size: 10.0 };
        let page = vec![
            at("the pressure is given by the momentum equation of the shock", 50.0, 700.0, 290.0),
            at("us U", 110.0, 680.0, 130.0),
            at("Ps = + Po (1)", 80.0, 673.0, 290.0),
            at("vo", 115.0, 665.0, 125.0),
            at("where the particle velocity is half the impact velocity and", 50.0, 645.0, 290.0),
            at("n = 12.", 50.0, 633.0, 90.0),
            at("The samples were cut into plates of the same thickness", 50.0, 621.0, 290.0),
        ];
        let found = equations(&page, 10.0, &[]);
        assert_eq!(found.len(), 1, "{found:?}");
        // The whole fraction, and neither the text around it nor the end of a sentence.
        assert!(found[0].0[1] <= 665.0 && found[0].0[3] >= 690.0 && found[0].0[1] >= 655.0 && found[0].0[3] <= 700.0, "{found:?}");
        assert!(equations(&page, 10.0, &[[40.0, 600.0, 300.0, 720.0]]).is_empty());

        let (roman, bold) = ((1, 0), (2, 0));
        let mut lines = Vec::new();
        let mut fonts = Vec::new();
        let mut y = 700.0;
        for (t, f, gap) in [
            ("The rocks were studied in thin sections with a microscope", roman, 12.0),
            ("Optical properties", bold, 22.0),
            ("The mineral is colourless and has a high refractive index", roman, 12.0),
            ("and it shows no cleavage in any of the many grains seen here", roman, 12.0),
            ("Raman spectra", bold, 22.0),
            ("Spectra were taken with a green laser at the lowest power", roman, 12.0),
            ("Important", bold, 12.0),
            ("words inside a paragraph are no heads even if they are bold", roman, 12.0),
        ] {
            y -= gap;
            lines.push(at(t, 50.0, y, 290.0));
            fonts.push(Some(f));
        }
        let mut heads: Vec<String> = font_heads(&[(1, lines)], &[fonts], 10.0).into_iter().map(|h| h.1).collect();
        heads.sort();
        assert_eq!(heads, ["Optical properties", "Raman spectra"]);
    }
}
