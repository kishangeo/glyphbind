//! Robustness: random and damaged input into the readers that take files from outside
//! (repair, XPS, EPUB / CBZ, e-mail, XFDF, SyncTeX, JBIG2 / image decoding, JavaScript) must
//! return errors, never crash. A cheap stand-in for cargo-fuzz (which needs nightly Rust).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use glyphbind_core::*;

fn bytes(seed: &mut u64, n: usize) -> Vec<u8> {
    (0..n)
        .map(|_| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            (*seed >> 24) as u8
        })
        .collect()
}

/// Real files with bytes overwritten here and there.
fn damaged(base: &[u8], seed: &mut u64, hits: usize) -> Vec<u8> {
    let mut b = base.to_vec();
    for _ in 0..hits {
        let r = bytes(seed, 3);
        if b.is_empty() {
            break;
        }
        let i = ((r[0] as usize) << 8 | r[1] as usize) * 7919 % b.len();
        b[i] = r[2];
    }
    b
}

#[test]
fn readers_survive_random_and_damaged_input() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut pdf = Vec::new();
    let mut doc = pages::blank_document(200.0, 200.0);
    stamp::add_text_at(&mut doc, 1, 0.1, 0.5, "Ringwoodite", &Default::default()).unwrap();
    doc.save_to(&mut pdf).unwrap();
    let mut zip = Vec::new();
    {
        // A small valid EPUB-like zip to damage.
        let snap = render::RenderSnapshot::from_document(&doc).unwrap();
        zip.extend(convertin::pdf_to_cbz(&snap, &[1], 20.0).unwrap());
    }
    for round in 0..200 {
        let n = 1 + (round * 37) % 3000;
        let rnd = bytes(&mut seed, n);
        let _ = edittools::repair(&rnd);
        let _ = edittools::repair(&damaged(&pdf, &mut seed, 1 + round % 20));
        let _ = xps::xps_to_pdf(&rnd);
        let _ = convertin::cbz_to_pdf(&damaged(&zip, &mut seed, 1 + round % 10));
        let dir = std::env::temp_dir().join(format!("gb-fuzz-{}-{round}", std::process::id()));
        let _ = convertin::epub_to_html(&damaged(&zip, &mut seed, 3), &dir);
        let _ = convertin::eml_to_html(&rnd, &dir);
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&rnd).into_owned();
        let mut d = doc.clone();
        let _ = review::import_comments_xfdf(&mut d, &format!("<xfdf><annots><highlight page=\"0\" coords=\"{text}\" rect=\"1,2\">{text}</highlight></annots></xfdf>"));
        let _ = synctex::SyncTex::parse(&format!("Content:\n{{1\n[{text}\n"), std::path::Path::new("."));
        let _ = plugins::run_check(&text, &doc);
        let _ = review::signature_from_photo(&rnd);
        let _ = media::images_to_pdf(&[rnd.clone()]);
    }
}

/// A damaged paper is opened, read (text, plot data, manuscript checks) and drawn: errors are
/// fine, panics are not. The valid file is cut short at 40 places and has bytes overwritten
/// in 200 copies.
#[test]
fn damaged_papers_open_read_and_draw_without_crashing() {
    let mut doc = pages::blank_document(300.0, 400.0);
    stamp::add_text_block(&mut doc, 1, 0.1, 0.1, &vec!["Ringwoodite at 20 GPa (see Fig. 1).".to_string(); 4], &stamp::TextStyle { size: 10.0, ..Default::default() }, 14.0).unwrap();
    let mut good = Vec::new();
    doc.save_to(&mut good).unwrap();
    let mut cases: Vec<Vec<u8>> = (1..=40).map(|i| good[..good.len() * i / 41].to_vec()).collect();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for round in 0..200 {
        cases.push(damaged(&good, &mut seed, 1 + round % 6));
    }
    let mut crashed = Vec::new();
    for (i, c) in cases.into_iter().enumerate() {
        let ok = std::panic::catch_unwind(move || {
            let Ok(doc) = lopdf::Document::load_mem(&c) else { return };
            let n = doc.get_pages().len() as u32;
            for p in 1..=n.min(3) {
                let _ = text::page_text(&doc, p);
                let _ = plotdata::series_in(&doc, p, [0.0, 0.0, 1.0, 1.0]);
            }
            let _ = peerreview::check_manuscript(&doc);
            if let Ok(snap) = render::RenderSnapshot::from_document(&doc) {
                for p in 1..=n.min(2) {
                    let _ = snap.render_page(p, 0.25);
                }
            }
        });
        if ok.is_err() {
            crashed.push(i);
        }
    }
    assert!(crashed.is_empty(), "damaged copies that crashed: {crashed:?}");
}
