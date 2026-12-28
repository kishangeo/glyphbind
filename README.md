<p align="center"><img src="assets/logo/glyphbind-wordmark.png" alt="Glyphbind" width="520"></p>

# Glyphbind

[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.24707252.svg)](https://doi.org/10.5281/zenodo.24707252)

Author: [Kishan Tiwari](https://kishangeo.github.io/) (kishantiwari@iitkgp.ac.in)

**The PDF editor built for research.** Free and open source, written in Rust, for Windows,
macOS, Linux and Android, with the same engine on the command line.

![Scale bars are found in a figure and a length is measured in µm](docs/media/measure.gif)

| Hover a citation, click, come back | Tables to Excel, Word or CSV |
|---|---|
| ![A citation shows its references and opens the list](docs/media/citations.gif) | ![The tables of a paper are found and previewed](docs/media/tables.gif) |

<sub>Paper shown: Tiwari K, Ghosh S, Miyahara M, Ray D (2025) [*Progress in Earth and Planetary Science* 12:81](https://doi.org/10.1186/s40645-025-00721-7), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).</sub>

## Quick start

1. Download it for your system from <https://glyphbind.vercel.app> or the
   [Releases page](https://github.com/kishangeo/glyphbind/releases/latest). There is no account.
2. Open a paper and rest the pointer on a citation.
3. Try **Measure → Find scale bar** on a micrograph, or **Export → Export tables**.

## Why Glyphbind

Most PDF editors are made for contracts and forms. Glyphbind is made for the way researchers
read, review and write:

- **Reads papers the way you do.** Hover a citation such as [12] to see the reference, click
  to jump to it. Text is copied in reading order across columns. The DOI on page 1 becomes a
  formatted citation, BibTeX or RIS, and files can be renamed to
  `Author_Year_Journal_Title.pdf`.
- **Searches your whole library at once.** Index a folder of thousands of PDFs (or Zotero's)
  and search all of them in under a second, even by value and year
  (`ringwoodite 20-25 GPa year:2010-2024`). A literature map shows which of your papers cite
  which, and the cited papers missing from your folder. Ask questions answered from your own
  pages (local AI, with sources). Find duplicates, including papers inside combined binders.
- **Measures micrographs.** It finds the scale bar on SEM and BSE images, then measures
  lengths and areas in µm, counts grains and saves the statistics as CSV.
- **Helps you review and revise.** Check a reference list for unknown DOIs and retracted
  papers, and a manuscript for missing captions, figures out of order, undefined
  abbreviations and units written two ways. Compare versions line by line, read exact data
  out of vector plots (axes found automatically), and jump between LaTeX and the PDF with SyncTeX.
- **Fits your tools.** Send references to Zotero, keep reading notes in an Obsidian folder,
  export highlights, tables and figures.
- **Private enough for peer review.** No account, no telemetry, no cloud; the optional AI runs
  on your own computer. Offline mode (or the `offline-only` build) blocks every connection.
- **And everything you use Acrobat for**: editing, comments, forms, real redaction,
  certificate signatures with time stamps, OCR, PDF/A and PDF/X, accessibility tagging.

## Download

**Website and downloads: https://glyphbind.vercel.app**

Installers for Windows (x64 and ARM), macOS (Apple Silicon and Intel) and Linux (AppImage,
.deb, tar.gz) are on the Releases page. How releases and the download website (Vercel) are
made: [packaging/README.md](packaging/README.md).

## What it does

| Area | Features |
|---|---|
| **Read** | Single, continuous and two-page views; tabs; select and copy text in reading order (multi-column aware); search; night reading; read aloud; clickable citations (hover shows the reference, click jumps to it) |
| **Library** | Full-text index of a whole folder tree or Zotero's PDFs (3,000+ PDFs searched in well under a second); search by value range and year; literature map (who cites whom, cited papers missing); ask your library (local AI); duplicate finder (identical files, same DOI or text, papers contained in binders) |
| **References** | DOI read from the paper (or title search on Crossref); citation (APA, Nature, Elsevier, Vancouver), BibTeX and RIS; send to Zotero; rename files to `Author_Year_Journal_Title.pdf`; fill document properties; reference-list check (uncited, unknown DOIs, retractions) and manuscript check (captions, figure order, abbreviations, units) |
| **Measure** | Find scale bars automatically (label in the text or read from the image) or calibrate by hand, then measure lengths and areas on SEM/BSE images; statistics and CSV for grain sizes; overlay maps on micrographs and line them up from two features; data out of plots (vector curves read exactly with axes found automatically, or clicked points) |
| **Organize** | Reorder by dragging thumbnails, rotate, delete, insert, extract, split (by pages, size or bookmarks), merge, crop, page labels, Bates numbers, print layouts (pages per sheet, booklet, poster) |
| **Edit** | Replace text and whole paragraphs (in the document's own font where possible), move/replace images, add text, images, links, video and sound, watermarks, headers and footers |
| **Comment** | Notes, highlights, underline, strike-out, drawing, shapes, clouds, callouts, stamps, replies; merge reviewers' comments; flatten |
| **Forms and signatures** | Fill and create fields (text, check box, radio, list, date, image, QR barcode), number / percent / date formats, calculations and calculation order (Acrobat-compatible), XFDF; drawn signatures; certificate signatures (PKCS#7, co-signing, RFC 3161 timestamps, trust list, revocation via OCSP and CRL) |
| **Protect** | AES-256 passwords and permissions, true redaction (text and images are removed), remove hidden content |
| **Scan and OCR** | Scanner (WIA), straighten and clean scans, built-in OCR (PP-OCRv6, offline; Latin scripts, Greek letters, Chinese, Japanese; Russian, Hindi, Arabic and others by the bundled Tesseract) |
| **Export** | Word (with headings, tables and figures), Excel, PowerPoint, HTML, RTF, text, images; tables to Excel, Word or CSV as printed; highlights and notes to Markdown/Word; figures with captions |
| **Create** | From images, scanner, Office files (through Microsoft Office or LibreOffice; also from a Glyphbind tab in Word, Excel and PowerPoint, and a "Glyphbind PDF" printer) and web pages (through Edge/Chrome) |
| **Standards and print** | PDF/A-2b, PDF/X-4, PDF/E-1, embed missing fonts, CMYK conversion through ICC press profiles, grayscale, ink separations and coverage, Fast Web View (linearization) |
| **Accessibility** | Auto-tagging (headings, paragraphs, lists, tables, figures), alt text, checks |
| **Safety nets** | Undo/redo with a history list (Edit → History), autosave with crash recovery, remembered settings, recent files, reopen at the last page |

The **user manual** is `docs/USER_MANUAL.md` (PDF: `docs/USER_MANUAL.pdf`; in the app: Help → User manual, F1).

`FEATURE_GAP.md` compares the features with Acrobat's tools in detail; `FEATURE_IDEAS.md`
lists what could come next.

## Running it

To build it yourself you need the Rust toolchain from <https://rustup.rs>, on Windows 10/11, macOS
or Linux. (On Windows the `stable-x86_64-pc-windows-gnu` toolchain is used here; MSVC works too,
but the .exe then has no embedded icon.) Optional:

- Tesseract for OCR of Russian, Hindi, Arabic and similar scripts: the released packages bring it;
  for your own build, `sh packaging/tesseract/build.sh windows-x64 target/release/tesseract`;
- Microsoft Office for "Create PDF from Office file";
- Edge or Chrome for "Create PDF from web page".

```powershell
cargo run --release -p glyphbind-app            # the desktop app
cargo run --release -p glyphbind-app -- a.pdf b.pdf   # open files, one tab each
cargo test                                         # all tests
```

The built programs are `target\release\glyphbind-app.exe` and `target\release\glyphbind.exe`.
In the app, **Help → Add Glyphbind to "Open with"** registers it for PDF files (for your
Windows account only).

## Command line

`glyphbind <command> --help` explains each command. Commands write a new file and never
change their input.

| Group | Commands |
|---|---|
| Read | `inspect`, `preflight`, `text`, `search`, `scale-bars`, `compare` (alias `diff`, exit code 1 when different), `verify` (`--revocation`) |
| Pages | `merge`, `split`, `split-by`, `rotate`, `bates`, `impose` (N-up, booklet, poster) |
| Signatures and encryption | `sign` (`--certify 1/2/3` certifies as the author), `verify`, `protect --policy NAME` (saved security policies: `policies`, `policy-add`, `policy-remove`), `encrypt-cert` (encrypt for colleagues' certificates instead of a password), `decrypt-cert` |
| Edit and protect | `redact` (text, `--pattern` email / phone / card / ssn / date / url / doi, `--regex`, `--dry-run`), `links` (clickable URLs/DOIs), `initial-view`, `sanitize`, `protect`, `unlock`, `sign`, `ltv` (long-term validation data) |
| Optimize and standards | `optimize` (`--downsample`, `--fast-web-view`), `space` (audit), `marks` (printer marks), `hairlines`, `ocr` (`--lang deu+eng`), `languages [add|remove]`, `pdfa`, `pdfx`, `cmyk`, `grayscale`, `embed-fonts`, `tag` |
| Export | `convert` (.docx .xlsx .html .rtf .txt .tif .ps .eps), `tables`, `notes`, `figures`, `merge-forms` (returned forms → spreadsheet) |
| Check | `spell`, `ocr-suspects`, `inks`, `access-check` (Acrobat's 32 accessibility rules, HTML report, fixes), `tags`, `preflight --profile`, `content-audit` |
| Clean and convert | `layers` (show / hide / flatten), `web-links`, `clean-links` `spots-to-process`, `perspective` (photographed pages), `comments-summary`, `duplicate-field`, `text --reflow`, `compare --report`, `tags --artifact`, `search --attachments` |
| Forms and pages | `recognize-fields` (auto-detect fields on flat forms), `js` (Acrobat form JavaScript: run, document scripts, field scripts), `form` (fill, formats, calculations, order, images), `transition` (page transitions; Ctrl+L full screen in the app) |
| Batch and barcodes | `batch --action` (Acrobat's six ready-made actions), `barcode --kind qr|datamatrix|pdf417` |
| Print | `boxes` (set and list trim, bleed, art and crop boxes) |
| Images | `images` (save every image; JBIG2, fax and JPEG 2000 included) |
| Maps, signatures, web | `geo` (geospatial PDFs: coordinates, distances, registering a map), `signed-version` (view or clear signatures), `web-capture` (follow links), `from-xps` (XPS → PDF), `tags --region` (reading order), `convert` to XML and JPEG 2000 |
| Forms and packaging | `barcode` (QR of the form data or a text), `merge-forms`, `portfolio`, `html-split` |
| References and library | `cite` (`--format bibtex|ris|text`, `--rename`), `library index|search|duplicates` |
| Many files | `batch --steps ... --out-dir ...` or `batch --recipe steps.txt` (a recipe saved from the Batch tool) |

```powershell
glyphbind cite paper.pdf --format bibtex >> references.bib
glyphbind ocr scan.pdf scan_searchable.pdf
glyphbind tables paper.pdf tables.xlsx
glyphbind library index D:\Papers
glyphbind library search "\"post-stishovite\" raman"
glyphbind batch --steps ocr,embed-fonts,pdfa --out-dir archived *.pdf
```

The library index is shared with the app (`%APPDATA%\Glyphbind\library.bin`).

Set `GLYPHBIND_OFFLINE=1` to forbid every network connection (Crossref, timestamps,
revocation checks, OCR language downloads, web pages); the app has the same switch under
**View → Offline mode**.

In git, PDFs can be compared as text:

```powershell
git config diff.pdf.textconv "glyphbind text"     # with  *.pdf diff=pdf  in .gitattributes
git difftool -x "glyphbind diff" -- paper.pdf
```

## Development

```powershell
.\check.ps1      # build, all tests (core, command line, headless interface tests), smoke test
```

The interface tests (`crates/glyphbind-app/src/ui_tests.rs`) run the real app without a
window, feeding it mouse and keyboard events and finding buttons by their text; they never
touch your settings. `.github/workflows/build.yml` builds and
tests it on Windows, macOS and Linux on GitHub.
`docs/build_manual.py` rebuilds `docs/USER_MANUAL.pdf` from the Markdown (needs Word).

## Where Glyphbind keeps its data

All in `%APPDATA%\Glyphbind`:

| File | Contents |
|---|---|
| `settings.json` | Theme, author name, OCR language, recent files and their last page and zoom, library folder |
| `library.bin` | The full-text library index (compressed) |
| `recovery\` | Copies of unsaved work (removed after a normal save, close or quit) |
| `trusted\` | Certificates you trust for signature checks |
| `tessdata\` | OCR languages you added (plus a copy of English) |

## Code layout

A Cargo workspace with four crates:

- **`crates/glyphbind-core`**: the PDF engine, no user interface. Built on
  [lopdf](https://crates.io/crates/lopdf) (reading/writing) and
  [hayro](https://crates.io/crates/hayro) (rendering). Main modules:
  - `text`: where every glyph sits (selection, search, reading order, redaction, text replacement)
  - `pages`, `annotations`, `forms`, `outline`, `stamp`, `media`, `multimedia`: document editing
  - `sign`, `security`: signatures, encryption, sanitizing
  - `ocr`, `pixels`, `render`: scans, OCR, rendering, visual comparison
  - `office`, `convert`, `figures`, `create`: export and creation
  - `standards`, `fonts`, `colour`, `linearize`, `preflight`, `accessibility`: standards and print
  - `library`, `reference`, `citations`, `measure`: research tools
  - `batch`: running steps over many files
- **`crates/glyphbind-app`**: the desktop app ([egui](https://crates.io/crates/egui)/eframe).
  `state.rs` holds the app state and tabs, `actions.rs` file actions, `ui/` the panels,
  `render_worker.rs` background rendering, `print.rs` printing, `settings.rs`, `recovery.rs`, `openwith.rs`.
- **`crates/glyphbind-cli`**: the `glyphbind` command-line tool.
- **`crates/glyphbind-android`**: the wrapper that makes the Android app from `glyphbind-app`.
- **`crates/glyphbind-ios`**: the same for iPhone and iPad; `packaging/ios/build.sh` builds it on a Mac.

`assets/logo` holds the logo (SVG sources, PNG and .ico).
