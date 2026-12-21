//! Export to Word (.docx) and Excel (.xlsx), written directly as Office Open XML.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::io::Write;

use lopdf::Document;

use crate::error::{GlyphbindError, Result};
use crate::text::{group_lines, page_glyphs, reading_lines, Glyph};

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

/// Paragraphs of a page in reading order. Lines are joined until a vertical gap,
/// a jump to the next column, or a change to/from heading size; hyphenated line
/// breaks are re-joined. Returns (text, is_heading).
fn paragraphs(doc: &Document, page: u32) -> Vec<(String, bool)> {
    let glyphs = page_glyphs(doc, page).unwrap_or_default();
    let mut sizes: Vec<f64> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).map(|g| g.size).collect();
    sizes.sort_by(|a, b| a.total_cmp(b));
    let body = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    // Headings: clearly larger than body text and made of words (not page marks like "123").
    let is_heading = |t: &str, size: f64| size > body * 1.25 && t.chars().filter(|c| c.is_alphabetic()).count() >= 4;

    let mut out: Vec<(String, bool)> = Vec::new();
    let mut cur = String::new();
    let mut cur_heading = false;
    let mut prev: Option<crate::text::TextLine> = None;
    for l in reading_lines(&glyphs) {
        let heading = is_heading(&l.text, l.size);
        let new_para = match &prev {
            None => true,
            Some(p) => {
                let h = (p.bbox[3] - p.bbox[1]).max(1.0);
                p.bbox[1] - l.bbox[3] > h * 0.8 || l.bbox[1] > p.bbox[3] || heading != cur_heading
            }
        };
        if new_para && !cur.trim().is_empty() {
            out.push((std::mem::take(&mut cur).trim().to_string(), cur_heading));
        }
        if new_para {
            cur.clear();
            cur_heading = heading;
        }
        if cur.ends_with('-') && l.text.chars().next().is_some_and(char::is_lowercase) {
            cur.pop();
        } else if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(&l.text);
        prev = Some(l);
    }
    if !cur.trim().is_empty() {
        out.push((cur.trim().to_string(), cur_heading));
    }
    out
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

fn para_xml(text: &str, style: Para) -> String {
    let p = |id: &str| format!("<w:pPr><w:pStyle w:val=\"{id}\"/></w:pPr>");
    match style {
        Para::PageBreak => "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>".into(),
        Para::Normal => format!("<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", xml(text)),
        Para::Heading1 => format!("<w:p>{}<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", p("Heading1"), xml(text)),
        Para::Heading2 => format!("<w:p>{}<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", p("Heading2"), xml(text)),
        Para::Quote => format!("<w:p>{}<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", p("Quote"), xml(text)),
    }
}

/// A Word document from styled paragraphs.
pub fn docx_from_paragraphs(paras: &[(String, Para)]) -> Result<Vec<u8>> {
    docx_package(&paras.iter().map(|(t, s)| para_xml(t, *s)).collect::<String>())
}

/// The document's text as a Word document: paragraphs, headings, one page per page.
pub fn to_docx(doc: &Document) -> Result<Vec<u8>> {
    let n = doc.get_pages().len() as u32;
    let mut paras = Vec::new();
    for p in 1..=n {
        for (text, heading) in paragraphs(doc, p) {
            paras.push((text, if heading { Para::Heading1 } else { Para::Normal }));
        }
        if p < n {
            paras.push((String::new(), Para::PageBreak));
        }
    }
    docx_from_paragraphs(&paras)
}

fn docx_package(body: &str) -> Result<Vec<u8>> {
    let mut z = Zip::new();
    z.add(
        "[Content_Types].xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#,
    )?;
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
    )?;
    z.add(
        "word/_rels/document.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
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
    z.add(
        "word/document.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/></w:sectPr></w:body></w:document>"#
        )
        .as_bytes(),
    )?;
    Ok(z.finish())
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

/// Rows of cells on a page: each line, split where there is a wide gap.
fn table_rows(doc: &Document, page: u32) -> Vec<Vec<String>> {
    let glyphs = page_glyphs(doc, page).unwrap_or_default();
    let refs: Vec<&Glyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
    // Group into lines first, then cut each line at gaps wider than ~1.5 em.
    let mut rows = Vec::new();
    for line in group_lines(&refs) {
        let mut cells: Vec<String> = Vec::new();
        let mut members: Vec<&Glyph> = refs
            .iter()
            .copied()
            .filter(|g| {
                let c = ((g.bbox[0] + g.bbox[2]) / 2.0, (g.bbox[1] + g.bbox[3]) / 2.0);
                c.0 >= line.bbox[0] - 0.01 && c.0 <= line.bbox[2] + 0.01 && c.1 >= line.bbox[1] - 0.01 && c.1 <= line.bbox[3] + 0.01
            })
            .collect();
        members.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
        let visible = crate::text::word_gap(&members);
        let mut cur = String::new();
        let mut prev: Option<&Glyph> = None;
        for g in members {
            if let Some(p) = prev {
                let gap = g.bbox[0] - p.bbox[2];
                if gap > g.size * 1.5 {
                    cells.push(std::mem::take(&mut cur));
                } else if g.starts_word(p, gap, visible) {
                    cur.push(' ');
                }
            }
            cur.push_str(&g.text);
            prev = Some(g);
        }
        cells.push(cur);
        rows.push(cells.into_iter().map(|c| c.trim().to_string()).collect());
    }
    rows
}

/// Text laid out as spreadsheet rows and columns, one worksheet per page.
pub fn to_xlsx(doc: &Document) -> Result<Vec<u8>> {
    let n = doc.get_pages().len() as u32;
    if n == 0 {
        return Err(GlyphbindError::InvalidArgument("Empty document".into()));
    }
    let sheets: Vec<(String, Vec<Vec<String>>)> = (1..=n).map(|p| (format!("Page {p}"), table_rows(doc, p))).collect();
    xlsx_from_sheets(&sheets)
}

/// An Excel workbook with one worksheet per (name, rows). Numbers become numeric cells.
pub fn xlsx_from_sheets(input: &[(String, Vec<Vec<String>>)]) -> Result<Vec<u8>> {
    if input.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Nothing to export".into()));
    }
    let mut z = Zip::new();
    let mut overrides = String::new();
    let mut sheets = String::new();
    let mut rels = String::new();
    for (i, (name, rows)) in input.iter().enumerate() {
        let p = i + 1;
        // Sheet names: at most 31 characters, without []:*?/\
        let name: String = name.chars().filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\')).take(31).collect();
        overrides.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{p}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
        sheets.push_str(&format!(r#"<sheet name="{}" sheetId="{p}" r:id="rId{p}"/>"#, xml(&name)));
        rels.push_str(&format!(r#"<Relationship Id="rId{p}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{p}.xml"/>"#));
        let mut data = String::new();
        for (r, row) in rows.iter().enumerate() {
            data.push_str(&format!(r#"<row r="{}">"#, r + 1));
            for (c, cell) in row.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                let at = format!("{}{}", col_name(c), r + 1);
                let numeric = cell.replace(',', "");
                if !numeric.is_empty() && numeric.parse::<f64>().is_ok_and(|v| v.is_finite()) && !numeric.starts_with('+') {
                    data.push_str(&format!(r#"<c r="{at}"><v>{numeric}</v></c>"#));
                } else {
                    data.push_str(&format!(r#"<c r="{at}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, xml(cell)));
                }
            }
            data.push_str("</row>");
        }
        z.add(
            &format!("xl/worksheets/sheet{p}.xml"),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#)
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
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#,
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
            b"BT /F1 18 Tf 72 740 Td (Results) Tj ET BT /F1 10 Tf 72 700 Td (Sample) Tj 120 0 Td (Pressure) Tj ET BT /F1 10 Tf 72 686 Td (NWA 7031) Tj 120 0 Td (23.5) Tj ET".to_vec(),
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
        let pos = zip.windows(name.len()).position(|w| w == name.as_bytes()).expect("entry missing");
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
        assert!(body.contains(r#"<w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t xml:space="preserve">Results</w:t>"#), "{body}");
        assert!(body.contains("NWA 7031"));
        assert!(unzip(&z, "docProps/core.xml").contains("<dc:creator>kishan tiwari</dc:creator>"));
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
    fn xlsx_splits_columns_and_numbers() {
        let z = to_xlsx(&table_doc()).unwrap();
        let sheet = unzip(&z, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(r#"<c r="A3" t="inlineStr"><is><t xml:space="preserve">NWA 7031</t>"#), "{sheet}");
        assert!(sheet.contains(r#"<c r="B3"><v>23.5</v></c>"#), "{sheet}");
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(27), "AB");
    }
}
