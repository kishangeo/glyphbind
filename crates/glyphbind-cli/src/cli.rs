//! Glyphbind command line: the app's PDF operations for scripts and batch work (the library half;
//! src/main.rs is the `glyphbind` program).
//! Every command writes a new output file; inputs are never modified.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand, ValueEnum};
use glyphbind_core::accessibility::audit_accessibility;
use glyphbind_core::pages::{apply_bates_numbering, extract_page_range, merge_documents, rotate_page};
use glyphbind_core::preflight::run_preflight;
use glyphbind_core::security::sanitize_document;
use glyphbind_core::DocumentSession;

type Res = Result<(), Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(name = "glyphbind", version, about = "Glyphbind PDF tools for scripts and batch work", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum CiteFormat {
    Text,
    Bibtex,
    Ris,
}

#[derive(Subcommand)]
enum LibraryCmd {
    /// Build or update the full-text index of a folder (all subfolders)
    Index { folder: PathBuf },
    /// Search the index: every word must appear; "quotes" match a phrase
    Search {
        query: String,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// List duplicate files and papers contained in binders
    Duplicates,
}

#[derive(Subcommand)]
enum LangCmd {
    /// Download languages, e.g. `add deu fra rus` (1–5 MB each)
    Add {
        #[arg(required = true)]
        codes: Vec<String>,
    },
    /// Remove downloaded languages
    Remove {
        #[arg(required = true)]
        codes: Vec<String>,
    },
}

#[derive(Subcommand)]
enum Commands {
    // ---------- Inspect and read ----------
    /// Metadata, page sizes and other facts (JSON)
    Inspect { input: PathBuf },
    /// Preflight and accessibility checks (JSON)
    /// Preflight with a profile (default Basic; see --list) and accessibility checks
    Preflight {
        #[arg(required_unless_present = "list")]
        input: Option<PathBuf>,
        /// Profile name: Basic, "Print (press-ready)", "Archive (PDF/A-like)", "Web and e-mail",
        /// Accessibility, or one of your own made in the app
        #[arg(long)]
        profile: Option<String>,
        /// List the profiles
        #[arg(long)]
        list: bool,
    },
    /// The text in reading order (to a file, or printed)
    Text {
        input: PathBuf,
        output: Option<PathBuf>,
        /// Paragraphs (lines joined, hyphenation removed) instead of lines
        #[arg(long)]
        reflow: bool,
    },
    /// Find scale bars (e.g. "50 µm" on SEM images) and the calibration they give (JSON)
    ScaleBars {
        input: PathBuf,
        /// Only this page (default: every page)
        #[arg(long)]
        page: Option<u32>,
        /// Do not read labels inside images (page text only)
        #[arg(long)]
        no_ocr: bool,
    },
    /// Equation to LaTeX with a local AI model that reads pictures (Ollama): a picture of the
    /// equation (PNG, JPEG), or an area of a PDF page (--page and --area). Prints the LaTeX
    EquationLatex {
        /// A picture (.png, .jpg) or a PDF
        input: PathBuf,
        /// The model's name in Ollama (e.g. llava, qwen2.5vl)
        #[arg(long)]
        model: String,
        /// The model server, on this computer
        #[arg(long, default_value = "http://localhost:11434")]
        endpoint: String,
        /// For a PDF: the page
        #[arg(long, default_value_t = 1)]
        page: u32,
        /// For a PDF: the area as fractions of the page from the top left, x0,y0,x1,y1
        #[arg(long)]
        area: Option<String>,
    },
    /// Benchmark: open, render (150 dpi) and text times per page on your PDFs (median of
    /// --repeat runs), peak memory, and the accuracy of grain sizes and plot reading on synthetic
    /// inputs with known values. Prints CSV
    Bench {
        /// PDFs to time (none: only the accuracy checks)
        pdfs: Vec<PathBuf>,
        #[arg(long, default_value_t = 3)]
        repeat: usize,
        /// Pages timed per file at most
        #[arg(long, default_value_t = 20)]
        pages: u32,
        /// Leave out the accuracy checks
        #[arg(long)]
        no_accuracy: bool,
    },
    /// Compare papers with a local AI model (Ollama): one row per PDF, one column per question;
    /// each value with the page it is from ("?" when it is not found there). Prints CSV
    ComparePapers {
        #[arg(required = true)]
        pdfs: Vec<PathBuf>,
        /// Columns, separated by ;
        #[arg(long, default_value = glyphbind_core::compare::DEFAULT_COLUMNS)]
        columns: String,
        /// The model's name in Ollama (e.g. llama3.1, qwen2.5)
        #[arg(long)]
        model: String,
        /// The model server, on this computer
        #[arg(long, default_value = "http://localhost:11434")]
        endpoint: String,
        /// Also write the table as Markdown, values linked to their pages
        #[arg(long)]
        markdown: Option<PathBuf>,
    },
    /// Response to reviewers: the points of a decision letter (text file) or of the comments in a
    /// manuscript PDF, point by point with Response and Changes to fill in (text, or --docx)
    ResponseLetter {
        /// The decision letter (.txt) or the commented manuscript (.pdf)
        input: PathBuf,
        /// Also write a Word document
        #[arg(long)]
        docx: Option<PathBuf>,
        /// Manuscript title for the heading (default: the file name)
        #[arg(long)]
        title: Option<String>,
    },
    /// Grain sizes of micrographs (a folder or image files): scale from the microscope's
    /// metadata or the scale bar; prints one summary line per image (CSV)
    Grains {
        /// A folder of images (.tif, .png, .jpg, .bmp) or image files
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// Grey level 0-255 separating grains (default: chosen for each image)
        #[arg(long)]
        threshold: Option<u8>,
        /// Grains are lighter than the threshold (default: darker)
        #[arg(long)]
        lighter: bool,
        /// Smallest grain, in pixels
        #[arg(long, default_value_t = 20)]
        min_px: usize,
        /// Count grains that touch as one (default: parted at their necks)
        #[arg(long)]
        keep_touching: bool,
        /// Micrometres per pixel for images without a scale
        #[arg(long)]
        um_per_px: Option<f64>,
        /// Leave out this many rows at the bottom (default: the data bar is found)
        #[arg(long)]
        bottom: Option<usize>,
        /// Do not read scale bars in the images
        #[arg(long)]
        no_ocr: bool,
        /// Also write every grain to this CSV file
        #[arg(long)]
        grains_csv: Option<PathBuf>,
    },
    /// Pages where the words occur
    Search {
        input: PathBuf,
        query: String,
        #[arg(long)]
        whole_words: bool,
        #[arg(long)]
        match_case: bool,
        /// Also search bookmark titles, comments, and attached PDFs / text files
        #[arg(long)]
        bookmarks: bool,
        #[arg(long)]
        comments: bool,
        #[arg(long)]
        attachments: bool,
    },
    /// Differences between two versions, word by word: [-taken out-] {+put in+}, as in git's word
    /// diff, long passages shortened (the report has all); exit code 1 when they differ
    /// (`diff` works too, e.g. `git difftool -x "glyphbind diff"`)
    #[command(alias = "diff")]
    Compare {
        old: PathBuf,
        new: PathBuf,
        /// Also save an HTML report of the changes
        #[arg(long)]
        report: Option<PathBuf>,
    },
    /// Check digital signatures (JSON)
    Verify {
        input: PathBuf,
        /// Also check revocation: the file's validation data, else online
        #[arg(long)]
        revocation: bool,
    },
    /// Copy a signed PDF with long-term validation data added (PAdES-LTV)
    Ltv {
        input: PathBuf,
        output: PathBuf,
        /// Extra trusted certificates (DER or PEM) to complete chains
        #[arg(long)]
        trust: Vec<PathBuf>,
    },

    // ---------- Pages ----------
    /// Merge two or more PDFs into one
    Merge {
        output: PathBuf,
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
    /// Extract an inclusive 1-based page range
    Split {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        start: u32,
        #[arg(long)]
        end: u32,
    },
    /// Rotate a 1-based page by degrees (90, 180, 270)
    Rotate {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        page: u32,
        #[arg(long)]
        degrees: i64,
    },
    /// Sequential Bates numbers on every page
    Bates {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value = "EXH-")]
        prefix: String,
        #[arg(long, default_value_t = 1)]
        start: u64,
        #[arg(long, default_value_t = 6)]
        pad: usize,
    },

    // ---------- Edit and protect ----------
    /// Remove every occurrence of a word or phrase, a built-in pattern or a regular
    /// expression (text is deleted, not just covered). Patterns: email, phone, card, ssn,
    /// date, url, doi. --dry-run lists what would be removed and writes nothing.
    Redact {
        input: PathBuf,
        output: Option<PathBuf>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        pattern: Vec<String>,
        #[arg(long)]
        regex: Option<String>,
        #[arg(long)]
        dry_run: bool,
        /// Text printed on each redacted area, e.g. a FOIA exemption code "(b)(6)"
        #[arg(long)]
        label: Option<String>,
    },
    /// Make web addresses, DOIs and e-mail addresses in the text clickable
    Links { input: PathBuf, output: PathBuf },
    /// Add printer marks (crop, bleed, registration marks, colour bars, page info) around the trim box
    Marks {
        input: PathBuf,
        output: PathBuf,
        /// Bleed in mm
        #[arg(long, default_value_t = 3.0)]
        bleed: f64,
    },
    /// Raise line widths below --min (pt) to --min, so thin lines print
    Hairlines {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 0.25)]
        min: f64,
    },
    /// What the file's bytes are spent on (images, fonts, content…), as JSON
    Space { input: PathBuf },
    /// Show (no output) or set how the file opens: --layout SinglePage|OneColumn|TwoColumnLeft|
    /// TwoColumnRight|TwoPageLeft|TwoPageRight, --mode UseNone|UseOutlines|UseThumbs|
    /// UseAttachments|FullScreen, --zoom Fit|FitH|125, --page N, --title (show the document title)
    InitialView {
        input: PathBuf,
        output: Option<PathBuf>,
        #[arg(long)]
        layout: Option<String>,
        #[arg(long)]
        mode: Option<String>,
        #[arg(long)]
        zoom: Option<String>,
        #[arg(long)]
        page: Option<u32>,
        #[arg(long)]
        title: Option<bool>,
    },
    /// Remove scripts, automatic actions and hidden metadata
    Sanitize { input: PathBuf, output: PathBuf },
    /// Password-protect (AES-256)
    Protect {
        input: PathBuf,
        output: PathBuf,
        /// Open password (or use --policy)
        #[arg(long, required_unless_present = "policy")]
        password: Option<String>,
        /// A saved security policy (see `policies`)
        #[arg(long, conflicts_with = "password")]
        policy: Option<String>,
        /// Permissions password (default: same as --password)
        #[arg(long)]
        owner: Option<String>,
    },
    /// List the saved security policies
    Policies,
    /// Save a security policy: passwords (--password / --owner; saved encrypted for this
    /// Windows user, or asked for with --ask) or certificates (--cert, repeatable).
    /// --allow: print, copy, annotate, fill, modify, assemble (default print,copy,annotate,fill)
    PolicyAdd {
        name: String,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        cert: Vec<PathBuf>,
        #[arg(long, value_delimiter = ',', default_value = "print,copy,annotate,fill")]
        allow: Vec<String>,
        /// Do not save the passwords; they must be typed when the policy is applied in the app
        #[arg(long)]
        ask: bool,
    },
    /// Delete a saved security policy
    PolicyRemove { name: String },
    /// Remove the password from a file you can open
    Unlock {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        password: String,
    },
    /// Sign with a digital ID (.pfx / .p12)
    Sign {
        input: PathBuf,
        output: PathBuf,
        /// A digital ID file (.pfx/.p12), or use --store
        #[arg(long)]
        id: Option<PathBuf>,
        #[arg(long, default_value = "")]
        password: String,
        /// Sign with this ID from the Windows certificate store / smart card (its name, see
        /// `store-ids`); Windows asks for a PIN if the card needs one
        #[arg(long)]
        store: Option<String>,
        #[arg(long, default_value = "")]
        reason: String,
        /// Add a trusted timestamp from this server (e.g. https://freetsa.org/tsr)
        #[arg(long)]
        timestamp: Option<String>,
        /// Certify instead of approve (first signature only): 1 = no changes allowed,
        /// 2 = form filling and signing, 3 = also comments
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=3))]
        certify: Option<u8>,
    },
    /// Encrypt for certificates: only the holders of these certificates (.cer/.crt/.pem/.der)
    /// can open the file, each with their own digital ID; no password is shared.
    /// --allow: print, copy, annotate, fill, modify, assemble (default print,copy,annotate,fill)
    EncryptCert {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, required = true)]
        cert: Vec<PathBuf>,
        #[arg(long, value_delimiter = ',', default_value = "print,copy,annotate,fill")]
        allow: Vec<String>,
    },
    /// Open a certificate-encrypted file with your digital ID (.pfx/.p12) and save it unencrypted
    DecryptCert {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        id: PathBuf,
        #[arg(long)]
        password: String,
    },

    // ---------- Optimize and standards ----------
    /// Smaller file: lossless clean-up, optional image downsampling, optional Fast Web View
    Optimize {
        input: PathBuf,
        output: PathBuf,
        /// Downsample images above this resolution (dpi)
        #[arg(long)]
        downsample: Option<f64>,
        #[arg(long, default_value_t = 80)]
        quality: u8,
        /// Linearize for fast opening over the web
        #[arg(long)]
        fast_web_view: bool,
    },
    /// Recognise text in pages without a text layer (built in; Tesseract only for languages such as rus or hin)
    Ocr {
        input: PathBuf,
        output: PathBuf,
        /// Languages joined with +, main language first (e.g. deu+eng)
        #[arg(long, default_value = "eng")]
        lang: String,
        /// Read scans that have a hidden text again too, and replace that text
        #[arg(long)]
        again: bool,
    },
    /// OCR languages: list them (no subcommand), add or remove
    Languages {
        #[command(subcommand)]
        command: Option<LangCmd>,
    },
    /// Convert to PDF/A-2b (archiving)
    Pdfa { input: PathBuf, output: PathBuf },
    /// Convert to PDF/X-4 for print, with a CMYK press profile (.icc)
    Pdfx {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        profile: PathBuf,
    },
    /// Convert RGB colours to CMYK through a press profile (.icc)
    Cmyk {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        profile: PathBuf,
    },
    /// Convert to grayscale
    Grayscale { input: PathBuf, output: PathBuf },
    /// Embed fonts the PDF uses but does not contain (from Windows' fonts)
    EmbedFonts { input: PathBuf, output: PathBuf },
    /// Add accessibility tags (headings, paragraphs, lists, tables, figures)
    Tag {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value = "en-US")]
        lang: String,
    },

    // ---------- Export ----------
    /// Convert to .docx, .xlsx, .html, .rtf or .txt (chosen by the output's extension)
    /// To .docx, .xlsx, .html, .rtf, .txt, or pages as images in .tif (multi-page), .ps or .eps
    /// (one page: --page) at --dpi
    Convert {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 300.0)]
        dpi: f32,
        /// Pages for .tif / .ps (e.g. 1-3,7; default all) or the page for .eps (default 1)
        #[arg(long)]
        pages: Option<String>,
    },
    /// Spelling check (Windows' dictionaries) of comments, form fields and, with --page-text,
    /// the page text; prints page/place, word and suggestions
    Spell {
        input: PathBuf,
        /// Dictionary, e.g. en-GB (default: Windows' language)
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        page_text: bool,
        /// Also capitalised words (names) in the page text
        #[arg(long)]
        names: bool,
    },
    /// Add a QR barcode field (bottom-right of --page, 1.2 inch): with --text it holds that
    /// text, without it the form's data (field names and values), updated as fields change
    Barcode {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        text: Option<String>,
        /// qr (default), datamatrix or pdf417
        #[arg(long, default_value = "qr")]
        kind: String,
        #[arg(long, default_value_t = 1)]
        page: u32,
    },
    /// The text as linked web pages, one per top-level bookmark, plus index.html, into a folder
    HtmlSplit { input: PathBuf, folder: PathBuf },
    /// Make a PDF Portfolio of any files (embedded unchanged, with a cover page)
    Portfolio {
        output: PathBuf,
        #[arg(long)]
        title: Option<String>,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Spot inks (Separation / DeviceN colours) and the pages that use them, as JSON
    Inks { input: PathBuf },
    /// SyncTeX: --forward FILE.tex:LINE prints the page and box; --inverse PAGE,X,Y (points
    /// from the page's top-left) prints the source file and line
    Synctex {
        input: PathBuf,
        #[arg(long)]
        forward: Option<String>,
        #[arg(long)]
        inverse: Option<String>,
    },
    /// Run your plugin check scripts (*.js in the plugin folder) on a PDF; --dir to use
    /// another folder. Exit code 1 when a check reports problems.
    PluginCheck {
        input: PathBuf,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove blank pages (no text and almost no ink; --ink 0.002 = 0.2 % dark)
    BlankPages {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 0.002)]
        ink: f64,
    },
    /// Turn pages whose text is sideways or upside down (the built-in reader tells which way)
    AutoRotate { input: PathBuf, output: PathBuf },
    /// Split at separator sheets: pages with a QR code containing --marker (default
    /// "split"), and with --blank also blank pages; separators are left out
    SplitSeparators {
        input: PathBuf,
        folder: PathBuf,
        #[arg(long, default_value = "split")]
        marker: String,
        #[arg(long)]
        blank: bool,
    },
    /// Cut every page into COLSxROWS pieces (e.g. 2x1 for scanned spreads)
    SplitGrid { input: PathBuf, output: PathBuf, #[arg(long)] grid: String },
    /// All pages as one long page
    LongPage { input: PathBuf, output: PathBuf },
    /// Fit every page onto one paper size: a4, a3, a5, letter, legal, or WxH in mm
    ScalePaper { input: PathBuf, output: PathBuf, #[arg(long)] paper: String },
    /// Make a PDF from Markdown, SVG, HTML, e-mail (.eml), EPUB or CBZ
    ToPdf { input: PathBuf, output: PathBuf },
    /// Save as a CBZ comic (--dpi), an EPUB e-book, or an AVI slide-show video (--seconds,
    /// --height), by the output's extension
    Export {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 150.0)]
        dpi: f32,
        #[arg(long, default_value_t = 5)]
        seconds: u32,
        #[arg(long, default_value_t = 1080)]
        height: u32,
    },
    /// Put OVERLAY's pages over (or with --under, under) every page; --repeat cycles them
    Overlay {
        input: PathBuf,
        overlay: PathBuf,
        output: PathBuf,
        #[arg(long)]
        under: bool,
        #[arg(long)]
        repeat: bool,
    },
    /// Recolour: --invert, or --text #RRGGBB --background #RRGGBB (high contrast)
    Recolour {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        invert: bool,
        #[arg(long, default_value = "#000000")]
        text: String,
        #[arg(long, default_value = "#FFFFFF")]
        background: String,
    },
    /// Remove every picture
    RemoveImages { input: PathBuf, output: PathBuf },
    /// Make pages look photocopied (pictures of the pages, slightly turned and grainy)
    ScanLook {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 150.0)]
        dpi: f32,
    },
    /// Clear the read-only flag of every form field
    UnlockFields { input: PathBuf, output: PathBuf },
    /// Store every stream uncompressed (readable in a text editor)
    Uncompress { input: PathBuf, output: PathBuf },
    /// Repair a damaged PDF (rebuilds the cross-reference table from the objects)
    Repair { input: PathBuf, output: PathBuf },
    /// Save each photo of a scan of several photos as its own PNG in FOLDER
    ExtractPhotos {
        input: PathBuf,
        folder: PathBuf,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 300.0)]
        dpi: f32,
    },
    /// Suggest a file name from the title (--apply renames the file)
    Rename {
        input: PathBuf,
        #[arg(long)]
        apply: bool,
    },
    /// Add a document timestamp (RFC 3161) from a timestamp server
    Timestamp {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value = "https://freetsa.org/tsr")]
        server: String,
    },
    /// Digital IDs in the Windows certificate store (incl. smart cards) that can sign
    StoreIds,
    /// Check against the main PDF/A-2b rules (exit code 1 when problems are found)
    PdfaCheck { input: PathBuf },
    /// Page templates: --list, --make PAGE --name N, --spawn N --after PAGE, --remove N
    Template {
        input: PathBuf,
        #[arg(long)]
        list: bool,
        #[arg(long)]
        make: Option<u32>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        spawn: Option<String>,
        #[arg(long, default_value_t = 0)]
        after: u32,
        #[arg(long)]
        remove: Option<String>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Import page --from-page of OTHER onto --page as a new layer --layer
    ImportLayer {
        input: PathBuf,
        other: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 1)]
        from_page: u32,
        #[arg(long, default_value = "Imported")]
        layer: String,
    },
    /// Discard page thumbnails, alternate images and application object data, and pictures
    /// hidden under others
    Discard { input: PathBuf, output: PathBuf },
    /// Transparency on each page (what the flattener would flatten), as JSON
    Transparency { input: PathBuf },
    /// Peer review: a reviewer report from the comments in a manuscript, each tied to its
    /// margin line numbers ("L42–45"); comments starting "Major" (or red) are major points
    ReviewReport { input: PathBuf },
    /// Check a manuscript before submission: figures and tables without a caption, never mentioned
    /// or out of order, abbreviations never explained, units written in several ways, word count
    CheckManuscript { input: PathBuf },
    /// Peer review: references never cited; with --online also DOIs Crossref does not know
    /// and retracted papers (only the DOIs are sent)
    CheckRefs {
        input: PathBuf,
        #[arg(long)]
        online: bool,
    },
    /// The reference list as BibTeX (Zotero, JabRef, LaTeX); --online fills entries with a
    /// DOI from Crossref
    RefsBibtex {
        input: PathBuf,
        #[arg(long)]
        online: bool,
    },
    /// Margin line numbers found on a page, as JSON
    LineNumbers {
        input: PathBuf,
        #[arg(long, default_value_t = 1)]
        page: u32,
    },
    /// Watch a folder: every PDF that lands in it is run through the steps (a recipe file or
    /// a ready-made action) into --out-dir, once it has finished copying. Ctrl+C stops;
    /// --once processes what is there and exits.
    Watch {
        folder: PathBuf,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(long)]
        recipe: Option<PathBuf>,
        #[arg(long)]
        action: Option<String>,
        #[arg(long)]
        once: bool,
    },
    /// Diagnostics: OCR, spelling, Office, browser, fonts, offline mode, and self-tests of
    /// the renderer and JavaScript engine (--json for a machine-readable report). Exit code 1
    /// when a self-test fails.
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Print layouts as a new PDF: --n-up 2x2, --booklet, or --poster 200 (percent, tiled on
    /// --tile a4|letter with --overlap points)
    Impose {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        n_up: Option<String>,
        #[arg(long)]
        booklet: bool,
        #[arg(long)]
        poster: Option<f64>,
        #[arg(long, default_value = "a4")]
        tile: String,
        #[arg(long, default_value_t = 18.0)]
        overlap: f64,
        /// Draw a frame around each page (N-up)
        #[arg(long)]
        border: bool,
    },
    /// Split into files in a folder: every N pages, by file size, or at top-level bookmarks
    SplitBy {
        input: PathBuf,
        folder: PathBuf,
        #[arg(long)]
        every: Option<u32>,
        #[arg(long)]
        size_mb: Option<f64>,
        #[arg(long)]
        bookmarks: bool,
    },
    /// Save every image into a folder: JPEGs and JPEG 2000 as they are, others (JBIG2, fax,
    /// Flate…) as PNG
    Images { input: PathBuf, folder: PathBuf },
    /// Straighten a photographed page: the sheet is found against a darker background, or
    /// give its corners as fractions of the page: --corners x1,y1,x2,y2,x3,y3,x4,y4
    /// (top-left, top-right, bottom-right, bottom-left)
    Perspective {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, value_delimiter = ',')]
        corners: Vec<f64>,
        #[arg(long, default_value_t = 200.0)]
        dpi: f32,
    },
    /// Accessibility Full Check (32 rules) as text; --report saves HTML; --fix makes the
    /// automatic fixes (tab order, title shown, language with --lang) into --output
    AccessCheck {
        input: PathBuf,
        #[arg(long)]
        report: Option<PathBuf>,
        #[arg(long)]
        fix: bool,
        #[arg(long, default_value = "en-US")]
        lang: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Layers (optional content): list them, or with --hide / --show NAME (repeatable) set
    /// which are shown, or --flatten, into --output
    Layers {
        input: PathBuf,
        #[arg(long)]
        hide: Vec<String>,
        #[arg(long)]
        show: Vec<String>,
        #[arg(long)]
        flatten: bool,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// List the web links (page and address); --remove-all deletes every link into --output
    WebLinks {
        input: PathBuf,
        #[arg(long)]
        remove_all: bool,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// The structure tree (tags), indented
    Tags {
        input: PathBuf,
        /// Change the tag with this number (as listed) to an artifact, into --output
        #[arg(long)]
        artifact: Option<usize>,
        /// Reading-order touch-up: the content in PAGE:X0,Y0,X1,Y1 becomes one tag of type --as
        /// (P, H1, Figure… or Artifact), after the others; repeat in reading order
        #[arg(long)]
        region: Vec<String>,
        #[arg(long = "as", default_value = "P")]
        typ: Vec<String>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Fill a form and set field formats and calculations: --set NAME=VALUE, --format
    /// NAME=number:2[:CURRENCY] | percent:1 | date:dd/mm/yyyy | none, --calc NAME=SUM:a,b (SUM PRD
    /// AVG MIN MAX) or NAME=expr:price*qty or NAME=none, --order a,b,c, --image NAME=picture.png.
    /// Calculations are worked out afterwards; the fields are listed.
    Form {
        input: PathBuf,
        #[arg(long)]
        set: Vec<String>,
        #[arg(long)]
        format: Vec<String>,
        #[arg(long)]
        calc: Vec<String>,
        #[arg(long, value_delimiter = ',')]
        order: Vec<String>,
        #[arg(long)]
        image: Vec<String>,
        /// Field properties: NAME=tooltip:TEXT, readonly:yes, required:yes, multiline:yes,
        /// maxlen:N, align:left|centre|right, size:PT, border:#RRGGBB|none, fill:#RRGGBB|none,
        /// default:TEXT (repeatable)
        #[arg(long)]
        prop: Vec<String>,
        /// Clear the form first: every field back to its default, or empty
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Acrobat JavaScript: run a script against the form (--run CODE or --file F.js), list the
    /// document scripts (--list), add one (--add NAME=F.js), remove one (--remove NAME), or set a
    /// field script (--field NAME=C|K|V|F:F.js; C calculate, K keystroke, V validate, F format).
    /// Field changes and calculations are kept; give --output to save.
    Js {
        input: PathBuf,
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        list: bool,
        #[arg(long)]
        add: Vec<String>,
        #[arg(long)]
        remove: Vec<String>,
        #[arg(long)]
        field: Vec<String>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Geospatial maps: list them; --at PAGE:X,Y gives latitude / longitude of a page point;
    /// --find "LAT, LON" gives the page point; --distance "LAT,LON;LAT,LON" the great-circle
    /// distance; --register PAGE:X0,Y0,X1,Y1 --corners "TOP-LEFT LAT,LON;BOTTOM-RIGHT LAT,LON"
    /// geo-registers a north-up map into --output
    Geo {
        input: PathBuf,
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        find: Option<String>,
        #[arg(long)]
        distance: Option<String>,
        #[arg(long)]
        register: Option<String>,
        #[arg(long)]
        corners: Option<String>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// The document as it was when signature N was made (1 = first) into --output; or with
    /// --clear, remove all signatures (empty fields stay) into --output
    SignedVersion {
        input: PathBuf,
        #[arg(long, default_value_t = 1)]
        signature: usize,
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        output: PathBuf,
    },
    /// Form field recognition: finds fill-in lines, empty boxes and check boxes on a flat form
    /// and creates named fields there (--pages, default all)
    RecognizeFields {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        pages: Option<String>,
    },
    /// Web Capture: a web page and the pages it links to (--levels deep, --max pages, --any-site
    /// to leave the site), one PDF with a bookmark per page
    WebCapture {
        url: String,
        output: PathBuf,
        #[arg(long, default_value_t = 1)]
        levels: u32,
        #[arg(long, default_value_t = 20)]
        max: usize,
        #[arg(long)]
        any_site: bool,
    },
    /// Convert an XPS or OpenXPS document to PDF (text stays text)
    FromXps { input: PathBuf, output: PathBuf },
    /// Convert a Word, Excel, PowerPoint or OpenDocument file to PDF with Microsoft Office or
    /// LibreOffice: links stay links and headings become bookmarks
    FromOffice { input: PathBuf, output: PathBuf },
    /// Windows: add the Glyphbind tab to Word, Excel and PowerPoint for this user (--remove takes
    /// it away)
    OfficeAddin {
        #[arg(long)]
        remove: bool,
    },
    /// Windows: add the "Glyphbind PDF" printer (--remove takes it away); Windows asks for an
    /// administrator's consent
    Printer {
        #[arg(long)]
        remove: bool,
    },
    /// Page boxes: list them, or --set TrimBox=LEFT,BOTTOM,RIGHT,TOP (margins in points inside
    /// the media box; 0,0,0,0 removes it; CropBox, TrimBox, BleedBox, ArtBox) into --output
    Boxes {
        input: PathBuf,
        #[arg(long)]
        set: Vec<String>,
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Comments as an FDF file (--export F.fdf), or merged in from an FDF file or a reviewer's
    /// PDF (--import FILE, into --output)
    Comments {
        input: PathBuf,
        #[arg(long)]
        export: Option<PathBuf>,
        #[arg(long)]
        import: Option<PathBuf>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Page transitions for full-screen mode: --style Fade|Wipe|Push|Cover|Uncover|Split|Box|
    /// Blinds|Dissolve|Glitter|Fly|R (none), --seconds, --direction 0|90|180|270, --advance S
    Transition {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, default_value = "Fade")]
        style: String,
        #[arg(long, default_value_t = 1.0)]
        seconds: f32,
        #[arg(long, default_value_t = 0)]
        direction: u16,
        #[arg(long)]
        advance: Option<f32>,
        #[arg(long)]
        pages: Option<String>,
    },
    /// Remove links and bookmarks that point nowhere, and unused named destinations
    CleanLinks { input: PathBuf, output: PathBuf },
    /// How often each drawing operator is used (Content Stream Audit)
    ContentAudit { input: PathBuf },
    /// A PDF listing every comment page by page (author, date, status, text)
    CommentsSummary { input: PathBuf, output: PathBuf },
    /// Put copies of a form field on other pages (they share its value)
    DuplicateField {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        name: String,
        /// e.g. 2-5 (default: every page)
        #[arg(long)]
        pages: Option<String>,
    },
    /// Print spot colours with process inks, through each spot's own tint transform
    SpotsToProcess { input: PathBuf, output: PathBuf },
    /// Words OCR is unsure of (re-read at 300 dpi), as page, confidence, word
    OcrSuspects {
        input: PathBuf,
        #[arg(long, default_value_t = 70.0)]
        below: f32,
        #[arg(long, default_value = "eng")]
        lang: String,
        #[arg(long)]
        pages: Option<String>,
    },
    /// Merge the field values of filled-in forms into one .csv or .xlsx (one row per file)
    MergeForms {
        output: PathBuf,
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
    /// Tables to .xlsx (one sheet each), .docx, .csv, .md or .tex, as printed
    Tables {
        input: PathBuf,
        output: PathBuf,
        /// The pages the tables are on (such as 3,5-7), for tables that are not found by themselves
        #[arg(long)]
        pages: Option<String>,
    },
    /// Highlights and comments to .md or .docx
    Notes { input: PathBuf, output: PathBuf },
    /// Figures as PNG files plus a Markdown list of captions, into a folder
    Figures {
        input: PathBuf,
        folder: PathBuf,
        #[arg(long, default_value_t = 200.0)]
        dpi: f32,
    },

    // ---------- References and library ----------
    /// The paper's reference from Crossref (DOI read from the PDF, or --doi)
    Cite {
        input: PathBuf,
        #[arg(long)]
        doi: Option<String>,
        #[arg(long, value_enum, default_value_t = CiteFormat::Text)]
        format: CiteFormat,
        /// Rename the file to Author_Year_Journal_Title.pdf
        #[arg(long)]
        rename: bool,
    },
    /// Full-text index of a folder of PDFs (shared with the app)
    Library {
        #[command(subcommand)]
        command: LibraryCmd,
        /// Index file (default: the app's, in %APPDATA%\Glyphbind)
        #[arg(long, global = true)]
        index: Option<PathBuf>,
    },
    /// Run steps over many files, writing <name>_processed.pdf into --out-dir.
    /// Steps: optimize, remove-hidden, page-numbers, watermark=TEXT, flatten, embed-fonts,
    /// pdfa, fast-web-view, ocr[=LANG], downsample=DPI[:QUALITY], protect=PASSWORD.
    /// --recipe reads them from a file instead: one step per line, # for comments
    /// (the app's Batch tool saves such files).
    Batch {
        #[arg(long, value_delimiter = ',', required_unless_present_any = ["recipe", "action"], conflicts_with_all = ["recipe", "action"])]
        steps: Vec<String>,
        #[arg(long, conflicts_with = "action")]
        recipe: Option<PathBuf>,
        /// A ready-made action: "Make Accessible", "Archive Documents", "Publish Sensitive
        /// Information", "Optimize for Web and Mobile", "Optimize Scanned Documents",
        /// "Prepare for Distribution"
        #[arg(long)]
        action: Option<String>,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
}

fn open(input: &Path) -> Result<DocumentSession, Box<dyn std::error::Error>> {
    if !input.is_file() {
        return Err(format!("{}: file not found", input.display()).into());
    }
    let s = DocumentSession::open(input).map_err(|e| match e {
        // These already name the file.
        glyphbind_core::error::GlyphbindError::InvalidArgument(m) => m,
        e => format!("{}: {e}", input.display()),
    })?;
    if s.repaired {
        eprintln!("{} {}.", input.display(), glyphbind_core::edittools::repair_note(&s.document));
    }
    Ok(s)
}

/// `*` and `?` in file names, expanded here because PowerShell and cmd do not do it.
fn expand(inputs: &[PathBuf]) -> Vec<PathBuf> {
    fn matches(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => matches(&p[1..], n) || (!n.is_empty() && matches(p, &n[1..])),
            (Some('?'), Some(_)) => matches(&p[1..], &n[1..]),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && matches(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let mut out = Vec::new();
    for i in inputs {
        let name = i.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !name.contains(['*', '?']) {
            out.push(i.clone());
            continue;
        }
        let dir = i.parent().filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let pat: Vec<char> = name.chars().collect();
        let mut found: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && matches(&pat, &p.file_name().unwrap_or_default().to_string_lossy().chars().collect::<Vec<_>>())).collect();
        found.sort();
        out.extend(found);
    }
    out
}

fn default_index() -> PathBuf {
    glyphbind_core::data_dir().join("library.bin")
}

/// Runs the command line with these arguments (the first is the program name) and returns the
/// exit code: 0 done, 1 failed, 2 wrong arguments, 101 crashed.
pub fn main_from(args: Vec<std::ffi::OsString>) -> i32 {
    // Parsing the many commands and the one big match over them outgrow the main thread's 1 MB.
    std::thread::Builder::new().stack_size(64 << 20).spawn(|| parse_and_run(args)).expect("thread").join().unwrap_or(101)
}

fn parse_and_run(args: Vec<std::ffi::OsString>) -> i32 {
    // GLYPHBIND_OFFLINE=1: no network connections (see `glyphbind_core::net`).
    glyphbind_core::net::set_offline(std::env::var_os("GLYPHBIND_OFFLINE").is_some_and(|v| v != "0" && !v.is_empty()));
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return e.exit_code();
        }
    };
    match run(cli) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn run(cli: Cli) -> Res {
    match cli.command {
        Commands::Inspect { input } => println!("{}", serde_json::to_string_pretty(&open(&input)?.overview())?),
        Commands::Preflight { input, profile, list } => {
            use glyphbind_core::preflight::{all_profiles, profiles_path, run_profile};
            let profiles = all_profiles(&profiles_path());
            if list {
                for p in &profiles {
                    println!("{}\t{}", p.name, p.description);
                }
                return Ok(());
            }
            let s = open(input.as_deref().ok_or("Give the PDF")?)?;
            let report = match &profile {
                Some(name) => run_profile(&s.document, profiles.iter().find(|p| p.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("No profile called {name} (see --list)"))?),
                None => run_preflight(&s.document),
            };
            let payload = serde_json::json!({ "profile": profile.unwrap_or_else(|| "Basic".into()), "preflight": report, "accessibility": audit_accessibility(&s.document) });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        Commands::Text { input, output, reflow } => {
            let s = open(&input)?;
            let text = glyphbind_core::text::by_page(1..=s.document.get_pages().len() as u32, |p| {
                if reflow {
                    let paras: Vec<String> = glyphbind_core::text::reflow_paragraphs(&s.document, p).into_iter().map(|(t, h)| if h { format!("## {t}") } else { t }).collect();
                    format!("{}\n\u{c}", paras.join("\n\n"))
                } else {
                    format!("{}\n\u{c}", glyphbind_core::text::page_text(&s.document, p))
                }
            })
            .concat();
            match output {
                Some(o) => std::fs::write(o, text)?,
                None => print!("{text}"),
            }
        }
        Commands::ScaleBars { input, page, no_ocr } => {
            let s = open(&input)?;
            let snap = glyphbind_core::render::RenderSnapshot::from_document(&s.document)?;
            let tess = (!no_ocr).then(glyphbind_core::ocr::label_reader);
            let pages: Vec<u32> = match page {
                Some(p) => vec![p],
                None => (1..=s.document.get_pages().len() as u32).collect(),
            };
            let mut out = Vec::new();
            for p in pages {
                for b in glyphbind_core::scalebar::find_scale_bars(&s.document, &snap, p, tess.as_deref())? {
                    out.push(serde_json::json!({
                        "page": p, "label": b.label, "value": b.value, "unit": b.unit,
                        "bar_pt": (b.length_pt * 100.0).round() / 100.0,
                        "start": [b.start.0.round(), b.start.1.round()], "end": [b.end.0.round(), b.end.1.round()],
                        "units_per_pt": b.scale.units_per_pt, "from_image": b.from_image,
                        // The picture the scale holds in (page space); null = the whole page.
                        "picture": b.scale.within.map(|r| r.map(f64::round)),
                    }));
                }
            }
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Commands::EquationLatex { input, model, endpoint, page, area } => {
            let ai = glyphbind_core::ai::LocalAi { endpoint, model };
            let is_pdf = input.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            let latex = if is_pdf {
                let a: Vec<f64> = area.as_deref().unwrap_or("0,0,1,1").split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if a.len() != 4 {
                    return Err("--area needs four fractions: x0,y0,x1,y1".into());
                }
                ai.equation_latex_in(&open(&input)?.document, page, (a[0], a[1]), (a[2], a[3]))?
            } else {
                ai.equation_latex(&std::fs::read(&input)?)?
            };
            println!("{latex}");
        }
        Commands::Bench { pdfs, repeat, pages, no_accuracy } => {
            use glyphbind_core::bench;
            println!("# Glyphbind {} on {} {}, {} threads", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
            let pdfs = expand(&pdfs);
            if !pdfs.is_empty() {
                let mut rows = Vec::new();
                for f in &pdfs {
                    match bench::bench_file(f, repeat, pages) {
                        Ok(r) => rows.push(r),
                        Err(e) => eprintln!("{}: {e}", f.display()),
                    }
                }
                print!("{}", bench::files_csv(&rows));
            }
            if !no_accuracy {
                println!();
                print!("{}", bench::accuracy_csv(&bench::accuracy()?));
            }
            if let Some(mb) = bench::peak_memory_mb() {
                println!("{}# peak memory: {mb:.0} MB", if no_accuracy && pdfs.is_empty() { "" } else { "
" });
            }
        }
        Commands::ComparePapers { pdfs, columns, model, endpoint, markdown } => {
            use glyphbind_core::compare;
            let ai = glyphbind_core::ai::LocalAi { endpoint, model };
            let columns = compare::parse_columns(&columns);
            let mut rows = Vec::new();
            for f in &pdfs {
                let row = match compare::Paper::from_file(f) {
                    Ok(p) => compare::compare_paper(&ai, &p, &columns),
                    Err(e) => compare::Row { path: f.clone(), cells: vec![Default::default(); columns.len()], error: Some(e.to_string()) },
                };
                if let Some(e) = &row.error {
                    eprintln!("{}: {e}", f.display());
                }
                rows.push(row);
            }
            if let Some(p) = markdown {
                std::fs::write(p, compare::table_markdown(&rows, &columns))?;
            }
            print!("{}", compare::table_csv(&rows, &columns));
        }
        Commands::ResponseLetter { input, docx, title } => {
            use glyphbind_core::response;
            let points = if input.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                response::points_from_comments(&open(&input)?.document)
            } else {
                response::parse_letter(&std::fs::read_to_string(&input)?)
            };
            let title = title.unwrap_or_else(|| input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            if let Some(p) = docx {
                std::fs::write(p, response::response_docx(&points, &title)?)?;
            }
            print!("{}", response::response_text(&points, &title));
            eprintln!("{} point(s)", points.len());
        }
        Commands::Grains { inputs, threshold, lighter, min_px, keep_touching, um_per_px, bottom, no_ocr, grains_csv } => {
            use glyphbind_core::grains;
            let mut files = Vec::new();
            for i in &inputs {
                if i.is_dir() { files.extend(grains::list_images(i)?) } else { files.push(i.clone()) }
            }
            let tesseract = (!no_ocr).then(glyphbind_core::ocr::label_reader);
            let o = grains::Options { threshold, bright: lighter, min_px, split: !keep_touching, um_per_px, bottom_rows: bottom, tesseract };
            let mut results = Vec::new();
            for f in &files {
                match grains::analyse_file(f, &o) {
                    Ok(r) => results.push(r),
                    Err(e) => eprintln!("{}: {e}", f.display()),
                }
            }
            if let Some(p) = grains_csv {
                std::fs::write(p, grains::grains_csv(&results))?;
            }
            print!("{}", grains::summary_csv(&results));
        }
        Commands::Search { input, query, whole_words, match_case, bookmarks, comments, attachments } => {
            let opts = glyphbind_core::inspect::SearchOptions { whole_words, match_case, bookmarks, comments, attachments };
            let hits = glyphbind_core::inspect::search_with(&open(&input)?.document, &query, opts, 1000);
            for h in &hits {
                println!("p.{}\t{}", h.page, h.snippet);
            }
            eprintln!("{} match(es)", hits.len());
        }
        Commands::Compare { old, new, report } => {
            use glyphbind_core::convert::shortened;
            let diffs = glyphbind_core::convert::compare_documents(&open(&old)?.document, &open(&new)?.document);
            if let Some(path) = &report {
                std::fs::write(path, glyphbind_core::convert::compare_report_html(&old.display().to_string(), &new.display().to_string(), &diffs))?;
                eprintln!("Report: {}", path.display());
            }
            for d in &diffs {
                println!("── page {} ──", d.page);
                for c in &d.changes {
                    let gone = if c.removed.is_empty() { String::new() } else { format!("[-{}-] ", shortened(&c.removed)) };
                    let come = if c.added.is_empty() { String::new() } else { format!("{{+{}+}} ", shortened(&c.added)) };
                    println!("{} {gone}{come}{}", c.before, c.after);
                }
            }
            eprintln!("{} page(s) differ", diffs.len());
            if !diffs.is_empty() {
                std::process::exit(1);
            }
        }
        Commands::Verify { input, revocation } => {
            let file = std::fs::read(&input)?;
            let sigs = glyphbind_core::sign::verify_signatures(&file);
            let out: Vec<_> = sigs
                .iter()
                .map(|s| {
                    let mut v = serde_json::json!({ "signer": s.signer, "date": s.date, "valid": s.valid, "covers_whole_file": s.covers_whole_file, "unchanged_since_signing": s.ok(), "certification": s.certification.map(glyphbind_core::sign::certify_level_label), "validation_data_added": s.validation_added, "self_signed": s.self_signed, "timestamp": s.timestamp, "problem": s.problem });
                    if revocation {
                        use glyphbind_core::sign::{check_revocation, embedded_revocation, Revocation};
                        let (r, source) = match embedded_revocation(&file, &s.certificate, &s.embedded) {
                            Some(r) => (r, "file"),
                            None => (check_revocation(&s.certificate, &s.embedded), "online"),
                        };
                        v["revocation"] = match r {
                            Revocation::Good => serde_json::json!({ "status": "good", "source": source }),
                            Revocation::Revoked(d) => serde_json::json!({ "status": "revoked", "date": d, "source": source }),
                            Revocation::Unknown(why) => serde_json::json!({ "status": "unknown", "reason": why }),
                        };
                    }
                    v
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Commands::Ltv { input, output, trust } => {
            let mut trusted = Vec::new();
            for t in &trust {
                let raw = std::fs::read(t)?;
                trusted.push(glyphbind_core::sign::certificate_der(&raw).unwrap_or(raw));
            }
            let (bytes, r) = glyphbind_core::sign::add_validation_data(&std::fs::read(&input)?, &trusted)?;
            std::fs::write(&output, bytes)?;
            println!("Added {} certificate(s), {} OCSP answer(s), {} revocation list(s).", r.certificates, r.ocsp, r.crls);
            for p in &r.problems {
                eprintln!("not covered: {p}");
            }
        }
        Commands::Merge { output, inputs } => {
            let inputs = expand(&inputs);
            merge_documents(&inputs)?.save(output)?;
            println!("Merged {} files.", inputs.len());
        }
        Commands::Split { input, output, start, end } => {
            extract_page_range(&open(&input)?.document, start, end)?.save(output)?;
            println!("Extracted pages {start}–{end}.");
        }
        Commands::Rotate { input, output, page, degrees } => {
            let mut s = open(&input)?;
            let rot = rotate_page(&mut s.document, page, degrees)?;
            s.save_as(output)?;
            println!("Rotated page {page} to {rot}°.");
        }
        Commands::Bates { input, output, prefix, start, pad } => {
            let mut s = open(&input)?;
            let n = apply_bates_numbering(&mut s.document, &prefix, start, pad)?;
            s.save_as(output)?;
            println!("Stamped Bates numbers on {n} pages.");
        }
        Commands::Redact { input, output, text, pattern, regex, dry_run, label } => {
            use glyphbind_core::patterns::{find_custom, find_pattern, Pattern};
            let mut s = open(&input)?;
            // (page, text, boxes) of everything to remove.
            let mut hits: Vec<(u32, String, Vec<[f64; 4]>)> = Vec::new();
            if let Some(t) = &text {
                for p in 1..=s.document.get_pages().len() as u32 {
                    let (seen, cropped) = glyphbind_core::text::glyphs_and_cropped(&s.document, p)?;
                    for b in [seen, cropped].iter().flat_map(|g| glyphbind_core::text::find_on_page(g, t)) {
                        hits.push((p, t.clone(), vec![b]));
                    }
                }
            }
            for name in &pattern {
                let pat = Pattern::from_name(name).ok_or_else(|| format!("Unknown pattern {name}: use email, phone, card, ssn, date, url or doi"))?;
                hits.extend(find_pattern(&s.document, pat).into_iter().map(|h| (h.page, h.text, h.rects)));
            }
            if let Some(r) = &regex {
                hits.extend(find_custom(&s.document, r)?.into_iter().map(|h| (h.page, h.text, h.rects)));
            }
            if text.is_none() && pattern.is_empty() && regex.is_none() {
                return Err("Give --text, --pattern or --regex".into());
            }
            if dry_run {
                for (p, t, _) in &hits {
                    println!("page {p}: {t}");
                }
                println!("{} match(es); nothing written (--dry-run).", hits.len());
                return Ok(());
            }
            let output = output.ok_or("Give the output file (or --dry-run)")?;
            let mut removed = 0;
            let mut pages: Vec<u32> = hits.iter().map(|h| h.0).collect();
            pages.sort_unstable();
            pages.dedup();
            for p in pages {
                let boxes: Vec<[f64; 4]> = hits.iter().filter(|h| h.0 == p).flat_map(|h| h.2.iter().map(|b| [b[0] - 0.5, b[1] - 0.5, b[2] + 0.5, b[3] + 0.5])).collect();
                removed += glyphbind_core::text::redact(&mut s.document, p, &boxes, Some([0.0, 0.0, 0.0]))?.glyphs;
                if let Some(l) = &label {
                    glyphbind_core::stamp::label_areas(&mut s.document, p, &boxes, l, [0.0, 0.0, 0.0])?;
                }
            }
            let phrases: Vec<String> = hits.iter().map(|h| h.1.clone()).collect();
            let (hidden, noted) = glyphbind_core::hidden::forget(&mut s.document, &phrases);
            s.save_as(output)?;
            println!("{} match(es); removed {removed} character(s).", hits.len());
            if hidden > 0 {
                println!("Also taken out of {hidden} bookmark title(s), alternative text(s) or document properties.");
            }
            if noted > 0 {
                eprintln!("warning: {noted} comment(s) still contain it.");
            }
        }
        Commands::Links { input, output } => {
            let mut s = open(&input)?;
            let n = glyphbind_core::patterns::link_addresses(&mut s.document)?;
            s.save_as(output)?;
            println!("Added {n} link(s).");
        }
        Commands::Marks { input, output, bleed } => {
            let mut s = open(&input)?;
            let opts = glyphbind_core::production::MarkOptions { bleed_pt: bleed / 25.4 * 72.0, ..Default::default() };
            let name = input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let n = glyphbind_core::production::add_printer_marks(&mut s.document, &[], &opts, &name)?;
            s.save_as(output)?;
            println!("Added printer marks to {n} page(s).");
        }
        Commands::Hairlines { input, output, min } => {
            let mut s = open(&input)?;
            let n = glyphbind_core::production::fix_hairlines(&mut s.document, min)?;
            s.save_as(output)?;
            println!("Raised {n} line width(s) to {min} pt.");
        }
        Commands::Space { input } => {
            let s = open(&input)?;
            println!("{}", serde_json::to_string_pretty(&glyphbind_core::production::space_usage(&s.document))?);
        }
        Commands::InitialView { input, output, layout, mode, zoom, page, title } => {
            use glyphbind_core::pages::{initial_view, set_initial_view};
            let mut s = open(&input)?;
            let mut v = initial_view(&s.document);
            let Some(output) = output else {
                println!("{v:#?}");
                return Ok(());
            };
            if let Some(l) = layout {
                v.layout = l;
            }
            if let Some(m) = mode {
                v.mode = m;
            }
            if let Some(z) = zoom {
                v.zoom = z;
            }
            if let Some(p) = page {
                v.page = p;
            }
            if let Some(t) = title {
                v.display_title = t;
            }
            set_initial_view(&mut s.document, &v)?;
            s.save_as(output)?;
            println!("Saved: opens at page {} ({} {} {}).", v.page, if v.layout.is_empty() { "default layout" } else { &v.layout }, if v.mode.is_empty() { "" } else { &v.mode }, v.zoom);
        }
        Commands::Sanitize { input, output } => {
            let mut s = open(&input)?;
            let report = sanitize_document(&mut s.document, true);
            s.save_as(output)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::Protect { input, output, password, policy, owner } => {
            let mut s = open(&input)?;
            s.protection = Some(match &policy {
                Some(name) => glyphbind_core::policy::find_policy(name)?.protection(None)?,
                None => glyphbind_core::security::Protection { user_password: password.unwrap_or_default(), owner_password: owner.unwrap_or_default(), ..Default::default() },
            });
            s.save_as(output)?;
            match policy {
                Some(name) => println!("Saved with security policy \"{name}\"."),
                None => println!("Saved with AES-256 password protection."),
            }
        }
        Commands::Policies => {
            let all = glyphbind_core::policy::load_policies(&glyphbind_core::policy::policies_path());
            for p in &all {
                println!("{}\t{}", p.name, p.summary());
            }
            println!("{} policy(ies) in {}", all.len(), glyphbind_core::policy::policies_path().display());
        }
        Commands::PolicyAdd { name, password, owner, cert, allow, ask } => {
            use glyphbind_core::policy::{policies_path, save_policy, Policy};
            let mut perms = glyphbind_core::security::Permissions { print: false, copy: false, modify: false, annotate: false, fill_forms: false, assemble: false };
            for a in &allow {
                match a.trim() {
                    "print" => perms.print = true,
                    "copy" => perms.copy = true,
                    "annotate" => perms.annotate = true,
                    "fill" => perms.fill_forms = true,
                    "modify" => perms.modify = true,
                    "assemble" => perms.assemble = true,
                    "" | "none" => {}
                    other => return Err(format!("Unknown permission {other}: use print, copy, annotate, fill, modify, assemble").into()),
                }
            }
            let policy = if cert.is_empty() {
                Policy::password(&name, password.as_deref().unwrap_or(""), owner.as_deref().unwrap_or(""), perms, !ask)?
            } else {
                let mut ders = Vec::new();
                for c in &cert {
                    ders.push(glyphbind_core::sign::certificate_der(&std::fs::read(c)?).ok_or_else(|| format!("{}: not a certificate", c.display()))?);
                }
                Policy::certificates(&name, &ders, perms)?
            };
            let summary = policy.summary();
            save_policy(&policies_path(), policy)?;
            println!("Saved policy \"{name}\": {summary}");
        }
        Commands::PolicyRemove { name } => {
            glyphbind_core::policy::remove_policy(&glyphbind_core::policy::policies_path(), &name)?;
            println!("Deleted policy \"{name}\".");
        }
        Commands::Unlock { input, output, password } => {
            let mut s = DocumentSession::open_with_password(&input, &password)?;
            s.protection = None;
            s.save_as(output)?;
            println!("Saved without a password.");
        }
        Commands::Sign { input, output, id, password, store, reason, timestamp, certify } => {
            let id = match (id, store) {
                (Some(f), None) => glyphbind_core::sign::DigitalId::from_pkcs12(&std::fs::read(f)?, &password)?,
                (None, Some(name)) => {
                    let ids = glyphbind_core::winstore::list_store_ids()?;
                    let found = ids.iter().find(|i| i.name.eq_ignore_ascii_case(name.trim())).ok_or_else(|| format!("No ID called {name} in the Windows store (see store-ids)"))?;
                    glyphbind_core::sign::DigitalId::from_windows_store(&found.der, false)?
                }
                _ => return Err("Give --id FILE or --store NAME".into()),
            };
            let opts = glyphbind_core::sign::SignOptions { field: None, page: 1, rect: None, reason, location: String::new(), certify };
            let file = std::fs::read(&input)?;
            // Signed by appending, so earlier signatures stay valid.
            let signed = glyphbind_core::sign::sign_incremental(&file, &id, &opts, timestamp.as_deref())?;
            std::fs::write(output, signed)?;
            match certify {
                Some(p) => println!("Certified ({}).", glyphbind_core::sign::certify_level_label(p)),
                None => println!("Signed."),
            }
        }
        Commands::EncryptCert { input, output, cert, allow } => {
            use glyphbind_core::security::Permissions;
            let mut perms = Permissions { print: false, copy: false, modify: false, annotate: false, fill_forms: false, assemble: false };
            for a in &allow {
                match a.trim() {
                    "print" => perms.print = true,
                    "copy" => perms.copy = true,
                    "annotate" => perms.annotate = true,
                    "fill" => perms.fill_forms = true,
                    "modify" => perms.modify = true,
                    "assemble" => perms.assemble = true,
                    "" | "none" => {}
                    other => return Err(format!("Unknown permission {other}: use print, copy, annotate, fill, modify, assemble").into()),
                }
            }
            let mut ders = Vec::new();
            for c in &cert {
                ders.push(glyphbind_core::sign::certificate_der(&std::fs::read(c)?).ok_or_else(|| format!("{}: not a certificate", c.display()))?);
            }
            let mut s = open(&input)?;
            s.protection = Some(glyphbind_core::security::Protection { permissions: perms, recipients: ders.clone(), ..Default::default() });
            s.save_as(&output)?;
            println!("Encrypted for {}.", ders.iter().map(|d| glyphbind_core::certsec::certificate_name(d)).collect::<Vec<_>>().join(", "));
        }
        Commands::DecryptCert { input, output, id, password } => {
            let id = glyphbind_core::sign::DigitalId::from_pkcs12(&std::fs::read(id)?, &password)?;
            let mut s = DocumentSession::open_with_id(&input, &id)?;
            s.save_as(&output)?;
            println!("Opened with {}'s digital ID and saved without encryption.", id.name());
        }
        Commands::Optimize { input, output, downsample, quality, fast_web_view } => {
            let before = std::fs::metadata(&input)?.len();
            let mut s = open(&input)?;
            glyphbind_core::security::optimize_document(&mut s.document);
            if let Some(dpi) = downsample {
                let r = glyphbind_core::media::downsample_images(&mut s.document, dpi, quality)?;
                println!("{} image(s) downsampled.", r.images);
            }
            s.compact = true;
            s.fast_web_view = fast_web_view;
            s.save_as(&output)?;
            println!("{} → {} bytes{}", before, std::fs::metadata(&output)?.len(), if fast_web_view { " (Fast Web View)" } else { "" });
        }
        Commands::Ocr { input, output, lang, again } => {
            use glyphbind_core::ocr::{text_layer, TextLayer};
            let tess = glyphbind_core::ocr::engine_for(&lang)?;
            let mut s = open(&input)?;
            let wanted = |t: TextLayer| t == TextLayer::None || again && t == TextLayer::Hidden;
            let pages: Vec<u32> = (1..=s.document.get_pages().len() as u32).filter(|p| wanted(text_layer(&s.document, *p))).collect();
            let seen = glyphbind_core::library::Progress::default();
            if !pages.is_empty() {
                let snap = glyphbind_core::render::RenderSnapshot::from_document(&s.document)?;
                for (p, pdf) in glyphbind_core::ocr::recognize_pages(&tess, &snap, &pages, &lang, &seen)? {
                    glyphbind_core::ocr::apply_ocr_layer(&mut s.document, p, &pdf)?;
                }
            }
            s.save_as(output)?;
            println!("Recognised {} page(s).", pages.len());
            let unread = seen.unread.into_inner();
            if unread > 0 {
                eprintln!("{unread} page(s) could hardly be read. If they are in Russian, Korean, Arabic or another script, say which with --lang (see `glyphbind languages`).");
            }
        }
        Commands::Languages { command } => {
            use glyphbind_core::ocr::{download_language, language_name, remove_language, tesseract_languages, BUILT_IN_LANGUAGES, LANGUAGES};
            let tess = glyphbind_core::ocr::find_tesseract().ok_or("Tesseract is missing from this copy of Glyphbind: install Glyphbind again")?;
            match command {
                Some(LangCmd::Add { codes }) => {
                    for c in codes {
                        download_language(&tess, &c)?;
                        println!("Added {} ({c})", language_name(&c));
                    }
                }
                Some(LangCmd::Remove { codes }) => {
                    for c in codes {
                        remove_language(&c)?;
                        println!("Removed {} ({c})", language_name(&c));
                    }
                }
                None => {
                    let have = tesseract_languages(&tess);
                    println!("Read by Tesseract, which comes with Glyphbind: {}", have.iter().map(|c| format!("{} ({c})", language_name(c))).collect::<Vec<_>>().join(", "));
                    let own: Vec<&str> = LANGUAGES.iter().filter(|(c, _)| BUILT_IN_LANGUAGES.contains(c)).map(|(_, n)| *n).collect();
                    println!("Read by the built-in reader, no choice needed: {}", own.join(", "));
                    println!("Any other Tesseract language can be added with `glyphbind languages add <code>`.");
                }
            }
        }
        Commands::Pdfa { input, output } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::standards::convert_to_pdfa2b(&mut s.document)?;
            s.save_as(output)?;
            report(&r);
        }
        Commands::Pdfx { input, output, profile } => {
            let icc = std::fs::read(&profile)?;
            let condition = profile.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut s = open(&input)?;
            let r = glyphbind_core::standards::convert_to(&mut s.document, glyphbind_core::standards::Target::PdfX4 { icc: &icc, condition: &condition })?;
            s.save_as(output)?;
            report(&r);
        }
        Commands::Cmyk { input, output, profile } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::colour::convert_to_cmyk(&mut s.document, &std::fs::read(profile)?)?;
            s.save_as(output)?;
            println!("Converted {} content stream(s), {} image(s) and {} gradient(s) to CMYK.", r.streams, r.images, r.gradients);
        }
        Commands::Grayscale { input, output } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::colour::convert_to_grayscale(&mut s.document)?;
            s.save_as(output)?;
            println!("Converted {} content stream(s), {} image(s) and {} gradient(s) to grayscale.", r.streams, r.images, r.gradients);
        }
        Commands::EmbedFonts { input, output } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::fonts::embed_missing_fonts(&mut s.document);
            s.save_as(output)?;
            println!("Embedded: {}", if r.embedded.is_empty() { "none needed".into() } else { r.embedded.join(", ") });
            if !r.skipped.is_empty() {
                println!("Not embedded: {}", r.skipped.join(", "));
            }
        }
        Commands::Tag { input, output, lang } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::accessibility::auto_tag(&mut s.document, &lang)?;
            s.save_as(output)?;
            println!("Tagged {} heading(s), {} paragraph(s), {} list(s), {} table(s), {} figure(s).", r.headings, r.paragraphs, r.lists, r.tables, r.figures);
        }
        Commands::Convert { input, output, dpi, pages } => {
            let s = open(&input)?;
            let ext = output.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "jp2" | "j2k") {
                // One image per page: name.jp2 for one page, name_p3.jp2 … for several.
                let total = s.document.get_pages().len() as u32;
                let list = match &pages {
                    Some(r) => glyphbind_core::pages::parse_page_ranges(r, total)?,
                    None => (1..=total).collect(),
                };
                let snap = glyphbind_core::render::RenderSnapshot::from_document(&s.document)?;
                for &p in &list {
                    let path = if list.len() == 1 { output.clone() } else { output.with_file_name(format!("{}_p{p}.jp2", output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())) };
                    std::fs::write(&path, glyphbind_core::rasterfile::to_jp2(&snap, p, dpi, Some(20.0))?)?;
                    println!("Wrote {}", path.display());
                }
                return Ok(());
            }
            if matches!(ext.as_str(), "tif" | "tiff" | "ps" | "eps") {
                let total = s.document.get_pages().len() as u32;
                let mut list = match &pages {
                    Some(r) => glyphbind_core::pages::parse_page_ranges(r, total)?,
                    None => (1..=total).collect(),
                };
                if ext == "eps" && pages.is_none() {
                    list.truncate(1);
                }
                let snap = glyphbind_core::render::RenderSnapshot::from_document(&s.document)?;
                let bytes = match ext.as_str() {
                    "tif" | "tiff" => glyphbind_core::rasterfile::to_tiff(&snap, &list, dpi)?,
                    _ => glyphbind_core::rasterfile::to_postscript(&snap, &list, dpi, ext == "eps")?,
                };
                std::fs::write(&output, bytes)?;
                println!("Wrote {} ({} page(s) at {dpi} dpi)", output.display(), list.len());
                return Ok(());
            }
            let title = input.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let bytes = match ext.as_str() {
                "docx" => glyphbind_core::office::to_docx(&s.document)?,
                "xlsx" => glyphbind_core::office::to_xlsx(&s.document)?,
                "html" | "htm" => glyphbind_core::convert::to_html(&s.document, &title).into_bytes(),
                "rtf" => glyphbind_core::convert::to_rtf(&s.document).into_bytes(),
                "xml" => glyphbind_core::convert::to_xml(&s.document).into_bytes(),
                "txt" => (1..=s.document.get_pages().len() as u32).map(|p| format!("{}\n\u{c}", glyphbind_core::text::page_text(&s.document, p))).collect::<String>().into_bytes(),
                _ => return Err("Output must end in .docx, .xlsx, .html, .rtf, .txt, .xml, .tif, .jp2, .ps or .eps".into()),
            };
            std::fs::write(&output, bytes)?;
            println!("Wrote {}", output.display());
        }
        Commands::Spell { input, lang, page_text, names } => {
            use glyphbind_core::spell::{check_document, default_language, PageCheck, Place};
            let s = open(&input)?;
            let lang = lang.unwrap_or_else(default_language);
            let (found, other) = check_document(&s.document, &lang, PageCheck { page_text, capitalised: names })?;
            for m in &found {
                let place = match &m.place {
                    Place::Comment { page, .. } => format!("page {page} (comment)"),
                    Place::Field { name } => format!("field {name}"),
                    Place::Page { page } => format!("page {page}"),
                };
                println!("{place}\t{}\t{}", m.word, m.suggestions.join(", "));
            }
            println!("{} possible mistake(s) ({lang}).", found.len());
            if other > 0 {
                println!("{other} word(s) in passages that are no {lang} text, or badly read, were not checked.");
            }
        }
        Commands::Barcode { input, output, text, kind, page } => {
            let mut s = open(&input)?;
            let n = glyphbind_core::forms::list_fields(&s.document).len();
            let (w, h) = glyphbind_core::stamp::page_display_size(&s.document, page)?;
            let (fw, fh) = (86.4 / w, 86.4 / h);
            let sym = glyphbind_core::barcode::Symbology::from_name(&kind).ok_or("Use --kind qr, datamatrix or pdf417")?;
            glyphbind_core::barcode::add_barcode_field_as(&mut s.document, page, (1.0 - fw - 36.0 / w, 1.0 - fh - 36.0 / h), (1.0 - 36.0 / w, 1.0 - 36.0 / h), &format!("barcode{}", n + 1), text.as_deref(), sym)?;
            s.save_as(&output)?;
            println!("Added a QR barcode on page {page}{}.", if text.is_some() { "" } else { " with the form's data" });
        }
        Commands::HtmlSplit { input, folder } => {
            let s = open(&input)?;
            std::fs::create_dir_all(&folder)?;
            let title = input.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let files = glyphbind_core::convert::to_html_sections(&s.document, &title);
            for (name, html) in &files {
                std::fs::write(folder.join(name), html)?;
            }
            println!("Wrote {} section(s) and index.html to {}", files.len() - 1, folder.display());
        }
        Commands::Portfolio { output, title, files } => {
            let files = expand(&files);
            let mut items = Vec::new();
            for f in &files {
                items.push((f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?));
            }
            let title = title.unwrap_or_else(|| output.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            let mut doc = glyphbind_core::create::create_portfolio(&title, &items)?;
            std::fs::write(&output, glyphbind_core::save_bytes(&mut doc, true)?)?;
            println!("Portfolio with {} file(s): {}", items.len(), output.display());
        }
        Commands::Perspective { input, output, page, corners, dpi } => {
            let mut s = open(&input)?;
            let given = match corners.len() {
                0 => None,
                8 => Some([(corners[0], corners[1]), (corners[2], corners[3]), (corners[4], corners[5]), (corners[6], corners[7])]),
                _ => return Err("--corners needs 8 numbers".into()),
            };
            let used = glyphbind_core::perspective::correct_page(&mut s.document, page, given, dpi)?;
            s.save_as(&output)?;
            println!("Straightened page {page}; corners {:?}", used.map(|(x, y)| ((x * 1000.0).round() / 1000.0, (y * 1000.0).round() / 1000.0)));
        }
        Commands::AccessCheck { input, report, fix, lang, output } => {
            use glyphbind_core::acccheck::{full_check, report_html};
            let mut s = open(&input)?;
            if fix {
                let output = output.ok_or("--fix needs --output")?;
                for r in full_check(&s.document) {
                    if let Some(f) = r.fix {
                        println!("{}", glyphbind_core::acccheck::fix(&mut s.document, f, &lang)?);
                    }
                }
                s.save_as(&output)?;
            }
            let results = full_check(&s.document);
            let mut group = "";
            for r in &results {
                if r.group != group {
                    group = r.group;
                    println!("{group}");
                }
                println!("  {:<20} {:<32} {}", r.status.label(), r.rule, r.detail);
            }
            if let Some(path) = report {
                std::fs::write(&path, report_html(&input.display().to_string(), &results))?;
                println!("Report: {}", path.display());
            }
        }
        Commands::Layers { input, hide, show, flatten, output } => {
            use glyphbind_core::layers::{flatten_layers, list_layers, set_layer_visible};
            let mut s = open(&input)?;
            let changing = !hide.is_empty() || !show.is_empty() || flatten;
            for (names, on) in [(&hide, false), (&show, true)] {
                for n in names {
                    let l = list_layers(&s.document).into_iter().find(|l| l.name.eq_ignore_ascii_case(n)).ok_or_else(|| format!("No layer called {n}"))?;
                    set_layer_visible(&mut s.document, l.id, on)?;
                }
            }
            if flatten {
                println!("{} hidden item(s) removed", flatten_layers(&mut s.document)?);
            }
            for l in list_layers(&s.document) {
                println!("{}\t{}{}", if l.visible { "shown" } else { "hidden" }, l.name, if l.locked { " (locked)" } else { "" });
            }
            if changing {
                s.save_as(output.ok_or("Give --output")?)?;
            }
        }
        Commands::WebLinks { input, remove_all, output } => {
            let mut s = open(&input)?;
            if remove_all {
                let n = glyphbind_core::patterns::remove_all_links(&mut s.document)?;
                s.save_as(output.ok_or("Give --output")?)?;
                println!("Removed {n} link(s).");
            } else {
                for (p, u) in glyphbind_core::patterns::web_links(&s.document) {
                    println!("page {p}\t{u}");
                }
            }
        }
        Commands::Tags { input, artifact, region, typ, output } => {
            let mut s = open(&input)?;
            if !region.is_empty() {
                for (i, r) in region.iter().enumerate() {
                    let (p, rest) = r.split_once(':').ok_or("Expected PAGE:X0,Y0,X1,Y1")?;
                    let n: Vec<f64> = rest.split(',').map(|v| v.trim().parse::<f64>()).collect::<Result<_, _>>()?;
                    if n.len() != 4 {
                        return Err("Expected PAGE:X0,Y0,X1,Y1".into());
                    }
                    let t = typ.get(i).or(typ.last()).map(String::as_str).unwrap_or("P");
                    let k = glyphbind_core::acccheck::retag_region(&mut s.document, p.parse()?, [n[0], n[1], n[2], n[3]], t)?;
                    println!("{r}: {k} piece(s) of content tagged <{t}>");
                }
                s.save_as(output.ok_or("Give --output")?)?;
                return Ok(());
            }
            if let Some(n) = artifact {
                let tree = glyphbind_core::acccheck::tag_tree(&s.document);
                let t = tree.get(n.wrapping_sub(1)).ok_or_else(|| format!("No tag {n}: there are {}", tree.len()))?;
                let k = glyphbind_core::acccheck::tag_to_artifact(&mut s.document, t.id)?;
                s.save_as(output.ok_or("Give --output")?)?;
                println!("<{}> changed to an artifact ({k} piece(s) of content)", t.typ);
                return Ok(());
            }
            let tree = glyphbind_core::acccheck::tag_tree(&s.document);
            for (i, t) in tree.iter().enumerate() {
                print!("{:>4} ", i + 1);
                println!("{}<{}>{}{}", "  ".repeat(t.depth), t.typ, t.page.map(|p| format!(" p.{p}")).unwrap_or_default(), t.alt.as_ref().map(|a| format!(" alt=\"{a}\"")).unwrap_or_default());
            }
            println!("{} tag(s)", tree.len());
        }
        Commands::Form { input, set, format, calc, order, image, prop, clear, output } => {
            use glyphbind_core::formcalc::{self as fc, Calculation, Format};
            let mut s = open(&input)?;
            if clear {
                println!("Cleared {} field(s).", glyphbind_core::forms::clear_form(&mut s.document)?);
            }
            let split = |a: &str| a.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).ok_or_else(|| format!("Expected NAME=VALUE, got {a}"));
            for a in &format {
                let (name, v) = split(a)?;
                let mut parts = v.splitn(3, ':');
                let f = match parts.next().unwrap_or("").to_lowercase().as_str() {
                    "number" => Format::Number { decimals: parts.next().and_then(|d| d.parse().ok()).unwrap_or(2), separator: true, currency: parts.next().unwrap_or("").to_string() },
                    "percent" => Format::Percent { decimals: parts.next().and_then(|d| d.parse().ok()).unwrap_or(2) },
                    "date" => Format::Date(v.split_once(':').map(|x| x.1.to_string()).unwrap_or_else(|| "dd/mm/yyyy".into())),
                    "none" => Format::None,
                    o => return Err(format!("Unknown format {o}: number, percent, date or none").into()),
                };
                fc::set_format(&mut s.document, &name, &f)?;
            }
            for a in &calc {
                let (name, v) = split(a)?;
                let c = match v.split_once(':') {
                    _ if v.eq_ignore_ascii_case("none") => None,
                    Some((k, e)) if k.eq_ignore_ascii_case("expr") => Some(Calculation::Expression(e.to_string())),
                    Some((op, list)) => Some(Calculation::Simple { op: op.to_uppercase(), fields: list.split(',').map(|x| x.trim().to_string()).collect() }),
                    None => return Err(format!("Expected NAME=SUM:a,b or NAME=expr:..., got {a}").into()),
                };
                fc::set_calculation(&mut s.document, &name, c.as_ref())?;
            }
            if !order.is_empty() {
                fc::set_calculation_order(&mut s.document, &order)?;
            }
            for a in &set {
                let (name, v) = split(a)?;
                let f = glyphbind_core::forms::list_fields(&s.document).into_iter().find(|f| f.name == name).ok_or_else(|| format!("No field called {name}"))?;
                glyphbind_core::forms::set_field_value(&mut s.document, &f, &v)?;
            }
            for a in &image {
                let (name, path) = split(a)?;
                fc::set_button_image(&mut s.document, &name, &std::fs::read(&path)?)?;
            }
            for a in &prop {
                let (name, kv) = split(a)?;
                let (k, v) = kv.split_once(':').ok_or_else(|| format!("Expected NAME=KEY:VALUE, got {a}"))?;
                let f = glyphbind_core::forms::list_fields(&s.document).into_iter().find(|f| f.name == name).ok_or_else(|| format!("No field called {name}"))?;
                let mut p = glyphbind_core::forms::field_props(&s.document, &f);
                let yes = matches!(v.to_lowercase().as_str(), "yes" | "true" | "1" | "on");
                let colour = |v: &str| -> Result<Option<[f32; 3]>, String> {
                    if v.eq_ignore_ascii_case("none") {
                        return Ok(None);
                    }
                    let h = u32::from_str_radix(v.trim_start_matches('#'), 16).map_err(|_| format!("Colour as #RRGGBB or none, got {v}"))?;
                    Ok(Some([((h >> 16) & 255) as f32 / 255.0, ((h >> 8) & 255) as f32 / 255.0, (h & 255) as f32 / 255.0]))
                };
                match k.to_lowercase().as_str() {
                    "tooltip" => p.tooltip = v.to_string(),
                    "readonly" => p.read_only = yes,
                    "required" => p.required = yes,
                    "multiline" => p.multiline = yes,
                    "maxlen" => p.max_len = v.parse()?,
                    "align" => p.align = match v.to_lowercase().as_str() { "centre" | "center" => 1, "right" => 2, _ => 0 },
                    "size" => p.font_size = v.parse()?,
                    "border" => p.border = colour(v)?,
                    "fill" => p.fill = colour(v)?,
                    "default" => p.default = v.to_string(),
                    other => return Err(format!("Unknown property {other}").into()),
                }
                glyphbind_core::forms::set_field_props(&mut s.document, &f, &p)?;
            }
            fc::recalculate(&mut s.document)?;
            for f in glyphbind_core::forms::list_fields(&s.document) {
                let fmt = match fc::field_format(&s.document, f.id) {
                    Format::None => String::new(),
                    other => format!("  [{other:?}]"),
                };
                let c = fc::calculation(&s.document, f.id).map(|c| format!("  = {c:?}")).unwrap_or_default();
                println!("{}\t{:?}\t{}{fmt}{c}", f.name, f.kind, f.value);
            }
            let order = fc::calculation_order(&s.document);
            if !order.is_empty() {
                println!("Calculation order: {}", order.join(", "));
            }
            if let Some(out) = output {
                s.save_as(&out)?;
            }
        }
        Commands::Js { input, run, file, list, add, remove, field, output } => {
            use glyphbind_core::{formcalc, js};
            let mut s = open(&input)?;
            for a in &add {
                let (name, path) = a.split_once('=').ok_or("Expected NAME=FILE.js")?;
                js::set_document_script(&mut s.document, name, &std::fs::read_to_string(path)?)?;
            }
            for n in &remove {
                js::set_document_script(&mut s.document, n, "")?;
            }
            for a in &field {
                let (name, rest) = a.split_once('=').ok_or("Expected NAME=C|K|V|F:FILE.js")?;
                let (kind, path) = rest.split_once(':').ok_or("Expected NAME=C|K|V|F:FILE.js")?;
                let src = std::fs::read_to_string(path)?;
                match kind {
                    "C" => formcalc::set_custom_calculation(&mut s.document, name, &src)?,
                    k => formcalc::set_custom_script(&mut s.document, name, k, &src)?,
                }
            }
            if list {
                for (n, src) in js::document_scripts(&s.document) {
                    println!("== {n}\n{src}");
                }
            }
            let code = match (&run, &file) {
                (Some(c), _) => Some(c.clone()),
                (None, Some(f)) => Some(std::fs::read_to_string(f)?),
                _ => None,
            };
            if let Some(code) = code {
                let r = js::console(&mut s.document, &code)?;
                for l in r.log.iter().chain(r.alerts.iter()) {
                    println!("{l}");
                }
                if !r.result.is_empty() {
                    println!("{}", r.result);
                }
            }
            formcalc::recalculate(&mut s.document)?;
            if let Some(out) = output {
                s.save_as(&out)?;
            }
        }
        Commands::Geo { input, at, find, distance, register, corners, output } => {
            use glyphbind_core::geo;
            let mut s = open(&input)?;
            let page_xy = |v: &str| -> Result<(u32, Vec<f64>), String> {
                let (p, rest) = v.split_once(':').ok_or("Expected PAGE:X,Y")?;
                let nums: Vec<f64> = rest.split(',').map(|n| n.trim().parse::<f64>().map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
                Ok((p.trim().parse().map_err(|_| "bad page")?, nums))
            };
            if let (Some(r), Some(c)) = (&register, &corners) {
                let (page, n) = page_xy(r)?;
                let (tl, br) = c.split_once(';').ok_or("Expected TOP-LEFT;BOTTOM-RIGHT")?;
                let (tl, br) = (geo::parse_lat_lon(tl).ok_or("Bad top-left")?, geo::parse_lat_lon(br).ok_or("Bad bottom-right")?);
                if n.len() != 4 {
                    return Err("Expected PAGE:X0,Y0,X1,Y1".into());
                }
                geo::register_map(&mut s.document, page, [n[0], n[1], n[2], n[3]], [tl, (tl.0, br.1), br, (br.0, tl.1)], "Map")?;
                s.save_as(output.as_ref().ok_or("Give --output")?)?;
            }
            for m in geo::geo_maps(&s.document) {
                let (a, b) = (m.to_geo(m.bbox[0], m.bbox[3]), m.to_geo(m.bbox[2], m.bbox[1]));
                println!("page {}\t{}\t[{:.1} {:.1} {:.1} {:.1}]\t{} to {}", m.page, m.name, m.bbox[0], m.bbox[1], m.bbox[2], m.bbox[3], geo::format_lat_lon(a.0, a.1), geo::format_lat_lon(b.0, b.1));
            }
            if let Some(v) = &at {
                let (page, n) = page_xy(v)?;
                let m = geo::map_at(&s.document, page, n[0], n[1]).ok_or("That point is not on a map")?;
                let (lat, lon) = m.to_geo(n[0], n[1]);
                println!("{}", geo::format_lat_lon(lat, lon));
            }
            if let Some(v) = &find {
                let (lat, lon) = geo::parse_lat_lon(v).ok_or("Bad location")?;
                let hit = geo::geo_maps(&s.document).into_iter().find_map(|m| m.to_page(lat, lon).filter(|p| m.contains(p.0, p.1)).map(|p| (m.page, p)));
                match hit {
                    Some((p, (x, y))) => println!("page {p} at {x:.1}, {y:.1}"),
                    None => println!("Not on any map"),
                }
            }
            if let Some(v) = &distance {
                let (a, b) = v.split_once(';').ok_or("Expected LAT,LON;LAT,LON")?;
                let d = geo::geodesic_distance(geo::parse_lat_lon(a).ok_or("Bad first point")?, geo::parse_lat_lon(b).ok_or("Bad second point")?);
                println!("{:.3} km", d / 1000.0);
            }
        }
        Commands::SignedVersion { input, signature, clear, output } => {
            if clear {
                let mut s = open(&input)?;
                let n = glyphbind_core::sign::clear_signatures(&mut s.document)?;
                s.save_as(&output)?;
                println!("Cleared {n} signature(s).");
            } else {
                let file = std::fs::read(&input)?;
                let sigs = glyphbind_core::sign::verify_signatures(&file);
                let st = sigs.get(signature.wrapping_sub(1)).ok_or_else(|| format!("No signature {signature}: the file has {}", sigs.len()))?;
                std::fs::write(&output, glyphbind_core::sign::signed_version(&file, st).ok_or("No signed version")?)?;
                println!("Signed version by {} ({} bytes of {}).", st.signer, st.signed_end, file.len());
            }
        }
        Commands::RecognizeFields { input, output, pages } => {
            let mut s = open(&input)?;
            let total = s.document.get_pages().len() as u32;
            let list = match &pages {
                Some(r) => glyphbind_core::pages::parse_page_ranges(r, total)?,
                None => (1..=total).collect(),
            };
            let made = glyphbind_core::fieldrec::recognize_fields(&mut s.document, &list)?;
            for n in &made {
                println!("{n}");
            }
            s.save_as(&output)?;
            eprintln!("{} field(s) created", made.len());
        }
        Commands::WebCapture { url, output, levels, max, any_site } => {
            for u in glyphbind_core::create::web_capture(&url, levels, !any_site, max, &output)? {
                println!("{u}");
            }
        }
        Commands::FromXps { input, output } => {
            let mut doc = glyphbind_core::xps::xps_to_pdf(&std::fs::read(&input)?)?;
            doc.save(&output)?;
            println!("Wrote {} ({} page(s))", output.display(), doc.get_pages().len());
        }
        Commands::FromOffice { input, output } => {
            glyphbind_core::create::office_to_pdf(&input, &output)?;
            println!("Wrote {}", output.display());
        }
        Commands::OfficeAddin { remove } => {
            use glyphbind_core::officeaddin as addin;
            if remove {
                addin::remove_from_office()?;
            } else {
                addin::add_to_office(&addin::addin_dll().ok_or("The Office add-in (office\\GlyphbindOffice.dll) is not beside this program")?)?;
            }
            println!("{} Restart Word, Excel and PowerPoint.", if remove { "Removed the Glyphbind tab." } else { "Added the Glyphbind tab." });
        }
        Commands::Printer { remove } => {
            glyphbind_core::officeaddin::set_printer(!remove)?;
            println!("{} the {} printer.", if remove { "Removed" } else { "Added" }, glyphbind_core::officeaddin::PRINTER);
        }
        Commands::Boxes { input, set, pages, output } => {
            let mut s = open(&input)?;
            let total = s.document.get_pages().len() as u32;
            let list = match &pages {
                Some(r) => glyphbind_core::pages::parse_page_ranges(r, total)?,
                None => (1..=total).collect(),
            };
            for a in &set {
                let (name, m) = a.split_once('=').ok_or("Expected BOX=LEFT,BOTTOM,RIGHT,TOP")?;
                let v: Vec<f64> = m.split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>()?;
                if v.len() != 4 {
                    return Err("Give four margins: LEFT,BOTTOM,RIGHT,TOP".into());
                }
                glyphbind_core::production::set_page_box(&mut s.document, &list, name, [v[0], v[1], v[2], v[3]])?;
            }
            for p in &list {
                let b: Vec<String> = glyphbind_core::production::page_boxes(&s.document, *p).into_iter().map(|(n, r)| format!("{n} [{:.1} {:.1} {:.1} {:.1}]", r[0], r[1], r[2], r[3])).collect();
                println!("page {p}	{}", b.join("  "));
            }
            if !set.is_empty() {
                s.save_as(output.ok_or("Give --output")?)?;
            }
        }
        Commands::Comments { input, export, import, output } => {
            let mut s = open(&input)?;
            if let Some(f) = &import {
                let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                let n = if ext == "xfdf" {
                    glyphbind_core::review::import_comments_xfdf(&mut s.document, &std::fs::read_to_string(f)?)?.0
                } else if ext == "fdf" {
                    glyphbind_core::annotations::import_comments_fdf(&mut s.document, &std::fs::read(f)?)?
                } else {
                    glyphbind_core::annotations::import_comments(&mut s.document, &open(f)?.document)?
                };
                s.save_as(output.as_ref().ok_or("Give --output")?)?;
                println!("Imported {n} comment(s).");
            }
            if let Some(f) = &export {
                let name = input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                let title = input.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match ext.as_str() {
                    "xfdf" => std::fs::write(f, glyphbind_core::review::export_comments_xfdf(&s.document, &name))?,
                    "md" => {
                        // With glyphbind:// links back to the pages (Obsidian and other note programs).
                        let abs = std::path::absolute(&input).unwrap_or_else(|_| input.clone());
                        std::fs::write(f, glyphbind_core::review::comments_markdown_linked(&s.document, &title, glyphbind_core::review::GroupBy::Page, Some(&abs)))?
                    }
                    "tsv" => std::fs::write(f, glyphbind_core::review::comments_tsv(&s.document))?,
                    "csv" => std::fs::write(f, glyphbind_core::annotations::comments_csv(&s.document))?,
                    _ => std::fs::write(f, glyphbind_core::annotations::export_comments_fdf(&s.document, &name)?)?,
                }
                println!("Wrote {}", f.display());
            }
        }
        Commands::Transition { input, output, style, seconds, direction, advance, pages } => {
            let mut s = open(&input)?;
            let total = s.document.get_pages().len() as u32;
            let list = match &pages {
                Some(r) => glyphbind_core::pages::parse_page_ranges(r, total)?,
                None => (1..=total).collect(),
            };
            let style = glyphbind_core::pages::TRANSITIONS.iter().find(|(c, n)| c.eq_ignore_ascii_case(&style) || n.eq_ignore_ascii_case(&style)).map(|(c, _)| c.to_string()).ok_or_else(|| format!("Unknown transition {style}"))?;
            let t = glyphbind_core::pages::Transition { style, duration: seconds, direction, advance, ..Default::default() };
            let n = glyphbind_core::pages::set_transition(&mut s.document, &list, Some(&t))?;
            s.save_as(&output)?;
            println!("Transition set on {n} page(s).");
        }
        Commands::CleanLinks { input, output } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::outline::clean_links(&mut s.document)?;
            s.save_as(&output)?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        Commands::ContentAudit { input } => {
            let s = open(&input)?;
            for u in glyphbind_core::production::content_audit(&s.document) {
                println!("{:<6} {:<28} {}", u.operator, u.description, u.count);
            }
        }
        Commands::CommentsSummary { input, output } => {
            let s = open(&input)?;
            let title = input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut d = glyphbind_core::annotations::comment_summary(&s.document, &title)?;
            std::fs::write(&output, glyphbind_core::save_bytes(&mut d, true)?)?;
            println!("Wrote {}", output.display());
        }
        Commands::DuplicateField { input, output, name, pages } => {
            let mut s = open(&input)?;
            let total = s.document.get_pages().len() as u32;
            let list = match &pages {
                Some(r) => glyphbind_core::pages::parse_page_ranges(r, total)?,
                None => (1..=total).collect(),
            };
            let n = glyphbind_core::forms::duplicate_field(&mut s.document, &name, &list)?;
            s.save_as(&output)?;
            println!("Added {n} copy(ies) of \"{name}\".");
        }
        Commands::SpotsToProcess { input, output } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::colour::spots_to_process(&mut s.document)?;
            s.save_as(&output)?;
            println!("Converted {} spot colour(s) ({}) in {} content stream(s).", r.inks.len(), r.inks.join(", "), r.streams);
        }
        Commands::Images { input, folder } => {
            let s = open(&input)?;
            std::fs::create_dir_all(&folder)?;
            let mut seen = std::collections::HashSet::new();
            let (mut saved, mut failed) = (0, Vec::new());
            for p in 1..=s.document.get_pages().len() as u32 {
                for img in glyphbind_core::media::page_images(&s.document, p).unwrap_or_default() {
                    let Some(id) = img.id.filter(|id| seen.insert(*id)) else { continue };
                    match glyphbind_core::media::extract_image(&s.document, id) {
                        Ok((bytes, ext)) => {
                            std::fs::write(folder.join(format!("p{p:03}_{}.{ext}", id.0)), bytes)?;
                            saved += 1;
                        }
                        Err(e) => failed.push(format!("page {p}, object {}: {e}", id.0)),
                    }
                }
            }
            println!("Saved {saved} image(s) to {}.", folder.display());
            for f in &failed {
                println!("  not saved: {f}");
            }
        }
        Commands::SplitBy { input, folder, every, size_mb, bookmarks } => {
            let by = match (every, size_mb, bookmarks) {
                (Some(n), None, false) => glyphbind_core::pages::SplitBy::Pages(n),
                (None, Some(mb), false) => glyphbind_core::pages::SplitBy::Size((mb * 1_048_576.0) as u64),
                (None, None, true) => glyphbind_core::pages::SplitBy::Bookmarks,
                _ => return Err("Give one of --every N, --size-mb X or --bookmarks".into()),
            };
            let s = open(&input)?;
            std::fs::create_dir_all(&folder)?;
            let stem = input.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let parts = glyphbind_core::pages::split_by(&s.document, by)?;
            for (name, mut d) in parts.iter().cloned() {
                d.save(folder.join(format!("{stem}_{name}.pdf")))?;
                println!("{stem}_{name}.pdf: {} page(s)", d.get_pages().len());
            }
            println!("Wrote {} file(s).", parts.len());
        }
        Commands::Impose { input, output, n_up, booklet, poster, tile, overlap, border } => {
            let s = open(&input)?;
            use glyphbind_core::impose;
            let mut doc = match (n_up, booklet, poster) {
                (Some(g), false, None) => {
                    let (c, r) = g.to_lowercase().split_once('x').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))).ok_or("Write the grid as COLSxROWS, e.g. 2x2")?;
                    impose::n_up(&s.document, c, r, None, border)?
                }
                (None, true, None) => impose::booklet(&s.document)?,
                (None, false, Some(pc)) => {
                    let t = if tile.eq_ignore_ascii_case("letter") { (612.0, 792.0) } else { (595.28, 841.89) };
                    impose::poster(&s.document, pc / 100.0, t, overlap)?
                }
                _ => return Err("Give one of --n-up COLSxROWS, --booklet or --poster PERCENT".into()),
            };
            doc.save(&output)?;
            println!("Wrote {} sheet(s) to {}.", doc.get_pages().len(), output.display());
        }
        Commands::Doctor { json } => {
            let checks = glyphbind_core::doctor::run();
            if json {
                println!("{}", serde_json::to_string_pretty(&checks)?);
            } else {
                println!("{}", glyphbind_core::doctor::report(&checks));
            }
            if checks.iter().any(|c| !c.ok && (c.name == "Page renderer" || c.name == "JavaScript engine")) {
                std::process::exit(1);
            }
        }
        Commands::Watch { folder, out_dir, recipe, action, once } => {
            use glyphbind_core::batch::{parse_recipe, Watch, BUILTIN_RECIPES};
            let steps = match (recipe, action) {
                (_, Some(a)) => parse_recipe(BUILTIN_RECIPES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(a.trim())).ok_or_else(|| format!("No action called {a}"))?.2)?,
                (Some(r), None) => parse_recipe(&std::fs::read_to_string(&r)?)?,
                (None, None) => return Err("Give --recipe FILE or --action NAME".into()),
            };
            std::fs::create_dir_all(&out_dir)?;
            let mut w = Watch::default();
            println!("Watching {} → {} (Ctrl+C stops)", folder.display(), out_dir.display());
            loop {
                for item in w.scan(&folder, &steps, &out_dir) {
                    match (&item.output, &item.error) {
                        (Some(o), _) => println!("ok    {} → {}", item.input.display(), o.display()),
                        (None, e) => println!("FAIL  {}: {}", item.input.display(), e.clone().unwrap_or_default()),
                    }
                }
                if once && w.scan(&folder, &steps, &out_dir).is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(if once { 1 } else { 3 }));
            }
        }
        Commands::BlankPages { input, output, ink } => {
            let mut s = open(&input)?;
            let gone = glyphbind_core::pagetools::remove_blank_pages(&mut s.document, ink)?;
            s.save_as(&output)?;
            println!("Removed {} blank page(s): {:?}", gone.len(), gone);
        }
        Commands::AutoRotate { input, output } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::pagetools::auto_rotate(&mut s.document)?;
            s.save_as(&output)?;
            for (p, d) in &r {
                println!("page {p}: turned {d}°");
            }
            println!("{} page(s) turned.", r.len());
        }
        Commands::SplitSeparators { input, folder, marker, blank } => {
            let s = open(&input)?;
            std::fs::create_dir_all(&folder)?;
            let stem = input.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let parts = glyphbind_core::pagetools::split_at_separators(&s.document, &marker, blank)?;
            for (i, mut d) in parts.into_iter().enumerate() {
                let p = folder.join(format!("{stem}_part{:03}.pdf", i + 1));
                d.save(&p)?;
                println!("{}: {} page(s)", p.display(), d.get_pages().len());
            }
        }
        Commands::SplitGrid { input, output, grid } => {
            let (c, r) = grid.to_lowercase().split_once('x').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))).ok_or("Write the grid as COLSxROWS, e.g. 2x1")?;
            let mut d = glyphbind_core::pagetools::split_grid(&open(&input)?.document, c, r)?;
            d.save(&output)?;
            println!("{} page(s).", d.get_pages().len());
        }
        Commands::LongPage { input, output } => {
            glyphbind_core::pagetools::single_long_page(&open(&input)?.document)?.save(&output)?;
            println!("Wrote one long page.");
        }
        Commands::ScalePaper { input, output, paper } => {
            let mm = |v: f64| v * 72.0 / 25.4;
            let size = match paper.to_lowercase().as_str() {
                "a4" => (mm(210.0), mm(297.0)),
                "a3" => (mm(297.0), mm(420.0)),
                "a5" => (mm(148.0), mm(210.0)),
                "letter" => (612.0, 792.0),
                "legal" => (612.0, 1008.0),
                other => other.split_once('x').and_then(|(a, b)| Some((mm(a.trim().parse().ok()?), mm(b.trim().parse().ok()?)))).ok_or("Paper: a4, a3, a5, letter, legal or WxH in mm")?,
            };
            glyphbind_core::pagetools::scale_to_paper(&open(&input)?.document, size)?.save(&output)?;
            println!("Scaled to {:.0} × {:.0} pt.", size.0, size.1);
        }
        Commands::ToPdf { input, output } => {
            glyphbind_core::convertin::file_to_pdf(&input, &output)?;
            println!("Wrote {}.", output.display());
        }
        Commands::Export { input, output, dpi, seconds, height } => {
            let s = open(&input)?;
            let ext = output.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let pages: Vec<u32> = (1..=s.document.get_pages().len() as u32).collect();
            let bytes = match ext.as_str() {
                "cbz" => glyphbind_core::convertin::pdf_to_cbz(&glyphbind_core::render::RenderSnapshot::from_document(&s.document)?, &pages, dpi)?,
                "epub" => glyphbind_core::convertin::pdf_to_epub(&s.document, &input.file_stem().unwrap_or_default().to_string_lossy())?,
                "avi" => glyphbind_core::convertin::pdf_to_video(&glyphbind_core::render::RenderSnapshot::from_document(&s.document)?, &pages, seconds, height)?,
                _ => return Err("Output must end in .cbz, .epub or .avi".into()),
            };
            std::fs::write(&output, bytes)?;
            println!("Wrote {}.", output.display());
        }
        Commands::Overlay { input, overlay, output, under, repeat } => {
            let mut s = open(&input)?;
            let n = glyphbind_core::edittools::overlay_pdf(&mut s.document, &open(&overlay)?.document, !under, repeat)?;
            s.save_as(&output)?;
            println!("Overlaid {n} page(s).");
        }
        Commands::Recolour { input, output, invert, text, background } => {
            let rgb = |h: &str| -> Result<[f32; 3], String> {
                let h = h.trim_start_matches('#');
                let v = u32::from_str_radix(h, 16).map_err(|_| format!("Colour {h}: use #RRGGBB"))?;
                Ok([((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0])
            };
            let mut s = open(&input)?;
            if invert {
                glyphbind_core::edittools::invert_colours(&mut s.document)?;
            } else {
                glyphbind_core::edittools::recolour(&mut s.document, rgb(&text)?, rgb(&background)?)?;
            }
            s.save_as(&output)?;
            println!("Recoloured.");
        }
        Commands::RemoveImages { input, output } => {
            let mut s = open(&input)?;
            let n = glyphbind_core::edittools::remove_all_images(&mut s.document)?;
            s.save_as(&output)?;
            println!("Removed {n} picture(s).");
        }
        Commands::ScanLook { input, output, dpi } => {
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(7);
            glyphbind_core::edittools::scanner_effect(&open(&input)?.document, dpi, seed)?.save(&output)?;
            println!("Wrote {}.", output.display());
        }
        Commands::UnlockFields { input, output } => {
            let mut s = open(&input)?;
            let n = glyphbind_core::edittools::unlock_fields(&mut s.document)?;
            s.save_as(&output)?;
            println!("Unlocked {n} field(s).");
        }
        Commands::Uncompress { input, output } => {
            let mut s = open(&input)?;
            let n = glyphbind_core::edittools::uncompress(&mut s.document);
            s.document.save(&output)?;
            println!("Uncompressed {n} stream(s).");
        }
        Commands::Repair { input, output } => {
            let (mut d, repaired) = glyphbind_core::edittools::repair(&std::fs::read(&input)?)?;
            d.save(&output)?;
            match repaired {
                true => println!("{} {}.", input.display(), glyphbind_core::edittools::repair_note(&d)),
                false => println!("The file was readable; {} page(s) saved.", d.get_pages().len()),
            }
        }
        Commands::ExtractPhotos { input, folder, page, dpi } => {
            let s = open(&input)?;
            let snap = glyphbind_core::render::RenderSnapshot::from_document(&s.document)?;
            let photos = glyphbind_core::edittools::extract_photos(&snap, page, dpi)?;
            std::fs::create_dir_all(&folder)?;
            for (i, png) in photos.iter().enumerate() {
                std::fs::write(folder.join(format!("photo{:02}.png", i + 1)), png)?;
            }
            println!("Saved {} photo(s).", photos.len());
        }
        Commands::Rename { input, apply } => {
            let name = glyphbind_core::edittools::suggested_name(&open(&input)?.document).ok_or("No title found")?;
            let target = input.with_file_name(format!("{name}.pdf"));
            if apply {
                if target.exists() {
                    return Err(format!("{} already exists", target.display()).into());
                }
                std::fs::rename(&input, &target)?;
                println!("Renamed to {}", target.display());
            } else {
                println!("{name}.pdf");
            }
        }
        Commands::Timestamp { input, output, server } => {
            let stamped = glyphbind_core::sign::timestamp_document(&std::fs::read(&input)?, &server)?;
            std::fs::write(&output, stamped)?;
            println!("Timestamped by {server}.");
        }
        Commands::StoreIds => {
            for id in glyphbind_core::winstore::list_store_ids()? {
                println!("{}\t(issued by {}, expires {})", id.name, id.issuer, id.expires);
            }
        }
        Commands::PdfaCheck { input } => {
            let p = glyphbind_core::standards::check_pdfa(&open(&input)?.document);
            if p.is_empty() {
                println!("Passes the PDF/A-2b checks.");
            } else {
                for x in &p {
                    println!("✖ {x}");
                }
                std::process::exit(1);
            }
        }
        Commands::Template { input, list, make, name, spawn, after, remove, output } => {
            use glyphbind_core::acrotools as at;
            let mut s = open(&input)?;
            let mut changed = false;
            if let Some(p) = make {
                at::make_template(&mut s.document, p, name.as_deref().ok_or("Give --name")?)?;
                changed = true;
            }
            if let Some(n) = spawn {
                println!("Added page {}.", at::spawn_template(&mut s.document, &n, after)?);
                changed = true;
            }
            if let Some(n) = remove {
                at::remove_template(&mut s.document, &n)?;
                changed = true;
            }
            if list || !changed {
                for t in at::list_templates(&s.document) {
                    println!("{t}");
                }
            }
            if changed {
                s.save_as(output.as_ref().ok_or("Give --output")?)?;
            }
        }
        Commands::ImportLayer { input, other, output, page, from_page, layer } => {
            let mut s = open(&input)?;
            glyphbind_core::acrotools::import_as_layer(&mut s.document, page, &open(&other)?.document, from_page, &layer)?;
            s.save_as(&output)?;
            println!("Added layer \"{layer}\" on page {page}.");
        }
        Commands::Discard { input, output } => {
            let mut s = open(&input)?;
            let r = glyphbind_core::acrotools::discard_extras(&mut s.document);
            let n = glyphbind_core::acrotools::remove_covered_images(&mut s.document)?;
            s.save_as(&output)?;
            println!("Discarded {} thumbnail(s), {} alternate image(s), {} object data, {} hidden picture(s).", r.thumbnails, r.alternate_images, r.object_data, n);
        }
        Commands::ReviewReport { input } => {
            let s = open(&input)?;
            let title = input.file_stem().map(|t| t.to_string_lossy().into_owned()).unwrap_or_default();
            print!("{}", glyphbind_core::peerreview::reviewer_report(&s.document, &title));
        }
        Commands::CheckRefs { input, online } => {
            let s = open(&input)?;
            for i in glyphbind_core::peerreview::check_references(&s.document, online)? {
                println!("{} (p. {}): {}", i.what, i.page, i.problem);
            }
        }
        Commands::CheckManuscript { input } => {
            let s = open(&input)?;
            for i in glyphbind_core::peerreview::check_manuscript(&s.document) {
                println!("{} (p. {}): {}", i.what, i.page, i.problem);
            }
        }
        Commands::RefsBibtex { input, online } => {
            let s = open(&input)?;
            print!("{}", glyphbind_core::peerreview::references_bibtex(&s.document, online)?);
        }
        Commands::LineNumbers { input, page } => {
            let s = open(&input)?;
            println!("{}", serde_json::to_string(&glyphbind_core::peerreview::line_numbers(&s.document, page))?);
        }
        Commands::Transparency { input } => {
            let s = open(&input)?;
            let mut out = Vec::new();
            for p in 1..=s.document.get_pages().len() as u32 {
                let (boxes, other) = glyphbind_core::acrotools::transparency_areas(&s.document, p)?;
                if !boxes.is_empty() || other {
                    out.push(serde_json::json!({ "page": p, "transparent_pictures": boxes, "other_transparency": other }));
                }
            }
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Commands::Synctex { input, forward, inverse } => {
            let st = glyphbind_core::synctex::SyncTex::for_pdf(&input)?;
            if let Some(f) = forward {
                let (file, line) = f.rsplit_once(':').and_then(|(a, b)| Some((a.to_string(), b.parse::<u32>().ok()?))).ok_or("Write FILE.tex:LINE")?;
                let (page, b) = st.forward(std::path::Path::new(&file), line).ok_or("That line is not in this PDF")?;
                println!("page {page}  box {:.1},{:.1} – {:.1},{:.1} pt from the top-left", b[0], b[1], b[2], b[3]);
            }
            if let Some(q) = inverse {
                let v: Vec<f64> = q.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                let [p, x, y] = v[..] else { return Err("Write PAGE,X,Y".into()) };
                let (file, line) = st.inverse(p as u32, x, y).ok_or("No source line there")?;
                println!("{}:{line}", file.display());
            }
        }
        Commands::PluginCheck { input, dir } => {
            let s = open(&input)?;
            let dir = dir.unwrap_or_else(glyphbind_core::plugins::plugins_dir);
            let mut problems = 0;
            for (name, r) in glyphbind_core::plugins::run_checks(&dir, &s.document) {
                match r {
                    Ok(p) => {
                        problems += p.len();
                        println!("{name}: {}", if p.is_empty() { "ok".to_string() } else { p.join("; ") });
                    }
                    Err(e) => println!("{name}: ✖ {e}"),
                }
            }
            if problems > 0 {
                std::process::exit(1);
            }
        }
        Commands::Inks { input } => {
            let s = open(&input)?;
            println!("{}", serde_json::to_string_pretty(&glyphbind_core::colour::spot_inks(&s.document))?);
        }
        Commands::OcrSuspects { input, below, lang, pages } => {
            let tess = glyphbind_core::ocr::engine_for(&lang)?;
            let s = open(&input)?;
            let total = s.document.get_pages().len() as u32;
            let list = match &pages {
                Some(r) => glyphbind_core::pages::parse_page_ranges(r, total)?,
                None => (1..=total).collect(),
            };
            let snap = glyphbind_core::render::RenderSnapshot::from_document(&s.document)?;
            let found = glyphbind_core::ocr::ocr_suspects(&s.document, &snap, &tess, &list, &lang, below)?;
            for f in &found {
                println!("page {}\t{:.0}%\t{}", f.page, f.confidence, f.text);
            }
            println!("{} doubtful word(s) below {below:.0}%.", found.len());
        }
        Commands::MergeForms { output, inputs } => {
            let inputs = expand(&inputs);
            let table = glyphbind_core::forms::merge_form_data(&inputs);
            let bytes = if output.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx")) {
                glyphbind_core::office::xlsx_from_sheets(&[("Form data".to_string(), table.clone())])?
            } else {
                glyphbind_core::forms::table_csv(&table).into_bytes()
            };
            std::fs::write(&output, bytes)?;
            println!("{} form(s), {} field(s) → {}", table.len() - 1, table[0].len() - 1, output.display());
        }
        Commands::Tables { input, output, pages } => {
            let s = open(&input)?;
            let list = glyphbind_core::pages::parse_page_ranges(pages.as_deref().unwrap_or(""), s.document.get_pages().len() as u32)?;
            let mut tables = glyphbind_core::tables::find_tables(&s.document, &list, pages.is_some());
            tables.extend(glyphbind_core::tables::read_pictured(&s.document, &list, &tables)?);
            tables.sort_by_key(|t| t.page);
            for (page, label) in glyphbind_core::tables::pictured(&s.document, &list, &tables) {
                eprintln!("{label} (page {page}) is a picture that could not be read");
            }
            if tables.is_empty() {
                return Err(if pages.is_some() { "No table could be read on these pages (scanned pages need OCR first)" } else { "No tables found (scanned pages need OCR first; --pages names the pages they are on)" }.into());
            }
            let ext = output.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let bytes = match ext.as_str() {
                "md" => tables.iter().map(|t| format!("### {}\n\n{}", glyphbind_core::tables::title(t), glyphbind_core::review::table_markdown(&t.grid()))).collect::<Vec<_>>().join("\n").into_bytes(),
                "tex" => tables.iter().map(|t| format!("% {}\n{}", glyphbind_core::tables::title(t), glyphbind_core::review::table_latex(&t.grid()))).collect::<Vec<_>>().join("\n").into_bytes(),
                "csv" => glyphbind_core::office::tables_csv(&tables).into_bytes(),
                "docx" => glyphbind_core::office::tables_docx(&tables)?,
                _ => glyphbind_core::office::tables_xlsx(&tables)?,
            };
            std::fs::write(&output, bytes)?;
            for t in &tables {
                println!("page {}\t{} rows x {} columns\t{}", t.page, t.rows.len(), t.columns, glyphbind_core::tables::title(t));
            }
            println!("Exported {} table(s).", tables.len());
        }
        Commands::Notes { input, output } => {
            let s = open(&input)?;
            let notes = glyphbind_core::annotations::review_notes(&s.document);
            let title = input.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if output.extension().is_some_and(|e| e.eq_ignore_ascii_case("docx")) {
                std::fs::write(&output, glyphbind_core::annotations::notes_docx(&notes, &title)?)?;
            } else {
                std::fs::write(&output, glyphbind_core::annotations::notes_markdown(&notes, &title))?;
            }
            println!("Exported {} note(s).", notes.len());
        }
        Commands::Figures { input, folder, dpi } => {
            use glyphbind_core::figures::{figures_markdown, find_figures, render_figures};
            let s = open(&input)?;
            std::fs::create_dir_all(&folder)?;
            let figs = find_figures(&s.document);
            let snap = glyphbind_core::render::RenderSnapshot::from_document(&s.document)?;
            let saved = render_figures(&s.document, &snap, &figs, dpi, |f, img| -> glyphbind_core::error::Result<String> {
                std::fs::write(folder.join(f.file_name()), img.to_png()?)?;
                Ok(f.file_name())
            });
            let files = saved.into_iter().map(Option::transpose).collect::<Result<Vec<_>, _>>()?;
            let title = input.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            std::fs::write(folder.join(format!("{title}_figures.md")), figures_markdown(&figs, &files, &title))?;
            println!("Exported {} figure(s), {} with pictures.", figs.len(), files.iter().flatten().count());
        }
        Commands::Cite { input, doi, format, rename } => {
            let doi = match doi {
                Some(d) => d,
                None => glyphbind_core::reference::document_doi(&open(&input)?.document).ok_or("No DOI found in the PDF; pass --doi")?,
            };
            let w = glyphbind_core::reference::lookup(&doi)?;
            match format {
                CiteFormat::Text => println!("{}", w.citation()),
                CiteFormat::Bibtex => print!("{}", w.bibtex()),
                CiteFormat::Ris => print!("{}", w.ris()),
            }
            if rename {
                let target = input.with_file_name(w.file_name());
                if target != input {
                    if target.exists() {
                        return Err(format!("{} already exists", target.display()).into());
                    }
                    std::fs::rename(&input, &target)?;
                    eprintln!("Renamed to {}", target.display());
                }
            }
        }
        Commands::Library { command, index } => {
            use glyphbind_core::library::{Library, Progress};
            let index = index.unwrap_or_else(default_index);
            match command {
                LibraryCmd::Index { folder } => {
                    let t = std::time::Instant::now();
                    // A folder that cannot be read must not empty the saved index.
                    std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                    let lib = Library::build(&folder, Library::load(&index), &Progress::default());
                    lib.save(&index)?;
                    println!("Indexed {} PDFs ({} pages) in {:.0} s → {}", lib.entries.len(), lib.pages(), t.elapsed().as_secs_f32(), index.display());
                }
                LibraryCmd::Search { query, limit } => {
                    let lib = Library::load(&index).ok_or("No index yet: run `glyphbind library index <folder>` first")?;
                    let hits = lib.search(&query, limit);
                    for h in &hits {
                        println!("{}\tp.{}\t{} match(es)\n    {}", h.path.display(), h.page, h.count, h.snippet);
                    }
                    eprintln!("{} file(s)", hits.len());
                }
                LibraryCmd::Duplicates => {
                    let lib = Library::load(&index).ok_or("No index yet: run `glyphbind library index <folder>` first")?;
                    for g in lib.duplicates() {
                        println!("{}:", g.reason);
                        for f in g.files {
                            println!("    {}", f.display());
                        }
                    }
                }
            }
        }
        Commands::Batch { steps, recipe, action, out_dir, inputs } => {
            use glyphbind_core::batch::{parse_recipe, Step, BUILTIN_RECIPES};
            let steps: Vec<Step> = match (recipe, action) {
                (_, Some(a)) => {
                    let (_, _, r) = BUILTIN_RECIPES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(a.trim())).ok_or_else(|| format!("No action called {a}: {}", BUILTIN_RECIPES.iter().map(|r| r.0).collect::<Vec<_>>().join(", ")))?;
                    parse_recipe(r)?
                }
                (Some(r), _) => parse_recipe(&std::fs::read_to_string(&r).map_err(|e| format!("{}: {e}", r.display()))?).map_err(|e| format!("{}: {e}", r.display()))?,
                (None, None) => steps.iter().map(|s| Step::parse(s)).collect::<Result<_, _>>()?,
            };
            let inputs = expand(&inputs);
            if inputs.is_empty() {
                return Err("No files match".into());
            }
            std::fs::create_dir_all(&out_dir)?;
            let mut failed = 0;
            for item in glyphbind_core::batch::run_batch(&inputs, &steps, &out_dir) {
                match (&item.output, &item.error) {
                    (Some(o), _) => println!("ok    {} → {}", item.input.display(), o.display()),
                    (None, e) => {
                        failed += 1;
                        println!("FAIL  {}: {}", item.input.display(), e.clone().unwrap_or_default());
                    }
                }
            }
            if failed > 0 {
                return Err(format!("{failed} file(s) failed").into());
            }
        }
    }
    Ok(())
}

fn report(r: &glyphbind_core::standards::PdfaReport) {
    for f in &r.fixed {
        println!("fixed: {f}");
    }
    for p in &r.problems {
        println!("problem: {p}");
    }
    if r.problems.is_empty() {
        println!("Conforms (as far as automatic checks can tell).");
    }
}
