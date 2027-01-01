//! Application state and the actions every panel shares.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use glyphbind_core::annotations::{list_annotations, AnnotationInfo};
use glyphbind_core::error::GlyphbindError;
use glyphbind_core::forms::{list_fields, FormField};
use glyphbind_core::inspect::{DocumentMetadata, DocumentOverview, SearchHit, SearchOptions};
use glyphbind_core::outline::{list_attachments, list_bookmarks, Attachment, BookmarkEntry};
use glyphbind_core::preflight::{run_preflight, PreflightIssue};
use glyphbind_core::render::RenderSnapshot;
use glyphbind_core::security::Protection;
use glyphbind_core::stamp::{Anchor, TextStyle};
use glyphbind_core::DocumentSession;
use lopdf::Document;

use crate::render_worker::{PageWorker, SnapshotWorker, ThumbWorker, WordWorker};

/// The tool groups on the left rail (mirrors Acrobat's tool centre).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    View,
    Measure,
    Library,
    Organize,
    Edit,
    Comment,
    Forms,
    Redact,
    Protect,
    Compare,
    Ocr,
    Certificates,
    Batch,
    Production,
    Optimize,
    Export,
    Inspect,
}

/// Workspace presets: (name, what it is for, the tools shown). Everything stays reachable
/// through Ctrl+K and the menus.
pub const WORKSPACES: [(&str, &str, &[Tool]); 5] = [
    ("Everything", "All tools", &Tool::ALL),
    ("Reading", "Read, search, note", &[Tool::View, Tool::Library, Tool::Comment, Tool::Export]),
    ("Research & SEM", "Papers, measurements, figures", &[Tool::View, Tool::Measure, Tool::Library, Tool::Comment, Tool::Ocr, Tool::Compare, Tool::Export]),
    ("Legal & forms", "Forms, signatures, redaction", &[Tool::View, Tool::Organize, Tool::Forms, Tool::Redact, Tool::Protect, Tool::Certificates, Tool::Compare, Tool::Batch]),
    ("Prepress & PDF/UA", "Print production, standards, accessibility", &[Tool::View, Tool::Organize, Tool::Edit, Tool::Production, Tool::Optimize, Tool::Inspect, Tool::Batch]),
];

impl Tool {
    /// Whether the tool works on this device: the Library indexes folders, which Android does
    /// not let apps read.
    pub fn here(self) -> bool {
        !(cfg!(mobile) && self == Tool::Library)
    }

    pub const ALL: [Tool; 17] = [
        Tool::View,
        Tool::Measure,
        Tool::Library,
        Tool::Organize,
        Tool::Edit,
        Tool::Comment,
        Tool::Forms,
        Tool::Redact,
        Tool::Protect,
        Tool::Compare,
        Tool::Ocr,
        Tool::Certificates,
        Tool::Batch,
        Tool::Production,
        Tool::Optimize,
        Tool::Export,
        Tool::Inspect,
    ];

    pub fn icon(self) -> &'static str {
        match self {
            Tool::View => "📖",
            Tool::Measure => "📏",
            Tool::Library => "📚",
            Tool::Organize => "🗐",
            Tool::Edit => "✏",
            Tool::Comment => "💬",
            Tool::Forms => "☑",
            Tool::Redact => "⬛",
            Tool::Protect => "🔒",
            Tool::Compare => "⚖",
            Tool::Ocr => "🔤",
            Tool::Certificates => "🔏",
            Tool::Batch => "⚙",
            Tool::Production => "🎨",
            Tool::Optimize => "📉",
            Tool::Export => "📤",
            Tool::Inspect => "🔬",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::View => "Read",
            Tool::Measure => "Measure",
            Tool::Library => "Library",
            Tool::Organize => "Organize",
            Tool::Edit => "Edit",
            Tool::Comment => "Comment",
            Tool::Forms => "Fill & Sign",
            Tool::Redact => "Redact",
            Tool::Protect => "Protect",
            Tool::Compare => "Compare",
            Tool::Ocr => "Scan & OCR",
            Tool::Certificates => "Certificates",
            Tool::Batch => "Batch",
            Tool::Production => "Print Prod.",
            Tool::Optimize => "Optimize",
            Tool::Export => "Export",
            Tool::Inspect => "Inspect",
        }
    }

    /// The label under the tool's icon in the narrow tool rail.
    pub fn rail_label(self) -> &'static str {
        match self {
            Tool::Production => "Production",
            Tool::Certificates => "Certificates",
            other => other.label(),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Tool::View => "Read, select and copy text",
            Tool::Measure => "Lengths and areas, calibrated from a scale bar (SEM, BSE, maps)",
            Tool::Library => "Search all your PDFs at once; find duplicates and papers inside binders",
            Tool::Organize => "Reorder, rotate, delete, insert, extract, split, replace pages; page labels",
            Tool::Edit => "Edit text and paragraphs, move or replace images, add text, links, video and sound, watermarks, headers & footers, Bates numbers; crop",
            Tool::Comment => "Notes, highlights, drawing, shapes, clouds, callouts, stamps, replies; merge reviewers' comments",
            Tool::Forms => "Fill forms, create fields, sign, import/export form data",
            Tool::Redact => "Permanently remove sensitive text and images",
            Tool::Protect => "Password-protect (AES-256), restrict permissions, remove hidden content",
            Tool::Compare => "Find what changed between two versions",
            Tool::Ocr => "Scan paper, straighten and clean scans, make scanned pages searchable (OCR)",
            Tool::Certificates => "Digitally sign with a certificate and check signatures",
            Tool::Batch => "Run the same steps on many files, including OCR (Action Wizard)",
            Tool::Production => "Ink separations and coverage, convert to CMYK or grayscale, embed fonts",
            Tool::Optimize => "Reduce file size, downsample images, Fast Web View",
            Tool::Export if cfg!(mobile) => "Word, Excel, PowerPoint, HTML, text, images; PDF/A, PDF/X, PDF/E",
            Tool::Export => "Word, Excel, PowerPoint, HTML, text, images; PDF/A, PDF/X, PDF/E; PDF from Office files and web pages",
            Tool::Inspect => "Properties, metadata, preflight, accessibility tags, video, sound and 3D",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftTab {
    Pages,
    Bookmarks,
    Attachments,
    Layers,
    Comments,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Rendered,
    Continuous,
    TwoPage,
    Text,
}

/// What a click (or drag) on the page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickTool {
    None,
    SelectText,
    AddText,
    Note,
    FreeText,
    Stamp,
    Highlight,
    Underline,
    StrikeOut,
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Ink,
    Sign,
    Link,
    Image,
    TextField,
    CheckBox,
    Redact,
    Measure,
    SelectImage,
    Polygon,
    PolyLine,
    Caret,
    ImageStamp,
    Radio,
    Choice,
    DigitalSign,
    Cloud,
    Callout,
    Media,
    Calibrate,
    MeasureArea,
    /// Fill & Sign mark (check, cross, dot…), see `GlyphbindApp::mark_kind`.
    Mark,
    /// A QR barcode field (`GlyphbindApp::barcode_text`, empty = the form's data).
    Barcode,
    /// Clicking a photographed sheet's four corners for perspective correction.
    Corners,
    /// A text field formatted as a date (`GlyphbindApp::fp_date`).
    DateField,
    /// A button field that shows a picture.
    ImageField,
    /// Dragging out a map area to geo-register (`GlyphbindApp::geo_corners`).
    GeoRegister,
    /// Reading-order touch-up: a box around content makes it a tag of `GlyphbindApp::ro_type`.
    ReadingOrder,
    /// An empty signature field for someone to sign later.
    SignatureField,
    /// A file attached as a comment (`GlyphbindApp::pending_file`).
    AttachFile,
    /// Copies a dragged area as a picture (Acrobat's Snapshot tool).
    Snapshot,
    /// Erases parts of ink drawings (Acrobat's pencil eraser).
    EraseInk,
    /// Draws the boxes of a new article thread, in reading order.
    Article,
    /// Click to see that spot magnified, rendered sharp (Acrobat's Loupe tool).
    Loupe,
    /// Drag a box to zoom into it (Acrobat's Marquee Zoom).
    ZoomBox,
    /// Drag over the area to print (Acrobat's Print → Selected area).
    PrintArea,
    /// Plot digitizer: two x ticks, two y ticks, then the data points.
    Digitize,
    /// Drag over a micrograph to count its grains.
    Grains,
    /// Drag around a vector plot to read its curves and markers (after the digitizer's ticks).
    PlotCurves,
    /// Line up an overlay: a feature on the overlay, the same underneath, then a second pair.
    AlignOverlay,
    /// Drag around an equation to have the local AI write it as LaTeX.
    Equation,
    /// Hand: dragging the page moves the view (after zooming in), in any direction.
    Hand,
}

impl ClickTool {
    /// Tools placed with a click; the rest are dragged.
    pub fn is_click(self) -> bool {
        matches!(self, ClickTool::AddText | ClickTool::Note | ClickTool::AttachFile | ClickTool::Loupe | ClickTool::FreeText | ClickTool::Stamp | ClickTool::Mark | ClickTool::Corners | ClickTool::Caret | ClickTool::Polygon | ClickTool::PolyLine | ClickTool::Cloud | ClickTool::MeasureArea | ClickTool::Digitize | ClickTool::AlignOverlay)
    }

    pub fn prompt(self) -> &'static str {
        match self {
            ClickTool::None => "",
            ClickTool::SelectText => "Drag over text to select it",
            ClickTool::AddText => "Click where the text should start",
            ClickTool::Note => "Click to place a sticky note",
            ClickTool::AttachFile => "Click where the attached file's paper clip goes",
            ClickTool::FreeText => "Click to place the text box",
            ClickTool::Stamp => "Click to place the stamp",
            ClickTool::Highlight => "Drag over text to highlight it (or any area)",
            ClickTool::Underline => "Drag over text to underline it",
            ClickTool::StrikeOut => "Drag over text to strike it out",
            ClickTool::Rectangle => "Drag to draw a rectangle",
            ClickTool::Ellipse => "Drag to draw an ellipse",
            ClickTool::Line => "Drag to draw a line",
            ClickTool::Arrow => "Drag to draw an arrow",
            ClickTool::Ink => "Draw freehand; press Finish when done",
            ClickTool::Sign => "Sign on the page; press Finish when done",
            ClickTool::Link => "Drag over the area that should be clickable",
            ClickTool::Image => "Drag out where the image goes",
            ClickTool::TextField => "Drag out the new text field",
            ClickTool::CheckBox => "Drag out the new check box",
            ClickTool::DateField => "Drag out the new date field",
            ClickTool::ImageField => "Drag out the new image field",
            ClickTool::GeoRegister => "Drag over the map area whose corners you typed",
            ClickTool::ReadingOrder => "Draw a box around content, in reading order; it becomes the chosen tag",
            ClickTool::SignatureField => "Drag out the signature field",
            ClickTool::ZoomBox => "Drag a box around what to zoom into",
            ClickTool::PrintArea => "Drag over the area to print",
            ClickTool::Digitize => "Click two x-axis ticks, two y-axis ticks, then the data points",
            ClickTool::Grains => "Drag over the micrograph to count its grains",
            ClickTool::PlotCurves => "Drag a box around the plot's data area",
            ClickTool::Equation => "Drag a box around the equation",
            ClickTool::Hand => "Drag the page to move it",
            ClickTool::AlignOverlay => "Click a feature on the overlay, then the same feature underneath; then a second pair",
            ClickTool::Loupe => "Click a spot to magnify it; the loupe window shows it rendered sharp",
            ClickTool::Article => "Drag a box around each part of the article, in reading order, then Finish",
            ClickTool::EraseInk => "Drag across a drawing to erase that part of it",
            ClickTool::Snapshot => "Drag over the area to copy it as a picture (300 dpi)",
            ClickTool::Redact => "Drag over content to mark it for redaction",
            ClickTool::Measure => "Drag to measure a length (hold Shift for a straight line)",
            ClickTool::Calibrate => "Drag along the scale bar, end to end (hold Shift to keep it straight)",
            ClickTool::MeasureArea => "Click around the outline; click the first point, double-click or press Enter to close it",
            ClickTool::Mark => "Click where the mark goes",
            ClickTool::Barcode => "Drag out the barcode (a square works best)",
            ClickTool::Corners => "Click the sheet's corners: top-left, top-right, bottom-right, bottom-left",
            ClickTool::SelectImage => "Click an image to select it; drag to move, drag its corner to resize",
            ClickTool::Polygon => "Click the corners; click the first one, double-click or press Enter to close it",
            ClickTool::PolyLine => "Click the points; double-click or press Enter to finish",
            ClickTool::Caret => "Click where text should be inserted",
            ClickTool::ImageStamp => "Drag out where the stamp goes",
            ClickTool::Radio => "Drag out the radio button",
            ClickTool::Choice => "Drag out the drop-down list",
            ClickTool::DigitalSign => "Drag out where the signature appears",
            ClickTool::Cloud => "Click the corners of the cloud; press Finish when done",
            ClickTool::Callout => "Drag from the point to annotate to where the text box goes",
            ClickTool::Media => "Drag out where the video or sound plays",
        }
    }
}

/// Which pages an Edit/Export operation targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Selected,
    Range,
}

pub struct StampOptions {
    pub text: String,
    pub anchor: Anchor,
    pub style: TextStyle,
    pub scope: Scope,
    pub range: String,
}

pub struct HeaderFooter {
    /// Top left, top center, top right, bottom left, bottom center, bottom right.
    pub slots: [String; 6],
    pub style: TextStyle,
    pub scope: Scope,
    pub range: String,
}

/// A document open in a background tab, with everything that belongs to it.
pub struct Tab {
    pub session: DocumentSession,
    selected_page: u32,
    page_spot: f32,
    zoom: f32,
    fit_width: bool,
    fit_page: bool,
    undo: Vec<(Document, String)>,
    redo: Vec<(Document, String)>,
    sig_status: Vec<glyphbind_core::sign::SignatureStatus>,
    measurements: Vec<Measurement>,
    calibrations: std::collections::HashMap<u32, glyphbind_core::measure::Scale>,
    picture_scales: Vec<(u32, glyphbind_core::measure::Scale)>,
    ref_doi: String,
    ref_query: String,
    ref_read: bool,
    ref_work: Option<glyphbind_core::reference::Work>,
    ref_matches: Vec<glyphbind_core::reference::Work>,
    edits: u64,
    autosaved_edits: u64,
    redaction_marks: Vec<(u32, [f64; 4])>,
    protection: Protection,
    pdfa_report: Option<glyphbind_core::standards::PdfaReport>,
    revocation: Vec<(glyphbind_core::sign::Revocation, bool)>,
    search_query: String,
    search_hits: Vec<SearchHit>,
    search_done: bool,
}

impl Tab {
    /// Where this background tab was left.
    pub fn position(&self) -> Option<crate::settings::Recent> {
        Some(crate::settings::Recent { path: self.session.path.clone()?, page: self.selected_page, zoom: self.zoom, fit_width: self.fit_width, fit_page: self.fit_page, spot: self.page_spot })
    }

    pub fn name(&self) -> String {
        self.session.path.as_deref().map(crate::actions::display_name).unwrap_or_else(|| "Untitled".into())
    }
}

/// One length or area measured on a page. Points are page fractions (for drawing);
/// sizes are in PDF points, converted with the page's scale when shown.
#[derive(Debug, Clone)]
pub struct Measurement {
    pub page: u32,
    pub points: Vec<(f64, f64)>,
    pub area: bool,
    /// Length (pt), or area (pt²) for areas.
    pub size_pt: f64,
    /// Perimeter (pt) for areas.
    pub perimeter_pt: f64,
}

impl GlyphbindApp {
    /// The scale that holds for a measurement: its page's, unless that was read from a
    /// picture's bar and the measurement leaves that picture.
    pub fn scale_for(&self, m: &Measurement) -> Option<&glyphbind_core::measure::Scale> {
        let user: Vec<(f64, f64)> = self.session.as_ref().map(|s| m.points.iter().filter_map(|p| glyphbind_core::stamp::page_frac_to_user(&s.document, m.page, p.0, p.1).ok()).collect()).unwrap_or_default();
        // The newest scale of a picture the measurement lies in, else the page's.
        self.picture_scales.iter().rev().find(|(p, s)| *p == m.page && s.covers(&user)).map(|(_, s)| s).or_else(|| self.calibrations.get(&m.page).filter(|s| s.covers(&user)))
    }

    /// A measurement's value and unit, using its page's scale (else millimetres of the page).
    pub fn measured(&self, m: &Measurement) -> (f64, String, bool) {
        // On a geo-registered map: distances and areas on the Earth.
        if let Some(doc) = self.session.as_ref().map(|s| &s.document) {
            let user: Vec<(f64, f64)> = m.points.iter().filter_map(|p| glyphbind_core::stamp::page_frac_to_user(doc, m.page, p.0, p.1).ok()).collect();
            if let Some(map) = user.first().and_then(|p| glyphbind_core::geo::map_at(doc, m.page, p.0, p.1)).filter(|map| user.iter().all(|p| map.contains(p.0, p.1))) {
                let geo: Vec<(f64, f64)> = user.iter().map(|p| map.to_geo(p.0, p.1)).collect();
                return if m.area {
                    let a = glyphbind_core::geo::geodesic_area(&geo);
                    if a >= 1e6 { (a / 1e6, "km²".into(), true) } else { (a, "m²".into(), true) }
                } else {
                    let d: f64 = geo.windows(2).map(|w| glyphbind_core::geo::geodesic_distance(w[0], w[1])).sum();
                    if d >= 1000.0 { (d / 1000.0, "km".into(), true) } else { (d, "m".into(), true) }
                };
            }
        }
        match self.scale_for(m) {
            Some(s) if m.area => (s.area(m.size_pt), format!("{}²", s.unit), true),
            Some(s) => (s.length(m.size_pt), s.unit.clone(), true),
            None if m.area => (m.size_pt * (25.4 / 72.0f64).powi(2), "mm²".into(), false),
            None => (m.size_pt * 25.4 / 72.0, "mm".into(), false),
        }
    }
}

/// An action waiting for the user to save or discard unsaved changes.
#[derive(Debug, Clone)]
pub enum Pending {
    Open,
    OpenPath(PathBuf),
    Merge,
    New,
    Close,
    Quit,
}

/// The "Grain sizes of a folder" window: the folder, settings beyond the Count grains ones, a
/// preview of one image and the results.
#[derive(Default)]
pub struct GrainBatch {
    pub open: bool,
    pub dir: Option<std::path::PathBuf>,
    pub files: Vec<std::path::PathBuf>,
    /// Use the threshold slider for every image (else each image gets its own, by Otsu's method).
    pub fixed_threshold: bool,
    /// µm per pixel for images that carry no scale.
    pub um_per_px: String,
    pub preview_file: usize,
    pub preview: Option<(usize, usize, Vec<u8>, u8)>,
    pub preview_tex: Option<egui::TextureHandle>,
    pub results: Option<Vec<glyphbind_core::grains::ImageResult>>,
}

/// Compare papers: the columns and the rows filled so far (the job adds them one by one).
#[derive(Default)]
pub struct Comparison {
    pub open: bool,
    pub columns: Vec<String>,
    pub rows: std::sync::Arc<std::sync::Mutex<Vec<glyphbind_core::compare::Row>>>,
    pub total: usize,
}

/// The pages that "Recognize text" reads.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OcrPages {
    NoText,
    Current,
    /// Those without text and those whose text is hidden under the picture.
    Scans,
}

pub enum JobResult {
    Status(String),
    /// The tables of the document (see `ui::tables`).
    Tables(Box<crate::ui::tables::Found>),
    /// Grain sizes of a folder of micrographs (see `ui::grains`).
    /// Results, and the files that could not be read.
    GrainBatch(Result<(Vec<glyphbind_core::grains::ImageResult>, Vec<String>), String>),
    GrainPreview(Result<(usize, usize, Vec<u8>, u8), String>),
    Search(Vec<SearchHit>),
    Compare(String, Vec<glyphbind_core::convert::PageDiff>),
    /// Tesseract output per page, or an error message.
    Ocr(Result<Vec<(u32, Vec<u8>)>, String>),
    Batch(Vec<glyphbind_core::batch::BatchItem>),
    /// A scanned image; `true` = insert after the current page.
    /// (With the number of pages that could hardly be read.)
    Scanned(Result<(Document, usize), String>, bool),
    /// Skew angle (degrees) found per page.
    Deskew(Vec<(u32, f64)>),
    /// Per page: share of changed pixels and the overlay image.
    Visual(String, Vec<(u32, Option<u32>, f64, glyphbind_core::render::RenderedPage)>),
    /// A PDF made from an Office file or web page.
    Created(Result<PathBuf, String>),
    /// Revocation results, one per signature; `true` = read from the file's own validation data.
    Revocation(Vec<(glyphbind_core::sign::Revocation, bool)>),
    /// Text from the local AI (a summary or an answer).
    AiText(Result<String, String>),
    /// An equation as LaTeX (local AI).
    Latex(Result<String, String>),
    /// Alt-text drafts for Figure tags.
    AltDrafts(Result<Vec<(lopdf::ObjectId, String)>, String>),
    /// The loupe's sharp picture (RGB), or why it failed.
    Loupe(Result<(u32, u32, Vec<u8>), String>),
    /// Reference-list check (peer review).
    /// The problems, how many references were read, and how many DOIs were looked up online.
    RefCheck(Result<Vec<glyphbind_core::peerreview::RefIssue>, String>, usize, Option<usize>),
    /// Scale bars found on a page.
    ScaleBars(u32, Result<Vec<glyphbind_core::scalebar::ScaleBar>, String>),
    /// The axes of the plot asked for (document `serial`, page and area), read from its look.
    PlotAxes(u64, (u32, [f64; 4]), Option<(glyphbind_core::measure::Axis, glyphbind_core::measure::Axis)>),
    /// A copy saved with long-term validation data, and what went into it.
    Validation(Result<(PathBuf, glyphbind_core::sign::LtvReport), String>),
    /// Folder search hits and number of files searched.
    Folder(Vec<glyphbind_core::inspect::FolderHit>, usize),
    /// The reference list found for document `serial`.
    Citations(u64, glyphbind_core::citations::References),
    /// A built or loaded library index.
    Library(Option<glyphbind_core::library::Library>, String),
    /// Spelling check results.
    /// The misspellings, and the number of words in another language that were left out.
    Spelling(Result<(Vec<glyphbind_core::spell::Misspelling>, usize), String>),
    /// Words OCR was unsure of.
    Suspects(Result<Vec<glyphbind_core::ocr::Suspect>, String>),
    /// Crossref results: one work for a DOI, or candidates for a title search.
    Reference(Result<Vec<glyphbind_core::reference::Work>, String>, bool),
    /// The newest release; `true` = the user asked.
    Update(Result<glyphbind_core::update::Release, String>, bool),
    /// The downloaded installer.
    UpdateReady(Result<PathBuf, String>),
    /// Manuscript check results.
    Manuscript(Vec<glyphbind_core::peerreview::RefIssue>),
}

pub struct Job {
    pub rx: Receiver<JobResult>,
    pub label: String,
    pub started: std::time::Instant,
    /// Set by the Cancel button, for jobs that check it (batch runs).
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

pub struct PasswordPrompt {
    pub path: PathBuf,
    pub password: String,
    pub error: Option<String>,
}

const UNDO_LIMIT: usize = 30;
/// Undo keeps whole copies of the document: their total stays under this budget, so a
/// 500 MB scanned book gets fewer undo steps than a paper (at least 3).
const UNDO_BUDGET: usize = 1_500 << 20;

/// Approximate size of a document in memory (its streams dominate).
fn doc_bytes(doc: &Document) -> usize {
    doc.objects.values().map(|o| o.as_stream().map_or(64, |s| s.content.len() + 64)).sum()
}

/// How many undo steps fit the budget for a document of `bytes`.
fn undo_limit(bytes: usize) -> usize {
    (UNDO_BUDGET / bytes.max(1)).clamp(3, UNDO_LIMIT)
}

/// Text picked with the Select tool: page and one box (user space) per line.
pub struct TextSelection {
    pub page: u32,
    pub lines: Vec<glyphbind_core::text::TextLine>,
    /// Boxes of its first and last letter, where a touch screen has its handles.
    pub ends: [[f64; 4]; 2],
}

impl TextSelection {
    /// Whole lines; None when there are none.
    pub fn of_lines(page: u32, lines: Vec<glyphbind_core::text::TextLine>) -> Option<Self> {
        let (a, b) = (lines.first()?.bbox, lines.last()?.bbox);
        Some(Self { page, ends: [[a[0], a[1], a[0] + 1.0, a[3]], [b[2] - 1.0, b[1], b[2], b[3]]], lines })
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    pub fn counts(&self) -> glyphbind_core::text::Counts {
        glyphbind_core::text::Counts::of(self.lines.iter().map(|l| l.text.as_str()))
    }
}

pub struct GlyphbindApp {
    pub session: Option<DocumentSession>,
    /// Open documents in tab order; the active one (`active_tab`) lives in the fields
    /// above and its slot here is None.
    pub tabs: Vec<Option<Tab>>,
    /// Changes whenever a different document is shown (tabs, open, close).
    pub doc_serial: u64,
    /// Clickable citations: the reference list (for `cites_serial`), spots per page, back / flash.
    pub cites: Option<Arc<glyphbind_core::citations::References>>,
    pub cites_serial: u64,
    pub cite_spots: std::collections::HashMap<u32, Vec<glyphbind_core::citations::Spot>>,
    pub cite_spots_gen: u64,
    /// The links of the pages shown (for this document and edit), read once a page.
    pub link_spots: std::collections::HashMap<u32, std::sync::Arc<Vec<([f64; 4], glyphbind_core::outline::LinkTo)>>>,
    pub link_spots_gen: (u64, u64),
    /// Pages that need OCR, found a few per frame: (document, edit), pages looked at, and the ones found.
    pub scans: ((u64, u64), u32, Vec<u32>, Vec<u32>),
    pub cite_back: Option<u32>,
    /// Where on that page the view was when the citation was clicked, to return to the same spot.
    pub cite_back_spot: f32,
    pub cite_flash: Option<(u32, [f64; 4], std::time::Instant)>,
    /// Markdown comment summaries carry glyphbind:// links to the pages.
    pub md_links: bool,
    /// Thumbnail size in the Organize grid (1 = the sidebar's size).
    pub grid_scale: f32,
    /// Pages cut or copied from the thumbnails (right-click), for Paste.
    pub page_clipboard: Option<lopdf::Document>,
    /// Peer review: the last reference check's findings.
    pub ref_issues: Option<Vec<glyphbind_core::peerreview::RefIssue>>,
    /// Plot digitizer: clicked points (page fractions; the first four are the axis ticks) on
    /// `digitize_page`, the tick values typed (x1, x2, y1, y2) and logarithmic x / y.
    pub digitize_pts: Vec<(f64, f64)>,
    pub digitize_page: u32,
    /// Curves and markers read from a vector plot (page fractions).
    pub plot_series: Vec<glyphbind_core::plotdata::Series>,
    /// Axes read from the plot's tick labels (used when no ticks were clicked).
    pub plot_axes: Option<(glyphbind_core::measure::Axis, glyphbind_core::measure::Axis)>,
    /// The plot (page and area) whose axes are still to be read from its look, and the one being read.
    pub plot_req: Option<(u32, [f64; 4])>,
    pub plot_reading: Option<(u32, [f64; 4])>,
    /// Opacity of images placed with the Image tool (below 1 = an overlay).
    pub image_opacity: f32,
    /// Citation style for Reference → Citation (index into reference::STYLES).
    pub cite_style: usize,
    /// Clicks for lining up an overlay (page fractions).
    pub align_pts: Vec<(f64, f64)>,
    pub digitize_vals: [String; 4],
    pub digitize_log: [bool; 2],
    /// Grain counting: grey threshold, grains lighter than the background, smallest grain (px).
    pub grain_threshold: u8,
    pub grain_bright: bool,
    pub grain_min: usize,
    /// Touching grains are parted at their necks.
    pub grain_split: bool,
    /// The "Grain sizes of a folder" window.
    pub grain_batch: GrainBatch,
    /// The "Compare papers" window.
    pub comparison: Comparison,
    pub table_export: crate::ui::tables::TableExport,
    pub active_tab: usize,
    pub overview: Option<DocumentOverview>,
    pub selected_page: u32,
    /// Pages picked in the Organize grid / sidebar (Ctrl/Shift-click). Empty = current page.
    pub selection: BTreeSet<u32>,
    pub editable_meta: DocumentMetadata,
    pub preflight_issues: Vec<PreflightIssue>,
    pub bookmarks: Vec<BookmarkEntry>,
    pub attachments: Vec<Attachment>,
    pub annotations: Vec<AnnotationInfo>,
    pub fields: Vec<FormField>,
    pub field_edits: Vec<String>,

    pub tool: Tool,
    pub left_tab: LeftTab,
    pub show_left: bool,
    pub dark: bool,
    pub applied_dark: Option<bool>,
    pub view_mode: ViewMode,
    /// Logical points on screen per PDF point; recomputed while a fit mode is on.
    pub zoom: f32,
    pub fit_width: bool,
    pub fit_page: bool,
    pub page_input: String,

    pub undo: Vec<(Document, String)>,
    pub redo: Vec<(Document, String)>,
    pub pending: Option<Pending>,
    pub password_prompt: Option<PasswordPrompt>,
    pub show_about: bool,
    /// A newer version found by Help → Check for updates.
    pub update: Option<glyphbind_core::update::Release>,
    pub show_shortcuts: bool,
    pub show_words: bool,
    /// Help → Diagnostics: the report, once run.
    pub doctor: Option<Vec<glyphbind_core::doctor::Check>>,
    pub allow_quit: bool,
    pub jobs: Vec<Job>,

    /// Bumped on every document change (keys the glyph cache).
    pub edit_gen: u64,
    pub glyph_cache: Option<(u32, u64, Arc<Vec<glyphbind_core::text::Glyph>>)>,
    pub text_selection: Option<TextSelection>,
    /// A finger choosing text, where the selected text is on screen, and two fingers moving the
    /// page under a tool that draws with one.
    pub hold: Option<crate::ui::touch::Hold>,
    pub sel_rect: Option<egui::Rect>,
    pub two_fingers: bool,
    pub replacement: String,
    /// The replace field of the floating selection toolbar is open.
    pub replace_open: bool,
    /// View → Customize toolbar is open.
    pub show_customize: bool,
    /// Command palette (Ctrl+K): typed text and highlighted row, while open.
    pub palette: Option<(String, usize)>,
    /// Help → Search the manual: the query while its window is open.
    pub manual_search: Option<String>,
    /// Where the single-page view last drew the page (for tests and positioning).
    pub page_rect: Option<(u32, egui::Rect)>,
    /// Page and position where the page's right-click menu was opened.
    pub menu_at: (u32, (f64, f64)),
    pub redaction_marks: Vec<(u32, [f64; 4])>,
    pub redact_fill: [f32; 3],
    /// Search & Redact: index into `patterns::Pattern::ALL`, or ALL.len() for the expression below.
    pub redact_pattern: usize,
    pub redact_regex: String,
    /// Fill & Sign marks: index into `annotations::Mark::ALL` and size (pt).
    pub mark_kind: usize,
    pub mark_size: f64,
    pub printer_marks: glyphbind_core::production::MarkOptions,
    pub hairline_min: f64,
    pub space_report: Option<(u64, Vec<glyphbind_core::production::SpaceUse>)>,
    /// Initial view being edited, for the document state (`edits`) it was read from.
    pub initial_view: Option<(u64, u64, glyphbind_core::pages::InitialView)>,
    pub ink_strokes: Vec<Vec<(f64, f64)>>,
    pub ink_page: u32,
    pub ink_width: f64,
    pub measure: Option<(u32, (f64, f64), (f64, f64))>,
    pub stamp_label: usize,
    pub free_text_size: f64,
    pub link_url: String,
    pub link_page: u32,
    pub link_to_page: bool,
    pub image_data: Option<(String, Vec<u8>)>,
    pub field_name: String,
    pub page_labels: Vec<String>,
    pub label_ranges: Vec<glyphbind_core::outline::LabelRange>,
    pub label_new: glyphbind_core::outline::LabelRange,
    pub compare_with: String,
    pub compare_result: Option<Vec<glyphbind_core::convert::PageDiff>>,
    /// Tesseract's languages; None = not looked yet.
    pub tesseract: Option<Option<Vec<String>>>,
    pub ocr_lang: String,
    /// Saved between sessions (theme, author, recent files, positions).
    pub settings: crate::settings::Settings,
    pub ocr_which: OcrPages,
    pub speech: Option<crate::actions::Speech>,
    pub speech_paused: bool,
    pub image_sel: Option<(u32, usize, [f64; 4])>,
    pub poly_points: Vec<(f64, f64)>,
    /// Scale per page, from a scale bar (e.g. on an SEM image).
    pub calibrations: std::collections::HashMap<u32, glyphbind_core::measure::Scale>,
    /// Scales read from pictures' own bars (page, scale): a page can hold several pictures.
    pub picture_scales: Vec<(u32, glyphbind_core::measure::Scale)>,
    /// The scale bar's label, e.g. "50 µm".
    pub calib_text: String,
    /// Scale bars found on a page: (page, bar, the value as shown for checking).
    pub scale_bars: Vec<(u32, glyphbind_core::scalebar::ScaleBar, String)>,
    /// The found bar whose row the mouse is on, in this frame: it is lit up on the page.
    pub scale_bar_hover: Option<usize>,
    pub measurements: Vec<Measurement>,
    /// The list as it was before Clear or Save as comments, to bring back.
    pub cleared_measurements: Vec<Measurement>,
    /// Reference panel: DOI (editable), title search, the chosen work and search matches.
    /// Library tool: the index (None while loading or building), progress, search and duplicates.
    pub library: Option<glyphbind_core::library::Library>,
    pub library_loaded: bool,
    pub lib_progress: Option<std::sync::Arc<glyphbind_core::library::Progress>>,
    pub lib_query: String,
    /// Pages recognised so far by a running OCR job.
    pub ocr_progress: Option<std::sync::Arc<glyphbind_core::library::Progress>>,
    /// The scale-bar search under way: pictures read so far.
    pub scale_progress: Option<std::sync::Arc<glyphbind_core::library::Progress>>,
    /// Autosave: edits made, edits already copied, when, and copies offered after a crash.
    pub edits: u64,
    pub autosaved_edits: u64,
    pub last_autosave: std::time::Instant,
    pub recovery_offer: Vec<crate::recovery::Recovery>,
    /// Why the last "Recover" failed, shown in the same window.
    pub recovery_error: Option<String>,
    pub lib_hits: Vec<glyphbind_core::library::Hit>,
    pub lib_dups: Option<Vec<glyphbind_core::library::DuplicateGroup>>,
    /// Library → Literature map, once made.
    pub lib_map: Option<glyphbind_core::library::LitMap>,
    /// The index was brought up to date once this session (done by itself after loading).
    pub lib_refreshed: bool,
    /// Peer review → Check the manuscript, once run.
    pub ms_issues: Option<Vec<glyphbind_core::peerreview::RefIssue>>,
    /// Response to reviewers: the decision letter as pasted.
    pub review_letter: String,
    /// The DOI and title of the paper: read when the Reference tool first shows them.
    pub ref_doi: String,
    pub ref_query: String,
    ref_read: bool,
    pub ref_work: Option<glyphbind_core::reference::Work>,
    pub ref_matches: Vec<glyphbind_core::reference::Work>,
    pub poly_page: u32,
    pub reply_to: Option<(u32, usize)>,
    /// The comment whose text is being typed in the comment list: page, index, the text,
    /// and whether its box still has to take the keyboard.
    pub edit_comment: Option<(u32, usize, String, bool)>,
    /// A text box being typed on the page: page, where it goes, a callout's target, the text,
    /// and whether the cursor has been put in it.
    pub type_box: Option<(u32, (f64, f64), Option<(f64, f64)>, String, bool)>,
    /// The comment picked in the list or on the page (page, index), and whether the list
    /// still has to scroll to its card.
    pub comment_focus: Option<(u32, usize, bool)>,
    /// A spot the page view is asked to bring to its middle: page and box (user space).
    pub jump_to: Option<(u32, [f64; 4])>,
    /// The continuous view moved last frame: work that reads a page's text for the pointer
    /// (citations) waits until it rests, so scrolling does not stall on every new page.
    pub scrolling: bool,
    /// Where each comment belongs, by page and box: the words it marks and its manuscript
    /// lines ("L18–19"). Filled a little each frame, kept across edits.
    pub comment_where: std::collections::HashMap<(u32, [u64; 4]), (String, String)>,
    pub reply_text: String,
    pub stamp_image: Option<(String, Vec<u8>)>,
    pub media_file: Option<(String, Vec<u8>)>,
    pub radio_group: String,
    pub radio_value: String,
    pub choice_options: String,
    pub digital_id: Option<Arc<glyphbind_core::sign::DigitalId>>,
    pub id_name: String,
    pub id_email: String,
    pub id_org: String,
    pub id_password: String,
    pub sig_reason: String,
    /// Certify (level 1–3) instead of an approval signature.
    pub certify: Option<u8>,
    /// Certificates (DER) to encrypt the document for (Protect → Encrypt with certificates).
    pub cert_recipients: Vec<Vec<u8>>,
    /// A certificate-encrypted file waiting for a digital ID to open it, and why the
    /// last try failed.
    pub cert_locked: Option<PathBuf>,
    pub cert_error: String,
    /// Spelling: dictionary ("" = Windows' default), options and results.
    pub spell_lang: String,
    /// Open the Spelling section (Edit → Check spelling, F7).
    pub spell_open: bool,
    /// A section of a tool panel asked for from Ctrl+K: opened and scrolled to once.
    pub open_section: Option<String>,
    pub stamp_dynamic: bool,
    /// Text printed on redacted areas (e.g. a FOIA code).
    pub redact_label: String,
    /// Protect → Security policies: name for a new policy, and whether to save passwords.
    pub policy_name: String,
    pub policy_remember: bool,
    /// Where the policies are kept (the user's policies.json; tests use their own).
    pub policies_file: PathBuf,
    /// Preflight: the chosen profile, the file with your own, and one being edited.
    pub preflight_profile: String,
    pub profiles_file: PathBuf,
    pub profile_edit: Option<glyphbind_core::preflight::Profile>,
    /// Corners clicked so far for perspective correction (page fractions).
    pub corner_pts: Vec<(f64, f64)>,
    /// Reflow view: paragraphs of the page shown, for (document, edits, page).
    pub reflow: Option<((u64, u64, u32), Vec<(String, bool)>)>,
    /// Accessibility Full Check results (run on request).
    pub full_check: Vec<glyphbind_core::acccheck::RuleResult>,
    /// Tags panel: the selected tag and the type / alternate text being edited.
    pub tag_sel: Option<(lopdf::ObjectId, String, String)>,
    /// Comment list filters: type, author, status ("" = all), only unchecked.
    pub comment_filter: (String, String, String, bool),
    /// Duplicate a field across pages: which field and the pages.
    pub dup_field: String,
    pub dup_pages: String,
    /// Field properties: the field, its format (0 none, 1 number, 2 percent, 3 date) and
    /// settings, its calculation (0 none, 1-5 SUM…MAX, 6 expression), and which field the
    /// controls were loaded from.
    pub fp_field: String,
    /// Field properties being edited: the field, which one they were loaded from, the values.
    pub look_field: String,
    /// Set Page Boxes: which box, its margins (left, bottom, right, top), pages, and whether
    /// the boxes are drawn on the page.
    pub box_name: String,
    pub box_margins: [f64; 4],
    pub box_scope: Scope,
    pub box_range: String,
    pub show_boxes: bool,
    /// The empty signature field the next digital signature goes into (taken when signing).
    pub sig_field: Option<String>,
    /// The file the Attach-file comment tool places next: (name, bytes).
    pub pending_file: Option<(String, Vec<u8>)>,
    /// Fill & Sign: tint form fields on the page (Acrobat's "Highlight existing fields").
    pub highlight_fields: bool,
    /// Snapshot tool: an area waiting to be rendered and copied (page, from, to).
    pub snapshot_req: Option<(u32, (f64, f64), (f64, f64))>,
    /// An equation area to turn into LaTeX, and the LaTeX it became (shown in a small window).
    pub equation_req: Option<(u32, (f64, f64), (f64, f64))>,
    pub latex: Option<String>,
    /// View → Grid: lines every `grid_mm` millimetres, and the pointer's position on the page.
    pub show_grid: bool,
    /// Bookmarks panel → Destinations: name for a new one.
    pub new_dest: String,
    /// Organize → cut pages into a grid (across, down); page template name.
    pub grid_cut: (u32, u32),
    pub template_name: String,
    /// Edit → recolour: text colour on background colour.
    pub recolour: ([f32; 3], [f32; 3]),
    /// Certificates → digital IDs found in the Windows store.
    pub store_ids: Option<Vec<glyphbind_core::winstore::StoreId>>,
    /// Print production → flattener preview on the page.
    pub show_transparency: bool,
    /// Batch → watched folder: (folder, results, stop flag).
    pub watching: Option<(PathBuf, PathBuf, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    /// View → Split view: the page shown in the second view, and its own renderer.
    pub split_page: Option<u32>,
    /// Split view follows the main view at this page offset.
    pub split_follow: Option<i64>,
    /// Keys: points to scroll the view by (consumed by the page views), and when `g`
    /// was last pressed (for `gg`).
    pub scroll_by: f32,
    /// Name for the next saved reading session.
    pub session_name: String,
    /// Local AI: the last answer, and the question being asked.
    pub ai_answer: Option<String>,
    /// The library passages the last answer was given from.
    pub ai_sources: Vec<glyphbind_core::library::Passage>,
    pub ai_question: String,
    pub vim_g: Option<std::time::Instant>,
    pub split_strip: ThumbWorker,
    /// Marquee zoom: the page area to scroll to once zoomed; the page view's visible size.
    pub zoom_to: Option<(u32, (f64, f64))>,
    /// Auto-reload / forward search: last check, the file's (time, size) and a newer one
    /// waiting to settle; the SyncTeX data of the open PDF.
    pub tex_poll: std::time::Instant,
    /// Another launch handed this window a file: bring it to the front (next frame).
    pub raise_window: bool,
    /// Redactions applied this session, for the audit report.
    pub redaction_log: Vec<glyphbind_core::review::RedactionEntry>,
    /// Before / after preview: (what, before, after, wipe position).
    pub preview: Option<(String, egui::TextureHandle, egui::TextureHandle, f32)>,
    /// Signature vault: name for the next one, and strokes drawn on its pad.
    pub vault_name: String,
    pub vault_strokes: Vec<Vec<(f32, f32)>>,
    pub file_stamp: Option<(PathBuf, (std::time::SystemTime, u64), Option<(std::time::SystemTime, u64)>)>,
    pub synctex: Option<(PathBuf, glyphbind_core::synctex::SyncTex)>,
    pub view_size: egui::Vec2,
    /// Article tool: boxes drawn so far (page, user-space rect) and the new article's title.
    pub article_boxes: Vec<(u32, [f64; 4])>,
    pub article_title: String,
    /// Loupe: magnification, the spot to render next (page, fraction), and the last picture.
    pub loupe_mag: f32,
    pub loupe_req: Option<(u32, (f64, f64))>,
    pub loupe_img: Option<(u32, u32, Vec<u8>)>,
    pub loupe_tex: Option<egui::TextureHandle>,
    /// View → Pan & Zoom window; the single-page view's scroll (offset, visible size,
    /// content size) and a scroll position it should jump to.
    pub show_pan_zoom: bool,
    pub view_scroll: (egui::Vec2, egui::Vec2, egui::Vec2),
    pub pan_to: Option<egui::Vec2>,
    /// Where zooming is centred: the pointer for Ctrl+wheel / pinch (this frame), else the
    /// last spot clicked on a page while it is in view (`zoom_click_seen`, from last frame),
    /// else the middle of the view.
    pub zoom_focus: Option<egui::Pos2>,
    pub zoom_click: Option<(u32, (f64, f64))>,
    pub zoom_click_seen: Option<egui::Pos2>,
    /// View → Automatically scroll: points per second (continuous view), and where it is.
    pub auto_scroll: Option<f32>,
    pub cont_offset: f32,
    /// The continuous view has to go to this spot of the selected page (0 = its top): a page was
    /// chosen. Scrolling into another page never sets it, so the view is not moved then.
    pub go_to: Option<f32>,
    /// Where the top of the view is on the selected page (fraction of the page's height).
    pub page_spot: f32,
    /// Continuous view's sideways scroll position.
    pub cont_offset_x: f32,
    /// How far the hand tool dragged the page since the last frame.
    pub hand_pan: egui::Vec2,
    pub grid_mm: f64,
    /// JavaScript → page actions editor: (page, open script, close script).
    pub page_actions: Option<(u32, String, String)>,
    /// JavaScript → document actions: which one (index into js::DOC_ACTIONS) and its editor text.
    pub doc_action: usize,
    pub doc_action_src: Option<String>,
    pub look_loaded: String,
    pub look: glyphbind_core::forms::FieldProps,
    pub fp_loaded: String,
    pub fp_format: usize,
    pub fp_decimals: u8,
    pub fp_currency: String,
    pub fp_date: String,
    pub fp_calc: usize,
    pub fp_calc_fields: Vec<String>,
    pub fp_expr: String,
    /// Custom calculation script, and keystroke / validate / format scripts.
    pub fp_script: String,
    /// Geospatial: the map's top-left and bottom-right "lat, lon", and a place to find.
    pub geo_corners: (String, String),
    pub geo_find: String,
    /// Reading-order tool: the tag type boxes get.
    pub ro_type: String,
    pub fp_kvf: [String; 3],
    /// JavaScript: document script being edited (name, source), console input and output.
    pub js_name: String,
    pub js_source: String,
    pub js_console: String,
    pub js_output: Vec<String>,
    /// Page transition being set up in Organize, and full-screen mode when on.
    pub trans: glyphbind_core::pages::Transition,
    pub presenting: Option<crate::ui::present::Presentation>,
    /// Search options (whole words, match case, bookmarks, comments).
    pub search_opts: glyphbind_core::inspect::SearchOptions,
    /// Prepare Form: barcode text (empty = form data), fields chosen for arranging.
    pub barcode_text: String,
    /// Barcode symbology (index into barcode::Symbology::ALL).
    pub barcode_kind: usize,
    pub arrange_sel: Vec<String>,
    pub arrange_how: usize,
    /// OCR suspects: confidence bar and the words found.
    pub suspect_below: f32,
    pub suspects: Vec<(glyphbind_core::ocr::Suspect, String)>,
    pub spell_page_text: bool,
    pub spell_names: bool,
    pub spell_results: Vec<glyphbind_core::spell::Misspelling>,
    pub sig_location: String,
    pub sig_visible: bool,
    pub sig_status: Vec<glyphbind_core::sign::SignatureStatus>,
    /// Save over a signed file: the question is showing / was answered "save anyway".
    pub confirm_sig_save: bool,
    pub sig_save_confirmed: bool,
    pub ds_dpi: f64,
    pub ds_quality: u8,
    pub batch_files: Vec<PathBuf>,
    pub batch_steps: Vec<glyphbind_core::batch::Step>,
    pub batch_result: Vec<glyphbind_core::batch::BatchItem>,
    pub batch_watermark: String,
    pub batch_password: String,
    pub pdfa_report: Option<glyphbind_core::standards::PdfaReport>,
    pub tsa_url: String,
    pub use_tsa: bool,
    pub tag_lang: String,
    pub figures: Vec<(lopdf::ObjectId, u32, String)>,
    pub figure_alts: Vec<String>,
    pub scripts: Vec<(String, String)>,
    pub script_edits: Vec<String>,
    pub new_script: String,
    /// Page, the page of the other file with the same text, share of changed pixels, picture.
    pub visual: Vec<(u32, Option<u32>, f64, glyphbind_core::render::RenderedPage)>,
    pub visual_shown: Option<(usize, egui::TextureHandle)>,
    /// Trusted certificates (DER), kept in the user's settings folder.
    pub trusted: Vec<Vec<u8>>,
    pub issue_name: String,
    pub web_url: Option<String>,
    /// Web capture: how many levels of links to follow, and whether to stay on the site.
    pub web_levels: u32,
    pub web_same_site: bool,
    pub plate: glyphbind_core::pixels::Plate,
    pub ink_limit: f64,
    /// (page, plate, limit, edit generation) → preview texture and coverage.
    pub prod_cache: Option<((u32, u8, i32, u64), egui::TextureHandle, glyphbind_core::pixels::InkCoverage)>,
    pub clean_whiten: u8,
    pub clean_despeckle: bool,
    pub clean_all: bool,
    /// Also trust the root certificates Windows trusts.
    pub use_windows_roots: bool,
    pub windows_roots: Option<Vec<Vec<u8>>>,
    pub revocation: Vec<(glyphbind_core::sign::Revocation, bool)>,
    pub profiles: Option<Vec<(String, PathBuf)>>,
    pub profile_index: usize,
    pub folder_hits: Vec<glyphbind_core::inspect::FolderHit>,
    pub folder_searched: Option<usize>,

    // Tool options
    pub click_tool: ClickTool,
    pub drag_from: Option<(u32, (f64, f64))>,
    pub new_text: String,
    pub text_style: TextStyle,
    pub note_text: String,
    /// The name on the user's comments (empty: none, or not asked yet).
    pub author: String,
    /// The question for that name is open: the name typed so far, and what goes on after it.
    pub name_ask: Option<(String, Box<dyn FnOnce(&mut GlyphbindApp)>)>,
    pub markup_color: [f32; 3],
    pub watermark: StampOptions,
    pub header_footer: HeaderFooter,
    pub bates_prefix: String,
    pub bates_start: u64,
    pub bates_pad: usize,
    pub bates_anchor: Anchor,
    pub crop: [f32; 4],
    pub crop_scope: Scope,
    pub crop_range: String,
    pub blank_size: usize,
    pub split_every: u32,
    /// Split mode: 0 every n pages, 1 by file size (`split_mb`), 2 by top-level bookmarks.
    pub split_mode: u8,
    pub split_mb: f64,
    /// Print layouts: 0 N-up, 1 booklet, 2 poster; N-up grid and frame; poster scale (%),
    /// overlap (pt) and tiles on A4 (else Letter).
    pub layout_mode: u8,
    pub nup: (u32, u32),
    pub nup_border: bool,
    pub poster_scale: f64,
    pub poster_overlap: f64,
    pub poster_a4: bool,
    pub extract_range: String,
    pub export_dpi: f32,
    pub export_scope: Scope,
    pub export_range: String,
    pub protection: Protection,
    pub confirm_password: String,
    pub new_bookmark: String,
    pub search_query: String,
    pub search_hits: Vec<SearchHit>,
    /// The words and options the hits are for, and the hit gone to last.
    pub searched: (String, SearchOptions),
    pub search_at: Option<usize>,
    pub search_spot: Option<(u32, [f64; 4])>,
    pub search_done: bool,
    pub focus_search: bool,
    pub status_message: String,

    /// Render-ready copy of the document; `None` while `snapshots` rebuilds it after an edit.
    pub render: Option<Arc<RenderSnapshot>>,
    pub snapshots: SnapshotWorker,
    pub words: WordWorker,
    /// The words of each page, and the document (`doc_serial`) they were counted in.
    pub word_counts: (u64, Vec<glyphbind_core::text::Counts>),
    /// A copy of the open document handed back by `snapshots`, tagged with the
    /// (`doc_serial`, `edit_gen`) it matches: the next edit's undo copy, so an edit copies the
    /// document once (for the snapshot) instead of twice.
    // ponytail: keeps one extra copy in memory; share streams via Arc (copy-on-write) to drop it.
    pub spare: Option<((u64, u64), Document)>,
    pub render_error: Option<String>,
    /// Main page view, rendered on a background thread.
    pub page_view: PageWorker,
    /// Thumbnails (sidebar and Organize grid), rendered on a background thread.
    pub thumbs: ThumbWorker,
    /// Page bitmaps for the continuous-scroll view, and the scale they were made at.
    pub strip: ThumbWorker,
    pub strip_px: f32,
}

/// Paper sizes offered for new and inserted pages, in points.
pub const PAPER: [(&str, f64, f64); 4] =
    [("A4", 595.0, 842.0), ("US Letter", 612.0, 792.0), ("A3", 842.0, 1191.0), ("US Legal", 612.0, 1008.0)];

impl GlyphbindApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self::with_context(&cc.egui_ctx, crate::settings::Settings::load());
        if app.settings.update_check {
            crate::update::check(&mut app, &cc.egui_ctx, false);
        }
        crate::update::tidy();
        // Android: why the app stopped last time (see glyphbind-android).
        if let Some(note) = std::env::var_os("GLYPHBIND_CRASH_NOTE").map(std::path::PathBuf::from) {
            if let Ok(why) = std::fs::read_to_string(&note) {
                let _ = std::fs::remove_file(note);
                app.status_message = format!("⚠ Glyphbind stopped last time: {why}. Please report it (Help).");
            }
        }
        app
    }

    /// The app for a given egui context (a window's, or a headless one in tests).
    pub fn with_context(egui_ctx: &egui::Context, settings: crate::settings::Settings) -> Self {
        crate::theme::install_fonts(egui_ctx);
        // A wheel notch moves 100 points (egui's 40 felt slow next to other PDF readers).
        egui_ctx.options_mut(|o| o.input_options.line_scroll_speed = 100.0);
        if crate::ui::touch() {
            // A finger held this long selects a word, as elsewhere on a phone (egui: 0.8 s).
            egui_ctx.options_mut(|o| o.input_options.max_click_duration = 0.5);
        }
        crate::startup_mark("fonts installed");
        let dark = settings.dark.unwrap_or(egui_ctx.global_style().visuals.dark_mode);
        crate::render_worker::NIGHT.store(settings.night, std::sync::atomic::Ordering::Relaxed);
        crate::render_worker::SCHEME.store(settings.page_colours, std::sync::atomic::Ordering::Relaxed);
        glyphbind_core::net::set_offline(settings.offline);
        Self {
            session: None,
            tabs: Vec::new(),
            doc_serial: 1,
            cites: None,
            cites_serial: 0,
            cite_spots: Default::default(),
            cite_spots_gen: 0,
            link_spots: Default::default(),
            link_spots_gen: (0, 0),
            scans: Default::default(),
            cite_back: None,
            cite_back_spot: 0.0,
            cite_flash: None,
            md_links: true,
            grid_scale: 1.0,
            page_clipboard: None,
            ref_issues: None,
            digitize_pts: Vec::new(),
            digitize_page: 0,
            plot_series: Vec::new(),
            plot_axes: None,
            plot_req: None,
            plot_reading: None,
            image_opacity: 1.0,
            cite_style: 0,
            align_pts: Vec::new(),
            digitize_vals: Default::default(),
            digitize_log: [false; 2],
            grain_threshold: 100,
            grain_bright: false,
            grain_min: 20,
            grain_split: true,
            grain_batch: GrainBatch::default(),
            comparison: Comparison::default(),
            table_export: Default::default(),
            active_tab: 0,
            overview: None,
            selected_page: 1,
            selection: BTreeSet::new(),
            editable_meta: DocumentMetadata::default(),
            preflight_issues: Vec::new(),
            bookmarks: Vec::new(),
            attachments: Vec::new(),
            annotations: Vec::new(),
            fields: Vec::new(),
            field_edits: Vec::new(),
            tool: Tool::View,
            left_tab: LeftTab::Pages,
            show_left: true,
            dark,
            applied_dark: None,
            view_mode: if settings.single_page { ViewMode::Rendered } else { ViewMode::Continuous },
            zoom: 1.0,
            fit_width: true,
            fit_page: false,
            page_input: "1".into(),
            undo: Vec::new(),
            redo: Vec::new(),
            pending: None,
            password_prompt: None,
            show_about: false,
            update: None,
            show_shortcuts: false,
            show_words: false,
            doctor: None,
            allow_quit: false,
            jobs: Vec::new(),
            edit_gen: 0,
            glyph_cache: None,
            text_selection: None,
            hold: None,
            sel_rect: None,
            two_fingers: false,
            replacement: String::new(),
            replace_open: false,
            show_customize: false,
            palette: None,
            manual_search: None,
            page_rect: None,
            menu_at: (0, (0.5, 0.5)),
            redaction_marks: Vec::new(),
            redact_fill: [0.0, 0.0, 0.0],
            redact_pattern: 0,
            redact_regex: String::new(),
            mark_kind: 0,
            mark_size: 12.0,
            printer_marks: Default::default(),
            hairline_min: 0.25,
            space_report: None,
            initial_view: None,
            ink_strokes: Vec::new(),
            ink_page: 1,
            ink_width: 1.5,
            measure: None,
            stamp_label: 0,
            free_text_size: 12.0,
            link_url: "https://".into(),
            link_page: 1,
            link_to_page: false,
            image_data: None,
            field_name: String::new(),
            page_labels: Vec::new(),
            label_ranges: Vec::new(),
            label_new: glyphbind_core::outline::LabelRange {
                first_page: 1,
                style: glyphbind_core::outline::LabelStyle::RomanLower,
                prefix: String::new(),
                start: 1,
            },
            compare_with: String::new(),
            compare_result: None,
            tesseract: None,
            ocr_lang: settings.ocr_lang.clone().unwrap_or_else(|| "eng".into()),
            settings: settings.clone(),
            ocr_which: OcrPages::NoText,
            speech: None,
            speech_paused: false,
            image_sel: None,
            poly_points: Vec::new(),
            calibrations: Default::default(),
            picture_scales: Vec::new(),
            calib_text: "50 µm".into(),
            scale_bars: Vec::new(),
            scale_bar_hover: None,
            measurements: Vec::new(),
            cleared_measurements: Vec::new(),
            library: None,
            library_loaded: false,
            lib_progress: None,
            lib_query: String::new(),
            ocr_progress: None,
            scale_progress: None,
            edits: 0,
            autosaved_edits: 0,
            last_autosave: std::time::Instant::now(),
            recovery_offer: crate::recovery::pending(),
            recovery_error: None,
            lib_hits: Vec::new(),
            lib_dups: None,
            lib_map: None,
            lib_refreshed: false,
            ms_issues: None,
            review_letter: String::new(),
            ref_doi: String::new(),
            ref_query: String::new(),
            ref_read: false,
            ref_work: None,
            ref_matches: Vec::new(),
            poly_page: 1,
            reply_to: None,
            edit_comment: None,
            type_box: None,
            comment_focus: None,
            jump_to: None,
            scrolling: false,
            comment_where: Default::default(),
            reply_text: String::new(),
            stamp_image: None,
            media_file: None,
            radio_group: String::new(),
            radio_value: String::new(),
            choice_options: String::new(),
            digital_id: None,
            id_name: if settings.author_asked { settings.author.clone().unwrap_or_default() } else { String::new() },
            id_email: String::new(),
            id_org: String::new(),
            id_password: String::new(),
            sig_reason: String::new(),
            certify: None,
            cert_recipients: Vec::new(),
            cert_locked: None,
            cert_error: String::new(),
            spell_lang: String::new(),
            spell_open: false,
            open_section: None,
            stamp_dynamic: false,
            redact_label: String::new(),
            policy_name: String::new(),
            policy_remember: true,
            policies_file: glyphbind_core::policy::policies_path(),
            preflight_profile: "Basic".into(),
            profiles_file: glyphbind_core::preflight::profiles_path(),
            profile_edit: None,
            corner_pts: Vec::new(),
            reflow: None,
            full_check: Vec::new(),
            tag_sel: None,
            comment_filter: Default::default(),
            dup_field: String::new(),
            dup_pages: String::new(),
            fp_field: String::new(),
            look_field: String::new(),
            box_name: "TrimBox".into(),
            box_margins: [0.0; 4],
            box_scope: Scope::All,
            box_range: String::new(),
            show_boxes: false,
            sig_field: None,
            pending_file: None,
            highlight_fields: false,
            snapshot_req: None,
            equation_req: None,
            latex: None,
            show_grid: false,
            new_dest: String::new(),
            grid_cut: (2, 1),
            template_name: String::new(),
            recolour: ([1.0, 1.0, 1.0], [0.0, 0.0, 0.0]),
            store_ids: None,
            show_transparency: false,
            watching: None,
            split_page: None,
            split_follow: None,
            scroll_by: 0.0,
            session_name: String::new(),
            ai_answer: None,
            ai_sources: Vec::new(),
            ai_question: String::new(),
            vim_g: None,
            split_strip: ThumbWorker::with_night(egui_ctx.clone(), true),
            zoom_to: None,
            tex_poll: std::time::Instant::now(),
            raise_window: false,
            redaction_log: Vec::new(),
            preview: None,
            vault_name: String::new(),
            vault_strokes: Vec::new(),
            file_stamp: None,
            synctex: None,
            view_size: egui::Vec2::new(800.0, 600.0),
            article_boxes: Vec::new(),
            article_title: String::new(),
            loupe_mag: 4.0,
            loupe_req: None,
            loupe_img: None,
            loupe_tex: None,
            show_pan_zoom: false,
            view_scroll: (egui::Vec2::ZERO, egui::Vec2::ZERO, egui::Vec2::ZERO),
            pan_to: None,
            zoom_focus: None,
            zoom_click: None,
            zoom_click_seen: None,
            auto_scroll: None,
            cont_offset: 0.0,
            go_to: None,
            page_spot: 0.0,
            cont_offset_x: 0.0,
            hand_pan: egui::Vec2::ZERO,
            grid_mm: 10.0,
            page_actions: None,
            doc_action: 1,
            doc_action_src: None,
            look_loaded: String::new(),
            look: Default::default(),
            fp_loaded: String::new(),
            fp_format: 0,
            fp_decimals: 2,
            fp_currency: String::new(),
            fp_date: "dd/mm/yyyy".into(),
            fp_calc: 0,
            fp_calc_fields: Vec::new(),
            fp_expr: String::new(),
            fp_script: String::new(),
            geo_corners: Default::default(),
            geo_find: String::new(),
            ro_type: "P".into(),
            fp_kvf: Default::default(),
            js_name: String::new(),
            js_source: String::new(),
            js_console: String::new(),
            js_output: Vec::new(),
            trans: glyphbind_core::pages::Transition { style: "Fade".into(), ..Default::default() },
            presenting: None,
            search_opts: Default::default(),
            barcode_text: String::new(),
            barcode_kind: 0,
            arrange_sel: Vec::new(),
            arrange_how: 0,
            suspect_below: 70.0,
            suspects: Vec::new(),
            spell_page_text: true,
            spell_names: false,
            spell_results: Vec::new(),
            sig_location: String::new(),
            sig_visible: true,
            sig_status: Vec::new(),
            confirm_sig_save: false,
            sig_save_confirmed: false,
            ds_dpi: 150.0,
            ds_quality: 75,
            batch_files: Vec::new(),
            batch_steps: Vec::new(),
            batch_result: Vec::new(),
            batch_watermark: "DRAFT".into(),
            batch_password: String::new(),
            pdfa_report: None,
            tsa_url: "https://freetsa.org/tsr".into(),
            use_tsa: false,
            tag_lang: "en-US".into(),
            figures: Vec::new(),
            figure_alts: Vec::new(),
            scripts: Vec::new(),
            script_edits: Vec::new(),
            new_script: String::new(),
            visual: Vec::new(),
            visual_shown: None,
            trusted: crate::actions::load_trusted(),
            issue_name: String::new(),
            web_url: None,
            web_levels: 0,
            web_same_site: true,
            plate: glyphbind_core::pixels::Plate::TotalInk,
            ink_limit: 300.0,
            prod_cache: None,
            clean_whiten: 200,
            clean_despeckle: true,
            clean_all: false,
            use_windows_roots: true,
            windows_roots: None,
            revocation: Vec::new(),
            profiles: None,
            profile_index: 0,
            folder_hits: Vec::new(),
            folder_searched: None,
            click_tool: ClickTool::None,
            drag_from: None,
            new_text: String::new(),
            text_style: TextStyle { size: 12.0, margin: 0.0, ..Default::default() },
            note_text: String::new(),
            author: settings.author.clone().filter(|_| settings.author_asked).unwrap_or_default(),
            name_ask: None,
            markup_color: [1.0, 0.85, 0.0],
            watermark: StampOptions {
                text: "CONFIDENTIAL".into(),
                anchor: Anchor::Center,
                style: TextStyle { size: 60.0, color: [0.8, 0.1, 0.1], opacity: 0.25, angle_deg: 45.0, margin: 36.0 },
                scope: Scope::All,
                range: String::new(),
            },
            header_footer: HeaderFooter {
                slots: Default::default(),
                style: TextStyle { size: 9.0, color: [0.2, 0.2, 0.2], margin: 28.0, ..Default::default() },
                scope: Scope::All,
                range: String::new(),
            },
            bates_prefix: "EXH-".into(),
            bates_start: 1,
            bates_pad: 6,
            bates_anchor: Anchor::BottomRight,
            crop: [0.0; 4],
            crop_scope: Scope::All,
            crop_range: String::new(),
            blank_size: 0,
            split_every: 1,
            split_mode: 0,
            split_mb: 10.0,
            layout_mode: 0,
            nup: (2, 1),
            nup_border: true,
            poster_scale: 200.0,
            poster_overlap: 18.0,
            poster_a4: true,
            extract_range: String::new(),
            export_dpi: 150.0,
            export_scope: Scope::All,
            export_range: String::new(),
            protection: Protection::default(),
            confirm_password: String::new(),
            new_bookmark: String::new(),
            search_query: String::new(),
            search_hits: Vec::new(),
            searched: Default::default(),
            search_at: None,
            search_spot: None,
            search_done: false,
            focus_search: false,
            status_message: if cfg!(mobile) { "Ready: open a PDF or start a new one.".into() } else { "Ready — open a PDF, drop one on the window, or combine files.".into() },
            render: None,
            snapshots: SnapshotWorker::new(egui_ctx.clone()),
            words: WordWorker::new(egui_ctx.clone()),
            word_counts: Default::default(),
            spare: None,
            render_error: None,
            page_view: PageWorker::new(egui_ctx.clone()),
            thumbs: ThumbWorker::new(egui_ctx.clone()),
            strip: ThumbWorker::with_night(egui_ctx.clone(), true),
            strip_px: 0.0,
        }
    }

    pub fn page_count(&self) -> u32 {
        self.overview.as_ref().map_or(0, |o| o.page_count as u32)
    }

    pub fn is_dirty(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.dirty)
    }

    pub fn file_name(&self) -> String {
        self.session
            .as_ref()
            .and_then(|s| s.path.as_ref())
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled.pdf".into())
    }

    /// Pages an Organize action applies to: the selection, else the current page.
    pub fn target_pages(&self) -> Vec<u32> {
        if self.selection.is_empty() {
            vec![self.selected_page]
        } else {
            self.selection.iter().copied().collect()
        }
    }

    /// Resolves a scope choice to page numbers (empty = every page).
    pub fn scope_pages(&self, scope: Scope, range: &str) -> Result<Vec<u32>, GlyphbindError> {
        match scope {
            Scope::All => Ok(Vec::new()),
            Scope::Selected => Ok(self.target_pages()),
            Scope::Range => glyphbind_core::pages::parse_page_ranges(range, self.page_count()),
        }
    }

    pub fn refresh_caches(&mut self) {
        self.spare = None;
        self.words.cancel();
        self.edit_comment = None;
        self.type_box = None;
        if let Some(session) = &self.session {
            let doc = &session.document;
            let ov = session.overview();
            if self.selected_page == 0 || self.selected_page as usize > ov.page_count {
                self.selected_page = ov.page_count.max(1) as u32;
            }
            self.selection.retain(|p| *p as usize <= ov.page_count);
            self.editable_meta = ov.metadata.clone();
            self.preflight_issues = match glyphbind_core::preflight::all_profiles(&self.profiles_file).into_iter().find(|p| p.name == self.preflight_profile) {
                Some(p) => glyphbind_core::preflight::run_profile(doc, &p),
                None => run_preflight(doc),
            };
            self.bookmarks = list_bookmarks(doc);
            self.attachments = list_attachments(doc);
            self.annotations = list_annotations(doc);
            self.fields = list_fields(doc);
            self.page_labels = glyphbind_core::outline::page_labels(doc);
            self.figures = glyphbind_core::accessibility::list_figures(doc);
            self.figure_alts = self.figures.iter().map(|f| f.2.clone()).collect();
            self.scripts = glyphbind_core::outline::list_javascript(doc);
            self.script_edits = self.scripts.iter().map(|s| s.1.clone()).collect();
            self.label_ranges = glyphbind_core::outline::page_label_ranges(doc);
            self.field_edits = self.fields.iter().map(|f| f.value.clone()).collect();
            self.overview = Some(ov);
            self.page_input = self.selected_page.to_string();
            self.edit_gen += 1;
            self.text_selection = None;
            self.render = None;
            self.render_error = None;
            self.page_view.reset();
            self.thumbs.reset();
            self.strip.refresh();
            self.split_strip.refresh();
            if let Ok(mut m) = crate::render_worker::PICTURE_AREAS.lock() {
                m.clear();
            }
            // Re-snapshot (off the UI thread) so the page view shows unsaved edits; the copy runs
            // here, on several threads (0.27 s for a 750 MB binder, 25 ms for a 47 MB book).
            if let Some(s) = self.session.as_mut() {
                self.snapshots.request(glyphbind_core::fast_clone(&mut s.document));
            }
        } else {
            self.render = None;
            self.render_error = None;
            self.snapshots.cancel();
            self.page_view.clear();
            self.thumbs.reset();
            self.overview = None;
            self.selection.clear();
            self.preflight_issues.clear();
            self.full_check.clear();
            self.tag_sel = None;
            self.bookmarks.clear();
            self.attachments.clear();
            self.annotations.clear();
            self.fields.clear();
            self.field_edits.clear();
            self.search_hits.clear();
            self.page_labels.clear();
            self.label_ranges.clear();
            self.redaction_marks.clear();
            self.ink_strokes.clear();
            self.compare_result = None;
            self.text_selection = None;
            self.glyph_cache = None;
        }
    }

    /// Glyph positions of a page of the current document (cached per edit).
    pub fn glyphs(&mut self, page: u32) -> Arc<Vec<glyphbind_core::text::Glyph>> {
        if let Some((p, g, cached)) = &self.glyph_cache {
            if *p == page && *g == self.edit_gen {
                return Arc::clone(cached);
            }
        }
        let glyphs = Arc::new(
            self.session
                .as_ref()
                .and_then(|s| glyphbind_core::text::page_glyphs(&s.document, page).ok())
                .unwrap_or_default(),
        );
        self.glyph_cache = Some((page, self.edit_gen, Arc::clone(&glyphs)));
        glyphs
    }

    /// Certificates that make a signature "trusted": the user's list, plus
    /// the Windows root store when enabled (loaded once, on first use).
    pub fn trust_anchors(&mut self) -> Vec<Vec<u8>> {
        let mut out = self.trusted.clone();
        if self.use_windows_roots {
            out.extend(self.windows_roots.get_or_insert_with(glyphbind_core::sign::windows_root_certificates).iter().cloned());
        }
        out
    }

    /// The label shown for a page ("iv", "S-1"…), or its number.
    pub fn page_label(&self, page: u32) -> String {
        self.page_labels.get(page as usize - 1).cloned().unwrap_or_else(|| page.to_string())
    }

    /// Installs a finished snapshot, if one arrived. Call once per frame.
    pub fn poll_snapshot(&mut self) {
        if let Some((key, pages, doc)) = self.words.poll().filter(|c| c.0 == (self.doc_serial, self.edit_gen)) {
            if let Some(pages) = pages {
                self.word_counts = (self.doc_serial, pages);
            }
            self.spare = Some((key, doc));
        }
        let Some((result, doc)) = self.snapshots.poll() else { return };
        match result {
            Ok(snap) => self.render = Some(Arc::new(snap)),
            Err(e) => self.render_error = Some(e),
        }
        // The words are counted in the copy; it is the spare one after that.
        self.words.start((self.doc_serial, self.edit_gen), doc);
    }

    /// The words of the open document's pages, once they are counted. After an edit the numbers of
    /// before stand until the new ones are there.
    pub fn counted(&self) -> Option<&[glyphbind_core::text::Counts]> {
        (self.word_counts.0 == self.doc_serial && self.session.is_some()).then_some(&self.word_counts.1)
    }

    /// Selects all the text of a page.
    pub fn select_all_text(&mut self, page: u32) {
        let lines = glyphbind_core::text::reading_lines(&self.glyphs(page));
        self.text_selection = TextSelection::of_lines(page, lines);
        self.status_message = match &self.text_selection {
            Some(s) => format!("Selected the text of page {page}: {} words", s.counts().words),
            None => "This page has no text yet: recognize it first (OCR).".into(),
        };
    }

    /// A copy of the open document: the spare from the snapshot worker when it still matches,
    /// else a fresh one.
    pub fn take_copy(&mut self) -> Option<Document> {
        let key = (self.doc_serial, self.edit_gen);
        let spare = self.spare.take();
        let session = self.session.as_mut()?;
        match spare {
            Some((k, d)) if k == key && d.max_id == session.document.max_id && d.objects.len() == session.document.objects.len() => Some(d),
            _ => Some(glyphbind_core::fast_clone(&mut session.document)),
        }
    }

    /// Goes to a page, and to a height on it (PDF points) where one is known.
    pub fn show_spot(&mut self, page: u32, top: Option<f64>) {
        self.select_page(page);
        self.jump_to = top.map(|y| (page, [0.0, y, 0.0, y]));
    }

    /// Goes to a place on a page: in the middle of the view, outlined for a moment.
    pub fn show_place(&mut self, page: u32, rect: [f64; 4]) {
        self.select_page(page);
        self.jump_to = Some((page, rect));
        self.cite_flash = Some((page, rect, std::time::Instant::now()));
    }

    /// Goes to a search hit.
    pub fn show_hit(&mut self, i: usize) {
        let Some(hit) = self.search_hits.get(i).cloned() else { return };
        if hit.page > self.page_count() {
            return;
        }
        self.search_at = Some(i);
        let boxes = glyphbind_core::text::locate_hit(&self.glyphs(hit.page), &self.searched.0, self.searched.1, &hit);
        self.search_spot = None;
        match boxes.into_iter().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) {
            Some(b) => {
                self.search_spot = Some((hit.page, b));
                self.show_place(hit.page, b);
            }
            None => self.select_page(hit.page),
        }
        self.status_message = format!("Match {} of {} for \"{}\"", i + 1, self.search_hits.len(), self.searched.0.trim());
    }

    /// Goes to the next (or previous) search hit, round and round; from the page being read
    /// when none was visited yet.
    pub fn step_hit(&mut self, back: bool) {
        let n = self.search_hits.len();
        if n == 0 {
            return;
        }
        let i = match (self.search_at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => self.search_hits.iter().position(|h| h.at.is_some() && h.page >= self.selected_page).unwrap_or(0),
            (None, true) => self.search_hits.iter().rposition(|h| h.at.is_some() && h.page <= self.selected_page).unwrap_or(n - 1),
        };
        self.show_hit(i);
    }

    /// Enter in a find box: the first time it searches, then it goes from hit to hit.
    pub fn search_or_next(&mut self, ctx: &egui::Context) {
        if self.search_done && !self.search_hits.is_empty() && self.searched == (self.search_query.clone(), self.search_opts) {
            self.step_hit(ctx.input(|i| i.modifiers.shift));
        } else {
            self.start_search(ctx);
        }
    }

    /// Shows a comment on the page: its page, in the middle of the view, outlined for a moment.
    pub fn show_comment(&mut self, page: u32, index: usize) {
        if let Some(rect) = self.annotations.iter().find(|a| (a.page, a.index) == (page, index)).map(|a| a.rect) {
            self.show_place(page, rect);
            self.comment_focus = Some((page, index, false));
        }
    }

    /// Works out where comments belong (marked words, manuscript lines) for the comment list.
    /// A few milliseconds a frame, a page at a time; true while some are still to do.
    pub fn fill_comment_where(&mut self) -> bool {
        let Some(doc) = self.session.as_ref().map(|s| &s.document) else { return false };
        let start = std::time::Instant::now();
        let mut page: Option<(u32, Vec<glyphbind_core::text::Glyph>, Vec<(u32, f64)>)> = None;
        for a in &self.annotations {
            let key = (a.page, a.rect.map(f64::to_bits));
            if self.comment_where.contains_key(&key) {
                continue;
            }
            if page.as_ref().map(|p| p.0) != Some(a.page) {
                if start.elapsed().as_millis() > 20 {
                    return true;
                }
                page = Some((a.page, glyphbind_core::text::page_glyphs(doc, a.page).unwrap_or_default(), glyphbind_core::peerreview::line_numbers(doc, a.page)));
            }
            let (_, glyphs, numbers) = page.as_ref().unwrap();
            let quote = glyphbind_core::review::marked_text(glyphs, &a.quads).split_whitespace().collect::<Vec<_>>().join(" ");
            let lines = match glyphbind_core::peerreview::lines_of(numbers, a.rect).filter(|_| a.rect[2] > a.rect[0]) {
                Some((x, y)) if x == y => format!("L{x}"),
                Some((x, y)) => format!("L{x}–{y}"),
                None => String::new(),
            };
            self.comment_where.insert(key, (quote, lines));
        }
        false
    }

    /// Opens a comment's text for typing in the comment list, with the Comment tool in sight
    /// (`index` None: the newest sticky note on the page, the one just placed).
    pub fn start_comment_edit(&mut self, page: u32, index: Option<usize>) {
        let found = self.annotations.iter().filter(|a| a.page == page && a.subtype != "FreeText" && index.map_or(a.subtype == "Text" && a.reply_to.is_none(), |i| a.index == i)).max_by_key(|a| a.index);
        if let Some(a) = found {
            self.edit_comment = Some((a.page, a.index, a.contents.clone(), true));
            self.tool = Tool::Comment;
        }
    }

    /// Places the text box (or callout) being typed on the page; true when one was open.
    pub fn finish_type_box(&mut self) -> bool {
        let Some((page, at, target, text, _)) = self.type_box.take() else { return false };
        if !text.trim().is_empty() {
            let (size, color, author) = (self.free_text_size, self.markup_color, self.author.clone());
            self.edit(|d| match target {
                Some(from) => glyphbind_core::annotations::add_callout(d, page, from, at, &text, size, color, &author).map(|_| format!("Added a callout on page {page}")),
                None => glyphbind_core::annotations::add_free_text(d, page, at.0, at.1, &text, size, color, &author).map(|_| format!("Added a text box on page {page}")),
            });
        }
        true
    }

    /// Applies an edit with undo support. On error the document is left untouched.
    pub fn edit(&mut self, f: impl FnOnce(&mut Document) -> Result<String, GlyphbindError>) {
        let Some(before) = self.take_copy() else { return };
        let Some(session) = &mut self.session else { return };
        match f(&mut session.document) {
            Ok(mut msg) => {
                if !self.sig_status.is_empty() {
                    msg.push_str(" — saving will invalidate the digital signature(s)");
                }
                session.dirty = true;
                self.edits += 1;
                let limit = undo_limit(doc_bytes(&before));
                self.undo.push((before, msg.clone()));
                while self.undo.len() > limit {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.status_message = msg;
                self.refresh_caches();
            }
            Err(e) => {
                session.document = before;
                self.status_message = format!("⚠ {e}");
            }
        }
    }

    pub fn undo(&mut self) {
        let Some(session) = &mut self.session else { return };
        if let Some((doc, label)) = self.undo.pop() {
            let current = std::mem::replace(&mut session.document, doc);
            self.redo.push((current, label.clone()));
            session.dirty = true;
            self.edits += 1;
            self.status_message = format!("Undid: {label}");
            self.refresh_caches();
        }
    }

    pub fn redo(&mut self) {
        let Some(session) = &mut self.session else { return };
        if let Some((doc, label)) = self.redo.pop() {
            let current = std::mem::replace(&mut session.document, doc);
            self.undo.push((current, label.clone()));
            session.dirty = true;
            self.edits += 1;
            self.status_message = format!("Redid: {label}");
            self.refresh_caches();
        }
    }

    /// Replaces the open document (Open / Combine / New).
    /// Opens a document in a new tab (or in the empty window).
    pub fn open_session(&mut self, session: DocumentSession) {
        if self.session.is_some() {
            self.remember_position();
            let parked = self.park();
            if self.tabs.is_empty() {
                self.tabs.push(None);
                self.active_tab = 0;
            }
            self.tabs[self.active_tab] = parked;
            self.tabs.push(None);
            self.active_tab = self.tabs.len() - 1;
        } else if self.tabs.is_empty() {
            self.tabs.push(None);
            self.active_tab = 0;
        }
        self.load_session(session);
    }

    /// Takes the active document and its state out of the window.
    fn park(&mut self) -> Option<Tab> {
        let session = self.session.take()?;
        if session.dirty {
            // Kept for crash recovery while it sits in the background.
            crate::recovery::write(session.document.clone(), &session);
        }
        Some(Tab {
            session,
            selected_page: self.selected_page,
            page_spot: self.page_spot,
            zoom: self.zoom,
            fit_width: self.fit_width,
            fit_page: self.fit_page,
            undo: std::mem::take(&mut self.undo),
            redo: std::mem::take(&mut self.redo),
            sig_status: std::mem::take(&mut self.sig_status),
            measurements: std::mem::take(&mut self.measurements),
            calibrations: std::mem::take(&mut self.calibrations),
            picture_scales: std::mem::take(&mut self.picture_scales),
            ref_doi: std::mem::take(&mut self.ref_doi),
            ref_query: std::mem::take(&mut self.ref_query),
            ref_read: self.ref_read,
            ref_work: self.ref_work.take(),
            ref_matches: std::mem::take(&mut self.ref_matches),
            edits: self.edits,
            autosaved_edits: self.autosaved_edits,
            redaction_marks: std::mem::take(&mut self.redaction_marks),
            protection: std::mem::take(&mut self.protection),
            pdfa_report: self.pdfa_report.take(),
            revocation: std::mem::take(&mut self.revocation),
            search_query: std::mem::take(&mut self.search_query),
            search_hits: std::mem::take(&mut self.search_hits),
            search_done: self.search_done,
        })
    }

    /// Brings a parked document back into the window.
    fn unpark(&mut self, t: Tab) {
        self.new_document_shown();
        self.session = Some(t.session);
        self.zoom = t.zoom;
        self.fit_width = t.fit_width;
        self.fit_page = t.fit_page;
        self.undo = t.undo;
        self.redo = t.redo;
        self.sig_status = t.sig_status;
        self.measurements = t.measurements;
        self.cleared_measurements.clear();
        self.calibrations = t.calibrations;
        self.picture_scales = t.picture_scales;
        self.scale_bars.clear();
        self.ref_doi = t.ref_doi;
        self.ref_query = t.ref_query;
        self.ref_read = t.ref_read;
        self.ref_work = t.ref_work;
        self.ref_matches = t.ref_matches;
        self.edits = t.edits;
        self.autosaved_edits = t.autosaved_edits;
        self.redaction_marks = t.redaction_marks;
        self.protection = t.protection;
        self.pdfa_report = t.pdfa_report;
        self.revocation = t.revocation;
        self.search_query = t.search_query;
        self.search_hits = t.search_hits;
        self.search_done = t.search_done;
        self.searched = (self.search_query.clone(), self.search_opts);
        self.search_at = None;
        self.image_sel = None;
        self.selection.clear();
        self.page_view.clear();
        self.selected_page = t.selected_page;
        self.refresh_caches();
        self.select_spot(t.selected_page, t.page_spot);
    }

    /// Forgets per-document derived state when another document comes into view.
    fn new_document_shown(&mut self) {
        self.doc_serial += 1;
        self.strip.reset();
        self.split_strip.reset();
        self.cites = None;
        self.cite_spots.clear();
        self.cite_back = None;
        self.cite_flash = None;
        self.comment_focus = None;
        self.jump_to = None;
        self.comment_where.clear();
        // Results that belong to the previous document (its page numbers and findings).
        self.ref_issues = None;
        self.ms_issues = None;
        self.compare_result = None;
        self.visual.clear();
        self.visual_shown = None;
        self.digitize_pts.clear();
        self.plot_series.clear();
        self.plot_axes = None;
        self.plot_req = None;
        self.plot_reading = None;
    }

    /// Says so when `unread` of `n` pages just recognized could hardly be read. The languages are
    /// opened, and the next press reads the same pages again.
    pub(crate) fn hardly_read(&mut self, unread: usize, n: usize) {
        if unread == 0 {
            return;
        }
        let what = if cfg!(target_os = "ios") {
            "Russian, Korean, Arabic and other scripts need Glyphbind on a computer or an Android phone"
        } else {
            "Are they in Russian, Korean, Arabic or another script? Tick it under Scan & OCR and recognize them again"
        };
        self.status_message = format!("⚠ {unread} of {n} page(s) could hardly be read. {what}");
        self.ocr_which = if n > 1 { OcrPages::Scans } else { OcrPages::Current };
        self.open_section = Some("ocr_languages".into());
    }

    /// The pages that need OCR, and whether all were looked at yet (some milliseconds of it per frame:
    /// a long paper takes seconds).
    pub fn pages_needing_ocr(&mut self) -> (Vec<u32>, Vec<u32>, bool) {
        use glyphbind_core::ocr::TextLayer;
        let (key, n) = ((self.doc_serial, self.edit_gen), self.page_count());
        if self.scans.0 != key {
            self.scans = (key, 0, vec![], vec![]);
        }
        let Some(s) = &self.session else { return (vec![], vec![], true) };
        let start = std::time::Instant::now();
        while self.scans.1 < n && start.elapsed().as_millis() < 12 {
            self.scans.1 += 1;
            match glyphbind_core::ocr::text_layer(&s.document, self.scans.1) {
                TextLayer::None => self.scans.2.push(self.scans.1),
                TextLayer::Hidden => self.scans.3.push(self.scans.1),
                TextLayer::Printed => {}
            }
        }
        (self.scans.2.clone(), self.scans.3.clone(), self.scans.1 >= n)
    }

    /// Citations on `page` (computed once per page and edit).
    pub fn page_citations(&mut self, page: u32) -> Vec<glyphbind_core::citations::Spot> {
        let (Some(refs), Some(s)) = (self.cites.clone(), &self.session) else { return vec![] };
        if self.cite_spots_gen != self.edit_gen {
            self.cite_spots.clear();
            self.cite_spots_gen = self.edit_gen;
        }
        let doc = &s.document;
        self.cite_spots.entry(page).or_insert_with(|| glyphbind_core::citations::page_citations(doc, page, &refs)).clone()
    }

    /// The links on a page: their areas and where they lead.
    pub fn page_links(&mut self, page: u32) -> std::sync::Arc<Vec<([f64; 4], glyphbind_core::outline::LinkTo)>> {
        let Some(s) = &self.session else { return Default::default() };
        if self.link_spots_gen != (self.doc_serial, self.edit_gen) {
            self.link_spots.clear();
            self.link_spots_gen = (self.doc_serial, self.edit_gen);
        }
        self.link_spots.entry(page).or_insert_with(|| glyphbind_core::outline::page_links(&s.document, page).into()).clone()
    }

    /// Starts finding the reference list of the shown document, once.
    pub fn ensure_citations(&mut self, ctx: &egui::Context) {
        if self.cites_serial == self.doc_serial {
            return;
        }
        self.cites_serial = self.doc_serial;
        let Some(s) = &self.session else { return };
        if s.document.get_pages().len() > 400 {
            return; // books: too slow to scan every page for a reference list
        }
        let doc = s.document.clone();
        let serial = self.doc_serial;
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(JobResult::Citations(serial, glyphbind_core::citations::reference_list(&doc)));
            ctx2.request_repaint();
        });
        self.jobs.push(Job { rx, label: "Finding the reference list".into(), started: std::time::Instant::now(), cancel: None });
    }

    /// Shows tab `i`.
    pub fn switch_tab(&mut self, i: usize) {
        if i == self.active_tab || i >= self.tabs.len() || self.tabs[i].is_none() {
            return;
        }
        self.remember_position();
        let parked = self.park();
        self.tabs[self.active_tab] = parked;
        let t = self.tabs[i].take().unwrap();
        self.active_tab = i;
        self.unpark(t);
    }

    /// Closes the active tab (unsaved changes already dealt with) and shows a neighbour.
    pub fn close_tab(&mut self) {
        self.close_document();
        if self.active_tab < self.tabs.len() {
            self.tabs.remove(self.active_tab);
        }
        if self.tabs.is_empty() {
            self.active_tab = 0;
            return;
        }
        // The tab that moved into this place, or the last one.
        let i = self.active_tab.min(self.tabs.len() - 1);
        self.active_tab = i;
        if let Some(t) = self.tabs[i].take() {
            self.unpark(t);
        }
    }

    /// A background tab with unsaved changes, if any.
    pub fn dirty_background_tab(&self) -> Option<usize> {
        self.tabs.iter().position(|t| t.as_ref().is_some_and(|t| t.session.dirty))
    }

    /// The tab already showing `path`, if it is open.
    pub fn tab_with(&self, path: &std::path::Path) -> Option<usize> {
        // The same file however the path is written (letter case, `..`, a short name).
        let real = std::fs::canonicalize(path).ok();
        let same = |p: Option<&std::path::Path>| p.is_some_and(|p| p == path || (real.is_some() && std::fs::canonicalize(p).ok() == real));
        if same(self.session.as_ref().and_then(|s| s.path.as_deref())) {
            return Some(self.active_tab);
        }
        self.tabs.iter().position(|t| t.as_ref().is_some_and(|t| same(t.session.path.as_deref())))
    }

    /// Replaces the window's document (used for a new tab).
    /// Copies `pages` of the active document to the end of the document in tab `tab`
    /// (dragging page thumbnails onto another tab).
    pub fn copy_pages_to_tab(&mut self, tab: usize, pages: &[u32]) -> Result<String, String> {
        let src = self.session.as_ref().ok_or("No document")?;
        let part = glyphbind_core::pages::extract_pages(&src.document, pages).map_err(|e| e.to_string())?;
        let t = self.tabs.get_mut(tab).and_then(|t| t.as_mut()).ok_or("That tab is not open")?;
        let end = t.session.document.get_pages().len() as u32;
        let before = t.session.document.clone();
        glyphbind_core::pages::insert_document(&mut t.session.document, part, end).map_err(|e| e.to_string())?;
        t.undo.push((before, "Copy pages from another tab".into()));
        t.session.dirty = true;
        Ok(format!("Copied {} page(s) to the end of {}", pages.len(), t.name()))
    }

    /// Replaces the active tab's document (a reload), keeping the tab.
    pub fn replace_session(&mut self, session: DocumentSession) {
        self.load_session(session);
    }

    fn load_session(&mut self, session: DocumentSession) {
        self.new_document_shown();
        self.remember_position();
        if let Some(old) = &self.session {
            crate::recovery::clear(old.path.as_deref(), old.id);
        }
        self.edits = 0;
        self.autosaved_edits = 0;
        // Check digital signatures against the file as it is on disk.
        self.sig_status = session
            .path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            // Only signed files need the trust anchors (loading Windows' roots takes a moment).
            .filter(|b| b.windows(10).any(|w| w == b"/ByteRange"))
            .map(|b| glyphbind_core::sign::verify_signatures_trusted(&b, &self.trust_anchors()))
            .unwrap_or_default();
        self.image_sel = None;
        self.pdfa_report = None;
        self.revocation.clear();
        self.session = Some(session);
        self.select_page(1);
        self.selection.clear();
        self.undo.clear();
        self.redo.clear();
        self.search_hits.clear();
        self.search_done = false;
        self.protection = Protection::default();
        self.page_view.clear(); // never show the previous file's page
        self.calibrations.clear();
        self.picture_scales.clear();
        self.scale_bars.clear();
        self.measurements.clear();
        self.cleared_measurements.clear();
        self.ref_work = None;
        self.ref_matches.clear();
        self.ref_read = false;
        self.ref_doi.clear();
        self.ref_query.clear();
        self.refresh_caches();
        // Reopen where this file was left last time.
        let path = self.session.as_ref().and_then(|s| s.path.clone());
        if let Some(r) = path.as_deref().and_then(|p| self.settings.find(p)).cloned() {
            self.zoom = r.zoom;
            self.fit_width = r.fit_width;
            self.fit_page = r.fit_page;
            self.select_spot(r.page, r.spot);
        }
        crate::settings::set_last_dir(path.as_deref().and_then(|p| p.parent()));
        self.remember_position();
    }

    /// Reads the paper's DOI (or its title) for the Reference tool, once per document.
    pub fn read_reference(&mut self) {
        if let (false, Some(s)) = (self.ref_read, &self.session) {
            self.ref_read = true;
            self.ref_doi = glyphbind_core::reference::document_doi(&s.document).unwrap_or_default();
            self.ref_query = if self.ref_doi.is_empty() { glyphbind_core::reference::guess_title(&s.document).unwrap_or_default() } else { String::new() };
        }
    }

    /// Records the open file's page and zoom, plus theme / author / OCR language, and saves them.
    /// The open, saved tabs and where each is, the active one last (a reading session).
    pub fn session_snapshot(&self) -> Vec<crate::settings::Recent> {
        let mut v: Vec<crate::settings::Recent> = self.tabs.iter().flatten().filter_map(Tab::position).collect();
        if let Some(path) = self.session.as_ref().and_then(|s| s.path.clone()) {
            v.push(crate::settings::Recent { path, page: self.selected_page, zoom: self.zoom, fit_width: self.fit_width, fit_page: self.fit_page, spot: self.page_spot });
        }
        v
    }

    /// Opens a saved session's files in tabs, each at its page and zoom. Returns the files
    /// that are no longer there.
    pub fn restore_session(&mut self, tabs: &[crate::settings::Recent]) -> Vec<PathBuf> {
        let mut missing = Vec::new();
        for t in tabs {
            if !t.path.is_file() {
                missing.push(t.path.clone());
                continue;
            }
            self.open_path(t.path.clone());
            self.zoom = t.zoom;
            self.fit_width = t.fit_width;
            self.fit_page = t.fit_page;
            let n = self.page_count().max(1);
            self.select_spot(t.page.clamp(1, n), t.spot);
        }
        missing
    }

    pub fn remember_position(&mut self) {
        if let Some(path) = self.session.as_ref().and_then(|s| s.path.clone()) {
            self.settings.remember(crate::settings::Recent { path, page: self.selected_page, zoom: self.zoom, fit_width: self.fit_width, fit_page: self.fit_page, spot: self.page_spot });
        }
        self.settings.dark = Some(self.dark);
        self.settings.single_page = self.view_mode == ViewMode::Rendered;
        self.settings.night = crate::render_worker::NIGHT.load(std::sync::atomic::Ordering::Relaxed);
        if self.settings.author_asked {
            self.settings.author = Some(self.author.clone());
        }
        self.settings.ocr_lang = Some(self.ocr_lang.clone());
        self.settings.last_dir = crate::settings::last_dir();
        self.settings.save();
    }

    /// Does `then`, which writes a comment: the first time only after asking whose name it carries.
    pub fn named(&mut self, then: impl FnOnce(&mut Self) + 'static) {
        if self.settings.author_asked {
            then(self);
        } else if self.name_ask.is_none() {
            self.name_ask = Some((self.settings.author.clone().unwrap_or_default(), Box::new(then)));
        }
    }

    /// The name for the user's comments, from now on (empty: none).
    pub fn set_author(&mut self, name: &str) {
        self.author = name.trim().to_string();
        self.settings.author_asked = true;
        self.settings.author = Some(self.author.clone());
        if self.id_name.is_empty() {
            self.id_name = self.author.clone();
        }
    }

    pub fn open_path(&mut self, path: PathBuf) {
        // XPS documents open as a new, unsaved PDF converted from them.
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xps") || e.eq_ignore_ascii_case("oxps")) {
            match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|d| glyphbind_core::xps::xps_to_pdf(&d).map_err(|e| e.to_string())) {
                Ok(doc) => {
                    let mut session = DocumentSession::from_document(doc);
                    session.dirty = true;
                    self.open_session(session);
                    self.status_message = format!("Converted {} to PDF; save it to keep it.", crate::actions::display_name(&path));
                }
                Err(e) => self.status_message = format!("⚠ Could not convert {}: {e}", crate::actions::display_name(&path)),
            }
            return;
        }
        if let Some(i) = self.tab_with(&path) {
            self.switch_tab(i);
            self.status_message = format!("{} is already open.", self.file_name());
            return;
        }
        match DocumentSession::open(&path) {
            Ok(session) => {
                // Just the name: a full path pushes the message off the status bar.
                let name = crate::actions::display_name(&path);
                self.status_message = match session.repaired {
                    true => format!("⚠ {name} {}.", glyphbind_core::edittools::repair_note(&session.document)),
                    false => format!("Opened {name}"),
                };
                self.open_session(session);
            }
            Err(GlyphbindError::PasswordRequired) => {
                self.password_prompt = Some(PasswordPrompt { path, password: String::new(), error: None });
            }
            Err(GlyphbindError::CertificateRequired) => match self.digital_id.clone() {
                Some(id) => self.open_with_id(path, &id),
                None => {
                    self.cert_error.clear();
                    self.cert_locked = Some(path);
                }
            },
            Err(e) => {
                // Not a PDF at all (e.g. a .txt chosen with "All files"): say so plainly.
                // (The core already says "… is not a PDF file" and "… is damaged" by name.)
                self.status_message = match e {
                    GlyphbindError::InvalidArgument(m) => format!("⚠ {m}"),
                    e => format!("⚠ Could not open {}: {e}", crate::actions::display_name(&path)),
                };
            }
        }
    }

    /// Opens a certificate-encrypted file with a digital ID.
    pub fn open_with_id(&mut self, path: PathBuf, id: &glyphbind_core::sign::DigitalId) {
        match DocumentSession::open_with_id(&path, id) {
            Ok(session) => {
                self.cert_locked = None;
                self.cert_error.clear();
                self.status_message = format!("Opened {} with {}'s digital ID (saving writes it unencrypted unless you protect it again)", crate::actions::display_name(&path), id.name());
                self.open_session(session);
            }
            Err(e) => {
                self.cert_error = e.to_string();
                self.cert_locked = Some(path);
            }
        }
    }

    pub fn close_document(&mut self) {
        self.remember_position();
        if let Some(old) = &self.session {
            crate::recovery::clear(old.path.as_deref(), old.id);
        }
        self.session = None;
        self.undo.clear();
        self.redo.clear();
        self.status_message = "Document closed.".into();
        self.refresh_caches();
    }

    /// Goes to the top of a page.
    pub fn select_page(&mut self, page_num: u32) {
        self.select_spot(page_num, 0.0);
    }

    /// Goes to a spot of a page (fraction of its height from the top).
    pub fn select_spot(&mut self, page_num: u32, spot: f32) {
        self.page_in_view(page_num);
        let spot = if spot.is_finite() { spot.clamp(-1.0, 1.0) } else { 0.0 };
        self.page_spot = spot;
        self.go_to = Some(spot);
    }

    /// Scrolling brought this page into view: it becomes the current one, and nothing moves.
    pub fn page_in_view(&mut self, page_num: u32) {
        self.selected_page = page_num.clamp(1, self.page_count().max(1));
        self.page_input = self.selected_page.to_string();
    }

    /// The next (`by` = 1) or previous (-1) page; in the two-page view, pair of pages.
    pub fn turn_page(&mut self, by: i64) {
        let pair = if self.view_mode == ViewMode::TwoPage { 2 } else { 1 };
        let first = (self.selected_page.max(1) as i64 - 1) / pair * pair + 1;
        let to = first + by * pair;
        if to >= 1 && to <= self.page_count() as i64 {
            self.select_page(to as u32);
        }
    }

    /// Runs `work` on a background thread; its message lands in the status bar.
    pub fn spawn_job(&mut self, ctx: &egui::Context, label: &str, work: impl FnOnce() -> JobResult + Send + 'static) {
        self.start_job(ctx, label, None, work);
    }

    /// `spawn_job` for work that can stop early: `work` gets the flag the Cancel button sets.
    pub fn spawn_cancellable(&mut self, ctx: &egui::Context, label: &str, work: impl FnOnce(&std::sync::atomic::AtomicBool) -> JobResult + Send + 'static) {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f = flag.clone();
        self.start_job(ctx, label, Some(flag), move || work(&f));
    }

    fn start_job(&mut self, ctx: &egui::Context, label: &str, cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>, work: impl FnOnce() -> JobResult + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // If the work crashes, `tx` is dropped unused: poll_jobs reports it.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                Ok(r) => drop(tx.send(r)),
                Err(_) => drop(tx),
            }
            ctx.request_repaint();
        });
        self.status_message = format!("{label}…");
        self.jobs.push(Job { rx, label: label.to_string(), started: std::time::Instant::now(), cancel });
    }

    /// Undoes (`steps` > 0) or redoes (`steps` < 0) several edits at once (Edit → History).
    pub fn travel(&mut self, steps: isize) {
        for _ in 0..steps.unsigned_abs() {
            if steps > 0 { self.undo() } else { self.redo() }
        }
    }

    pub fn poll_jobs(&mut self) {
        let mut finished = Vec::new();
        let mut crashed = None;
        self.jobs.retain(|job| match job.rx.try_recv() {
            Ok(r) => {
                finished.push(r);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => {
                crashed = Some(job.label.clone());
                false
            }
        });
        if let Some(label) = crashed {
            self.ocr_progress = None;
            self.scale_progress = None;
            self.status_message = format!("⚠ {label}: stopped by an error inside Glyphbind. The document itself is unchanged.");
        }
        for r in finished {
            match r {
                JobResult::Status(s) => self.status_message = s,
                JobResult::Tables(found) => crate::ui::tables::arrived(self, *found),
                JobResult::Compare(name, diffs) => {
                    let changes: usize = diffs.iter().map(|d| d.changes.len()).sum();
                    self.status_message = if diffs.is_empty() {
                        format!("No text differences with {name}")
                    } else {
                        format!("{changes} change(s) on {} page(s) compared with {name}", diffs.len())
                    };
                    self.compare_result = Some(diffs);
                }
                JobResult::Ocr(Err(e)) => {
                    self.ocr_progress = None;
                    self.status_message = format!("⚠ OCR: {e}");
                }
                JobResult::Batch(items) => {
                    let ok = items.iter().filter(|i| i.output.is_some()).count();
                    self.status_message = format!("Batch finished: {ok} of {} file(s) processed", items.len());
                    self.batch_result = items;
                }
                JobResult::Scanned(Err(e), _) => self.status_message = format!("⚠ Scan: {e}"),
                JobResult::RefCheck(r, entries, dois) => match r {
                    Ok(v) => {
                        // Say what was checked, so "no problems" is not mistaken for "nothing looked at".
                        let what = match dois {
                            Some(d) => format!("{entries} references, {d} DOI(s) looked up on Crossref"),
                            None => format!("{entries} references"),
                        };
                        self.status_message = if v.is_empty() { format!("References: no problems found ({what})") } else { format!("References: {} problem(s) ({what})", v.len()) };
                        self.ref_issues = Some(v);
                    }
                    Err(e) => self.status_message = format!("⚠ {e}"),
                },
                JobResult::Deskew(angles) => {
                    let fix: Vec<(u32, f64)> = angles.into_iter().filter(|(_, a)| a.abs() >= 0.15).collect();
                    if fix.is_empty() {
                        self.status_message = "No page is noticeably skewed.".into();
                    } else {
                        let n = fix.len();
                        self.edit(|d| {
                            for (p, a) in &fix {
                                glyphbind_core::pixels::rotate_page_content(d, *p, -a)?;
                            }
                            Ok(format!("Straightened {n} page(s)"))
                        });
                    }
                }
                JobResult::Created(Ok(path)) => {
                    self.open_path(path.clone());
                    self.status_message = format!("Created {}", crate::actions::display_name(&path));
                }
                JobResult::Created(Err(e)) => self.status_message = format!("⚠ Could not create the PDF: {e}"),
                JobResult::Validation(Ok((path, r))) => {
                    self.open_path(path.clone());
                    let what = format!("{} certificate(s), {} OCSP answer(s), {} revocation list(s)", r.certificates, r.ocsp, r.crls);
                    self.status_message = if r.problems.is_empty() {
                        format!("Saved {} with validation data: {what}", path.display())
                    } else {
                        format!("⚠ Saved {} with {what}; not covered: {}", path.display(), r.problems.join("; "))
                    };
                }
                JobResult::Validation(Err(e)) => self.status_message = format!("⚠ Could not add validation data: {e}"),
                JobResult::ScaleBars(page, Ok(bars)) => {
                    let stopped = self.scale_progress.take().is_some_and(|p| p.done.load(std::sync::atomic::Ordering::Relaxed) < p.total.load(std::sync::atomic::Ordering::Relaxed));
                    self.status_message = match bars.len() {
                        0 if stopped => format!("Scale-bar search stopped on page {page}: nothing found so far."),
                        0 => format!("No scale bar found on page {page}: calibrate by hand (type the length, then drag along the bar)."),
                        n => format!("Found {n} scale bar(s) on page {page}: check the value, then press Use."),
                    };
                    // A search stopped before it found anything leaves the earlier list as it was.
                    if !(stopped && bars.is_empty()) {
                        self.scale_bars.retain(|(p, _, _)| *p != page);
                    }
                    self.scale_bars.extend(bars.into_iter().map(|b| {
                        let text = format!("{} {}", b.value, b.unit);
                        (page, b, text)
                    }));
                }
                JobResult::ScaleBars(_, Err(e)) => {
                    self.scale_progress = None;
                    self.status_message = format!("⚠ Scale-bar search failed: {e}");
                }
                JobResult::GrainBatch(Ok((r, skipped))) => {
                    let n: usize = r.iter().map(|r| r.grains.len()).sum();
                    self.status_message = format!("Measured {n} grain(s) in {} image(s).", r.len());
                    if !skipped.is_empty() {
                        self.status_message += &format!(" ⚠ Not read: {}", skipped.join("; "));
                    }
                    self.grain_batch.results = Some(r);
                }
                JobResult::GrainPreview(Ok(p)) => {
                    self.grain_batch.preview = Some(p);
                    self.grain_batch.preview_tex = None;
                }
                JobResult::GrainBatch(Err(e)) | JobResult::GrainPreview(Err(e)) => self.status_message = format!("⚠ Grain sizes: {e}"),
                JobResult::Loupe(Ok(img)) => {
                    self.loupe_img = Some(img);
                    self.loupe_tex = None;
                }
                JobResult::Loupe(Err(e)) => self.status_message = format!("⚠ Loupe: {e}"),
                JobResult::Latex(r) => match r {
                    Ok(t) => {
                        self.status_message = "The equation as LaTeX: see the LaTeX window".into();
                        self.latex = Some(t);
                    }
                    Err(e) => self.status_message = format!("⚠ {e}"),
                },
                JobResult::AiText(r) => match r {
                    Ok(t) => self.ai_answer = Some(t),
                    Err(e) => self.status_message = format!("⚠ {e}"),
                },
                JobResult::AltDrafts(r) => match r {
                    Ok(d) if d.is_empty() => self.status_message = "No figure on this page is missing alt text".into(),
                    Ok(d) => {
                        let n = d.len();
                        self.edit(|doc| {
                            for (id, t) in &d {
                                glyphbind_core::acccheck::set_tag_alt(doc, *id, t)?;
                            }
                            Ok(format!("Drafted alt text for {n} figure(s); check it in Inspect → Tags"))
                        });
                    }
                    Err(e) => self.status_message = format!("⚠ {e}"),
                },
                JobResult::Revocation(r) => {
                    let revoked = r.iter().filter(|x| matches!(x.0, glyphbind_core::sign::Revocation::Revoked(_))).count();
                    self.status_message = if revoked > 0 { format!("⚠ {revoked} signer certificate(s) are revoked") } else { "Revocation check finished.".into() };
                    self.revocation = r;
                }
                JobResult::Reference(r, search) => match r {
                    Ok(mut works) if search => {
                        self.status_message = format!("{} possible match(es) on Crossref — pick the right one", works.len());
                        works.retain(|w| !w.title.is_empty());
                        self.ref_matches = works;
                    }
                    Ok(mut works) => {
                        self.ref_work = works.pop();
                        self.status_message = "Reference found on Crossref.".into();
                    }
                    Err(e) => self.status_message = format!("⚠ {e}"),
                },
                JobResult::Spelling(Ok((found, other))) => {
                    self.status_message = if found.is_empty() { "No spelling mistakes found".into() } else { format!("{} possible spelling mistake(s)", found.len()) };
                    if other > 0 {
                        self.status_message += &format!(". {other} words in passages that are no {} text, or badly read, were not checked", self.spell_lang);
                    }
                    self.spell_results = found;
                }
                JobResult::Spelling(Err(e)) => self.status_message = format!("⚠ {e}"),
                JobResult::Suspects(Ok(found)) => {
                    self.status_message = if found.is_empty() { "No doubtful words".into() } else { format!("{} doubtful word(s) to check", found.len()) };
                    self.suspects = found.into_iter().map(|s| { let t = s.text.clone(); (s, t) }).collect();
                }
                JobResult::Suspects(Err(e)) => self.status_message = format!("⚠ {e}"),
                JobResult::Update(r, manual) => crate::update::checked(self, r, manual),
                JobResult::UpdateReady(r) => crate::update::ready(self, r),
                JobResult::Manuscript(v) => {
                    self.status_message = format!("Manuscript check: {} finding(s)", v.len().saturating_sub(1));
                    self.ms_issues = Some(v);
                }
                JobResult::Library(lib, msg) => {
                    self.lib_progress = None;
                    self.library_loaded = true;
                    if lib.is_some() {
                        self.library = lib;
                        self.lib_dups = None;
                    }
                    self.status_message = msg;
                }
                JobResult::PlotAxes(serial, plot, axes) => {
                    // (Not for a plot read or cleared since.)
                    if serial == self.doc_serial && self.plot_reading == Some(plot) {
                        self.plot_reading = None;
                        self.status_message = if axes.is_some() {
                            "Axes read from the look of the numbers: check them against the plot in the Digitize panel.".into()
                        } else {
                            "The axis numbers could not be read: click the four ticks (x1, x2, y1, y2) to calibrate.".into()
                        };
                        self.plot_axes = axes;
                    }
                }
                JobResult::Citations(serial, refs) => {
                    if serial == self.doc_serial && !refs.entries.is_empty() {
                        self.cites = Some(Arc::new(refs));
                        self.cite_spots.clear();
                    }
                }
                JobResult::Folder(hits, searched) => {
                    self.status_message = format!("{} match(es) in {searched} PDF file(s)", hits.len());
                    self.folder_hits = hits;
                    self.folder_searched = Some(searched);
                }
                JobResult::Visual(name, pages) => {
                    let changed = pages.iter().filter(|p| p.2 > 0.0).count();
                    self.status_message = format!("Visual comparison with {name}: {changed} of {} page(s) differ", pages.len());
                    self.compare_with = name;
                    self.visual = pages;
                    self.visual_shown = None;
                }
                JobResult::Scanned(Ok((scan, unread)), insert) if insert && self.session.is_some() => {
                    let n = scan.get_pages().len();
                    let at = self.selected_page;
                    self.edit(|d| glyphbind_core::pages::insert_document(d, scan, at).map(|_| format!("Inserted the scan after page {at}")));
                    self.hardly_read(unread, n);
                }
                JobResult::Scanned(Ok((scan, unread)), _) => {
                    let n = scan.get_pages().len();
                    self.open_session(DocumentSession::from_document(scan));
                    self.status_message = "Scanned into a new document.".into();
                    self.hardly_read(unread, n);
                }
                JobResult::Ocr(Ok(pages)) => {
                    let unread = self.ocr_progress.take().map_or(0, |p| p.unread.load(std::sync::atomic::Ordering::Relaxed));
                    let n = pages.len();
                    self.edit(|d| {
                        for (p, pdf) in &pages {
                            glyphbind_core::ocr::apply_ocr_layer(d, *p, pdf)?;
                        }
                        Ok(format!("Recognized text on {n} page(s); they are now searchable"))
                    });
                    self.hardly_read(unread, n);
                }
                JobResult::Search(hits) => {
                    self.status_message = format!("{} match(es) for \"{}\"", hits.len(), self.searched.0.trim());
                    self.search_hits = hits;
                    self.search_done = true;
                    self.search_at = None;
                    if self.search_hits.iter().any(|h| h.at.is_some()) {
                        self.step_hit(false);
                    }
                }
            }
        }
    }

    pub fn start_search(&mut self, ctx: &egui::Context) {
        let Some(session) = &self.session else { return };
        let query = self.search_query.clone();
        if query.trim().is_empty() {
            return;
        }
        let doc = session.document.clone();
        self.left_tab = LeftTab::Search;
        self.show_left = true;
        self.search_done = false;
        let opts = self.search_opts;
        self.searched = (query.clone(), opts);
        self.spawn_job(ctx, "Searching", move || JobResult::Search(glyphbind_core::inspect::search_with(&doc, &query, opts, 500)));
    }
}

/// Saves the settings and the current file's position when the app closes.
impl Drop for GlyphbindApp {
    fn drop(&mut self) {
        self.remember_position();
        if std::thread::panicking() {
            return; // a crash: the recovery copies are what is left of the changes
        }
        // A clean exit: changes were saved or deliberately discarded.
        if let Some(s) = &self.session {
            crate::recovery::clear(s.path.as_deref(), s.id);
        }
        for t in self.tabs.iter().flatten() {
            crate::recovery::clear(t.session.path.as_deref(), t.session.id);
        }
    }
}

#[cfg(test)]
mod undo_tests {
    use super::*;

    #[test]
    fn undo_steps_shrink_for_big_documents() {
        assert_eq!(undo_limit(2 << 20), UNDO_LIMIT, "a 2 MB paper keeps all 30 steps");
        assert_eq!(undo_limit(150 << 20), 10);
        assert_eq!(undo_limit(1 << 30), 3, "a 1 GB scan still keeps 3");
        let doc = glyphbind_core::pages::blank_document(100.0, 100.0);
        assert!(doc_bytes(&doc) > 0 && doc_bytes(&doc) < 10_000);
    }
}
