//! Preflight with editable profiles (Acrobat's Preflight profiles): a profile is a
//! list of checks, each with its own limit and how serious a failure is. Built-in
//! profiles cover print, archiving, the web and accessibility; your own profiles are
//! saved in %APPDATA%\Glyphbind\preflight_profiles.json.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use lopdf::content::Content;
use lopdf::{Document, Object};
use serde::{Deserialize, Serialize};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{deref, inspect_document};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Pass,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightIssue {
    pub code: String,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
}

/// One kind of check. The number is its limit where it has one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Check {
    Encrypted,
    JavaScript,
    MixedPageSizes,
    FontsNotEmbedded,
    /// Colour / gray images below this resolution (ppi) where they are placed.
    ImagesBelowPpi(f64),
    /// Images above this resolution (larger files than needed).
    ImagesAbovePpi(f64),
    RgbColour,
    SpotColours,
    Transparency,
    /// Lines thinner than this (pt), including zero-width lines.
    LinesThinnerThan(f64),
    NoTrimBox,
    Comments,
    FormFields,
    Layers,
    NoTitle,
    NotTagged,
    NoLanguage,
    /// PDF version newer than this (e.g. 1.4).
    VersionAbove(f64),
}

impl Check {
    pub const ALL: [Check; 18] = [
        Check::Encrypted,
        Check::JavaScript,
        Check::MixedPageSizes,
        Check::FontsNotEmbedded,
        Check::ImagesBelowPpi(150.0),
        Check::ImagesAbovePpi(600.0),
        Check::RgbColour,
        Check::SpotColours,
        Check::Transparency,
        Check::LinesThinnerThan(0.25),
        Check::NoTrimBox,
        Check::Comments,
        Check::FormFields,
        Check::Layers,
        Check::NoTitle,
        Check::NotTagged,
        Check::NoLanguage,
        Check::VersionAbove(1.7),
    ];

    pub fn label(&self) -> String {
        match self {
            Check::Encrypted => "Encrypted".into(),
            Check::JavaScript => "JavaScript".into(),
            Check::MixedPageSizes => "Pages of different sizes".into(),
            Check::FontsNotEmbedded => "Fonts not embedded".into(),
            Check::ImagesBelowPpi(v) => format!("Images below {v:.0} ppi"),
            Check::ImagesAbovePpi(v) => format!("Images above {v:.0} ppi"),
            Check::RgbColour => "RGB colour".into(),
            Check::SpotColours => "Spot colours".into(),
            Check::Transparency => "Transparency".into(),
            Check::LinesThinnerThan(v) => format!("Lines thinner than {v} pt"),
            Check::NoTrimBox => "No trim box".into(),
            Check::Comments => "Comments".into(),
            Check::FormFields => "Form fields".into(),
            Check::Layers => "Layers".into(),
            Check::NoTitle => "No document title".into(),
            Check::NotTagged => "Not tagged".into(),
            Check::NoLanguage => "No document language".into(),
            Check::VersionAbove(v) => format!("PDF newer than {v:.1}"),
        }
    }

    /// The check's name without its limit (for the profile editor).
    pub fn name(&self) -> &'static str {
        match self {
            Check::ImagesBelowPpi(_) => "Low-resolution images (ppi)",
            Check::ImagesAbovePpi(_) => "Oversized images (ppi)",
            Check::LinesThinnerThan(_) => "Hairlines (pt)",
            Check::VersionAbove(_) => "PDF version above",
            Check::Encrypted => "Encrypted",
            Check::JavaScript => "JavaScript",
            Check::MixedPageSizes => "Pages of different sizes",
            Check::FontsNotEmbedded => "Fonts not embedded",
            Check::RgbColour => "RGB colour",
            Check::SpotColours => "Spot colours",
            Check::Transparency => "Transparency",
            Check::NoTrimBox => "No trim box",
            Check::Comments => "Comments",
            Check::FormFields => "Form fields",
            Check::Layers => "Layers",
            Check::NoTitle => "No document title",
            Check::NotTagged => "Not tagged",
            Check::NoLanguage => "No document language",
        }
    }

    /// The limit, for checks that have one.
    pub fn limit(&self) -> Option<f64> {
        match self {
            Check::ImagesBelowPpi(v) | Check::ImagesAbovePpi(v) | Check::LinesThinnerThan(v) | Check::VersionAbove(v) => Some(*v),
            _ => None,
        }
    }

    pub fn with_limit(self, v: f64) -> Check {
        match self {
            Check::ImagesBelowPpi(_) => Check::ImagesBelowPpi(v),
            Check::ImagesAbovePpi(_) => Check::ImagesAbovePpi(v),
            Check::LinesThinnerThan(_) => Check::LinesThinnerThan(v),
            Check::VersionAbove(_) => Check::VersionAbove(v),
            c => c,
        }
    }

    /// Same kind of check, whatever the limit.
    pub fn same_kind(&self, other: &Check) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub description: String,
    /// Checks run, each with how serious a failure is.
    pub checks: Vec<(Check, Severity)>,
    /// Built in (not saved, not deletable).
    #[serde(default)]
    pub builtin: bool,
}

fn builtin(name: &str, description: &str, checks: Vec<(Check, Severity)>) -> Profile {
    Profile { name: name.into(), description: description.into(), checks, builtin: true }
}

/// The profiles that come with Glyphbind.
pub fn builtin_profiles() -> Vec<Profile> {
    use Check::*;
    use Severity::{Error as E, Warning as W};
    vec![
        builtin("Basic", "Encryption, scripts and page sizes", vec![(Encrypted, E), (JavaScript, W), (MixedPageSizes, W)]),
        builtin(
            "Print (press-ready)",
            "What a print shop asks for: embedded fonts, enough image resolution, no RGB or hairlines, a trim box",
            vec![(Encrypted, E), (FontsNotEmbedded, E), (ImagesBelowPpi(220.0), W), (RgbColour, W), (Transparency, W), (LinesThinnerThan(0.25), W), (NoTrimBox, W), (Comments, W), (FormFields, W), (Layers, W), (JavaScript, E)],
        ),
        builtin(
            "Archive (PDF/A-like)",
            "Self-contained and long-lasting: no encryption or scripts, embedded fonts, a title",
            vec![(Encrypted, E), (JavaScript, E), (FontsNotEmbedded, E), (NoTitle, W), (Layers, W)],
        ),
        builtin("Web and e-mail", "Small and safe to share: no oversized images, no scripts", vec![(ImagesAbovePpi(300.0), W), (JavaScript, W), (Encrypted, W)]),
        builtin("Accessibility", "Readable with assistive technology", vec![(NotTagged, E), (NoTitle, E), (NoLanguage, E), (Encrypted, W)]),
    ]
}

/// Where your own profiles are kept.
pub fn profiles_path() -> PathBuf {
    crate::data_dir().join("preflight_profiles.json")
}

/// The built-in profiles followed by your own from `path`.
pub fn all_profiles(path: &Path) -> Vec<Profile> {
    let mine: Vec<Profile> = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    builtin_profiles().into_iter().chain(mine.into_iter().map(|mut p| {
        p.builtin = false;
        p
    })).collect()
}

/// Saves (or replaces, by name) one of your own profiles.
pub fn save_profile(path: &Path, profile: &Profile) -> Result<()> {
    let name = profile.name.trim();
    if name.is_empty() {
        return Err(GlyphbindError::InvalidArgument("Give the profile a name".into()));
    }
    if builtin_profiles().iter().any(|b| b.name.eq_ignore_ascii_case(name)) {
        return Err(GlyphbindError::InvalidArgument(format!("\"{name}\" is a built-in profile: choose another name")));
    }
    let mut mine: Vec<Profile> = all_profiles(path).into_iter().filter(|p| !p.builtin && !p.name.eq_ignore_ascii_case(name)).collect();
    mine.push(Profile { name: name.to_string(), builtin: false, ..profile.clone() });
    write_profiles(path, &mine)
}

pub fn remove_profile(path: &Path, name: &str) -> Result<()> {
    let all = all_profiles(path);
    let mine: Vec<Profile> = all.iter().filter(|p| !p.builtin && !p.name.eq_ignore_ascii_case(name)).cloned().collect();
    if mine.len() == all.iter().filter(|p| !p.builtin).count() {
        return Err(GlyphbindError::InvalidArgument(format!("No profile of yours called {name}")));
    }
    write_profiles(path, &mine)
}

fn write_profiles(path: &Path, mine: &[Profile]) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(mine).map_err(|e| GlyphbindError::InvalidArgument(e.to_string()))?)?;
    Ok(())
}

/// Facts gathered once per run.
struct Facts {
    /// (page, ppi) of every placed image (lower of the two directions).
    images: Vec<(u32, f64)>,
    rgb: Vec<u32>,
    transparency: Vec<u32>,
    /// (page, thinnest line width) per page.
    thinnest: Vec<(u32, f64)>,
}

fn pages_text(pages: &[u32]) -> String {
    let mut p = pages.to_vec();
    p.sort_unstable();
    p.dedup();
    let shown: Vec<String> = p.iter().take(10).map(u32::to_string).collect();
    format!("page{} {}{}", if p.len() == 1 { "" } else { "s" }, shown.join(", "), if p.len() > 10 { ", …" } else { "" })
}

fn gather(doc: &Document) -> Facts {
    let mut f = Facts { images: vec![], rgb: vec![], transparency: vec![], thinnest: vec![] };
    for (page, id) in doc.get_pages() {
        for img in crate::text::page_images(doc, page).unwrap_or_default() {
            let (w, h) = ((img.bbox[2] - img.bbox[0]).max(0.01), (img.bbox[3] - img.bbox[1]).max(0.01));
            let ppi = (img.width as f64 / (w / 72.0)).min(img.height as f64 / (h / 72.0));
            f.images.push((page, ppi));
            let rgb_image = img.id.and_then(|i| doc.get_object(i).ok()).and_then(|o| o.as_stream().ok()).and_then(|s| s.dict.get(b"ColorSpace").ok()).is_some_and(|cs| is_rgb(doc, cs));
            if rgb_image {
                f.rgb.push(page);
            }
        }
        // Content of the page (not forms): rgb operators and line widths.
        let mut thin = f64::MAX;
        {
            let data = doc.get_page_content(id);
            if let Ok(c) = Content::decode(&data) {
                for op in &c.operations {
                    match op.operator.as_str() {
                        "rg" | "RG" => f.rgb.push(page),
                        "w" => thin = thin.min(op.operands.first().map(|o| o.as_float().map(f64::from).or_else(|_| o.as_i64().map(|i| i as f64)).unwrap_or(1.0)).unwrap_or(1.0)),
                        _ => {}
                    }
                }
            }
        }
        if thin < f64::MAX {
            f.thinnest.push((page, thin));
        }
        // Transparency: soft masks, constant alpha below 1 or blend modes in graphics states.
        if let Some(Ok(res)) = crate::inspect::inherited_attr(doc, id, b"Resources").map(|o| deref(doc, o).as_dict()) {
            if let Ok(Ok(gs)) = res.get(b"ExtGState").map(|o| deref(doc, o).as_dict()) {
                let transparent = gs.iter().any(|(_, g)| {
                    deref(doc, g).as_dict().is_ok_and(|g| {
                        let num = |k: &[u8]| g.get(k).ok().and_then(|o| o.as_float().map(f64::from).or_else(|_| o.as_i64().map(|i| i as f64)).ok());
                        num(b"ca").is_some_and(|a| a < 1.0) || num(b"CA").is_some_and(|a| a < 1.0) || g.get(b"SMask").is_ok_and(|s| s.as_name().ok() != Some(b"None".as_slice())) || g.get(b"BM").is_ok_and(|b| !matches!(b.as_name().ok(), Some(b"Normal") | Some(b"Compatible")))
                    })
                });
                if transparent {
                    f.transparency.push(page);
                }
            }
        }
    }
    f
}

fn is_rgb(doc: &Document, cs: &Object) -> bool {
    match deref(doc, cs) {
        Object::Name(n) => n == b"DeviceRGB",
        Object::Array(a) => match a.first().and_then(|o| o.as_name().ok()) {
            Some(b"ICCBased") => a.get(1).and_then(|s| deref(doc, s).as_stream().ok()).and_then(|s| s.dict.get(b"N").ok()).and_then(|n| n.as_i64().ok()) == Some(3),
            Some(b"Indexed") => a.get(1).is_some_and(|b| is_rgb(doc, b)),
            Some(b"CalRGB") => true,
            _ => false,
        },
        _ => false,
    }
}

/// Runs a profile. Every check gives one line: passed, or failed at its severity.
pub fn run_profile(doc: &Document, profile: &Profile) -> Vec<PreflightIssue> {
    let overview = inspect_document(doc);
    let facts = profile.checks.iter().any(|(c, _)| matches!(c, Check::ImagesBelowPpi(_) | Check::ImagesAbovePpi(_) | Check::RgbColour | Check::Transparency | Check::LinesThinnerThan(_))).then(|| gather(doc));
    let catalog = doc.catalog().ok();
    let mut out = Vec::new();
    for (i, (check, severity)) in profile.checks.iter().enumerate() {
        // (failed, detail)
        let (failed, detail): (bool, String) = match check {
            Check::Encrypted => (overview.is_encrypted, if overview.is_encrypted { "The file is encrypted".into() } else { "Not encrypted".into() }),
            Check::JavaScript => (overview.has_javascript, if overview.has_javascript { "Contains JavaScript".into() } else { "No JavaScript".into() }),
            Check::MixedPageSizes => {
                let first = overview.pages.first();
                let mixed = first.is_some_and(|f| overview.pages.iter().any(|p| (p.width_pt - f.width_pt).abs() > 1.0 || (p.height_pt - f.height_pt).abs() > 1.0));
                (mixed, if mixed { "Pages are not all the same size".into() } else { format!("All {} page(s) the same size", overview.page_count) })
            }
            Check::FontsNotEmbedded => {
                let missing = crate::standards::unembedded_fonts(doc);
                (!missing.is_empty(), if missing.is_empty() { "All fonts embedded".into() } else { format!("Not embedded: {}", missing.join(", ")) })
            }
            Check::ImagesBelowPpi(limit) | Check::ImagesAbovePpi(limit) => {
                let below = matches!(check, Check::ImagesBelowPpi(_));
                let bad: Vec<(u32, f64)> = facts.as_ref().map(|f| f.images.iter().copied().filter(|(_, ppi)| if below { ppi < limit } else { ppi > limit }).collect()).unwrap_or_default();
                let worst = bad.iter().map(|b| b.1).fold(if below { f64::MAX } else { 0.0 }, |a, b| if below { a.min(b) } else { a.max(b) });
                (!bad.is_empty(), if bad.is_empty() { "All images within the limit".into() } else { format!("{} image(s), down to {worst:.0} ppi, on {}", bad.len(), pages_text(&bad.iter().map(|b| b.0).collect::<Vec<_>>())).replace("down to", if below { "down to" } else { "up to" }) })
            }
            Check::RgbColour => {
                let pages = facts.as_ref().map(|f| f.rgb.clone()).unwrap_or_default();
                (!pages.is_empty(), if pages.is_empty() { "No RGB colour".into() } else { format!("RGB on {}", pages_text(&pages)) })
            }
            Check::SpotColours => {
                let inks = crate::colour::spot_inks(doc);
                (!inks.is_empty(), if inks.is_empty() { "No spot colours".into() } else { inks.iter().map(|i| i.name.clone()).collect::<Vec<_>>().join(", ") })
            }
            Check::Transparency => {
                let pages = facts.as_ref().map(|f| f.transparency.clone()).unwrap_or_default();
                (!pages.is_empty(), if pages.is_empty() { "No transparency".into() } else { format!("Transparency on {}", pages_text(&pages)) })
            }
            Check::LinesThinnerThan(limit) => {
                let bad: Vec<u32> = facts.as_ref().map(|f| f.thinnest.iter().filter(|t| t.1 < *limit).map(|t| t.0).collect()).unwrap_or_default();
                (!bad.is_empty(), if bad.is_empty() { "No hairlines".into() } else { format!("Hairlines on {}", pages_text(&bad)) })
            }
            Check::NoTrimBox => {
                let missing: Vec<u32> = doc.get_pages().into_iter().filter(|(_, id)| doc.get_dictionary(*id).is_ok_and(|d| !d.has(b"TrimBox") && !d.has(b"ArtBox"))).map(|(p, _)| p).collect();
                (!missing.is_empty(), if missing.is_empty() { "Every page has a trim box".into() } else { format!("No trim box on {}", pages_text(&missing)) })
            }
            Check::Comments => {
                let n = crate::annotations::list_annotations(doc).iter().filter(|a| a.subtype != "Link" && a.subtype != "Widget").count();
                (n > 0, format!("{n} comment(s)"))
            }
            Check::FormFields => {
                let n = crate::forms::list_fields(doc).len();
                (n > 0, format!("{n} form field(s)"))
            }
            Check::Layers => {
                let has = catalog.is_some_and(|c| c.has(b"OCProperties"));
                (has, if has { "Has layers (optional content)".into() } else { "No layers".into() })
            }
            Check::NoTitle => {
                let missing = overview.metadata.title.trim().is_empty();
                (missing, if missing { "No title in the document properties".into() } else { format!("Title: {}", overview.metadata.title) })
            }
            Check::NotTagged => {
                let tagged = catalog.is_some_and(|c| c.has(b"StructTreeRoot"));
                (!tagged, if tagged { "Tagged".into() } else { "No structure tags".into() })
            }
            Check::NoLanguage => {
                let lang = catalog.and_then(|c| c.get(b"Lang").ok()).is_some();
                (!lang, if lang { "Language set".into() } else { "No document language".into() })
            }
            Check::VersionAbove(limit) => {
                let v: f64 = overview.pdf_version.parse().unwrap_or(0.0);
                (v > limit + 1e-9, format!("PDF {}", overview.pdf_version))
            }
        };
        out.push(PreflightIssue { code: format!("PF-{:03}", i + 1), severity: if failed { *severity } else { Severity::Pass }, title: check.label(), detail });
    }
    out
}

/// The Basic profile (what the Inspect tool shows by default).
pub fn run_preflight(doc: &Document) -> Vec<PreflightIssue> {
    run_profile(doc, &builtin_profiles()[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_check_what_they_say_and_can_be_saved() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        // A 100 × 100 px RGB image drawn 3 inches wide: about 33 ppi.
        let img = lopdf::Stream::new(lopdf::dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 100, "Height" => 100, "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8 }, vec![128u8; 30000]);
        let img = doc.add_object(img);
        let page = doc.get_pages()[&1];
        let c = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), b"q 216 0 0 216 10 10 cm /Im0 Do Q 0.1 w 0 0 m 100 0 l S".to_vec()));
        let p = doc.get_dictionary_mut(page).unwrap();
        p.set("Contents", c);
        p.set("Resources", lopdf::dictionary! { "XObject" => lopdf::dictionary! { "Im0" => img } });
        let print = builtin_profiles().into_iter().find(|p| p.name.starts_with("Print")).unwrap();
        let r = run_profile(&doc, &print);
        let failed = |t: &str| r.iter().any(|i| i.title.starts_with(t) && i.severity != Severity::Pass);
        assert!(failed("Images below 220") && failed("RGB") && failed("Lines thinner") && failed("No trim box"), "{r:#?}");
        assert!(!failed("Encrypted") && !failed("Fonts not embedded"));
        let low = r.iter().find(|i| i.title.starts_with("Images below")).unwrap();
        assert!(low.detail.contains("33 ppi"), "{}", low.detail);

        // A profile of your own, with a different limit.
        let file = std::env::temp_dir().join(format!("glyphbind-profiles-{}.json", std::process::id()));
        let mine = Profile { name: "Posters".into(), description: "".into(), checks: vec![(Check::ImagesBelowPpi(20.0), Severity::Error)], builtin: false };
        save_profile(&file, &mine).unwrap();
        assert!(save_profile(&file, &Profile { name: "basic".into(), ..mine.clone() }).is_err(), "built-in names are reserved");
        let all = all_profiles(&file);
        let back = all.iter().find(|p| p.name == "Posters").unwrap();
        assert_eq!(run_profile(&doc, back)[0].severity, Severity::Pass, "33 ppi is above 20");
        remove_profile(&file, "Posters").unwrap();
        assert!(remove_profile(&file, "Basic").is_err());
        std::fs::remove_file(&file).ok();
    }
}
