//! Figures with their captions: finds "Fig. 3 …" / "Figure 3 …" captions, the images
//! they belong to, and exports each figure as a picture plus its caption text.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::Document;

use crate::error::Result;
use crate::render::{RenderSnapshot, RenderedPage};
use crate::text::TextLine;

/// A figure found in the document.
#[derive(Debug, Clone)]
pub struct Figure {
    pub page: u32,
    /// "Fig. 3", "Figure 2a" … as printed.
    pub label: String,
    pub caption: String,
    /// The figure's area on the page (user space); None when no image was found for it
    /// (e.g. a figure drawn only with vector graphics).
    pub area: Option<[f64; 4]>,
}

/// "Fig. 3", "Figure 12", "FIG. 2" at the start of a line.
fn caption_label(line: &str) -> Option<String> {
    let t = line.trim_start();
    let lower = t.to_lowercase();
    let plen = ["figure", "fig.", "fig"].iter().find(|p| lower.starts_with(*p))?.len();
    let after = t.get(plen..)?.trim_start();
    let num: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    if num.is_empty() {
        return None;
    }
    // "Fig. 3 shows…" in running text is not a caption: captions follow the number with
    // punctuation or a capital, e.g. "Fig. 3." / "Figure 3:" / "Fig. 3 BSE image".
    let tail = after[num.len()..].trim_start();
    let next = tail.chars().next();
    if !matches!(next, None | Some('.' | ':' | '|' | '-' | '–' | '—' | '(' | ')')) && !next.is_some_and(|c| c.is_uppercase() || c.is_ascii_lowercase() && tail.len() < 3) {
        return None;
    }
    let label_len = t.len() - tail.len();
    Some(t[..label_len].trim_end_matches(['.', ':', ' ']).to_string())
}

fn overlaps_x(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2]
}

/// Captions and figure areas on every page.
pub fn find_figures(doc: &Document) -> Vec<Figure> {
    let mut out = Vec::new();
    for page in 1..=doc.get_pages().len() as u32 {
        let Ok(glyphs) = crate::text::page_glyphs(doc, page) else { continue };
        let lines: Vec<TextLine> = crate::text::reading_lines(&glyphs);
        let images: Vec<[f64; 4]> = crate::text::page_images(doc, page).unwrap_or_default().into_iter().filter(|i| (i.bbox[2] - i.bbox[0]) > 30.0 && (i.bbox[3] - i.bbox[1]) > 30.0).map(|i| i.bbox).collect();
        let mut i = 0;
        let mut captions: Vec<(String, String, [f64; 4])> = Vec::new();
        while i < lines.len() {
            let Some(label) = caption_label(&lines[i].text) else {
                i += 1;
                continue;
            };
            // The caption runs on while lines follow closely below, up to the next caption.
            let mut text = lines[i].text.clone();
            let mut bbox = lines[i].bbox;
            let mut j = i + 1;
            while j < lines.len() && j - i < 25 {
                let (prev, l) = (&lines[j - 1], &lines[j]);
                let gap = prev.bbox[1] - l.bbox[3];
                if caption_label(&l.text).is_some() || gap > prev.size.max(l.size) * 0.9 || gap < -prev.size || !overlaps_x(&bbox, &l.bbox) {
                    break;
                }
                if text.ends_with('-') {
                    text.pop();
                } else {
                    text.push(' ');
                }
                text.push_str(&l.text);
                bbox = [bbox[0].min(l.bbox[0]), bbox[1].min(l.bbox[1]), bbox[2].max(l.bbox[2]), bbox[3].max(l.bbox[3])];
                j += 1;
            }
            captions.push((label, text, bbox));
            i = j;
        }
        // First the images above / below each caption; then side captions may use only
        // images no other caption has claimed.
        let mut chosen: Vec<Vec<usize>> = Vec::new();
        for (k, (_, _, cap)) in captions.iter().enumerate() {
            let ceiling = captions[..k].iter().filter(|c| overlaps_x(&c.2, cap) && c.2[1] > cap[3]).map(|c| c.2[1]).fold(f64::MAX, f64::min);
            let above: Vec<usize> = (0..images.len()).filter(|i| { let b = &images[*i]; overlaps_x(b, cap) && b[1] >= cap[3] - 2.0 && b[3] <= ceiling + 2.0 }).collect();
            let below: Vec<usize> = (0..images.len()).filter(|i| { let b = &images[*i]; overlaps_x(b, cap) && b[3] <= cap[1] + 2.0 }).collect();
            chosen.push(if !above.is_empty() {
                above
            } else {
                // Only the nearest band below.
                let top = below.iter().map(|i| images[*i][3]).fold(f64::MIN, f64::max);
                below.into_iter().filter(|i| images[*i][3] >= top - 200.0).collect()
            });
        }
        let claimed: std::collections::HashSet<usize> = chosen.iter().flatten().copied().collect();
        for (k, (label, caption, cap)) in captions.iter().enumerate() {
            if chosen[k].is_empty() {
                // A caption set beside its figure (common in Science / Nature layouts).
                chosen[k] = (0..images.len()).filter(|i| { let b = &images[*i]; !claimed.contains(i) && !overlaps_x(b, cap) && b[1] < cap[3] && cap[1] < b[3] }).collect();
            }
            let area = (!chosen[k].is_empty()).then(|| chosen[k].iter().map(|i| images[*i]).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]));
            out.push(Figure { page, label: label.clone(), caption: caption.clone(), area });
        }
    }
    out
}

/// The figure's area rendered as a picture (`dpi` dots per inch), including anything
/// drawn over the images (labels, arrows, scale bars).
pub fn render_figure(doc: &Document, snapshot: &RenderSnapshot, fig: &Figure, dpi: f32) -> Result<Option<RenderedPage>> {
    let Some(a) = fig.area else { return Ok(None) };
    let img = snapshot.render_page(fig.page, dpi / 72.0)?;
    let corners = [(a[0], a[1]), (a[2], a[3]), (a[0], a[3]), (a[2], a[1])];
    let fr: Vec<(f64, f64)> = corners.iter().filter_map(|(x, y)| crate::stamp::page_user_to_frac(doc, fig.page, *x, *y).ok()).collect();
    if fr.len() < 4 {
        return Ok(None);
    }
    let (w, h) = (img.width as f64, img.height as f64);
    let x0 = (fr.iter().map(|f| f.0).fold(f64::MAX, f64::min) * w).floor().clamp(0.0, w) as u32;
    let x1 = (fr.iter().map(|f| f.0).fold(f64::MIN, f64::max) * w).ceil().clamp(0.0, w) as u32;
    let y0 = (fr.iter().map(|f| f.1).fold(f64::MAX, f64::min) * h).floor().clamp(0.0, h) as u32;
    let y1 = (fr.iter().map(|f| f.1).fold(f64::MIN, f64::max) * h).ceil().clamp(0.0, h) as u32;
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return Ok(None);
    }
    let mut rgba = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0..y1 {
        let row = (y * img.width) as usize * 4;
        rgba.extend_from_slice(&img.rgba[row + x0 as usize * 4..row + x1 as usize * 4]);
    }
    Ok(Some(RenderedPage { width: x1 - x0, height: y1 - y0, rgba, scale: img.scale }))
}

/// Captions as Markdown, linking each exported picture (file names from `files`).
pub fn figures_markdown(figs: &[Figure], files: &[Option<String>], title: &str) -> String {
    let mut md = format!("# Figures: {title}\n");
    for (f, file) in figs.iter().zip(files) {
        md.push_str(&format!("\n## {} (page {})\n\n", f.label, f.page));
        if let Some(name) = file {
            md.push_str(&format!("![{}]({})\n\n", f.label, name.replace(' ', "%20")));
        }
        md.push_str(&f.caption);
        md.push('\n');
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_labels() {
        assert_eq!(caption_label("Fig. 3 BSE image of the melt vein").as_deref(), Some("Fig. 3"));
        assert_eq!(caption_label("Figure 12: Raman spectra").as_deref(), Some("Figure 12"));
        assert_eq!(caption_label("FIG. 2. Diffraction pattern").as_deref(), Some("FIG. 2"));
        assert_eq!(caption_label("Fig. 7 Phase transition model").as_deref(), Some("Fig. 7"));
        assert_eq!(caption_label("Fig. 3 shows the melt vein"), None);
        assert_eq!(caption_label("Figures are shown"), None);
        assert_eq!(caption_label("The figure 3 shows"), None);
    }

    #[test]
    fn figure_with_caption_is_found_and_cut_out() {
        let mut doc = crate::pages::blank_document(400.0, 500.0);
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 8, 8);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&[200, 30, 30].repeat(64)).unwrap();
        }
        // Image in the upper part, caption right below it, body text further down.
        crate::media::add_image(&mut doc, 1, (0.2, 0.1), (0.8, 0.5), &png).unwrap();
        let st = crate::stamp::TextStyle { size: 9.0, ..Default::default() };
        crate::stamp::add_text_block(&mut doc, 1, 0.2, 0.52, &["Fig. 1 Red test square used to".into(), "check figure export".into()], &st, 11.0).unwrap();
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.8, "Body text continues here.", &st).unwrap();
        let figs = find_figures(&doc);
        assert_eq!(figs.len(), 1, "{figs:?}");
        assert_eq!(figs[0].label, "Fig. 1");
        assert_eq!(figs[0].caption, "Fig. 1 Red test square used to check figure export");
        let snap = RenderSnapshot::from_document(&doc).unwrap();
        let img = render_figure(&doc, &snap, &figs[0], 72.0).unwrap().unwrap();
        // The square image fitted (aspect kept) into a 240 × 200 pt box: 200 × 200 px at 72 dpi.
        assert!((img.width as i32 - 200).abs() <= 2 && (img.height as i32 - 200).abs() <= 2, "{}x{}", img.width, img.height);
        let red = img.rgba.chunks(4).filter(|p| p[0] > 150 && p[1] < 80).count();
        assert!(red as f64 > 0.9 * (img.width * img.height) as f64);
        let md = figures_markdown(&figs, &[Some("Fig 1 (p1).png".into())], "Test");
        assert!(md.contains("![Fig. 1](Fig%201%20(p1).png)") && md.contains("check figure export"));
    }
}
