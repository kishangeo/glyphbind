//! Page rasterization via `hayro` (pure Rust, CPU only).

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use lopdf::Document;

use crate::error::{GlyphbindError, Result};

/// Largest bitmap edge we will produce, in pixels (hayro's pixmaps are u16-sized).
const MAX_EDGE_PX: f32 = 8192.0;

/// An opaque RGBA8 bitmap of one page (white background, so premultiplied == straight alpha).
pub struct RenderedPage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Pixels per PDF point actually used (after clamping).
    pub scale: f32,
}

impl RenderedPage {
    /// The part between two points given as fractions of the page (from its top-left), as RGB.
    pub fn crop(&self, from: (f64, f64), to: (f64, f64)) -> Option<(u32, u32, Vec<u8>)> {
        let px = |f: f64, n: u32| ((f.clamp(0.0, 1.0) * n as f64).round() as u32).min(n);
        let (x0, x1) = (px(from.0.min(to.0), self.width), px(from.0.max(to.0), self.width));
        let (y0, y1) = (px(from.1.min(to.1), self.height), px(from.1.max(to.1), self.height));
        let (w, h) = (x1.checked_sub(x0)?, y1.checked_sub(y0)?);
        if w < 2 || h < 2 {
            return None;
        }
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * self.width + x) * 4) as usize;
                rgb.extend_from_slice(&self.rgba[i..i + 3]);
            }
        }
        Some((w, h, rgb))
    }
}

/// A parsed, render-ready snapshot of a document.
///
/// Built from the in-memory `lopdf` document, so it reflects unsaved edits.
/// Rebuild it after every edit.
pub struct RenderSnapshot {
    pdf: Pdf,
}

impl RenderSnapshot {
    pub fn from_document(doc: &Document) -> Result<Self> {
        Self::from_owned(doc.clone())
    }

    /// Like [`from_document`](Self::from_document) but consumes the document,
    /// avoiding a second copy when the caller already cloned it (e.g. to hand it to a thread).
    pub fn from_owned(mut doc: Document) -> Result<Self> {
        let mut bytes = Vec::new();
        // A full re-serialize per edit: ~25 ms for a 38 MB book, ~90 ms for 141 MB (measured), so incremental saves are not needed yet.
        doc.save_to(&mut bytes)?;
        Self::from_bytes(bytes)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        let pdf = Pdf::new(bytes).map_err(|e| {
            GlyphbindError::InvalidArgument(format!("Renderer could not parse PDF: {e:?}"))
        })?;
        Ok(Self { pdf })
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().iter().count()
    }

    /// Renders a 1-based page at `scale` pixels per PDF point (1.0 = 72 dpi).
    /// Honors /Rotate and the CropBox. The scale is clamped so neither edge exceeds 8192 px.
    pub fn render_page(&self, page_number: u32, scale: f32) -> Result<RenderedPage> {
        self.painter().page(page_number, scale)
    }

    /// Draws several pages one after the other, keeping what they share (fonts, letter shapes).
    pub fn painter(&self) -> Painter<'_> {
        Painter { snap: self, cache: RenderCache::new(), pages: 0 }
    }
}

/// See [`RenderSnapshot::painter`]. Stays on one thread.
pub struct Painter<'a> {
    snap: &'a RenderSnapshot,
    cache: RenderCache<'a>,
    pages: u32,
}

/// The renderer's cache only grows: it is started afresh after this many pages.
const PAGES_PER_CACHE: u32 = 24;

impl<'a> Painter<'a> {
    pub fn page(&mut self, page_number: u32, scale: f32) -> Result<RenderedPage> {
        if self.pages >= PAGES_PER_CACHE {
            (self.cache, self.pages) = (RenderCache::new(), 0);
        }
        self.pages += 1;
        let pdf = &self.snap.pdf;
        let total = self.snap.page_count() as u32;
        let page = page_number
            .checked_sub(1)
            .and_then(|i| pdf.pages().get(i as usize))
            .ok_or(GlyphbindError::InvalidPage { page: page_number, total })?;

        let (w_pt, h_pt) = page.render_dimensions();
        let scale = scale.clamp(0.05, MAX_EDGE_PX / w_pt.max(h_pt).max(1.0));

        let pixmap = render(
            page,
            &self.cache,
            &InterpreterSettings::default(), // bundled standard-14 fonts as fallback
            &RenderSettings::default(),
            &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
        );

        Ok(RenderedPage {
            width: pixmap.width() as u32,
            height: pixmap.height() as u32,
            rgba: pixmap.data_as_u8_slice().to_vec(),
            scale,
        })
    }
}

impl RenderedPage {
    /// Encodes the bitmap as a PNG file.
    pub fn to_png(&self) -> Result<Vec<u8>> {
        let err = |e: png::EncodingError| GlyphbindError::InvalidArgument(format!("PNG encoding failed: {e}"));
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, self.width, self.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(err)?;
        writer.write_image_data(&self.rgba).map_err(err)?;
        writer.finish().map_err(err)?;
        Ok(out)
    }
}

#[cfg(test)]
mod crop_tests {
    use super::*;

    #[test]
    fn crop_takes_the_fraction_box() {
        let p = RenderedPage { width: 10, height: 4, rgba: (0..40u32).flat_map(|i| [i as u8, 0, 0, 255]).collect(), scale: 1.0 };
        let (w, h, rgb) = p.crop((0.5, 0.25), (0.2, 0.75)).unwrap();
        assert_eq!((w, h), (3, 2));
        assert_eq!(&rgb[..3], &[12, 0, 0]);
        assert!(p.crop((0.1, 0.1), (0.1, 0.9)).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Object, Stream};

    /// One 200x100 pt page, rotated 90°, with a black square in its lower-left corner.
    fn square_doc() -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content = doc.add_object(Stream::new(dictionary! {}, b"0 0 0 rg 0 0 50 50 re f".to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
            "Rotate" => 90,
            "Contents" => content,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        doc
    }

    #[test]
    fn renders_rotated_page_with_correct_size_and_content() {
        let snap = RenderSnapshot::from_document(&square_doc()).unwrap();
        assert_eq!(snap.page_count(), 1);
        let img = snap.render_page(1, 2.0).unwrap();
        // Rotated 90°: displayed 100x200 pt -> 200x400 px at scale 2.
        assert_eq!((img.width, img.height), (200, 400));
        assert_eq!(img.rgba.len(), 200 * 400 * 4);
        let px = |x: u32, y: u32| &img.rgba[((y * img.width + x) * 4) as usize..][..3];
        // User-space lower-left goes to the displayed top-left under /Rotate 90.
        assert_eq!(px(20, 20), [0, 0, 0], "square should be top-left");
        assert_eq!(px(180, 380), [255, 255, 255], "far corner should be white background");
        assert!(snap.render_page(2, 1.0).is_err());
        let png = img.to_png().unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
}
