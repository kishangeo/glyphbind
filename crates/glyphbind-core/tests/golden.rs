//! Golden-image tests: documents of the kinds that tend to break renderers (rotated pages,
//! pictures, comments, form fields, encrypted files) are rendered and compared with stored
//! pictures in tests/golden/. A change in rendering shows up here on every platform's CI.
//!
//! A missing golden picture is written on the first run. After an intended rendering change,
//! run with GLYPHBIND_BLESS=1 to replace them, and look at the new pictures before keeping them.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use glyphbind_core::*;
use std::path::PathBuf;

/// 36 pixels per inch: small files, still enough to see text, rotation and pictures.
const SCALE: f32 = 0.5;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden")
}

fn text_page() -> lopdf::Document {
    let mut doc = pages::blank_document(300.0, 200.0);
    let style = stamp::TextStyle { size: 28.0, ..Default::default() };
    stamp::add_text_at(&mut doc, 1, 0.08, 0.3, "Ringwoodite", &style).unwrap();
    stamp::add_text_at(&mut doc, 1, 0.08, 0.6, "MgSiO3 · 23 GPa", &Default::default()).unwrap();
    doc
}

fn cases() -> Vec<(&'static str, lopdf::Document)> {
    let mut v = vec![("text", text_page())];

    let mut rotated = text_page();
    pages::rotate_pages(&mut rotated, &[1], 90).unwrap();
    v.push(("rotated", rotated));

    let mut picture = pages::blank_document(300.0, 200.0);
    let img = image::RgbImage::from_fn(40, 20, |x, y| image::Rgb([(x * 6) as u8, (y * 12) as u8, 160]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    media::add_image(&mut picture, 1, (0.1, 0.1), (0.9, 0.7), &png).unwrap();
    v.push(("picture", picture));

    let mut comments = text_page();
    annotations::add_note(&mut comments, 1, 0.8, 0.2, "Check the Raman shift", "K").unwrap();
    v.push(("comment", comments));

    let mut form = text_page();
    forms::add_field(&mut form, 1, (0.08, 0.75), (0.6, 0.9), forms::NewField::Text, "sample").unwrap();
    forms::add_field(&mut form, 1, (0.7, 0.75), (0.78, 0.87), forms::NewField::CheckBox, "shocked").unwrap();
    v.push(("form", form));

    // Encrypted with a password, saved and opened again: must look like the plain page.
    let dir = std::env::temp_dir().join(format!("gb-golden-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("locked.pdf");
    let mut s = DocumentSession::from_document(text_page());
    s.protection = Some(security::Protection { user_password: "olivine".into(), ..Default::default() });
    s.save_as(&path).unwrap();
    let reopened = DocumentSession::open_with_password(&path, "olivine").unwrap().document;
    let _ = std::fs::remove_dir_all(&dir);
    v.push(("encrypted", reopened));
    v
}

/// Share of pixels that differ by more than a small amount in any channel (anti-aliasing
/// may differ slightly between processors).
fn difference(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
    if a.dimensions() != b.dimensions() {
        return 1.0;
    }
    let differ = a.pixels().zip(b.pixels()).filter(|(p, q)| p.0.iter().zip(q.0.iter()).any(|(x, y)| x.abs_diff(*y) > 24)).count();
    differ as f64 / (a.width() * a.height()).max(1) as f64
}

#[test]
fn rendering_matches_the_golden_pictures() {
    let bless = std::env::var_os("GLYPHBIND_BLESS").is_some();
    let dir = golden_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let mut failures = Vec::new();
    for (name, doc) in cases() {
        let r = render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, SCALE).unwrap();
        let got = image::RgbaImage::from_raw(r.width, r.height, r.rgba).unwrap();
        // The page must not be blank (a renderer that draws nothing would match a blank golden).
        assert!(got.pixels().any(|p| p.0[0] < 200 || p.0[1] < 200 || p.0[2] < 200), "{name}: nothing drawn");
        let file = dir.join(format!("{name}.png"));
        if bless || !file.exists() {
            got.save(&file).unwrap();
            continue;
        }
        let want = image::open(&file).unwrap().to_rgba8();
        let d = difference(&got, &want);
        if d > 0.005 {
            let out = std::env::temp_dir().join(format!("glyphbind-golden-{name}-actual.png"));
            let _ = got.save(&out);
            failures.push(format!("{name}: {:.2}% of pixels differ (actual picture: {})", d * 100.0, out.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    // The encrypted file reopened looks like the plain one.
    let a = image::open(dir.join("text.png")).unwrap().to_rgba8();
    let b = image::open(dir.join("encrypted.png")).unwrap().to_rgba8();
    assert!(difference(&a, &b) < 0.001, "the decrypted page renders differently");
}
