# Glyphbind vs. Adobe Acrobat DC — feature coverage

Author: Kishan Tiwari (kishantiwari@iitkgp.ac.in)

Source of the Acrobat feature list: the tool definitions installed at
`C:\Program Files (x86)\Adobe\Acrobat DC\Acrobat\AcroApp\ENU\*.aapp` (one XML file per
tool, listing its commands), plus the plug-ins in `Acrobat\plug_ins`.

Legend: ✅ in Glyphbind · ⚠ partial · ❌ missing

## Organize Pages (`Pages.aapp`)
| Acrobat command | Glyphbind |
|---|---|
| Rotate, delete, extract, insert (file / blank / scanner), replace, split | ✅ |
| Reorder by dragging thumbnails | ✅ |
| Crop, Bates numbering, page labels | ✅ |
| SetTransitions, PageTemplate | ❌ (obsolete presentation features) |

## Edit PDF (`Edit.aapp`)
| Edit existing text | ✅ select → replace, at the original size and position in the document's own embedded font when it already contains every letter typed (subset fonts hold only the letters the document uses); otherwise Helvetica |
|---|---|
| Existing images: select, move, resize, replace, delete, save; export all | ✅ (images inside form XObjects can be listed/saved but not moved) |
| Add text, images, links, watermark, header & footer, bookmarks, attachments | ✅ |
| Replace a paragraph, rewrapped to its width and line spacing | ✅ same font rule as above; longer text is set smaller (down to 60 %) to stay in its space |
| Reflow across columns / pages while editing | ❌ |

## Comment (`Comments.aapp`)
| Notes, text boxes, highlight / underline / strike-out on text | ✅ |
|---|---|
| Pencil, rectangle, ellipse, line, arrow, polygon, polyline, insert mark (caret) | ✅ |
| Standard stamps and custom image stamps | ✅ |
| Replies, comment list, delete, flatten | ✅ |
| Shared review without a server: import comments from reviewers' copies, comment list as CSV | ✅ |
| Cloud shapes, callouts | ✅ |
| Sound comments | ❌ (obsolete) |

## Fill & Sign / Prepare Form / Certificates
| Fill all field types; create text fields, check boxes, radio groups, drop-down lists | ✅ |
|---|---|
| XFDF import/export, flatten | ✅ |
| Drawn (visual) signature | ✅ |
| Certificate signatures (PKCS#7 detached, RSA-2048/SHA-256), visible or invisible | ✅ verified independently with OpenSSL |
| Digital IDs: create self-signed, save/load password-encrypted (PKCS#8) | ✅ |
| Validate signatures in opened files (intact, covers whole file, self-signed) | ✅ |
| Import / export .pfx/.p12 IDs (incl. certificate chains) | ✅ interoperates with OpenSSL |
| Co-signing (incremental save keeps earlier signatures valid) | ✅ |
| RFC 3161 trusted timestamps | ✅ tested against freetsa.org |
| Trusted certificates: trust list, certificate-chain verification, validity at signing time | ✅ |
| Issue IDs for colleagues from your own ID (small certificate authority) | ✅ |
| Detect what changed after signing (DocMDP-style revision comparison) | ✅ |
| Revocation checks online (on request): the issuer's OCSP responder, then its CRL | ✅ answers must be signed by the issuer or its authorised responder and be current; checked against a real Microsoft responder |
| Long-term validation (PAdES-LTV): certificate chains and OCSP / CRL answers stored in a /DSS update | ✅ signatures stay valid; revocation can then be checked from the file offline; output read by pikepdf and OpenSSL |
| Offline mode (no network connections at all) | ✅ app switch and `GLYPHBIND_OFFLINE=1` for the command line |
| Command palette (Ctrl+K) | ✅ every menu command and tool |
| Scale-bar detection on micrographs (beyond Acrobat) | ✅ the label from the text or by OCR, the bar measured from the rendered page; offered for confirmation, never applied silently |
| Trust the certificate authorities Windows trusts | ✅ |

## Protect / Redact
| AES-256 passwords and permissions; open encrypted files | ✅ |
|---|---|
| Redaction of text and images (marks, every occurrence, apply) | ✅ vector drawings stay under the box |
| Remove hidden information | ✅ |

## Compare, Scan & OCR
| Compare two versions: text (page by page) and visual (pixel overlay) | ✅ |
|---|---|
| Scan from a scanner (Windows WIA) | ✅ new document or insert page |
| OCR to a searchable text layer (current page, all scanned pages, or a whole folder in Batch) | ✅ Tesseract 5.4 installed; tested on scanned EPSL papers: text lines up with the printed words |
| Straighten skewed scans (±5°) | ✅ |
| Scan clean-up: whiten background, remove specks | ✅ |

## Optimize
| Lossless optimize; compact saving (object streams) | ✅ |
|---|---|
| Image downsampling with JPEG re-encoding | ✅ (JPEG 2000 / JBIG2 / fax images are left alone) |
| Fast Web View (linearization), with page-offset and shared-object hint tables | ✅ own writer; passes qpdf's linearization check on 22 test files (no warnings) |

## Export / Create / Standards
| Word (.docx and .rtf), Excel (.xlsx), HTML, text, PNG, PDF pages | ✅ reading order with column detection; Word keeps paragraphs and headings, not exact layout |
|---|---|
| Create from images, scanner, blank; combine | ✅ |
| PDF/A-2b conversion | ✅ adds output intent + XMP, removes scripts/attachments, embeds missing fonts from Windows; fonts not installed (or not licensed for embedding) are reported |
| PowerPoint (.pptx), one picture slide per page | ✅ |
| Create from Word / Excel / PowerPoint files | ✅ through the installed Microsoft Office |
| Create from web pages / HTML files | ✅ through Edge or Chrome (headless) |
| PDF/X-4 (with an installed press profile such as Coated FOGRA39) and PDF/E-1 | ✅ embeds missing fonts; reports what cannot be fixed (e.g. missing title) |
| Embed fonts (Preflight fix-up) | ✅ Type 1 / TrueType fonts, from the installed Windows fonts (.ttf, .otf and .ttc collections; Helvetica → Arial, Times → Times New Roman, Courier → Courier New); also a Batch step |

## Print Production
| Output preview: C/M/Y/K separations, total ink coverage against a limit | ✅ separated through an installed ICC press profile (e.g. Coated FOGRA39); estimated when none is installed |
| Convert to grayscale (text, drawings, images incl. palette and inline images, gradients, patterns) | ✅ spot colours and mesh gradients keep their colour |
| Convert colours to CMYK through an ICC press profile (relative colorimetric): text, drawings, images, gradients, patterns | ✅ spot colours (on purpose) and mesh gradients keep their colour |
|---|---|
| Trapping | ❌ |

## Viewer & workflow
| Single, continuous and two-page views; zoom; find with highlights; select/copy text | ✅ |
|---|---|
| Measure, read aloud, print (own renderer through the Windows print dialog: printer, pages, copies) | ✅ tested by printing to "Microsoft Print to PDF" |
| Batch processing ("Action Wizard") | ✅ 11 step types (incl. OCR), any number of files |
| Search across a folder of PDFs (instead of Acrobat's catalog index) | ✅ |
| Undo/redo, themes, shortcuts, drag-and-drop | ✅ |

## Rich media (`RichMedia.aapp`, 3D)
| Insert video or sound (MP4, MOV, AVI, WMV, WebM, MP3, M4A, WAV) on a page | ✅ embedded as a standard Screen annotation with a rendition action and a poster |
|---|---|
| List video, sound, rich-media assets and 3D models (U3D / PRC); play, view or save them | ✅ played with the program Windows uses for the file type; old Sound annotations are saved as WAV |
| Play inside the page, interactive 3D viewing | ❌ (needs an embedded media player / 3D engine) |

## Not covered
Trapping (a press-shop step done in the RIP), in-page media playback and 3D viewing,
cloud-hosted review (needs a server), reflowing edited text across columns or pages.

## Accessibility & scripting
| Auto-tag (headings, paragraphs, bulleted and numbered lists, tables, figures), language, figure alt text | ✅ content-order based; tables from aligned columns of short cells (empty and column-spanning cells handled, top row tagged TH with column scope); a grid such as a matrix can be tagged as a table |
|---|---|
| Document JavaScript: view, edit, add, delete | ✅ (never executed by Glyphbind) |

## Second pass: everything in the install folder (29 Nov 2026)

Read this time: every tool definition and its right-hand-panel components
(`AcroApp\ENU\*.aapp`), the Action Wizard sequences (`Sequences\ENU\*.sequ`), the
Search & Redact patterns and redaction code sets (`DocSettings\Redaction`), stamps
(`plug_ins\Annotations\Stamps`), Preflight profiles and output intents (`plug_ins\Preflight`),
the Distiller job options (`Settings`), the colour-swatch libraries and the plug-in list
(`plug_ins\*.api`).

### Added in this pass
| Acrobat feature (source) | Glyphbind |
|---|---|
| Search & Redact patterns: phone, credit card, SSN, e-mail, dates (`SearchRedactPatterns.xml`) | ✅ Redact → pattern → Mark all; plus web addresses, DOIs and any regular expression; `redact --pattern/--regex --dry-run`. Card numbers pass a checksum; numbers inside longer number runs are skipped (no page ranges or ISSNs as phone numbers on real papers) |
| Create links from URLs (`weblink.api`) | ✅ web addresses, DOIs and e-mails, joined across line breaks; existing links kept; `links`. On a 13-page paper: 57 addresses linked, all complete |
| Fill & Sign marks: check, cross, dot, circle, line (`FillSign.aapp`) | ✅ |
| Printer marks (`PrintProduction.aapp` AddMarks) | ✅ crop, bleed, registration (in the /All colour), colour bars, page info; Trim/BleedBox set; `marks` |
| Fix hairlines (`HairlinesMenuItem`) | ✅ content, forms, patterns and graphics states; `hairlines` |
| Audit space usage (`PDFOptimizer`) | ✅ Optimize → Audit space usage; `space` |
| Initial view (Action Wizard `OpenInfo`: layout, navigation, magnification, page, window options) | ✅ Inspect → Initial view; `initial-view` |
| Certify a document (`DIGSIG:CertifyInvisible`, DocMDP P = 1 / 2 / 3) | ✅ Certificates → Certify as the author; `sign --certify`. Later changes are judged by the level (form filling, comments); level 1 refuses further signatures. Checked with pikepdf (/Perms /DocMDP) and OpenSSL (signature) |
| Spelling check (`Spelling.api`) | ✅ Windows' own dictionaries (shared with Word / Edge, user words included) through its COM spell-checker; comments, fields, page text with hyphenation joined across lines and columns; on a 13-page paper 249 → 25 flags, including a real typo ("asteriod") |
| Redaction overlay text and code sets (`U.S. FOIA.xml`, `U.S. Privacy Act.xml`) | ✅ Redact → Text on boxes / Codes; `redact --label` |
| Dynamic stamps (name, date, time), Sign Here set (`Stamps\ENU`) | ✅ |
| Merge data files into spreadsheet (`Forms.aapp` Advanced_CreateSpreadsheet) | ✅ .xlsx / .csv; `merge-forms` |
| Export TIFF, PostScript, EPS (`Export.aapp`) | ✅ pages as images (multi-page TIFF read back by PIL; PostScript image data decoded independently) |
| Security policies (`SecurityPolicyFavorites`) | ✅ named password or certificate policies with permissions; saved passwords encrypted with Windows DPAPI for the user (not readable in the file); Protect panel, Batch step `policy=NAME`, `protect --policy`; output checked in pikepdf (AES-256 R6, permissions as set) |
| Barcode form fields (`Forms.aapp` Barcode) | ✅ QR code of the form's data (redrawn as fields change) or of a fixed text; every module of the drawn code checked against the encoder from the rendered page |
| Align, centre, distribute, match size of form fields (`Forms.aapp`) | ✅ Fill & Sign → Arrange fields |
| HTML split by bookmarks with navigation (`Export.aapp`) | ✅ first bookmark level with several entries; `html-split` (a 63-page chapter → 6 linked sections) |
| PDF Portfolio (`CreatePDF:MultipleFiles:Portfolio`) | ✅ cover page + embedded files + /Collection (files come back byte-exact in pikepdf); PDF members open in a tab |
| Ink manager list (`InkManagerMenuItem`) | ✅ spot inks with their pages; `inks` |
| OCR suspects (`TouchUp:ShowCaptureSuspects`) | ✅ Tesseract word confidences; corrections go into the hidden text layer, the scan stays; `ocr-suspects` |
| Send by e-mail (`SendMail.api`) | ✅ Simple MAPI: the default mail program opens with the PDF attached |
| Certificate (public-key) encryption (`PPKLite.api`: Adobe.PubSec, adbe.pkcs7.s5, AES-256) | ✅ Protect → Encrypt with certificates; opened with a digital ID; `encrypt-cert` / `decrypt-cert`. Checked independently: OpenSSL opens the CMS envelope and the file key derived from it per ISO 32000-2 decrypts the streams. Older RC4 / AES-128 certificate encryption is not read |

### Still missing (found in this pass)
| Acrobat feature (source) | Note |
|---|---|
| Export to JPEG 2000; vector (not image) PostScript (`Export.aapp`) | no JPEG 2000 encoder available offline |
| Ink aliasing, transparency flattener preview, trap presets (`PrintProduction.aapp`) | spot colours can be listed and converted to process |
| Pantone / HKS / TOYO swatch libraries (`Color Swatches\*.acb`) | licensed colour data; spot colours are kept as they are |
| Preflight fix-up library, droplets, inventory report (`plug_ins\Preflight\*.kfp`) | profiles with checks exist; fix-ups are separate commands (fonts, hairlines, CMYK, spots, PDF/A, PDF/X) |
| Catalog / embedded full-text index (`Index.aapp`) | the Library index covers this outside the PDF |
| Geospatial measuring, object data (`Measure.aapp`) | |
| JavaScript debugger and document actions (`Developer.aapp`) | scripts can be viewed and edited, never run |
| XPS → PDF (`XPS2PDF.api`), cloud storage (`StorageConnectors.api`), shared review (`Review.aapp`) | |

## Third pass: plug-in strings (Checkers, Search, Compare, Annots, AcroForm, TouchUp)

The plug-ins' own interface text (menus, dialogs, checker rule names) was read for features the
tool definitions do not show.

| Acrobat feature (source) | Glyphbind |
|---|---|
| Editable preflight profiles (`Preflight.api`, `*.kfp`) | ✅ 18 parameterised checks; 5 built-in profiles; your own saved; `preflight --profile` |
| Convert spot colours to process (Ink Manager) | ✅ through each spot's tint function (types 0, 2, 3, 4: a PostScript calculator); `spots-to-process` |
| Perspective correction, MagicClean (`PaperToPDF.aapp`) | ✅ sheet found against the background, or 4 corners clicked; `perspective` |
| Accessibility Full Check, 32 rules, report, fixes (`Checkers.api`) | ✅ same rules and groups; HTML report; fixes for tab order, title, language; `access-check`. On a journal paper: untagged → auto-tag → fix leaves only what needs the author (title, figure alt text, table summaries) |
| Tags panel: view, retype, alt text, remove (`TouchUp.api`) | ✅ Inspect → Tags; the parent tree is repaired when a tag is removed; `tags` |
| Comment status (Accepted / Rejected / Cancelled / Completed), check marks, filters, Summarize comments (`Annots.api`) | ✅ stored as state replies like Acrobat; summary PDF; `comments-summary` |
| Content Stream Audit; remove invalid links / bookmarks / unused destinations (`Checkers.api` optimizer) | ✅ `content-audit`, `clean-links` |
| Duplicate field across pages (`AcroForm.api`) | ✅ copies are widgets of the same field; `duplicate-field` |
| Reflow view (`reflow.api`) | ✅ View → Reflow; `text --reflow` |
| Search options: whole words, match case, bookmarks, comments (`Search.api`) | ✅ |
| Compare: summary report (`Compare.api`) | ✅ HTML report; `compare --report` |
| Ligatures and symbols where a font's ToUnicode is empty | ✅ text now falls back to the font's glyph names (fi, ffl, T_h, uni03BC…) and WinAnsi: on a Springer paper "is approach" → "This approach", "di usion" → "diffusion"; search, copy, spell check and export all benefit |

| Layers panel: show / hide, Flatten (Merge) Layers (menu strings, `AcrobatRes.dll`) | ✅ left panel ◫; hidden layers vanish from the page view (the renderer follows the default ON/OFF); flatten removes hidden content (checked on your AGU 2021 iPoster: the hidden background block removed, all text kept); `layers` |
| View Web Links, Remove All Links (menu strings) | ✅ Edit → Links; `web-links` |
| Replace document colours (`Accessibility.api`) | ✅ View → Page colours (sepia, yellow / green on black, white on blue) |

Still missing after this pass: reading-order touch-up by drawing, and the earlier list above.

## Fourth round

| Acrobat feature (source) | Glyphbind |
|---|---|
| Field formats: number, percentage, date; date and image fields (`AcroForm.api`) | ✅ written as Acrobat's AFNumber_Format / AFPercent_Format / AFDate_FormatEx scripts and applied by Glyphbind; dates typed any usual way are rewritten in the pattern; image field = button with a picture; `form --format`, `form --image` |
| Calculations and calculation order (`AcroForm.api`) | ✅ Sum / Product / Average / Min / Max and simplified field notation, stored as AFSimple_Calculate and SFN scripts, worked out in the /CO order whenever a field is filled; `form --calc`, `--order` |
| Change tag to artifact (`TouchUp.api`) | ✅ content re-marked `/Artifact`, tag and its sub-tags leave the tree and the parent tree; `tags --artifact N` |
| Search inside attachments (`Search.api`) | ✅ attached PDFs and text files; `search --attachments` |
| Page transitions and Full Screen mode (`AcroRd32`/`Acrobat.dll` Full Screen, Organize Pages → Page Transitions) | ✅ all 12 transition styles set per page with duration, direction and auto-advance; Ctrl+L full screen plays Fade, Push, Cover, Uncover, Wipe, Split, Box, Blinds (Dissolve and Glitter as a fade); `transition` |

## Fifth round (overnight): the remaining list, then DigSig, MakeAccessible, WebPDF, ReadOutLoud, ImageConversion, SaveAsXML

| Acrobat feature (source) | Glyphbind |
|---|---|
| Form JavaScript (`EScript.api`): custom calculate / validate / keystroke / format scripts, document-level scripts, button actions, JavaScript console | ✅ Boa engine (pure Rust) with Acrobat's form object model (`getField`, `event`, `app.alert`, `util.printf/printd`, AF* built-ins); loop limit; scripts see only the fields; `js` |
| Geospatial (`Measure.aapp`): coordinates under the pointer, geodesic distance and area, find location, geo-registration | ✅ ISO 32000 /VP /GEO and OGC LGIDict (geographic); checked on GDAL's test files; `geo` |
| Reading Order tool: draw boxes to tag content in order (`TouchUp.api`) | ✅ Inspect → Tags; `tags --region` |
| View Signed Version, Compare Signed Version to Current, Clear All Signature Fields (`DigSig.api`) | ✅ Certificates panel; `signed-version` |
| Run Form Field Recognition (`MakeAccessible.api`, Prepare Form) | ✅ lines, underscores, boxes, labelled cells, check boxes, "$" cells, digit-box combs; about 4 in 5 fields found on IRS W-9 / W-4 / 8879 / SS-4; `recognize-fields` |
| Read to End of Document, Pause / Resume (`ReadOutLoud.api`) | ✅ View menu |
| Web Capture: capture linked pages, levels, same site (`WebPDF.api`) | ✅ create-from-web dialog; `web-capture` |
| Export JPEG 2000 (`ImageConversion.api`) | ✅ openjp2 (pure-Rust OpenJPEG); Pillow reads the files |
| Export XML 1.0 (`SaveAsXML` mapping tables) | ✅ follows the tag tree; `convert out.xml` |
| Barcode fields in Data Matrix and PDF417 (`AcroForm/PMP/*.pmp`) | ✅ both decode back (Data Matrix with its own decoder, PDF417 with rxing/ZXing); `barcode --kind` |
| Action Wizard's six predefined actions (`Actions.aapp`, `Sequences/*.sequ`) | ✅ ready-made actions in Batch, with new steps for tagging, field detection and pattern redaction; `batch --action` |
| Measurement comments (`Measure.aapp`): distances and areas saved as LineDimension / PolygonDimension annotations with their scale | ✅ Measure → Save as comments |
| Export / import comments as FDF (`Annots.api`) | ✅ appearances and replies kept; reads Acrobat's FDF without a cross-reference table; `comments` |
| Set Page Boxes and showing them (`PrintProduction.aapp`) | ✅ `boxes` |
| Form tab order by row / column / structure (Prepare Form) | ✅ |
| Create a blank signature field; sign an existing field (`DigSig.api`) | ✅ Fill & Sign and Certificates |
| Field Properties dialog: tooltip, read-only, required, multi-line, limit, alignment, font size, border / fill colour, default (`AcroForm.api`) | ✅ appearances follow them; `form --prop` |
| Dynamic forms: scripts show / hide fields, read-only, required; check-box actions | ✅ |
| CCITT G4 compression for black-and-white scans (`ImageConversion.api`, Optimize Scanned) | ✅ two-tone images and scanned text pages; 5.4 MB → 0.57 MB on a real 1992 scan; batch step `monochrome` |
| XPS → PDF (`XPS2PDF.api`) | ✅ paths (full geometry syntax, arcs), solid brushes, images (PNG/JPEG/TIFF), transforms, clips, opacity, embedded and obfuscated fonts kept as real text; checked on a 3-page XPS from Windows' own XPS writer (MuPDF renders it, text extracts); `from-xps` |

## Sixth round

| Acrobat feature (source) | Glyphbind |
|---|---|
| Projected geospatial maps (`Measure.aapp`, OGC LGIDict UT / TC) | ✅ UTM and Transverse Mercator, exact both ways (matches PROJ to 10⁻⁷°) |
| JBIG2, JPEG 2000 and CCITT images in image export, recolouring and other image edits | ✅ hayro's decoders; JBIG2 with shared globals checked on a 1991 Meteoritics scan; `images` |
| Attach File comment tool (`Comments.aapp`) | ✅ paper-clip FileAttachment comments, listed in attachments with their page |
| Split by file size and by top-level bookmarks (`Pages.aapp` Split) | ✅ `split-by` |
| Print dialog: multiple pages per sheet, booklet, poster tiling (`Acrobat.dll` print) | ✅ made as a new PDF to print; `impose` |
| Flip and rotate images (`Edit.aapp` TouchUpFlipHorizontal / Vertical, TouchUpRotate) | ✅ |
| Clear Form, Highlight existing fields (`Forms.aapp` Forms_ClearForm / Forms_Highlight) | ✅ `form --clear` |
| Create PDF from clipboard (`CreatePDF.aapp` Clipboard) | ✅ picture or text |
| Set Document Actions (`Developer.aapp` jsSetDocActions) | ✅ stored, not run by Glyphbind |
| Page Properties → page open / close actions (`AcrobatRes.dll` menus) | ✅ |
| Snapshot tool, Rulers & Grids, cursor coordinates (`AcrobatRes.dll` View menu) | ✅ 300 dpi area to the clipboard; grid in mm with the pointer's position |
| Pencil eraser (`Comments.aapp` EraseInk) | ✅ strokes split where cut |
| Diagnostics (`glyphbind doctor`, Help → Diagnostics) | ✅ not in Acrobat; suggested in review |
| Article threads: Articles panel and Article tool (`Edit.aapp` Thread) | ✅ |
| Loupe tool, Pan & Zoom window, Automatically Scroll (`AcrobatRes.dll` View menu) | ✅ |
| JBIG2 compression (`ImageConversion.api`, Optimize Scanned) | ✅ lossless generic region (MQ coder, template 0); smaller of JBIG2 / G4 per page; 27 % below G4 on a 1992 scan; checked with hayro and MuPDF |
| Destinations panel: create, go to, delete named destinations (`AcrobatRes.dll`) | ✅ |

## Seventh round: Stirling-PDF and Acrobat's menu commands

Stirling-PDF's tools (from its source code) and Acrobat's 777 menu commands were compared
with Glyphbind one by one.

| Feature (source) | Glyphbind |
|---|---|
| Remove blank pages; auto-rotate by text; split at QR / blank separator sheets; split pages into a grid; one long page; scale to a paper size (Stirling) | ✅ `blank-pages`, `auto-rotate`, `split-separators`, `split-grid`, `long-page`, `scale-paper` |
| Markdown, SVG, e-mail (.eml), EPUB and CBZ to PDF; PDF to EPUB, CBZ and video (Stirling) | ✅ EPUB output passes EPUBCheck 5.1; e-mail attachments kept; CBR (RAR) not read |
| Overlay another PDF; replace / invert colours; remove images; scanner effect; unlock form fields; decompress; repair; extract scanned photos; auto-rename (Stirling) | ✅ |
| Document timestamp, hardware / Windows-store signing (Stirling) | ✅ RFC 3161 DocTimeStamp, checked live with freetsa.org; Windows CNG and CryptoAPI keys incl. smart cards; ECDSA (P-256, P-384) verification added |
| PDF/A validation (Stirling) | ✅ the main PDF/A-2b rules (`pdfa-check`); not a full veraPDF |
| Pipelines and watched folder (Stirling) | ✅ batch recipes plus `watch` / Batch → Watched folder |
| Page templates, Import as Layer (`AcrobatRes.dll`) | ✅ |
| Split view, Marquee zoom, Look up word (`AcrobatRes.dll` View menu) | ✅ |
| Print odd / even pages, in grayscale, a selected area (Print dialog) | ✅ |
| Optimizer: remove page thumbnails, alternate images, object data, overlapping (hidden) pictures | ✅ |
| Transparency flattener preview | ✅ shows what is transparent; flattening itself is left to the printer's RIP |
| Embedded search index (`Index.aapp`) | ❌ Acrobat's own index format; Glyphbind's Library indexes PDFs outside the file instead |

## Eighth round: review suggestions (daily use, research)

| Suggestion | Glyphbind |
|---|---|
| Same-document split view, synced or independent | ✅ Follow keeps a page offset |
| Floating selection popover: Copy Markdown, Search Library, Cite | ✅ added to the existing floating bar |
| Dark mode that keeps photos, plots and micrographs | ✅ picture areas come from the PDF, not guessed |
| Scrollbar markers for search hits, comments, redaction marks | ✅ continuous view, clickable |
| Drag pages across tabs | ✅ drop thumbnails on another tab |
| Workspace presets | ✅ Reading, Research & SEM, Legal & forms, Prepress & PDF/UA |
| Before / after preview for adjustments | ✅ recolour, watermark, downsample (wipe slider) |
| SyncTeX forward / inverse search, auto-reload | ✅ checked against the reference parser's sample file and a pdfLaTeX-style file; not yet against a live TeX run (no TeX on this machine) |
| Comment summary (Markdown, by page / author / colour), XFDF import / export | ✅ replies are exported but not imported |
| Watched folders | ✅ (seventh round) |
| Tables as Markdown and LaTeX (booktabs) | ✅ draggable column dividers not added |
| Live grain statistics with histogram | ✅ |
| Redaction labels and audit report | ✅ |
| Separation and total-ink preview | ✅ already there (CMYK plates, ink limit in red) |
| Signature vault: drawn or photographed, one-click placing | ✅ |
| Plugins without recompiling | ✅ JavaScript checks (sandboxed) and regex packs; not WASM or Lua |

## Ninth round: pointer contrast and review suggestions

| Item | Glyphbind |
|---|---|
| Pointer and selection invisible on white pages | ✅ fixed: Glyphbind draws its own I-beam / crosshair, black on light paper and white on dark (from the page as shown), with a contrasting outline; selection shading chosen the same way, not from the app theme |
| First-run set-up: workspace, offline mode, manual, sessions | ✅ on the welcome screen |
| Click an issue to see it on the page | ✅ Compare changes; accessibility findings carry no positions yet |
| Keymap presets (Acrobat / Vim) | ✅ |
| Undo history; warning before breaking signatures | ✅ history menu existed; saving over a signed file now asks and offers a copy |
| Saved reading sessions | ✅ |
| Pages dragged between tabs (multi-selection) | ✅ (eighth round; a selected group moves together) |
| Local AI (localhost only) for alt text, Library Q&A, summaries | ✅ Ollama API; tested against a stand-in server, not a real model |
| Plugins: exporters and metadata transforms | ✅ exportDoc, metadata |
| Robustness tests in the style of cargo-fuzz | ✅ 200 rounds of random and damaged input into every outside-file reader |
| Manual contents updated | ✅ chapter 18 with a section per newer feature |
| Bundled UI font and SVG icon set | ❌ a look-and-feel choice left for later |
| egui 0.31+, MSVC / ARM builds, macOS Keychain, Linux PKCS#11, installers, CI | ❌ need other machines, the Visual Studio tools or a Git host; not doable on this PC as it is |

Not built, and why:
- **Trapping**: done by the press's RIP for a given press and inks.
- **Pantone / HKS / TOYO libraries**: licensed colour data; spot colours in files are kept and can be converted to process.
- **Cloud storage, shared review, tracked send, Adobe Sign**: need Adobe's servers.
- **DRM e-books (Adobe Digital Editions)**: Adobe's proprietary protection.
- **Rotate View** (turn the display without changing the file): Rotate Page covers it, and turning only the view would touch every tool's coordinates.
- **Embedded search index**: Acrobat's proprietary index format; the Library covers the need.
- **CBR comics**: RAR archives need the proprietary RAR decoder.
- **JBIG2 symbol coding** (lossy text-region mode): can swap look-alike letters, so only lossless JBIG2 is written.

## Tenth round: remaining items

| Item | Glyphbind |
|---|---|
| Accessibility findings shown on the page | Done: figures without alt text, click to outline |
| Before/after preview for deskew and perspective | Done |
| Interface font | Done: Inter bundled |
| Portable zip | Done: package.ps1 with SHA-256 |
| CI (MSVC x64 + ARM64) | Workflow written, not run here |
| winget manifest | Template; needs a published URL |
| egui upgrade, MSVC local builds, macOS/Linux signing | Not possible here (no Visual Studio tools, no Mac/Linux) |
| Trapping, Pantone libraries, DRM, CBR (RAR), Rotate View | Not done: licensed data or patented formats |

## Eleventh round: release on every platform

| Item | Glyphbind |
|---|---|
| Microsoft Store (MSIX, x64 + ARM64 bundle, .msixupload) | Done: manifest, build script, CI job; not built here (needs the Windows SDK) |
| Windows installer (.exe) | Done: Inno Setup script, per-user or all users; built in CI |
| macOS (.app, universal, .dmg, signing, notarisation) | Done: build script and CI job; not run here (needs a Mac) |
| Linux (AppImage, .deb, tar.gz, Flatpak manifest, desktop file, AppStream) | Done: build script and CI job; not run here |
| Code compiles for macOS and Linux | Checked here (`cargo check` for both targets, no warnings) |
| Printing, spelling, read-aloud pause, e-mail, clipboard on macOS / Linux | Done: CUPS, Hunspell, signals, Mail / xdg-email, pbpaste / wl-clipboard / xclip |
| Settings folder on macOS / Linux | Done: Application Support / XDG config (was the temp folder) |
| MSVC builds get the icon and manifest | Done: rc.exe + /MANIFESTINPUT in build.rs |
| `glyphbind://` deep links + Markdown/Obsidian export | Done |
| Section breadcrumb in the status bar | Done |
| Organize grid: size slider, hover rotate/delete | Done |
| Golden-image regression tests | Done: 6 cases (text, rotated, picture, comment, form, encrypted) |
| cargo-fuzz targets | Not done: needs nightly Rust; the robustness test covers the same readers |
| egui 0.31 upgrade | Not done: a large interface rewrite, best as its own step |
| macOS: PDFs double-clicked in Finder and glyphbind:// links | Not done: the window library (winit 0.30) does not pass macOS's open-file / open-URL events to the app; File → Open and drag-and-drop work |

## Twelfth round: manual, website, fixes

| Item | Glyphbind |
|---|---|
| User manual in the app | Done: F1 opens it in a tab; Shift+F1 searches it (sections and page text, results open at the page with matches highlighted); Ctrl+K lists matching manual sections; Help → Save the user manual as PDF |
| Public website | Done: `site/public`, static, Vercel-ready; real screenshots, every feature, command line, downloads from the latest GitHub release |
| Comment panel grew wider every frame when the document had comments | Fixed (card width now leaves room for its frame and the row gap); the tool panel is also capped at half the window |
| Screenshot mode for the website | `--features demo` build only; never in releases |
| Startup time | Measured: the window appears in about 50 ms, the first frame after about 1.1 s, most of it OpenGL set-up. Not yet optimised |
| Android APK | First version: same app on Android 8+ (arm64, x86_64), built by the release workflow with cargo-apk; own file browser, saves to Documents/Glyphbind. Not built or run on this PC (no Android SDK, NDK or device) |
