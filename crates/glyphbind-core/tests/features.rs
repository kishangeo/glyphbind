//! End-to-end checks for comments, bookmarks, attachments, forms, search and saving.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use glyphbind_core::annotations::{add_markup, add_note, delete_annotation, list_annotations, Markup};
use glyphbind_core::forms::{list_fields, set_field_value, FieldKind};
use glyphbind_core::inspect::search_text;
use glyphbind_core::outline::{add_attachment, add_bookmark, attachment_data, list_attachments, list_bookmarks, remove_attachment};
use glyphbind_core::pages::move_pages;
use glyphbind_core::render::RenderSnapshot;
use glyphbind_core::security::Protection;
use glyphbind_core::DocumentSession;
use lopdf::{dictionary, Document, Object, Stream};

/// Three pages ("Alpha", "Beta", "Gamma"), a text field and a check box on page 1.
fn doc() -> Document {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let mut kids = vec![];
    for word in ["Alpha", "Beta", "Gamma"] {
        let c = doc.add_object(Stream::new(dictionary! {}, format!("BT /F1 24 Tf 72 700 Td ({word} chondrule) Tj ET").into_bytes()));
        kids.push(Object::Reference(doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => c,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        })));
    }
    let on = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 12.into(), 12.into()] }, b"0 0 12 12 re f".to_vec()));
    let off = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 12.into(), 12.into()] }, vec![]));
    let text = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("sample"),
        "Rect" => vec![72.into(), 600.into(), 272.into(), 620.into()], "DA" => Object::string_literal("/Helv 0 Tf 0 g"),
    });
    let check = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Btn", "T" => Object::string_literal("shocked"),
        "Rect" => vec![72.into(), 560.into(), 84.into(), 572.into()], "V" => "Off", "AS" => "Off",
        "AP" => dictionary! { "N" => dictionary! { "Yes" => on, "Off" => off } },
    });
    if let Object::Reference(first) = kids[0] {
        doc.get_dictionary_mut(first).unwrap().set("Annots", vec![text.into(), check.into()]);
    }
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => 3 }));
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages_id,
        "AcroForm" => dictionary! { "Fields" => vec![text.into(), check.into()] },
    });
    doc.trailer.set("Root", catalog);
    doc
}

#[test]
fn comments_round_trip_and_render() {
    let mut d = doc();
    add_note(&mut d, 2, 0.5, 0.5, "Shock veins here", "Kishan Tiwari").unwrap();
    add_markup(&mut d, 2, (0.1, 0.1), (0.4, 0.15), Markup::Highlight, [1.0, 0.9, 0.0], "", "").unwrap();
    add_markup(&mut d, 3, (0.2, 0.2), (0.6, 0.5), Markup::Rectangle, [0.9, 0.1, 0.1], "", "").unwrap();
    assert!(add_markup(&mut d, 3, (0.2, 0.2), (0.2, 0.2), Markup::Rectangle, [0.0; 3], "", "").is_err());

    let list = list_annotations(&d);
    let kinds: Vec<_> = list.iter().map(|a| (a.page, a.subtype.as_str())).collect();
    assert_eq!(kinds, [(2, "Text"), (2, "Highlight"), (3, "Square")]); // widgets are not comments
    assert_eq!(list[0].contents, "Shock veins here");
    assert_eq!(list[0].author, "Kishan Tiwari");

    // The rectangle's appearance is drawn by the renderer.
    let snap = RenderSnapshot::from_document(&d).unwrap();
    let img = snap.render_page(3, 1.0).unwrap();
    let red = img.rgba.chunks(4).filter(|p| p[0] > 180 && p[1] < 80 && p[2] < 80).count();
    assert!(red > 100, "rectangle not rendered ({red} red px)");

    delete_annotation(&mut d, 2, 0).unwrap();
    assert_eq!(list_annotations(&d).len(), 2);
}

#[test]
fn every_comment_type_renders_and_flattens() {
    use glyphbind_core::annotations::*;
    use glyphbind_core::text::{find_on_page, page_glyphs};
    let mut d = doc();
    let hits = find_on_page(&page_glyphs(&d, 2).unwrap(), "Beta");
    assert_eq!(hits.len(), 1);
    add_text_markup(&mut d, 2, &hits, TextMarkup::Highlight, [1.0, 0.9, 0.0], "", "").unwrap();
    add_text_markup(&mut d, 2, &hits, TextMarkup::Underline, [0.0, 0.0, 1.0], "", "").unwrap();
    add_text_markup(&mut d, 2, &hits, TextMarkup::StrikeOut, [1.0, 0.0, 0.0], "", "").unwrap();
    add_ink(&mut d, 3, &[vec![(0.1, 0.5), (0.2, 0.55), (0.3, 0.5)]], [0.0, 0.0, 0.5], 2.0, "", "Kishan Tiwari").unwrap();
    add_shape(&mut d, 3, (0.1, 0.6), (0.4, 0.7), Shape::Arrow, [1.0, 0.0, 0.0], 2.0, "", "").unwrap();
    add_shape(&mut d, 3, (0.5, 0.6), (0.8, 0.8), Shape::Ellipse, [0.0, 0.6, 0.0], 2.0, "", "").unwrap();
    add_shape(&mut d, 3, (0.1, 0.9), (0.9, 0.9), Shape::Line, [0.0; 3], 1.0, "", "").unwrap();
    add_free_text(&mut d, 3, 0.5, 0.2, "Planar
deformation", 12.0, [0.0; 3], "").unwrap();
    add_stamp(&mut d, 3, 0.5, 0.4, "APPROVED", [0.0, 0.5, 0.0], "").unwrap();
    add_link(&mut d, 3, (0.0, 0.0), (0.2, 0.05), &LinkTarget::Url("https://doi.org/10.1007/s00269-013-0580-x".into())).unwrap();
    add_link(&mut d, 3, (0.0, 0.1), (0.2, 0.15), &LinkTarget::Page(1)).unwrap();
    let subtypes: Vec<String> = list_annotations(&d).into_iter().map(|a| a.subtype).collect();
    assert_eq!(subtypes, ["Highlight", "Underline", "StrikeOut", "Ink", "Line", "Circle", "Line", "FreeText", "Stamp"]);

    let render = |d: &Document, p: u32| RenderSnapshot::from_document(d).unwrap().render_page(p, 1.0).unwrap();
    let colored = |img: &glyphbind_core::render::RenderedPage| img.rgba.chunks(4).filter(|p| p[0].abs_diff(p[1]) > 60 || p[1].abs_diff(p[2]) > 60).count();
    let before = colored(&render(&d, 3));
    assert!(before > 200, "comments not drawn ({before} coloured px)");

    // Flattening keeps the look but leaves only the links as annotations.
    assert_eq!(flatten(&mut d, true).unwrap(), 9 + 2); // 9 comments + 2 form widgets
    assert!(list_annotations(&d).is_empty());
    assert!(glyphbind_core::forms::list_fields(&d).is_empty());
    let after = colored(&render(&d, 3));
    assert!((after as f64 - before as f64).abs() < before as f64 * 0.1, "{before} vs {after}");
    assert!(page_glyphs(&d, 3).unwrap().iter().map(|g| g.text.as_str()).collect::<String>().contains("Planar"));
}

#[test]
fn bookmarks_follow_their_pages() {
    let mut d = doc();
    add_bookmark(&mut d, "Petrography", 2).unwrap();
    add_bookmark(&mut d, "Raman spectra — α", 3).unwrap();
    let b = list_bookmarks(&d);
    assert_eq!(b.iter().map(|e| (e.title.as_str(), e.page)).collect::<Vec<_>>(), [("Petrography", Some(2)), ("Raman spectra — α", Some(3))]);
    // Reordering pages keeps bookmarks pointing at the same content.
    move_pages(&mut d, &[3], 1).unwrap();
    let b = list_bookmarks(&d);
    assert_eq!(b[1].page, Some(1));
    assert_eq!(b[0].page, Some(3));
}

#[test]
fn attachments_add_read_remove() {
    let mut d = doc();
    add_attachment(&mut d, "raman.csv", b"shift,intensity\n795,1200\n".to_vec()).unwrap();
    add_attachment(&mut d, "a.txt", b"x".to_vec()).unwrap();
    let names: Vec<_> = list_attachments(&d).into_iter().map(|a| (a.name, a.size)).collect();
    assert_eq!(names, [("a.txt".to_string(), 1), ("raman.csv".to_string(), 25)]);
    assert_eq!(attachment_data(&d, "raman.csv").unwrap(), b"shift,intensity\n795,1200\n");
    remove_attachment(&mut d, "a.txt").unwrap();
    assert_eq!(list_attachments(&d).len(), 1);
}

#[test]
fn forms_fill_text_and_checkbox() {
    let mut d = doc();
    let fields = list_fields(&d);
    assert_eq!(fields.len(), 2);
    assert_eq!((fields[0].name.as_str(), fields[0].kind), ("sample", FieldKind::Text));
    assert_eq!((fields[1].kind, fields[1].options.clone()), (FieldKind::CheckBox, vec!["Yes".to_string()]));

    set_field_value(&mut d, &fields[0], "NWA 7031").unwrap();
    set_field_value(&mut d, &fields[1], "Yes").unwrap();
    assert!(set_field_value(&mut d, &fields[1], "Maybe").is_err());
    let after = list_fields(&d);
    assert_eq!(after[0].value, "NWA 7031");
    assert_eq!(after[1].value, "Yes");
    assert_eq!(d.get_dictionary(fields[1].id).unwrap().get(b"AS").unwrap(), &Object::Name(b"Yes".to_vec()));
    // The new text appearance renders.
    let img = RenderSnapshot::from_document(&d).unwrap().render_page(1, 1.0).unwrap();
    let row = (792 - 610) as usize; // field's vertical middle, in pixels from the top
    let dark = (72..272).filter(|x| img.rgba[(row * img.width as usize + x) * 4] < 100).count();
    assert!(dark > 5, "field text not drawn");
}

#[test]
fn search_finds_every_page() {
    let d = doc();
    let hits = search_text(&d, "CHONDRULE", 100);
    assert_eq!(hits.iter().map(|h| h.page).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(hits[1].snippet.contains("Beta"));
    assert!(search_text(&d, "olivine", 100).is_empty());
}

#[test]
fn protected_save_and_password_open() {
    let dir = std::env::temp_dir().join(format!("glyphbind-feat-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("locked.pdf");
    let mut s = DocumentSession::from_document(doc());
    s.protection = Some(Protection { user_password: "olivine".into(), ..Default::default() });
    s.save_as(&path).unwrap();
    assert!(matches!(DocumentSession::open(&path), Err(glyphbind_core::error::GlyphbindError::PasswordRequired)));
    let opened = DocumentSession::open_with_password(&path, "olivine").unwrap();
    assert_eq!(opened.document.get_pages().len(), 3);
    assert_eq!(glyphbind_core::forms::list_fields(&opened.document).len(), 2);

    // Compact saving (object streams) round-trips.
    let mut s2 = DocumentSession::from_document(doc());
    let fast = dir.join("compact.pdf");
    s2.save_as(&fast).unwrap();
    let bytes = std::fs::read(&fast).unwrap();
    assert!(bytes.windows(6).any(|w| w == b"ObjStm"), "no object streams");
    let back = DocumentSession::open(&fast).unwrap();
    assert!(search_text(&back.document, "gamma", 10).len() == 1);
    // The in-memory document stayed readable after saving.
    assert!(!s.document.is_encrypted());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn polygons_carets_replies_radios_and_lists() {
    use glyphbind_core::annotations::*;
    use glyphbind_core::forms::*;
    let mut d = doc();
    add_polygon(&mut d, 2, &[(0.1, 0.1), (0.3, 0.1), (0.2, 0.3)], true, [1.0, 0.0, 0.0], 2.0, "", "").unwrap();
    add_polygon(&mut d, 2, &[(0.5, 0.1), (0.6, 0.2)], false, [0.0, 0.0, 1.0], 1.0, "", "").unwrap();
    add_caret(&mut d, 2, 0.5, 0.5, "insert 'shock'", "Kishan Tiwari").unwrap();
    add_reply(&mut d, 2, 2, "Agreed", "Reviewer").unwrap();
    let list = list_annotations(&d);
    let kinds: Vec<_> = list.iter().map(|a| a.subtype.as_str()).collect();
    assert_eq!(kinds, ["Polygon", "PolyLine", "Caret", "Text"]);
    assert_eq!(list[3].reply_to, Some(2));

    add_radio(&mut d, 3, (0.1, 0.1), (0.14, 0.14), "grade", "S4").unwrap();
    add_radio(&mut d, 3, (0.2, 0.1), (0.24, 0.14), "grade", "S5").unwrap();
    add_choice(&mut d, 3, (0.1, 0.3), (0.5, 0.35), "type", &["L6".into(), "H5".into()]).unwrap();
    let fields = list_fields(&d);
    let grade = fields.iter().find(|f| f.name == "grade").unwrap();
    assert_eq!((grade.kind, grade.options.clone()), (FieldKind::Radio, vec!["S4".to_string(), "S5".to_string()]));
    set_field_value(&mut d, grade, "S5").unwrap();
    let ty = list_fields(&d).into_iter().find(|f| f.name == "type").unwrap();
    assert_eq!((ty.kind, ty.value.as_str(), ty.options.len()), (FieldKind::Choice, "L6", 2));
    set_field_value(&mut d, &ty, "H5").unwrap();
    let ap = d.get_dictionary(ty.id).unwrap().get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap().as_reference().unwrap();
    let shown = d.get_object(ap).unwrap().as_stream().unwrap().content.clone();
    assert!(String::from_utf8_lossy(&shown).contains("(H5) Tj"), "drop-down redrawn with the chosen value");
    set_field_value(&mut d, &ty, "L6").unwrap();
    assert_eq!(list_fields(&d).iter().find(|f| f.name == "grade").unwrap().value, "S5");
    RenderSnapshot::from_document(&d).unwrap().render_page(3, 1.0).unwrap();
}

#[test]
fn clouds_callouts_and_document_scripts() {
    use glyphbind_core::annotations::*;
    use glyphbind_core::outline::{list_javascript, set_javascript};
    let mut d = doc();
    add_cloud(&mut d, 2, &[(0.2, 0.2), (0.6, 0.2), (0.6, 0.5), (0.2, 0.5)], [1.0, 0.0, 0.0], 1.5, "check", "").unwrap();
    add_callout(&mut d, 2, (0.1, 0.8), (0.4, 0.6), "Planar\nfeatures", 10.0, [0.0, 0.0, 1.0], "").unwrap();
    let kinds: Vec<_> = list_annotations(&d).into_iter().map(|a| a.subtype).collect();
    assert_eq!(kinds, ["Polygon", "FreeText"]);
    let img = RenderSnapshot::from_document(&d).unwrap().render_page(2, 1.0).unwrap();
    assert!(img.rgba.chunks(4).filter(|p| p[0] > 180 && p[1] < 80).count() > 100, "cloud not drawn");

    set_javascript(&mut d, "init", "app.alert('hi');").unwrap();
    set_javascript(&mut d, "calc", "var x = 1;").unwrap();
    assert_eq!(list_javascript(&d).iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["calc", "init"]);
    assert!(glyphbind_core::inspect::detect_javascript(&d));
    set_javascript(&mut d, "init", "").unwrap();
    set_javascript(&mut d, "calc", "").unwrap();
    assert!(list_javascript(&d).is_empty());
}

#[test]
fn review_merge_summary_folder_search_and_reflow() {
    use glyphbind_core::annotations::*;
    // Two reviewers comment on copies of the same document.
    let mut mine = doc();
    add_note(&mut mine, 1, 0.1, 0.1, "Check units", "Kishan Tiwari").unwrap();
    let mut theirs = doc();
    add_note(&mut theirs, 1, 0.1, 0.1, "Check units", "Kishan Tiwari").unwrap(); // same note: not duplicated
    add_markup(&mut theirs, 2, (0.1, 0.1), (0.4, 0.2), Markup::Rectangle, [1.0, 0.0, 0.0], "Figure?", "Reviewer B").unwrap();
    add_reply(&mut theirs, 2, 0, "Agreed", "Reviewer C").unwrap();
    assert_eq!(import_comments(&mut mine, &theirs).unwrap(), 2);
    let list = list_annotations(&mine);
    assert_eq!(list.len(), 3);
    assert_eq!((list[1].page, list[1].author.as_str()), (2, "Reviewer B"));
    assert_eq!(list[2].reply_to, Some(0), "reply link lost");
    RenderSnapshot::from_document(&mine).unwrap().render_page(2, 1.0).unwrap();
    let csv = comments_csv(&mine);
    assert!(csv.lines().count() == 4 && csv.contains("\"Reviewer B\"") && csv.contains("\"Figure?\""), "{csv}");

    // Folder search.
    let dir = std::env::temp_dir().join(format!("glyphbind-folder-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    doc().save(dir.join("a.pdf")).unwrap();
    doc().save(dir.join("sub").join("b.pdf")).unwrap();
    std::fs::write(dir.join("broken.pdf"), b"nope").unwrap();
    let (hits, searched) = glyphbind_core::inspect::search_folder(&dir, "gamma", 50);
    assert_eq!((searched, hits.len()), (2, 2));
    assert!(hits.iter().all(|h| h.page == 3));
    std::fs::remove_dir_all(&dir).ok();

    // Paragraph replacement wraps to the original width.
    let mut d = doc();
    let g = glyphbind_core::text::page_glyphs(&d, 1).unwrap();
    let b = g.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, g| [a[0].min(g.bbox[0]), a[1].min(g.bbox[1]), a[2].max(g.bbox[2]), a[3].max(g.bbox[3])]);
    let n = glyphbind_core::text::replace_paragraph(&mut d, 1, [b[0] - 1.0, b[1] - 1.0, b[2] + 1.0, b[3] + 1.0], "Shock veins cut through olivine and pyroxene grains in this meteorite").unwrap().0;
    assert!(n >= 2, "text was not wrapped ({n} line)");
    let text = glyphbind_core::text::page_text(&d, 1);
    assert!(text.contains("Shock veins") && !text.contains("Alpha"), "{text}");
}

#[test]
fn linearized_copy_keeps_forms_and_comments() {
    use glyphbind_core::annotations::*;
    let mut d = doc();
    add_note(&mut d, 2, 0.5, 0.5, "Shock veins", "Kishan Tiwari").unwrap();
    add_bookmark_helper(&mut d);
    let bytes = glyphbind_core::linearize::linearize(&d).unwrap();
    let back = Document::load_mem(&bytes).unwrap();
    assert_eq!(glyphbind_core::forms::list_fields(&back).len(), 2);
    assert_eq!(list_annotations(&back).len(), 1);
    assert_eq!(glyphbind_core::outline::list_bookmarks(&back)[0].page, Some(3));
    RenderSnapshot::from_bytes(bytes).unwrap().render_page(1, 1.0).unwrap();

    // Through the normal save path.
    let path = std::env::temp_dir().join(format!("glyphbind-fwv-{}.pdf", std::process::id()));
    let mut s = DocumentSession::from_document(d);
    s.fast_web_view = true;
    s.save_as(&path).unwrap();
    let saved = std::fs::read(&path).unwrap();
    assert!(saved[..200].windows(13).any(|w| w == b"/Linearized 1"));
    std::fs::remove_file(&path).ok();
}

fn add_bookmark_helper(d: &mut Document) {
    glyphbind_core::outline::add_bookmark(d, "Gamma", 3).unwrap();
}

#[test]
fn reading_notes_and_tables_export() {
    use glyphbind_core::annotations::{add_note, add_reply, add_text_markup, notes_docx, notes_markdown, review_notes, TextMarkup};
    let mut d = glyphbind_core::pages::blank_document(400.0, 300.0);
    let st = glyphbind_core::stamp::TextStyle { size: 12.0, ..Default::default() };
    glyphbind_core::stamp::add_text_at(&mut d, 1, 0.1, 0.1, "Seifertite forms from cristobalite", &st).unwrap();
    glyphbind_core::stamp::add_text_at(&mut d, 1, 0.1, 0.5, "Stishovite occurs in melt veins", &st).unwrap();
    let g = glyphbind_core::text::page_glyphs(&d, 1).unwrap();
    // Highlight "Stishovite" (the lower line) and comment on it.
    let word: Vec<&glyphbind_core::text::Glyph> = g.iter().filter(|x| x.bbox[1] < 160.0).take(10).collect();
    let b = [word[0].bbox[0], word[0].bbox[1], word[9].bbox[2], word[0].bbox[3]];
    add_text_markup(&mut d, 1, &[b], TextMarkup::Highlight, [1.0, 0.9, 0.0], "high-pressure phase", "Kishan Tiwari").unwrap();
    add_note(&mut d, 1, 0.6, 0.1, "Check the cristobalite precursor", "Kishan Tiwari").unwrap();
    add_reply(&mut d, 1, 1, "Agreed", "Reviewer").unwrap();
    let notes = review_notes(&d);
    assert_eq!(notes.len(), 2, "{notes:?}");
    // Top to bottom: the note (upper) first, then the highlight.
    assert_eq!((notes[0].kind.as_str(), notes[0].replies.len()), ("Note", 1));
    assert_eq!((notes[1].kind.as_str(), notes[1].quoted.as_str(), notes[1].comment.as_str()), ("Highlight", "Stishovite", "high-pressure phase"));
    let md = notes_markdown(&notes, "Test paper");
    assert!(md.contains("## Page 1") && md.contains("- **Highlight**: \u{201c}Stishovite\u{201d} — high-pressure phase") && md.contains("↳ Reviewer: Agreed"), "{md}");
    let docx = notes_docx(&notes, "Test paper").unwrap();
    assert!(docx.starts_with(b"PK"));
    // Tables to a workbook.
    let x = glyphbind_core::office::xlsx_from_sheets(&[("Table 1 (p. 2)".into(), vec![vec!["hkl".into(), "d".into()], vec!["110".into(), "4.309".into()]])]).unwrap();
    assert!(x.starts_with(b"PK"));
}
