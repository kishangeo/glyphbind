//! Times the work the app does after every edit, on a real PDF.
//! `GLYPHBIND_PROBE=file.pdf cargo test --release -p glyphbind-core --test perf_probe -- --ignored --nocapture`
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::time::Instant;

fn t<R>(name: &str, f: impl FnOnce() -> R) -> R {
    let s = Instant::now();
    let r = f();
    println!("{name:>22}: {:>8.1} ms", s.elapsed().as_secs_f64() * 1000.0);
    r
}

#[test]
#[ignore]
fn per_edit_costs() {
    let Ok(path) = std::env::var("GLYPHBIND_PROBE") else { return };
    use glyphbind_core::*;
    let mut session = t("open", || DocumentSession::open(&path).unwrap());
    t("fast_clone (per edit)", || fast_clone(&mut session.document));
    let doc = &session.document;
    t("overview", || session.overview());
    t("run_preflight", || preflight::run_preflight(doc));
    t("audit_accessibility", || accessibility::audit_accessibility(doc));
    t("list_bookmarks", || outline::list_bookmarks(doc));
    t("list_attachments", || outline::list_attachments(doc));
    t("list_annotations", || annotations::list_annotations(doc));
    t("list_fields", || forms::list_fields(doc));
    t("page_labels", || outline::page_labels(doc));
    t("list_figures", || accessibility::list_figures(doc));
    t("list_javascript", || outline::list_javascript(doc));
    t("page_label_ranges", || outline::page_label_ranges(doc));
    t("extract_page_text(1)", || inspect::extract_page_text(doc, 1));
    let c = t("document.clone (undo)", || doc.clone());
    t("snapshot (worker)", || render::RenderSnapshot::from_owned(c).unwrap());
}
