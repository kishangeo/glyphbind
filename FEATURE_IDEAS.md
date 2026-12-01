# Glyphbind — what to add next

Author: Kishan Tiwari (kishantiwari@iitkgp.ac.in)

Based on a read-through of the workspace (about 17,200 lines of Rust in `glyphbind-core`,
`glyphbind-app` and `glyphbind-cli`, 70 tests) and the known limits recorded in the code.
The Acrobat feature list is covered in `FEATURE_GAP.md`; this file lists what would make
Glyphbind better for daily research work and as a finished application.

## 1. Research-library features (highest value for a PhD workflow)

| Idea | Why | Builds on |
|---|---|---|
| ✅ **Done — Calibrated measurement on SEM/BSE images**: click the two ends of a scale bar, type "50 µm", then measure lengths and areas (grains, veins, lamellae) in µm | The Measure tool only reports pt / mm / inches of the page | `ClickTool::Measure`, polygon tool |
| ✅ **Done — DOI → reference** (plus title search when no DOI is printed): find the DOI on page 1, fetch metadata from Crossref, show a formatted citation, copy BibTeX / RIS | Building reference lists by hand is slow | `text::page_text`, `ureq` (already a dependency) |
| ✅ **Done — Rename files from metadata**: `Author_Year_Journal_Title.pdf`, the naming already used in the Meteorites folder | Keeps a 3,000-file library consistent | the DOI lookup above |
| ✅ **Done — Export tables to Excel/CSV** | Auto-tagging already finds tables (e.g. XRD d-spacing tables); exporting them saves retyping data | `accessibility::detect_tables`, `office::to_xlsx` |
| ✅ **Done — Export figures with their captions** | Building presentations and literature notes | `media::page_images`, reading-order text |
| ✅ **Done — Export my highlights and notes** to Markdown/Word, grouped by page, with the highlighted text | Turns reading into notes | `annotations::list`, `text_in_rect` |
| ✅ **Done — Library index**: a saved full-text index of a folder, so searching thousands of PDFs is instant | Folder search re-reads every file each time and stops two folders deep | `inspect::search_folder` |
| ✅ **Done — Duplicate finder** | The survey found 38 papers stored twice and several "Combined_…" binders repeating the same papers | page-text fingerprints |
| ✅ **Done — Clickable citations**: hover "[12]" to preview reference 12, click to jump | Faster reading | reading-order text, link annotations |

## 2. Everyday application features

| Idea | Why |
|---|---|
| ✅ **Done — Remember settings**: theme, author name, OCR language, zoom, last folder | Nothing is saved between sessions today |
| ✅ **Done — Recent files** list (File menu and start screen) | Reopening papers needs the file dialog each time |
| ✅ **Done — Reopen where I left off** (page and zoom per file) | Long papers and books |
| ✅ **Done — Several documents open at once** (tabs) | Only one document can be open; comparing or copying between papers needs two windows |
| ✅ **Done (Open with; Windows needs the user to choose "Always") — Register as a PDF viewer** ("Open with", optional default app) and an installer | Double-clicking a PDF does not open Glyphbind yet |
| ✅ **Done — Night reading**: invert page colours in dark mode | Dark theme still shows white pages |
| ✅ **Done — Autosave / recovery** after a crash | Unsaved edits are lost if the app closes |
| ✅ **Done (parallel: 10 pages in 13 s instead of 48 s; 23 languages can be added from the OCR panel or `glyphbind languages add`) — Faster OCR**: recognise several pages in parallel; offer more Tesseract languages from the OCR panel | OCR runs one page at a time (~5 s per page) |

## 3. Engineering health

| Item | Detail |
|---|---|
| ✅ **Done — CLI is far behind the app** | Now 32 commands; it had 7 (inspect, merge, split, rotate, bates, sanitize, preflight). OCR, Fast Web View, PDF/A, signing, conversion and batch steps are not available from scripts |
| ✅ **Done — README is out of date** | It describes the early 5-module core and MSVC setup; the app now has ~25 modules and builds with the GNU toolchain |
| ✅ **Done — Large documents** | Measured: after an edit, a 476-page book takes ~30 ms and a 141 MB book ~170 ms (mostly in the background); undo keeps fewer copies of big files (≤ 1.5 GB) |
| ✅ **Done — UI tests** | 8 headless interface tests drive the real app with mouse and keyboard events (`crates/glyphbind-app/src/ui_tests.rs`); they found and fixed a drag bug that cut off the first letters of selections and skewed measurements |
| ✅ **Done — CI** | `.github/workflows/ci.yml` (runs once the project is on GitHub) and `check.ps1` locally |
| ✅ **Done — Render threads** | Thumbnails and the continuous view render on up to 4 threads |

## 4. Smaller limits recorded in the code

- ~~Signatures: revocation is checked through CRLs only.~~ Done: OCSP first, then the CRL (checked against a real Microsoft responder and OpenSSL).
- ~~Forms: list and combo boxes get no regenerated appearance.~~ Done: redrawn after filling.
- ~~Fonts: `.ttc` collections and `.otf` (CFF) fonts are not used for embedding.~~ Done.
- ~~Colour: gradients, patterns, inline and palette images were left unchanged by CMYK / grayscale conversion.~~ Done (mesh gradients excepted; spot colours are kept on purpose, they print as their own ink).
- ~~Release .exe opened a console window and carried a 13 MB symbol table.~~ Fixed: GUI program, stripped, with a manifest (per-monitor DPI, long paths, UTF-8, themed dialogs); 46 MB → 23 MB.
- ~~Printing went through whichever PDF program Windows had.~~ Done: Glyphbind prints with its own renderer.
- ~~OCSP answers were accepted however old.~~ Done: stale answers are refused.
- ~~Highlights and other markups did not appear in the main page view until you changed page or zoom.~~ Fixed: the page view redraws after every edit.
- ~~Inspect: PDFDocEncoding is read as Latin-1.~~ Done: full PDFDocEncoding table.
- ~~Tables: header rows are tagged as ordinary cells.~~ Done: the top row is tagged TH (row headers are not detected).
- ~~Replace paragraph could run into the text below.~~ Done: longer text is set smaller (down to 60 %) to stay in its space.
- ~~Separations were estimates only.~~ Done: separated through the installed press profile.
- ~~Undo was one step at a time.~~ Done: Edit → History jumps back or forward several steps.
- ~~Background jobs were only a spinner.~~ Done: the status bar lists running jobs with their time; batch runs can be cancelled.
- ~~Batch steps had to be picked again each time.~~ Done: recipes (one step per line) saved from the Batch tool and run with `glyphbind batch --recipe`.
- ~~Acrobat install-folder survey, second pass~~: Search & Redact patterns, links from URLs and DOIs, Fill & Sign marks, printer marks, hairline fix, space audit and initial view added; what is still missing is listed at the end of `FEATURE_GAP.md`.

## Suggested order

1. ~~Remember settings + recent files + reopen where I left off~~ (done).
2. ~~Calibrated SEM measurement~~ (done: Measure tool, per-page scale, lengths, areas, statistics, CSV).
   ~~Scale-bar auto-detection~~ (done: page-text labels, and labels read from images with Tesseract; image readings must agree twice and be a usual scale value, so misreadings are skipped rather than used; checked on 5 papers from the Meteorites folder: 7 bars found, none wrong).
3. ~~DOI → reference, BibTeX export and rename-from-metadata~~ (done: Inspect → Reference).
4. ~~Table and highlight export~~ (done: Export tool → Tables, Reading notes).
5. Tabs and file association, then the CLI and README refresh.
