# Glyphbind User Manual

Author: Kishan Tiwari (kishantiwari@iitkgp.ac.in)

Glyphbind is a PDF editor for research documents. This manual explains every part of
the program: reading, editing, commenting, forms and signatures, scans and OCR,
measurement on images, the paper library, references, export, print production and
the command-line tool.

## 1. Getting started

### 1.1 Opening documents

- **File → Open** (Ctrl+O), or drag a PDF onto the window.
- **File → Open recent** lists the last fifteen files; the start screen shows the last eight.
  Glyphbind remembers thirty. A file that has been moved or deleted is removed from the list.
- To open several recent files together, tick them on the start screen, or use
  **File → Open recent → Choose several…**, which lists all thirty (Select all; Shift-click ticks a run).
  Then press **Open**: each opens in its own tab.
- Each file reopens at the page and zoom where you left it.
- Opening a second file adds a **tab**; the first stays open (see 1.4).
- Several PDFs selected in Explorer and opened together open one tab each.

To open PDFs from Explorer with Glyphbind, choose **Help → Add Glyphbind to "Open with" for PDFs**.
Then right-click a PDF → **Open with** → **Glyphbind**, and tick "Always use this app" if you want
it to be the default. The registration is for your Windows account only and can be undone
with **Help → Remove from "Open with"**.

**This manual is built into Glyphbind.** **Help → User manual** (F1) opens it in a tab;
**Help → Search the user manual** (Shift+F1) finds a word or phrase in it and opens the manual
at the page you pick, with the matches highlighted; **Help → Save the user manual as PDF** puts
a copy wherever you like. In the command palette (Ctrl+K), typing a topic such as "redact"
also lists the manual's sections about it.

### 1.2 The window

| Area | What it is |
|---|---|
| Menu bar | File, Edit, View, Tools, Help |
| Toolbar | Open, save, undo/redo, page navigation, zoom, view modes, select, measure, read aloud, rotate, your pinned buttons, and the search box |
| Tool rail (left edge) | The tools: Read, Measure, Library, Organize, Edit, Comment, Fill & Sign, Redact, Protect, Compare, Scan & OCR, Certificates, Batch, Print Production, Optimize, Export, Inspect |
| Side panel | Page thumbnails, bookmarks, attachments, comments and search results (tabs at its top) |
| Tool panel (right) | The options of the tool chosen in the rail |
| Status bar | Messages, PDF version, page size, zoom; while work runs in the background, "N running" lists each job and how long it has run (a batch run can be cancelled there) |

Hover over any button to see its name.

### 1.3 Saving

- **File → Save** (Ctrl+S) and **Save as** (Ctrl+Shift+S). Glyphbind writes the new file first
  and then replaces the old one, so a failed save never leaves a half-written file.
- A **●** before the file name (title bar and tab) means there are unsaved changes.
- **File → Print** (Ctrl+P) opens the Windows print dialog: choose the printer, the pages and
  the number of copies. Glyphbind draws the pages itself (up to 300 dpi), including unsaved
  edits, highlights and notes; pages larger than the paper are shrunk to fit.
- **Ctrl+K** opens the command palette: type part of any command or tool name ("measure",
  "two pages", "grayscale") and press Enter.
- **View → Offline mode** stops Glyphbind from connecting to the internet at all. Reference
  lookups, timestamps, online revocation checks, OCR language downloads and web pages are then
  refused with a message; everything else works as usual.
- **Help → Check for updates** asks GitHub for the newest version. If there is one,
  **Download and install** downloads the installer and starts it (Windows; on Android, the system asks you
  to confirm, and the first time to allow installing from Glyphbind); on macOS and Linux it
  opens the download page. Tick **Check for updates at start** to be told at each start
  (never in offline mode). Copies from the Microsoft Store are updated by the Store instead.
- **Undo / Redo**: Ctrl+Z / Ctrl+Y (the last 30 steps; fewer for very large files, at least 3, so that undo copies stay under about 1.5 GB of memory).
  **Edit → History** lists the steps, newest first: click one to go back to just before it
  (undone steps stay listed above "now" and can be redone the same way).
- **Autosave**: every two minutes unsaved changes are copied to a recovery folder. If
  Glyphbind or Windows stops unexpectedly, the next start offers **Recover** or **Discard**.
  Recovered work opens as unsaved changes; the original file is untouched until you save.

### 1.4 Tabs

- Every open document has a tab above the page. Click a tab to switch; **×** closes it.
- Tabs narrow as more files open, so all stay in view (a name cut short shows in full on
  hover), up to 14 at a time; past that, **◀ ▶** at the right of the tab bar move along them.
- Ctrl+Tab / Ctrl+Shift+Tab move between tabs; Ctrl+W closes the current tab.
- Each tab keeps its own page, zoom, undo history, measurements and search results.
- Opening a file that is already open switches to its tab, also when it is opened again from
  Explorer, Open with or a link.
- One window holds every document: a PDF double-clicked in Explorer while Glyphbind is open
  opens as a tab in that window, which comes to the front.
- Closing a tab or quitting asks about every tab with unsaved changes.

## 2. Reading

**Layers** (▣ tab in the left panel): documents with layers (optional content) list them here.
Untick a layer to hide it; this is saved as how the document opens. **Flatten layers** keeps
what is shown as ordinary content and removes hidden layers' content.

### 2.1 Views and zoom

**Page colours** (View menu): Sepia, Yellow on black, Green on black or White on blue, for
easier reading. Text and drawings take those colours (images become two-tone). Night reading
overrides it. The choice is remembered.

**Reflow** (View → Reflow) shows the page's text as paragraphs that wrap to the window, in
reading order (columns one after the other), with words hyphenated at line ends joined again
and headings set larger. Zoom changes the text size. Images and layout are left out. Use it to
read on a narrow window or a small screen.

**Full screen** (View → Full screen, Ctrl+L) shows one page at a time on black, for
presenting. Next page: →, ↓, Space, Enter, Page Down or a click. Previous page: ←, ↑,
Backspace, Page Up or a right-click. Home and End go to the first and last page; Esc leaves.
Pages play the transitions set for them (Organize → Page transitions) and move on by
themselves when a page has a time set.

- **View** menu: Single page, Continuous scroll (the default), Two pages, Text layer only.
  Glyphbind remembers whether you last used single pages or continuous scrolling. Changing the
  zoom keeps the part of the page you are reading in the middle of the window.
- Zoom: Ctrl++ / Ctrl+-, Ctrl+mouse wheel, the zoom box on the toolbar, Fit width,
  Fit page (Ctrl+0), Actual size (Ctrl+1). Ctrl+wheel and a touchpad pinch zoom around the
  pointer, so the spot under it stays put. Ctrl++ / Ctrl+- and the zoom box zoom around the
  last spot you clicked on the page (or where you started selecting) while it is in view;
  after a click outside the page, or once that spot has scrolled away, they zoom around the
  middle of the window, as Fit width and Fit page always do.
- Zoomed in past the window's width, a scroll bar along the bottom moves the page left and
  right, in every view. The **hand** (✋ on the toolbar, View → Reading tools → Hand, or Ctrl+K
  "hand") moves the page in any direction as you drag it; click ✋ again to go back to
  selecting text. Continuous scrolling stays on while the hand is chosen. Or hold **Space**
  and drag, whatever tool is chosen: let go of Space and the tool is back (not while typing
  in a text box).
- Pages: ← / →, Home / End, or type a number in the page box. Page Up / Page Down move by a
  screen when scrolling (by a page in the single page view), and ↑ / ↓ by a little. A file
  opened again, or a tab you come back to, is where you left it on the page.
- **Night reading** (View menu or right-click on a page): light text on dark pages. Images are
  inverted too. Glyphbind remembers the choice.
- **Light / dark theme**: the ☀ button at the top right, or View menu.
- **Read page aloud** (🔊): reads the current page with Windows' voice; click again to stop.
  **Read to end of document** reads from the current page on; while reading, **Pause** and
  **Resume** are in the View menu.

**View → Reading tools → Loupe** magnifies the spot you click (2–10 × the page view), rendered sharp rather than
enlarged pixels, in a small window: useful for fine detail in micrographs and maps.
**View → Reading tools → Pan & Zoom window** (single-page view) shows the whole page with the visible part outlined in
red; click or drag in it to move, ➖ ➕ to zoom. **View → Reading tools → Automatically scroll** glides down
the document in the continuous view at the speed you set; Esc stops it.

**View → Reading tools → Grid and pointer position** draws lines every so many millimetres (10 mm unless
you change it) and shows where the pointer is on the page, in millimetres from the top-left
corner. **View → Reading tools → Snapshot** (also in Edit → Images): drag over any area, such as a figure, a
micrograph or a table, and it is copied as a 300 dpi picture to paste into Word, PowerPoint
or an image editor.

### 2.2 Selecting and copying text

- With no tool chosen, **drag over text** to select it. The selection follows reading order,
  so a drag that continues past the end of a column carries on in the next column.
- **Double-click** a word to select it, click three times for its line, and press **Ctrl+A** for
  all text on the page.
- The **status bar** counts the words as Word does: "8,412 words", and "39 of 8,412 words" while
  text is selected. Click it (or *Edit → Word count*) for the characters too, for this page, the
  whole document, the selection, and the words without the reference list.
- **Ctrl+C** copies. A click on the page clears the selection.
- A small **floating toolbar** appears over the page (it does not move the page):
  copy, highlight, underline, strike out, highlight with a note, find in document,
  mark for redaction, and **Replace…**.
- **Right-click** on a page for the same actions plus: select all text on the page, copy the
  page's text, add a sticky note at that spot, zoom, fit width, rotate the page, measure,
  night reading. The floating toolbar can be switched off at the bottom of this menu.
- Scanned pages have no text until OCR has been run (section 6).

### 2.3 Searching

Search options: **Whole words**, **Match case**, and also searching **Bookmarks** and
**Comments** (their hits are listed first), and **Attachments** (attached PDFs and text
files; a hit names the file and its page).

- Type in the search box (Ctrl+F) and press Enter: the first match comes to the middle of the
  view, outlined. **Enter** again or **F3** goes to the next match, with **Shift** to the previous.
- All results are listed in the side panel's search tab and highlighted on the page; click one
  to go to it.
- To search all your PDFs at once, use the Library (section 9).

### 2.4 Clickable citations

In papers with a reference list, point at a citation such as "[12]", "(27, 28)" or
"Sharp et al. 1999": it is underlined and the full reference appears. Click to jump to the
reference (outlined for a few seconds); **↩ Back to page N** returns.

Works for numbered and author–year styles. Citations broken across two lines in author–year
papers are not found; documents over 400 pages are not scanned.

**Links on the page.** Point at a link to see where it leads and click it: a web or mail address opens
in your browser or mail program, a link inside the file goes to its place, and **Back** at the top
returns you. Links to programs or files on the computer are shown but never opened.

## 3. Customizing the toolbar

Anything you use often can get its own toolbar button:

- **Right-click** a tool in the left rail, an entry in the File / Edit / View menus, or a tool
  button inside a panel (Highlight, Sticky note, Measure length…) → **📌 Add to toolbar**.
- The pinned buttons appear after the built-in ones. **Drag** a pinned button to move it;
  **right-click** it to move it left or right or remove it.
- **View → Customize toolbar…** (or right-click an empty part of the toolbar) lists every
  command by group with tick boxes; the left column shows your toolbar in order.

## 4. Measuring (SEM / BSE images, maps)

Open the **Measure** tool (rail, or 📏 on the toolbar).

1. **Find scale bar** (quickest): Glyphbind looks for a label such as "50 µm" (in the page's
   text, or read from the micrograph) and the bar next to it, outlines what it
   found in green on the page and lists it with the value filled in.
   **Check the value against the figure**, correct it if needed, and press **Use**. A value read from an image is only
   offered when two readings agree and it is a usual scale value (1, 2, 2.5, 3, 4 or 5 × a
   power of ten); labels it cannot read reliably are skipped rather than guessed, so some bars
   (very small data-bar text, for example) still need step 2.
   Reading the pictures of a page takes a quarter of a minute or so: a bar shows how many
   are done, and **Stop** ends the search and keeps what was found. A scale read from a bar
   holds in that bar's picture only (in its own panel, when one picture holds several): a
   length drawn elsewhere is given in millimetres of the page, with a warning. The row of eleven dots that
   Hitachi microscopes print counts as a bar, from the first dot to the last.
2. **Calibrate** by hand: type the length written on the scale bar, e.g. `50 µm`, `0.5 mm`, `200 nm`,
   press **📐 Calibrate** and drag along the scale bar from end to end. Zoom in first; hold
   **Shift** to keep the line straight.
3. **Length**: drag across a feature.
4. **Area**: click around an outline, then close it: click the first point again (a ring shows
   when you are on it), double-click the last point, press **Enter**, or press **✔ Finish**. The
   area appears on the page at once, and your next click starts a new outline. **Backspace** takes
   back the last point; **Esc** drops an unfinished outline. Areas also give the perimeter and
   the equivalent-circle diameter. Polygons, polylines and clouds close the same way.

Every page has its own scale (images often differ in magnification); **Use on all pages**
applies one scale everywhere. Without a scale, values are millimetres on the page.

The panel lists all measurements and a summary such as
"Lengths (µm): n = 24, mean 3.2 ± 0.8 (1σ), median 3.1, range 1.9–5.0".
**✖** beside a measurement removes it; a cleared list can be brought back.
**📋 Copy as CSV** gives a table for Excel or Origin. **📌 Save as comments** puts the
measurements in the PDF as measurement comments: dimension lines and outlined areas with their
value and scale, which Acrobat lists with its own measuring tools.

**Geospatial maps.** On a geo-registered map, the pointer shows latitude and longitude, and
Measure gives geodesic distances (km or m) and areas on the WGS 84 ellipsoid. Maps are geo-registered
either as ISO 32000 viewports or in the older OGC LGIDict form. **Find location** (type
`21.27, 78.58` or `21°16'N 78°35'E`) goes to that place on the map. **Register a map**: for a
north-up map whose corner coordinates you know, type the top-left and bottom-right corners and
drag over the map area. Acrobat and GIS programs read it the same way. Geographic
(latitude/longitude), UTM and Transverse Mercator maps are supported (the datum is taken as
WGS 84). Other projections, such as Lambert or Albers, are not.

**Count grains** (Measure → ⬤ Count grains): for a micrograph, set the **Threshold** so grains
are darker than it (or tick *Grains are lighter* for bright grains on a dark matrix), set the
smallest grain in pixels to ignore specks, then press **⬤ Drag over the micrograph** and drag a
box over the image. Every grain inside is outlined, so you can see what was
counted (with its number once you have zoomed in enough), and becomes an area measurement with its equivalent-circle
diameter, so the table, summary, histogram and CSV above cover them. Grains that touch are
parted (see 4.1; untick *Part touching grains* to count them as one). Grains cut by the box edge
are left out, because their size is unknown. Calibrate the scale first for real units.

### 4.1 Grain sizes of a folder

**Grain sizes of a folder** (Measure → Count grains → **📁 Grain sizes of a folder…**, or Ctrl+K
and type *grain*) measures every micrograph in a folder at once: TIFF, PNG, JPEG or BMP files,
straight from the microscope. Press **📁 Choose folder…**. Each image's scale is read from the
microscope's own data in the file (Zeiss, FEI / Thermo Fisher and Tescan write the pixel size
there); otherwise from its scale bar (read from the picture); otherwise from
the *µm per pixel* you type. The data bar at the bottom of the image (the strip with the scale
bar, voltage and magnification) is found and left out.

The preview shows one image with everything counted as grain in orange, and the threshold it
used; ◀ ▶ step through the images. Tick *Grains are lighter* for bright grains such as metal
and sulfide in a BSE image. By default each image gets its own threshold (Otsu's method), which
copes with images of different brightness; tick *Same threshold for all* and move the slider to
set it yourself. Then press **🔬 Measure all**. The table gives, for each image, the number of
grains, the median and D90 of the equivalent-circle diameter and the share of the image that is
grain (the phase's area per cent); the line below it, and the histogram, cover all images
together: count, mean ± 1σ, median, D10, D90 and range. D10 and D90 are the sizes that 10 % and
90 % of the grains are smaller than. **💾 Save summary CSV…** writes one line per image and one
for all; **💾 Save every grain CSV…** writes each grain's area, diameter and position.

Grains cut by the image edge are left out, since their size is unknown (they still count in the
area per cent). Grains that touch are parted at their necks, where the neck is narrower than
about 0.7 of the smaller grain (a watershed of the distance to the grain's edge); the preview
shows dark lines there. Untick *Part touching grains* to count them as one. Grains that overlap
more than that stay joined, and a deeply notched single grain may be parted, so look at the
preview. Noisy images are smoothed first (median of 3 × 3 pixels), and specks and holes smaller
than the smallest grain are left out or filled. The same is available from the command line:
`glyphbind grains FOLDER --lighter --grains-csv grains.csv` prints the summary as CSV.

### 4.2 Digitize a plot

**Digitize a plot** (Measure → 📈 Digitize a plot) reads data back out of a published graph.
Type the values of two ticks on the x axis and two on the y axis (tick *log* for a logarithmic
axis), press **📈 Click ticks and points**, click those four ticks on the plot in the order x1,
x2, y1, y2, then click the data points. **📋 Copy CSV** gives x,y for every point;
**↶ Undo point** and **Clear** correct mistakes. Zoom in first for accuracy. If the ticks cannot make an
axis (the same value twice, or 0 on a log axis), the panel says which one to correct.
Numbers can be typed as 0.5, 0,5 or 1,000.

### 4.3 Read all curves (vector plots)

**Read all curves (vector plots)**: most plots in recent papers are drawn as lines, not
pictures. Press **〰 Read all curves** and drag a box around the plot's data area (inside the
axes). The axes are read from the tick numbers printed under and to the left of that box,
linear or logarithmic; where a journal prints the
numbers as shapes, not text, they are read from the look of the page (a second or so; at least
three numbers of an axis must fit together, so check the range shown). If they cannot be read, click the four
ticks first and those are used instead. Glyphbind reads every line and marker drawn there from the PDF itself, one
series per colour (lines as their points, markers as their centres; symbols of one colour are
kept apart by shape, such as open circles, diamonds and crosses, and so are several lines), leaving out axes, ticks,
gridlines and frames. **📋 Copy curves** or **💾 Save…** gives series, x, y for every
point, through the axes you calibrated. If nothing is found, the plot is a picture: click the
points instead.

## 5. Organizing, editing and commenting

### 5.1 Organize

Page thumbnails in a grid: drag to reorder; select (Ctrl+A for all) and rotate, delete
(Delete key), extract, split, insert pages from another file, a blank page or the scanner,
replace pages, crop, page labels (i, ii, 1, 2 …) and Bates numbers.

**Split** works three ways: every n pages, by file size (each file at most so many MB; a
single larger page gets a file of its own), or at the top-level bookmarks (one file per
chapter, named after it, with any pages before the first chapter in a "front" file).

**Clean up pages** (Organize panel):
- **Remove blank pages**: pages with no text and almost no ink (scanner dust is ignored).
- **Turn sideways and upside-down pages**: reads a few lines both ways to see how the text runs (300 dpi,
  only when it is sure). On a test with one page sideways and one upside down, exactly those two
  were turned.
- **Split at separator sheets**: a page with a QR code saying "split", or a blank page, divides
  a scanned batch into separate documents.
- **Cut pages into** n across × m down (2 × 1 splits scanned two-page spreads),
  **One long page**, and **Fit to A4 / Letter**. These open as a new document.

**Page templates**: make the current page a hidden template, then add copies of it wherever
needed (a continuation sheet of a form). **Import a page as a layer…** draws another PDF's
page on this one as a layer you can show or hide in the Layers panel.

**Print layouts** (in the Organize panel) make a new PDF to print:
- **Pages per sheet**: for example 2 across × 1 down, or 2 × 2, with an optional frame. The
  sheet turns to landscape when the grid is wider than tall.
- **Booklet**: pairs of pages ordered for saddle stitching. Print it double-sided, flipping on
  the short edge, and fold the stack.
- **Poster**: each page enlarged (for example 200 %) over A4 or Letter tiles that overlap by a
  little, each tile labelled with its row and column.

Comments and filled-in fields are drawn into the layout.

**Page transitions** (at the bottom of the Organize panel): the effect used when the selected
pages appear in full-screen mode. The effects are Fade, Dissolve, Wipe, Push, Cover, Uncover,
Split, Box, Blinds, Glitter and Fly. Set a direction and duration, and optionally a time
after which the next page comes up. Acrobat plays the same transitions. Glyphbind draws
Dissolve and Glitter as a fade.

### 5.2 Edit

- **Replace text**: select text, open **Replace…** on the floating toolbar, type the new text,
  press **Replace**. Glyphbind writes it in the document's own font when that font already
  contains every letter; otherwise in Helvetica.
- **Replace paragraph** rewraps the new text to the paragraph's width and line spacing. If the new
  text is longer, it is set slightly smaller (down to 60 %) so it does not run into the text below;
  the status bar says how much.
- **Images**: select, move, resize, replace, delete, save; save all images of the document.
- **Links**: the web links of the document are listed (click a page number to go there);
  **Remove all links** deletes every link.
- **Add**: text, images, links (to a web address or a page), video and sound clips,
  watermarks, headers and footers.
- **🔗 Link web addresses, DOIs and e-mails** makes every address printed in the text
  clickable: web addresses, DOIs (to https://doi.org/…) and e-mail addresses. Addresses broken over two
  lines, as in reference lists, are joined. Text that already has a link is left alone.

**Overlays** (Edit → Add image): set **Opacity** below 1 before dragging out the image, and it
is placed see-through. Lay an EBSD or EDS map over the BSE image of the same area, then line
them up: **📐 Line up an overlay** asks for four clicks: a feature on the overlay, the same
feature on the image underneath, a second feature on the overlay, and that one underneath.
The overlay is moved and scaled so both features meet (Ctrl+Z undoes it). **Select image**
still moves and resizes it by hand.

**Images** (Edit → Images on the page): besides replace, save and delete, a selected image can
be flipped (⇔ ⇕) or turned a quarter (⟲ ⟳) about its centre.

**👁 Preview** (beside Recolour, Watermark and Downsample): the current page before and after,
in a window with a slider that wipes between them; nothing changes until you apply it.

**Overlay, colours, pictures** (Edit panel): **Overlay a PDF / Underlay a PDF** puts another
PDF's pages over or under every page (letterhead, form background, a draft layer).
**Invert colours**, or **Recolour** all text and drawing in one colour on another (high contrast).
**Remove all pictures**, and **Make it look scanned** (a copy of slightly turned, grainy page
pictures, for offices that insist on "a scan").

### 5.3 Comment

**Peer review** (Comment → 🎓 Peer review), for refereeing a manuscript with line numbers in
its margin. Comment as usual: highlight, strike out or add notes. Start a comment with
**Major:** (or make it red) for a major point; everything else is a minor point.
**📋 Copy report** (or **💾 Save report…**) gives a reviewer report ready to paste into the
journal's form: a summary placeholder, then *Major comments* and *Minor comments* in manuscript
order. Each comment carries the manuscript's own line numbers ("L42–45") and the text it
refers to; a struck-out passage becomes "Delete “…”". Pages without margin line numbers use the
page number instead.

**📚 Check references** looks for references that are never cited in the text, including
author–year citations broken across lines and "1993a, b" for two papers. A citation with a
figure in the middle of it can still be missed, so look before you delete a reference. **🌐 …and DOIs online** also looks up each DOI in
the list on Crossref: DOIs Crossref does not know, and papers that were retracted, withdrawn
or carry an expression of concern. Only the DOIs are sent. Click a finding to go to it.
The list is found under a heading such as "References" or "Literature cited", run into the
text ("References: [1] …", as in abstracts) or, as in Nature, PNAS and Science, as a numbered
list without a heading.
**📝 Check the manuscript** reads the text (no internet) and lists, each with its page:
figures and tables mentioned but without a caption, captioned but never mentioned, or
mentioned too early (Figure 3 before Figure 2); abbreviations of three or more letters used
more than once but never explained, such as "(EBSD)" or "mid-ocean ridge basalt"; units
written in more than one way (GPa and Gpa, µm and um, wt% and wt.%); and the number of words
before the reference list. Figures of other papers and of a supplement are left out, as are
abbreviations every reader knows (SEM, XRD). They are points to look at: you decide.
Command line: `glyphbind check-manuscript ms.pdf`.
**📚 Save the reference list as BibTeX…** writes the list for Zotero (File → Import), JabRef or
LaTeX; entries with a DOI are filled in from Crossref (unless offline mode is on), the others
keep their printed text. Command line: `glyphbind review-report ms.pdf`,
`glyphbind check-refs ms.pdf --online`, `glyphbind refs-bibtex ms.pdf --online`.

**Articles** (Bookmarks panel → Articles): an article is a chain of boxes, column to column and
page to page, that readers follow in order. Click a part to go to it, 🗑 to delete an article,
or type a title and **Draw a new article…**: drag a box around each part in reading order,
then **✔ Finish**. Acrobat follows the same threads.

**Destinations** (Bookmarks panel → Destinations): named places that links and other documents can
point to. Add one at the current page, click one to go there, or 🗑 delete it.

**⌫ Pencil eraser** (Comment → Drawing): drag across a pencil drawing to rub out that part.
Strokes are split where you cut them. A drawing with nothing left is removed.

**📎 Attach a file as a comment**: pick any file (a spreadsheet of data, a spectrum, an
image), then click where its paper clip should go. The file travels inside the PDF. It is
listed in the attachments panel with its page, where 💾 saves it and 🗑 removes it.

**Export comments (FDF)…** saves just the comments in a small FDF file (Acrobat's format) to
send back to the author. **Import comments…** takes an FDF file or a reviewer's copy of the PDF
and adds their comments on the right pages, skipping ones already there. Command line:
`glyphbind comments paper.pdf --export notes.fdf` and `--import notes.fdf --output out.pdf`.

In the comment list, each comment has a **Status** menu (Accepted, Rejected, Cancelled,
Completed, None) and a ☐ / ☑ check mark, saved in the file the way Acrobat does. Filter the
list by type, reviewer and status, or show only unchecked comments. **Summarize comments…**
saves a PDF listing every comment page by page with author, date and status.

Stamps include SIGN HERE, INITIAL HERE, WITNESS, RECEIVED, ACCEPTED, REJECTED and REVISED. With *Add my name, date and time*, the comment author's name and the local time are printed under the stamp (a dynamic stamp).

**Spelling** (Edit → Check spelling, or F7) opens at the top of the Comment tool. It uses the
spelling dictionaries built into Windows: the same ones as Word and Edge, including words you
added there. The language is your Windows language (e.g. en-IN), and you can choose another. It
checks comments and form fields, and the page text when *Also the page text* is ticked. In the
page text, words hyphenated across lines or columns are joined, and these are skipped: parts of
web and e-mail addresses, formula-like words (MgSiO3), capitalised words (names, places) unless
you include them, words broken by ligatures the font does not decode, and passages in another
language, such as a French abstract (the status bar says how many words those were). Click a word to see
it on the page. A suggestion button corrects a comment or field. **Add** puts the word in your
Windows dictionary, and **Ignore** hides it. On a 13-page paper the check takes about 3 seconds.
On macOS, Linux and Android the checker and British and American English come with Glyphbind, and
**Add** keeps your words in Glyphbind's own folder.

Sticky notes, text boxes, callouts, highlight / underline / strike-out, freehand drawing,
rectangles, ellipses, lines, arrows, polygons, clouds, insert marks, stamps (standard or
your own image) and replies. The side panel's comment tab lists all comments.

**Your name on comments**: before your first comment the app asks which name to put on it; choose
*Leave out my name* for none. Change it any time under *Author* in the Comment tool.

**Typing and changing a comment**: after you place a sticky note, its text box opens in the
comment list: type the note and choose **Save**. To change a comment later, choose **Edit** on
its card or double-click it on the page. (Text typed under *Comment text* beforehand is used
for the next note instead.)

**A comment on marked words** (the usual reviewer's comment): with the **Select** tool, drag
over the words, choose **Highlight with a note** on the bar that appears (or in the right-click
menu), type the comment in the card that opens in the comment list and choose **Save**. Resting
the pointer on the highlight shows the comment, and so does any other PDF reader.

**Text boxes and callouts**: choose **Text box**, click where the text should start, type it
on the page, then click the page or press Ctrl+Enter to place it (Esc cancels). A callout is
typed the same way after you drag from the point it is about to where its box goes. The text
takes the chosen colour; a light colour such as the highlighter's yellow is written in black,
so that it can be read on paper.

**Finding a comment on the page**: each card in the comment list says where its comment
belongs. A highlight, underline or strike-out card quotes the words it marks, and on a
manuscript with line numbers the title gives the lines, as in "Highlight · page 2 · L52".
Click a card's title to bring that comment to the middle of the page with an outline around it;
rest the pointer on a card to outline its comment when it is in view. The other way round,
click a comment on the page and its card is picked in the list.

**Reading a comment on the page**: point at a highlight, a sticky note or any other comment
to see who wrote it and what it says, with any tool. Long comments wrap in the comment list, in
the Comment tool and in the side panel.

- **Merge reviewers' comments**: import the comments from reviewers' copies.
- **Comment list (.csv)** and **Flatten** (burn comments into the page).
- **Export → Reading notes** writes all highlights with the text they mark (section 10).
  Tick **Keep notes in a folder** and choose a folder (an Obsidian vault, for example): each
  time you save a PDF, its highlights and notes are written to `<folder>/<file name>.md`,
  with a link back to the PDF, so your notes stay up to date by themselves.

### 5.4 Response to reviewers

**Response to reviewers** (Comment tool → ✉ Response to reviewers) is for the other side: your
own paper came back with reviews. Paste the decision letter into the box. Each heading such as
*Reviewer #1*, *Referee B* or *Editor's comments* starts a reviewer, and their numbered or
bulleted points (or, without numbers, their paragraphs) become separate comments; the greeting
before the first heading is left out. If the reviewers commented the PDF itself instead, leave
the box empty: each comment author becomes a reviewer, with the comments in page order and their
line numbers. **💾 Save as Word…** writes the response letter: a heading per reviewer, each
comment quoted and numbered (E.1 for the editor, R1.1, R1.2 for Reviewer 1, …) with the place
it refers to (L42–45, p. 7), then *Response* and *Changes* lines to fill in. **📋 Copy as text**
gives the same as plain text. Command line: `glyphbind response-letter letter.txt --docx
response.docx` (or a commented .pdf instead of the letter).

## 6. Scans and OCR

**Straighten a photographed page** (Scan & OCR tool): for a page photographed at an angle.
**Find the sheet** detects it against a darker background and flattens it into a rectangle.
**Click 4 corners** lets you click top-left, top-right, bottom-right, bottom-left yourself. The
text layer is dropped, so recognise the text again afterwards.

**Check recognised text** (Scan & OCR tool) reads the pages again and lists the words
the reader was unsure of (below a confidence you choose, 70 % by default). Click one to see it
on the page, type the correct word and press ✔. The hidden text layer is corrected and the scan
image stays as it is. On a scanned 1994 Meteoritics paper, the doubtful words were mostly
mineral formulas and the page header.

The **Scan & OCR** tool:

- **Scan** from a scanner (Windows WIA), as a new document or inserted pages.
- **Straighten** skewed scans and **clean up** (whiten the background, remove specks).
- **Recognize text (OCR)**, so scanned pages can be searched, selected and copied. The page
  image is not changed; an invisible text layer is added over it. The reader is built in: there
  is nothing to install, it works offline, and the pages never leave your device. Choose
  **Without text** (pages that have none yet), **Current page** or **All scans**. *All scans* also
  reads scanned pages again that came with hidden text of poor quality, and the new text takes the
  place of the old one (command line: `glyphbind ocr --again`).

### 6.1 Languages

The built-in reader needs no language setting. It reads English, German, French, Spanish,
Italian, Portuguese, Dutch, Polish, Czech, Swedish, Turkish, Latin, Chinese and Japanese, and
Greek letters and symbols in formulas (α, Δ, µ, ±).

Other scripts: open **Russian, Hindi, Arabic and other scripts** in the panel and tick the
language of the page: Russian, Ukrainian, Greek, Korean, Hindi, Bengali, Arabic or Persian.

- These are read by Tesseract, which comes with Glyphbind: there is nothing to install or
  download, on computers and phones alike.
- Tick a language only for pages written in it: Tesseract then reads them instead of the
  built-in reader.
- On a computer, `glyphbind languages add mar` downloads a further Tesseract language (here
  Marathi) from the Tesseract project; it is then listed in the panel as well.

The built-in reader uses the PP-OCRv6 models of PaddleOCR, a larger one on computers and a small,
fast one on phones (PaddlePaddle Authors, Apache License
2.0: <https://github.com/PaddlePaddle/PaddleOCR>).

## 7. Forms, signatures and security

### 7.1 Fill & Sign

Fill text fields, check boxes, radio buttons and lists; create fields; import and export
form data (XFDF); draw a signature.

**Barcode field** (Fill & Sign → Create fields): choose QR code, Data Matrix or PDF417 (a wide, flat code; drag out a wide box), then drag out the field. With no text typed, the code
holds every field's name and value and is redrawn whenever the form is filled, so a returned
paper copy can be read back with a scanner or phone. With text (a DOI, a web address) it holds
that text. **Arrange fields**: tick fields, then align them (left, right, top, bottom, centre),
space them evenly, or give them the same width or height as the first one ticked.

**Date field** and **Image field** (Create fields): a date field accepts a date typed in
any usual way (30/11/2025, 2025-11-30, 30 Nov 2025) and writes it in its pattern, chosen
under Field format. It refuses dates that do not exist. An image field is a button that shows
a picture: **Choose image…** next to it in the field list puts a PNG or JPEG in it, fitted to
the box. In Acrobat, clicking it asks for a picture.

**🔍 Detect form fields** (Create fields) finds the places to fill in on a flat form and
creates named fields there. It finds fill-in lines and underscores, empty boxes, table cells
with the label printed at the top, check boxes (named after the text beside them), "$" amount
cells, and rows of digit boxes (one comb field). It works on the selected pages, or all pages.
On four IRS forms it found about four in five of the real fields. Check the result: an empty
table cell on an instruction page also becomes a field.

**Tab order** (Fill & Sign): the order Tab moves through the fields on every page is by
row, by column, by structure (tags), or the order the fields were added.

**Field properties** (as in Acrobat's Properties dialog): choose a field and set its tooltip
(also read by screen readers), read-only, required, multi-line (text wraps), a character
limit, alignment, font size (0 fits the box), border and fill colours, and a default value.
**Apply** redraws the field. Command line: `form --prop "Notes=multiline:yes"`.

**JavaScript.** Forms written for Acrobat run their scripts in Glyphbind:
custom calculation, validation, keystroke and format scripts, document-level scripts, and
buttons with JavaScript actions (**▶ Click** in the field list). Scripts can use
`this.getField("name").value`, `event.value` / `event.rc`, `app.alert`, `util.printf`,
`util.printd`, `resetForm`, `AFSimple_Calculate`, `AFNumber_Format`, `AFRange_Validate` and the
other AF functions. They run in a built-in engine (Boa) with a limit on runaway loops, and see
only the form's fields, so they cannot reach your files or the network. Under
**Field format and calculation**, **Custom script** sets a field's own calculation. The **JavaScript** section
lists and edits document scripts and has a **Console**: type a script, press **▶ Run**, and see
its output. Changes it makes to fields are kept. Scripts can also show or hide fields (`display.hidden`,
`display.visible`), make them read-only or required, and a check box's own action runs when
you tick it, so dynamic forms behave as in Acrobat.

**Field format and calculation**: choose a text field and set its format. Formats are
**Number** (decimals, currency symbol, thousands separator), **Percentage**, or **Date**
(dd/mm/yyyy, mmm d, yyyy, yyyy-mm-dd HH:MM…). Set its calculation: **Sum**, **Product**,
**Average**, **Minimum** or **Maximum** of ticked fields, or an **Expression** such as
`price * qty + shipping`. Calculated fields update whenever a field is filled.
**Calculation order** lists them top to bottom. Move a field below the fields it uses, as in Acrobat's
"Set field calculation order". These are stored as Acrobat's own form scripts
(AFNumber_Format, AFDate_FormatEx, AFSimple_Calculate, simplified field notation), so the
form works the same in Acrobat. Glyphbind works them out itself and runs no other JavaScript.

**Duplicate a field across pages**: choose a field and the pages (e.g. a sample ID on every
page); the copies are the same field, so they always show the same value.

**Merge filled forms into a spreadsheet…** (Form data) takes the returned copies of a form
and writes one row per file and one column per field (.xlsx or .csv).

For paper forms without fields, choose a mark (✔ check mark, ✖ cross, ● dot, ◯ circle or
— line), its size and colour, then **Click to place the mark** and click on the page.

**🔓 Unlock read-only fields** clears the read-only flag of every field.

**Highlight fields** tints every form field on the page (required ones outlined in red).
**🧹 Clear form** puts every field back to its default value, or empties it; on the command
line, `glyphbind form in.pdf --clear --output out.pdf`.

**Document actions** (Fill & Sign → JavaScript): scripts for Document Will Close, Will Save,
Did Save, Will Print and Did Print, as Acrobat's Set Document Actions. **Page actions** set
scripts for when the current page opens or closes (Acrobat's Page Properties → Actions). Glyphbind stores them
for Acrobat and other readers. It does not run them itself.

### 7.2 Certificates (digital signatures)

- Create a digital ID, or import a .pfx / .p12 file; export your ID.
- Sign visibly or invisibly; add a trusted timestamp. A file that is unchanged since
  opening is signed by appending, so earlier signatures stay valid.
- **Certify as the author** (before anyone else signs) and choose what is allowed afterwards:
  *no changes*, *filling in forms and signing*, or *forms, signing and commenting*. Changes
  outside that level show the certification as broken. At *no changes*, Glyphbind also refuses
  to add further signatures. Acrobat shows such a file as certified (blue ribbon).
- Opening a signed file shows a bar: valid, changed after signing, trusted or not.
- **Signature field (to sign later)** (Fill & Sign → Create fields) places an empty signature
  field, e.g. for an examiner. The Certificates tool lists empty signature fields, and
  **✍ Sign "…"** signs in that field with your digital ID.
- **View signed version** (for a signature followed by later changes) opens the document
  exactly as it was signed, in a new tab. **Compare with current** lists the words changed
  since. **Clear all signatures** removes the signatures but keeps empty signature fields to
  sign again.
- Trust list, Windows' certificate authorities, revocation checks (asks the certificate authority's OCSP
  service, else downloads its revocation list), and issuing IDs for
  colleagues from your own ID.
- **Add long-term validation data…** saves a copy of a signed file with each signer's
  certificate chain and the signed revocation answers stored inside it (PAdES-LTV). The
  signatures stay valid, and **Check revocation** can then answer from the file itself:
  offline, and years later when the certificates have expired.

**Document timestamp** (Certificates): a trusted timestamp for the whole file (RFC 3161), proving
it existed unchanged at that moment, without anyone signing it. Glyphbind checks such timestamps
too, including timestamp servers that sign with elliptic-curve (ECDSA) keys.

**Digital IDs in Windows (store, smart card)** → **Show them** lists the IDs Windows keeps,
including smart cards and USB tokens, and **Sign…** signs with one. The private key never leaves
Windows, which asks for the card's PIN itself. On the command line: `glyphbind store-ids` and
`glyphbind sign in.pdf out.pdf --store "Your Name"`.

### 7.3 Protect and Redact

- **Protect**: AES-256 passwords and permissions; remove hidden information (scripts,
  metadata, attachments).
- **Security policies** (top of the Protect tool): save the password settings or the
  certificate recipients, with their permissions, under a name. **Apply** then protects any
  document the same way in one click. Saved passwords are encrypted by Windows for your account
  only, never written as plain text. With *Save passwords* unticked, the policy uses the
  passwords you type each time. Policies are kept in `%APPDATA%\Glyphbind\policies.json`. They
  are also offered as Batch steps (`policy=NAME` in a recipe), and from the command line as
  `protect --policy NAME`, `policies`, `policy-add` and `policy-remove`.
- **Encrypt with certificates** (Protect tool): instead of sharing a password, add the people
  who may open the file. Use **Add my ID** and **Add certificate files…** for colleagues' .cer
  files. Each of them opens the file with their own digital ID; the permissions above apply to
  them. Add your own ID, or you cannot open the saved file yourself. When you open such a file,
  a *Digital ID required* window asks for your .pfx and its password.
- **Redact**: mark text (select it → Mark for redaction) or areas, then **Apply**. The text
  and images under the marks are removed from the file, not just covered. On a scanned page
  only the marked part of the page picture is blanked; the rest of the scan stays. Text that
  lies on top of other text is removed with it, so check the result before sharing it.
  Copies of a redacted phrase that no page shows any more are blacked out too: in bookmarks,
  alternative texts and the document properties. Comments are left as they are; the app tells
  you when one still holds the phrase.
- **Text on boxes**: print a code on every redacted area, e.g. a U.S. FOIA exemption
  ((b)(6)) or Privacy Act code from the **Codes** list, or any text you type. It is sized to
  fit each box.
- **Search & Redact**: choose a pattern (e-mail addresses, phone numbers, credit card numbers,
  social security numbers, dates, web addresses, DOIs, or your own regular expression) and press
  **Mark all**. Every match on every page is marked. Check the marks (click one to go to its page,
  × to drop it) before **Apply**. Card numbers must pass the card checksum. Number patterns are
  skipped when they are part of a longer run of numbers, so page ranges and ISSNs in a reference
  list are not taken for phone numbers.

## 8. Compare

Compare two versions of a paper: open the newer one and pick the earlier one.

- **Text**: every change word by word, with a few words around it: what was taken out is red and
  struck through, what was put in is green. Click a change to see it on the page. Text that only
  moved to another line, column or page is no change, so a paragraph added on page 1 is one change
  and not a list of every line behind it. A manuscript and its typeset version can be compared as
  well. Running heads are compared once; page numbers and the line numbers of manuscripts are left
  out, and so are differences of spacing in formulas.
- **Visual comparison** overlays the pages and marks the pixels that differ. Pages that belong
  together are laid over each other also where a page was added or removed before them.

**Save report…** writes an HTML summary of every change (removed in red, added in green).

## 9. Library: search all your PDFs

The **Library** tool keeps a full-text index of a folder and all its subfolders.

1. **Choose folder…**, then **Build index**. The first run reads every PDF (about 6 minutes for
   3,000 papers); later **Update index** only reads new or changed files.
2. **Search**: every word must appear; put a phrase in "quotes". Results show the file, the
   page of the first match and a snippet. Click a result to open it at that page with the
   words highlighted. Two additions narrow a search:
   - **a range with a unit** finds papers that give a value in it: `ringwoodite 20-25 GPa`,
     `grain 5 to 10 µm`, `1200..1500 K`. A value written as a range ("18–22 GPa") counts when
     it overlaps.
   - **year:2015** or **year:2010-2020** keeps papers from those years (the year in the file
     name, as in `Author_Year_Journal_Title.pdf`, else the first year on page 1).
   - **author:gillet** and **journal:epsl** (or `journal:"earth and planetary"`) keep papers
     with that name in the file name or on page 1 (for authors, near its top).
3. **Find duplicates**: identical files, files with the same DOI or the same text, and PDFs
   that contain another paper in full (binders). Nothing is deleted; **📂** shows a file in
   Explorer.

4. **Literature map** (**🕸 Map citations**): from the DOIs in each paper's reference list,
   the papers in your folder that others in it cite (most cited first; hover to see who cites
   them), and the papers your papers cite that are **missing from the folder**, most cited
   first. Click a missing DOI to open it, or **📋 Copy all DOIs** and paste them into Zotero's
   "Add item by identifier". **💾 Save as CSV…** writes every citation (citing file, cited DOI,
   cited file) for a spreadsheet or a network program such as Gephi. Only references printed
   with a DOI count, so older papers contribute less.

### 9.1 Zotero and keeping the index current

The index is brought up to date by itself the first time you open the Library in a session
(only new and changed files are read). If Zotero is installed, **Zotero's PDFs** indexes the
PDFs attached in your Zotero library (`Zotero/storage`).

Files over 250 MB are indexed by name and checksum only (reading them needs more memory
than most PCs have free). Scanned PDFs need OCR before their text can be found.

With Zotero running, **➕ Zotero** in the reference panel (chapter 11, Inspect) adds a paper to the
collection open in Zotero.

## 10. Export

- **XML…** writes XML 1.0 following the document's tags (one element per tag, with its text
  and alternate text). An untagged document gives one part per page with its paragraphs.
- **Tables on this page: Copy as Markdown / Copy as LaTeX (booktabs)** (Export panel); on the
  command line, `glyphbind tables paper.pdf tables.md` or `tables.tex`.
- **CBZ comic…, EPUB e-book…, Slide-show video…**: pages as pictures in a CBZ, the text as an
  EPUB 3 e-book (by sections; passes the W3C EPUBCheck validator), or an AVI video showing each
  page for a few seconds. **Photos on this page as pictures…** saves each photo of a scan of
  several photos as its own picture.
- **JPEG 2000…** saves the current page as a .jp2 image (about 20:1 compression). On the
  command line, `convert file.pdf out.jp2 --pages 1-5` writes one image per page.
- **File → Create PDF from Office file…** converts Word, Excel, PowerPoint and OpenDocument files
  through Microsoft Office, or LibreOffice where Office is not installed. Links stay links, Word's
  headings become bookmarks, and web and mail addresses typed as plain text become links.
- **The Glyphbind tab in Word, Excel and PowerPoint** (Windows; ticked in the installer, or
  Help → Office and printing): **Create PDF** saves the open document as a PDF and opens it here;
  **Preferences** sets how. **Create and E-mail** attaches the PDF to a new message, which you send
  yourself. **Create Small PDF** and **Create PDF/A** do what they say. In Word, **Mail Merge** makes
  one PDF for each record, and **Comments from PDF** brings a reviewer's comments into the document,
  each on the words it marks (one whose words are not found goes to the start, with its page number).
  **File → Save as Glyphbind PDF** is the same as Create PDF. The Store version cannot add the tab.
- **The Glyphbind PDF printer** (Windows; Help → Office and printing, or the installer): choose it in
  any program's Print window to get a PDF. Windows asks for an administrator's consent when it is
  added, and each print asks where to save. Printing carries no links or bookmarks, in any program:
  use the Glyphbind tab when you want them.
- **The Glyphbind menu in LibreOffice** (Windows, macOS, Linux): Help → Office and printing → Add the
  Glyphbind menu to LibreOffice; confirm the extension there and restart it.
- **File → Create PDF from XPS file…** (or open or drop an .xps file) converts XPS and OpenXPS documents (for example from
  Windows' "Microsoft XPS Document Writer"). Text stays searchable text in the document's own
  fonts, with gradients as real gradients.
- **File → Create PDF from Markdown, SVG, e-mail, EPUB or CBZ…**: Markdown (with tables and
  footnotes), SVG drawings, e-mails (.eml: headers, body, inline pictures, and attachments
  attached to the PDF), EPUB e-books (chapters in reading order, with pictures) and CBZ comics.
  The first four are laid out by Edge or Chrome, as web pages are. CBR comics (RAR) are not
  read: repack them as CBZ.
- **File → Open and repair a damaged PDF…** rebuilds a broken cross-reference table from the
  objects in the file. **File → Rename the file from its title** names it after the title in
  its properties, or the largest text on page 1.
- **File → Print with options**: odd pages only, even pages only, in grayscale, or just an area
  you drag over.
- **File → Create PDF from clipboard…** makes a PDF of a copied picture (a screenshot, a
  figure copied from another program) or, failing that, of copied text, wrapped on A4 pages.
- **Web capture** (File → Create from web page): **Also capture linked pages** follows the
  page's links 1–3 levels deep (on the same site unless you untick it, at most 50 pages). The
  result is one PDF with a bookmark per web page.

- **HTML by bookmarks…** writes one web page per section (the first bookmark level with several
  entries), plus `index.html`, with Contents / previous / next links.
- **File → Create PDF Portfolio…** puts any files (PDFs, spreadsheets, images, data) into one
  PDF with a cover page listing them. Acrobat shows it as a portfolio. In Glyphbind the files
  are in the attachments panel, where 📂 opens a PDF member in a new tab.

- **TIFF…** (all chosen pages in one multi-page file), **PostScript…** and **EPS…** (the current
  page, for layout programs) save the pages as images at the chosen resolution.
  **File → Send by e-mail…** opens a new message in your mail program (e.g. Thunderbird or Outlook) with the
  document attached as it is now.

| Export | Result |
|---|---|
| Pages as PNG | Chosen resolution and pages |
| Word, RTF, HTML, text | Text in reading order with headings |
| Excel | One worksheet per page: its tables in rows and columns, sideways ones too, and the rest of the text line by line. Numbers keep the decimals printed |
| PowerPoint | One slide per page |
| **Export tables** | Finds the tables of the paper and shows them; the ones you tick go to Excel (one worksheet each), Word or CSV with their caption, merged heads, bold, italic and small letters, lines and notes. In Excel, numbers are numbers with the decimals printed. When a table is missing or cut, type the pages it is on and press **Find there**. A table printed as a picture is named below the list: **Read from the picture** recognizes its text (check the numbers afterwards) |
| **Figures with captions** | Each "Fig. N" as a PNG (200 dpi), plus a Markdown file of all captions |
| **Reading notes → Markdown / Word** | Highlights with the text they mark, notes and replies, page by page |
| Save pages as a new PDF, split into files, PDF from images | |

## 11. Inspect: properties, references and media

- **Document**: file facts, Fast Web View, JavaScript, counts of bookmarks, comments and fields.
- **Reference (DOI)**: the DOI is read from the paper. **🔍 Look up** fetches the details from
  Crossref (only the DOI is sent). Without a DOI, **Search by title** shows candidates; press
  **Use** on the right one. Then copy a citation, BibTeX or RIS, save a .bib file,
  **Rename file** to `Author_Year_Journal_Title.pdf`, or **Fill document properties**.
  **Style** picks how the citation is written: Glyphbind's own, APA 7, Nature, Elsevier
  name–year journals (EPSL, GCA, Icarus) or Vancouver; **📋 Citation** copies it in that style.
  **➕ Zotero** adds the reference to the collection open in Zotero (Zotero must be running;
  it goes through Zotero's own connection on this computer, so nothing leaves it).
- **Video, sound & 3D**: lists media in the PDF; ▶ plays it, 💾 saves it.
- **Initial view**: how the file opens in Acrobat and other viewers. You can set the
  navigation panel (bookmarks, pages, attachments, full screen), the page layout (single,
  continuous, two-up, cover page), the magnification and the page to open at. You can also show the
  document title instead of the file name, and resize, centre or hide parts of the window.
- **Accessibility full check** (top of the Inspect tool): Acrobat's 32 rules in seven
  groups (document, page content, forms, alternate text, tables, lists, headings). Each rule
  is passed, failed, needs a manual check, or not applicable. **Fix** sets the tab order, shows
  the title or sets the language, and **Save report…** writes an HTML report.
- **Tags**: the structure tree. Select a tag to go to its page, change its type (e.g. P →
  H2), set its alternate text, or remove it (what it holds moves up to its parent).
  **Draw boxes in reading order** (the Reading Order tool): choose a type (P, H1, Figure,
  Table… or Artifact) and draw a box around content. What is inside becomes one tag of that
  type, after the existing ones, so drawing boxes one after another sets the reading order.
  **To artifact** changes a tag to an artifact. Its content stays on the page but is marked
  as decoration that screen readers skip. Use it for page numbers, running heads and
  ornaments.
- **Preflight profiles**: Basic, Print (press-ready), Archive (PDF/A-like), Web and e-mail,
  and Accessibility, each a list of checks with limits. These include image resolution, RGB,
  spot colours, transparency, hairlines, fonts, trim box, comments, form fields, layers, title,
  tags, language and PDF version. **Edit…** makes your own profile: tick checks, set limits and
  warning or error. Your profiles are kept in `%APPDATA%\Glyphbind\preflight_profiles.json`.
- **Metadata**, **preflight** and **accessibility** checks,- **Metadata**, **preflight** and **accessibility** checks, **auto-tagging** (headings,
  paragraphs, lists, tables, figures) and alternative text for figures, document JavaScript.

## 12. Print production and standards

**Set page boxes**: the trim box (finished size), bleed box (artwork beyond the trim), art
box and crop box, as margins inside the media box, for chosen pages.
**Show page boxes on the page** draws them: trim green, bleed blue, art red, crop black. Command line:
`glyphbind boxes in.pdf --set TrimBox=9,9,9,9 --output out.pdf`.

- **Convert to CMYK** through a press profile (Coated FOGRA39 and others installed with Windows):
  text, drawings, images and gradients. Spot colours stay as they are, because they print as their own ink.
- **Convert to grayscale**; **ink separations** and total ink coverage against a limit, separated
  through the chosen press profile (estimated from screen colours if none is installed).
- **Embed fonts** the PDF uses but does not contain (from Windows' fonts, including OpenType
  .otf fonts and font collections such as Cambria).
- **PDF/A-2b** (archiving), **PDF/X-4** (print, with a press profile), **PDF/E-1** (engineering).
- **Convert all spot colours to process** (Ink manager): each spot colour is printed with
  the process inks its own definition gives (exponential, sampled, stitched and PostScript-
  calculator tint functions are evaluated). Text and drawings are converted; images and
  gradients drawn in spot colours keep them.
- **Ink manager**: the spot colours (Separation / DeviceN inks, e.g. PANTONE) used in the
  document, their process fallback and the pages that use them.
- **Printer marks**: crop, bleed and registration marks, colour bars (C, M, Y, K, overprints, black
  tints) and page information (file, page, date) around each page's trim box. Marks print on every
  plate. The page grows to make room, and the TrimBox and BleedBox are set (bleed 0–10 mm, 3 mm by
  default). Artwork beyond the bleed is hidden. Marks go on the selected pages, or every page.
- **Fix hairlines**: line widths below a minimum (0.25 pt by default), including zero-width lines,
  are raised to it so they do not vanish on a press.
- **Optimize**: lossless clean-up, image downsampling, **Fast Web View** (opens page 1 first
  over the web), and **Audit space usage**, a table of what the file's bytes are spent on (images,
  fonts, page content, comments and fields, metadata, tags, bookmarks…).
- **Black-and-white scans (JBIG2 / CCITT G4)** (Optimize): scanned text pages become black and
  white, compressed with lossless JBIG2 or fax compression (CCITT Group 4), whichever is smaller
  for each page; often 5–10 times smaller than before. On a 1992 journal scan, the 11 text
  pages took 395 KB as JBIG2 against 539 KB as G4 (27 % less). A page counts as a
  scanned text page when its image covers at least half the page and is mostly paper and ink;
  photos and small pictures are left alone. Batch step `monochrome`.
- **Grain statistics** (Measure): with three or more values, a small histogram sits under the
  count, mean, median, spread and range.
- **Remove invalid links and bookmarks** (Optimize): links and bookmarks that point to
  missing pages or destinations, and named destinations nothing uses.
  **Content stream audit** counts the drawing operations by kind.

## 13. Batch processing

The **Batch** tool runs the same steps over many files: remove hidden content, optimize,
downsample images, watermark, page numbers, flatten comments, embed fonts, PDF/A,
password, Fast Web View and OCR. Each file is written as `<name>_processed.pdf` in the folder
you choose; the originals are never changed and a failing file does not stop the others.
A running batch can be cancelled from the status bar ("N running" → Cancel): it stops after
the file being processed, and the files already finished are kept.

**Ready-made actions** (the first list under Steps) are Acrobat's six predefined actions:
- **Make Accessible**: OCR, detect form fields, tag, language, tab order.
- **Archive Documents**: embed fonts, PDF/A.
- **Publish Sensitive Information**: redact e-mail addresses and phone numbers, remove hidden
  information, optimize.
- **Optimize for Web and Mobile**: downsample, optimize, Fast Web View.
- **Optimize Scanned Documents**: OCR, optimize.
- **Prepare for Distribution**: remove hidden information, watermark, page numbers.

Pick one and adjust its steps if needed. On the command line, use
`glyphbind batch --action "Make Accessible" --out-dir out *.pdf`. Recipes can also use the steps
`tag=en`, `detect-fields` and `redact=email` (or phone, card, ssn, date, url, doi).

**Save recipe…** writes the steps to a text file, one per line, so the same steps can be
loaded again later (**Load recipe…**) or run from the command line with
`glyphbind batch --recipe`. Passwords are never saved in a recipe. A recipe looks like this:

```
# Clean up downloaded papers
remove-hidden
ocr=eng
downsample=150:80
watermark=DRAFT
page-numbers
```

## 14. The command line

`glyphbind.exe` does the same work from scripts. `glyphbind <command> --help` explains each
command; every command writes a new file and leaves the input unchanged.

| Group | Commands |
|---|---|
| Read | `inspect`, `preflight`, `text`, `search`, `scale-bars`, `compare` (alias `diff`, exit code 1 when different), `verify` (`--revocation`) |
| Pages | `merge` (each file's links, page numbers and bookmarks stay, under a bookmark with its name), `split`, `split-by` (`--every N`, `--size-mb X`, `--bookmarks`), `rotate`, `bates`, `impose` (`--n-up 2x2 --border`, `--booklet`, `--poster 200 --tile a4 --overlap 18`) |
| Signatures and encryption | `sign` (`--certify 1/2/3`), `verify`, `ltv`, `protect --policy`, `policies`, `policy-add`, `policy-remove`, `encrypt-cert` (`--cert` per recipient, `--allow print,copy,…`), `decrypt-cert` (`--id my.pfx`) |
| Edit and protect | `redact` (`--text`, `--pattern` email / phone / card / ssn / date / url / doi, `--regex`, `--dry-run`), `links`, `initial-view`, `sanitize`, `protect`, `unlock`, `sign`, `ltv` |
| Optimize and standards | `optimize`, `space`, `ocr`, `languages`, `pdfa`, `pdfx`, `cmyk`, `grayscale`, `embed-fonts`, `tag`, `marks`, `hairlines` |
| Export | `convert` (.docx .xlsx .html .rtf .txt, and .tif .ps .eps at `--dpi`), `tables`, `notes`, `figures`, `merge-forms` |
| Check | `spell` (`--page-text`, `--lang en-GB`), `ocr-suspects` (`--below 70`), `inks`, `access-check` (`--report`, `--fix`), `tags`, `preflight --profile NAME` (`--list`), `content-audit` |
| Clean and convert | `layers` (`--hide`, `--show`, `--flatten`), `web-links` (`--remove-all`), `clean-links` `spots-to-process`, `perspective` (`--corners`), `comments-summary`, `duplicate-field`, `text --reflow`, `compare --report`, `tags --artifact N`, `search --attachments` |
| Forms and pages | `recognize-fields`, `js` (`--run`, `--file`, `--list`, `--add NAME=F.js`, `--field NAME=C:F.js`), `form` (`--set`, `--format date:dd/mm/yyyy`, `--calc total=SUM:a,b`, `--calc total=expr:price*qty`, `--order`, `--image`), `transition` (`--style Push --seconds 1 --advance 5`) |
| Batch | `batch --action "Archive Documents"`, `barcode --kind datamatrix` / `pdf417` |
| Comments | `comments` (`--export F.fdf`, `--import F.fdf|F.pdf`) |
| Print | `boxes` (`--set TrimBox=L,B,R,T`) |
| Pages (clean-up) | `blank-pages`, `auto-rotate`, `split-separators` (`--marker`, `--blank`), `split-grid --grid 2x1`, `long-page`, `scale-paper --paper a4`, `template` (`--make`, `--spawn`, `--remove`, `--list`), `import-layer` |
| Convert and edit | `to-pdf` (.md .svg .eml .epub .cbz .html), `export` (.cbz .epub .avi), `overlay` (`--under`, `--repeat`), `recolour` (`--invert`, `--text`, `--background`), `remove-images`, `scan-look`, `unlock-fields`, `uncompress`, `repair`, `extract-photos`, `rename` (`--apply`), `discard`, `transparency` |
| Signing and standards | `timestamp` (`--server`), `store-ids`, `sign --store NAME`, `pdfa-check` |
| Research | `synctex` (`--forward F.tex:L`, `--inverse P,X,Y`), `comments --export F.md/F.xfdf/F.csv`, `comments --import F.xfdf`, `tables F.pdf out.md/out.tex`, `plugin-check` |
| Automation | `watch FOLDER --out-dir DIR --recipe R.txt` (or `--action`, `--once`) |
| Images | `images FILE FOLDER` (JPEG and JPEG 2000 as they are; JBIG2, fax and other images as PNG) |
| Maps, signatures, web | `geo` (`--at 1:X,Y`, `--find "LAT, LON"`, `--distance`, `--register 1:X0,Y0,X1,Y1 --corners "TL;BR"`), `signed-version` (`--signature N`, `--clear`), `web-capture` (`--levels`, `--max`, `--any-site`), `from-xps`, `tags --region 1:X0,Y0,X1,Y1 --as H1`, `convert` to `.xml` / `.jp2` |
| Forms and packaging | `barcode` (`--text` or the form's data), `merge-forms`, `portfolio`, `html-split` |
| References and library | `cite`, `library index / search / duplicates` |
| Many files | `batch` |

Examples:

```
glyphbind cite paper.pdf --format bibtex >> references.bib
glyphbind ocr scan.pdf scan_searchable.pdf --lang deu+eng
glyphbind tables paper.pdf tables.xlsx
glyphbind library index D:\Papers
glyphbind library search "\"post-stishovite\" raman"
glyphbind batch --steps ocr,embed-fonts,pdfa --out-dir archived *.pdf
glyphbind batch --recipe cleanup.txt --out-dir cleaned *.pdf
glyphbind redact form.pdf --pattern email --pattern phone --dry-run
glyphbind links paper.pdf paper_linked.pdf
glyphbind spell manuscript.pdf --page-text
glyphbind portfolio "Katol project.pdf" paper.pdf data.xlsx images\*.png
glyphbind ocr-suspects old_scan.pdf --pages 1-3
glyphbind merge-forms returned.xlsx forms\*.pdf
glyphbind redact report.pdf public.pdf --pattern email --label "(b)(6)"
glyphbind marks poster.pdf poster_marks.pdf --bleed 3
glyphbind sign thesis.pdf thesis_certified.pdf --id me.pfx --password ... --certify 2
glyphbind encrypt-cert data.pdf data_locked.pdf --cert supervisor.cer --cert me.cer
glyphbind initial-view thesis.pdf thesis_out.pdf --mode UseOutlines --zoom FitH --title true
glyphbind diff old.pdf new.pdf
glyphbind ltv signed.pdf signed_LTV.pdf
```

**Benchmark**: `glyphbind bench papers\*.pdf > bench.csv` times opening, rendering at 150 dpi and
reading the text of each PDF (the median of three runs; `--repeat`, `--pages`), then checks the
accuracy of grain sizes and plot reading on generated test inputs whose true values are known,
and prints the peak memory. The first line names the version, system and number of threads, so
the numbers can be reported and repeated.

Set the environment variable `GLYPHBIND_OFFLINE=1` to keep the command line off the internet.

On Windows, `glyphbind.exe` is a small program that runs the command line inside
`glyphbind-app.exe` next to it, so keep the two together.

## 15. Keyboard shortcuts

| Keys | Action |
|---|---|
| Ctrl+K | Command palette: type part of any command's name, Enter runs it; it also lists matching sections of this manual |
| Shift+F1 | Search the user manual |
| Ctrl+O | Open |
| Ctrl+N | New blank PDF |
| Ctrl+S / Ctrl+Shift+S | Save / Save as |
| Ctrl+W | Close the tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Ctrl+P | Print |
| Ctrl+Z / Ctrl+Y | Undo / Redo |
| Ctrl+C | Copy the selected text |
| Ctrl+F | Find |
| F3 / Shift+F3 | Next / previous match |
| Ctrl+L | Full screen (Esc leaves) |
| Ctrl++ / Ctrl+- / Ctrl+wheel | Zoom |
| Ctrl+0 / Ctrl+1 | Fit page / Actual size |
| ← → | Previous / next page (pair of pages in the two-page view) |
| Page Up / Page Down | Scroll by a screen; previous / next page in the single page view |
| ↑ ↓ | Scroll a little |
| Home / End | First / last page |
| Ctrl+A | Select all text on the page |
| Ctrl+A, Delete (Organize) | Select all pages, delete selected pages |
| Esc | Leave the current tool, clear the selection |
| Shift while dragging (Measure) | Keep the line straight |

## 16. Where Glyphbind keeps its data

Everything is in `%APPDATA%\Glyphbind`:

| Item | Contents |
|---|---|
| `settings.json` | Theme, night reading, offline mode, author name, OCR languages, recent files and positions, library folder, pinned toolbar buttons |
| `library.bin` | The library index |
| `recovery\` | Copies of unsaved work (removed after a normal save, close or quit) |
| `tessdata\` | OCR languages you added |
| `trusted\` | Certificates you trust |

Deleting `settings.json` restores the default settings.

## 17. Troubleshooting

**Deep zoom**: past the largest picture your graphics card takes in one piece, the page is shown
slightly soft instead of being re-drawn sharper; use the Loupe for fine detail.

**Help → Diagnostics** (or `glyphbind doctor`) lists what Glyphbind found for the features
that need them: the text recognition models and languages, spelling dictionaries, Edge or
Chrome, Microsoft Office, installed fonts, and whether offline mode is on. It also runs quick
self-tests of the page renderer and the JavaScript engine. **Copy report** puts it all on the
clipboard, for a bug report.

| Problem | What to do |
|---|---|
| Text cannot be selected or found | The page is a scan: run OCR (section 6) |
| Russian, Hindi or Arabic text is wrong after OCR | Tick the document's language (6.1) |
| A citation is not clickable | It may be split across two lines, or the paper has no recognisable reference list |
| The DOI lookup fails | It needs internet (and **View → Offline mode** off); check the DOI, or use **Search by title** |
| A very large PDF keeps fewer undo steps | By design: undo copies stay under about 1.5 GB of memory (at least 3 steps) |
| A binder over 250 MB is not searchable in the Library | Index the individual papers instead (they are found anyway) |
| "Recover unsaved changes?" appears | Glyphbind did not close normally last time; choose Recover or Discard |
| The window pauses after each edit | See **Slow to respond** below |

**Slow to respond**: each edit keeps a copy of the document for undo, so on a very large file
(hundreds of MB) an edit can pause the window briefly; on papers and books it is not noticeable.
To report a slowdown, start Glyphbind with the environment variable `GLYPHBIND_FRAME_LOG` set to
a file path (in PowerShell: `$env:GLYPHBIND_FRAME_LOG="$HOME\glyphbind-slow.txt"; glyphbind-app`):
every moment the window took longer than 50 ms is written there, with the last action named,
and you can send that file with `glyphbind bench yourfile.pdf` output.

## 18. Research and power tools

### 18.1 Split view, workspaces and reading comfort

**View → Reading tools → Split view** shows a second page beside the first, with its own page number, for
comparing a figure with its discussion. Tick **Follow** to keep it the same number of pages
ahead of (or behind) the main view as you read, e.g. the References always beside the text.

**Workspaces**: the picker at the top of the left rail shows only the tools for a kind of work:
Reading, Research & SEM, Legal & forms, or Prepress & PDF/UA (Everything shows all). Every
command is still reachable from the menus and Ctrl+K.

**Scrollbar markers** (continuous view): small ticks beside the scrollbar show where search hits
(amber), comments (blue) and redaction marks (red) are; click one to go there.

**Night reading** now leaves pictures (photos, plots, micrographs) in their own colours; untick
**View → Keep pictures in colour** to invert them too.

**View → Interface size** makes menus, panels and their text 90–150 % of normal (the page zoom
is separate). On a screen at 100 % Windows scaling, 110 % or 125 % gives larger, sharper text.

**The pointer over the page** is drawn by Glyphbind in a colour that shows on the page under it:
black on light paper and white on dark paper (night reading, dark page colours, dark figures),
with a thin outline of the other colour. Selected text is shaded deep blue on light paper and
light blue on dark paper, whatever the app's own theme.

**Keys**: View → LaTeX, SyncTeX and keys switches between Acrobat-style keys and Vim-style keys: j / k scroll,
Ctrl+D / Ctrl+U half a page, h / l previous / next page, gg / G first / last page, / search,
n / N the next / previous page with a search hit.

### 18.2 LaTeX and Typst: SyncTeX and auto-reload

**LaTeX and Typst**: Glyphbind reloads the PDF when your compiler rewrites it, keeping the page
and zoom (never while you have unsaved edits; View → LaTeX, SyncTeX and keys → Reload when the file changes). With
SyncTeX (`pdflatex -synctex=1`), **Ctrl+click** on the page opens that line of the source in your
editor (View → LaTeX, SyncTeX and keys: the command, VS Code by default, `%f` file and `%l` line), and your editor's
forward search runs `glyphbind-app paper.pdf --forward paper.tex:LINE`, which shows the place
in the open window with a short flash. Command line: `glyphbind synctex paper.pdf --forward
paper.tex:42` or `--inverse 3,200,450`. **View → Reading tools → Marquee zoom**: drag a box, and the view zooms
until the box fills it.

### 18.3 Selection bar, comment summaries and XFDF

**Selected text** (the floating bar): besides copy, highlight and search, **M↓** copies it as a
Markdown quote with its source, **❝** copies "the quote" (Author et al. Year, p. N), **📚** finds
it in your Library, and **📖** looks the word up.

**Comment summaries and XFDF** (Comment panel):
**Summary as Markdown, by page / author / colour** writes every highlight (with the text it marks) and note;
**Export / Import comments (XFDF)** exchanges comments with Acrobat and PDF-XChange (highlights, underlines, strike-outs,
notes, text boxes, rectangles, ellipses, lines and drawings; replies are not imported).

### 18.4 Signatures and initials

**My signatures and initials** (Fill & Sign): draw one on the pad, or take a photo of it signed
on paper (the paper is removed and only the ink kept); then click it and click on the page to
place it. They are kept in Glyphbind's settings folder, on this computer only.

Saving edits **over a digitally signed file** breaks its signatures, so Glyphbind asks first and
offers to save a copy under a new name instead, keeping the signed original.

### 18.5 Redaction audit report

**Redaction audit report** (Redact panel, after applying): one page listing each redacted page,
the number of areas, the label (e.g. FOIA (b)(6)), when and by whom.

### 18.6 Watched folders

**Watched folder**: with steps chosen, **Watch a folder with these steps…** processes every PDF
that lands in a folder (once it has finished copying) into a results folder, until you stop it.

### 18.7 Plugins

**Plugins**: put files in `%APPDATA%\Glyphbind\plugins` (Inspect → Open plugin folder adds two
examples). A `.patterns` file holds redaction patterns, one `Label = regular expression` per
line; they appear in the Redact panel with **Mark all**. A `.js` file defines `check(doc)`, which
returns a list of problems; `doc` has `pages`, `text` (per page), `title`, `author`, `subject`,
`keywords`, `unembeddedFonts`, `fields` and `comments`. Scripts run in the built-in engine with
no file, network or system access, and a runaway loop is stopped. Inspect →
**Run plugin checks**, or `glyphbind plugin-check paper.pdf`.

Plugins can also **export** and **transform**: a script that defines `exportDoc(doc)` returning
`{ext, text}` appears in the Export panel as "Export with …" (your own formats); one that
defines `metadata(doc)` returning `{title, author, subject, keywords}` appears in Inspect as
"Set properties with …".

### 18.8 Reading sessions

**File → Reading sessions**: name the files you have open and save them as a session; later one
click reopens all of them, each at its page and zoom. The welcome screen lists your last few
sessions, with the workspace picker, offline mode and the manual.

### 18.9 Local AI (optional)

**Library → Local AI**: with a model server running on this computer (for example Ollama,
`http://localhost:11434`), Glyphbind can summarise the open document, answer a question from
passages it finds in your Library, and, in Inspect → Tags, draft alt text for the
figures on a page from the picture and its caption (a model that reads pictures, such as llava,
is needed for that). Only addresses on this computer are accepted, so nothing leaves it; check
the drafts before relying on them.

**Ask your library**: type a question such as "What shock pressure does ringwoodite in Tenham
record?" and press **Ask**. Glyphbind picks the eight pages of your Library that contain the
most of its words (not all words need to appear) and gives the model a passage of each. The
answer cites them as [1], [2] …, and the list under it links each number to its file and page:
click one to check the source.

**Equation to LaTeX**: **Library → Local AI → ∑ Equation to LaTeX…** (or the command palette),
then drag a box around an equation on the page. The model (one that reads pictures) returns its
LaTeX, which you can edit, copy, or copy as display math (`\[ … \]`). On the command line:
`glyphbind equation-latex paper.pdf --model llava --page 3 --area 0.1,0.4,0.9,0.5` (the area as
fractions of the page from the top left), or give a picture file instead of the PDF.
Check the result against the page before using it.

**Compare → click a change**: a change in the comparison list is outlined on the page when you
click it.

**Accessibility → Full check**: when figures have no alternate text, a numbered button for
each one is listed; click it to go to its page with the figure outlined.

**Preview before straightening**: in Scan & OCR, "Find the sheet" and "Straighten skewed pages"
have a Preview button that shows the current page before and after, with a wipe slider, without
changing the document.

**The interface font** is Inter (bundled, SIL Open Font License).

### 18.10 Links from your notes (Obsidian, Markdown)

**Comments → Summary as Markdown** with **Links back to the pages** ticked gives every comment a
`glyphbind://open?file=…&page=…` link, and the summary a link to the PDF itself. Paste the
summary into Obsidian or any Markdown notes: clicking a link opens the PDF in Glyphbind at that
page (in the window already open, if there is one). `glyphbind comments paper.pdf --export
notes.md` writes the same summary from the command line. Save the PDF before exporting, so the
links know where it is.

### 18.11 Sections and the page grid

**The status bar** shows where the current page is in the document's bookmarks, for example
"2 Methods › 2.2 EBSD › 2.2.1 Maps"; click a section to go to its first page.

**Organize** shows every page as a grid: the **Size** slider (or Ctrl + mouse wheel) makes the
thumbnails smaller to see 40 or more pages at once. Point at a page for rotate (⟲ ⟳) and
delete (🗑) buttons; they act on all the selected pages when the page is one of them.

### 18.12 Compare papers (local AI)

**Compare papers**: search your Library first (for example *ringwoodite shock veins*); the
papers found, up to 20, become the rows of a table. Type the columns you want, separated by
semicolons, such as *Sample; Method; Pressure (GPa); Temperature; Phases found; Main result*
(Glyphbind remembers them), and press **📊 Compare the papers found**. For each paper, the model
gets its first page and the pages that best match the columns, and answers each column with the
page it took the value from. Glyphbind then checks every value against that page: all its
numbers must be printed there (as whole numbers: 200 does not match 2000), or, for words, most
of them. A value that is not found is moved to a page that has it, if any; otherwise it is
marked ⚠. The table fills in paper by paper; click the page under a value to open the paper
there. **💾 Save CSV…** gives each value and its page (with ? after an unchecked page);
**💾 Save Markdown…** writes a table whose values link to their pages with glyphbind:// links,
which open the PDF at that page from Obsidian or another Markdown editor. A text model such as
llama3.1 or qwen2.5 works better here than a picture model. Command line: `glyphbind
compare-papers *.pdf --model llama3.1 --columns "Sample; Pressure (GPa)" --markdown table.md`.

## 19. Installing Glyphbind

### 19.1 Windows

- **Installer** (`Glyphbind-<version>-x64-setup.exe`, or `-arm64-` for ARM computers):
  installs for your account without administrator rights (or for everyone when run as
  administrator), with a Start menu entry. It can add Glyphbind to "Open with" for PDF
  files and put the `glyphbind` command-line tool on PATH. Uninstall from Settings → Apps.
- **Microsoft Store**: search for Glyphbind. Updates come through the Store.
- **Portable zip**: unzip anywhere and run `glyphbind-app.exe`; nothing is installed. Help →
  "Add Glyphbind to Open with" registers it for PDF files and `glyphbind://` links.

### 19.2 macOS

Open the `.dmg` and drag Glyphbind into Applications. It runs on Apple Silicon and Intel Macs
(macOS 11 or newer). The app is not yet signed with an Apple
developer certificate, so macOS stops the first start: open it once, then choose **Open Anyway**
under System Settings → Privacy & Security (macOS 14 or older: right-click the app → **Open**).
Open PDFs with File → Open, by dragging them onto the window or the Dock icon, or from the Finder
(Open With → Glyphbind; to make it the usual one: Get Info → Open with → Change All). The
command-line tool is inside the app:
`/Applications/Glyphbind.app/Contents/Resources/bin/glyphbind`.

### 19.3 Linux

- **AppImage**: make it executable (`chmod +x Glyphbind-*.AppImage`) and run it.
- **.deb** (Debian, Ubuntu, Mint): `sudo apt install ./glyphbind_<version>_amd64.deb`.
- **tar.gz**: unpack it and run `./install.sh` to install for your account, with a menu entry.
- **Flatpak**: from Flathub, once it is published there.

### 19.4 Android

Download `Glyphbind-android.apk` on the phone or tablet and open it; Android asks once to allow
installing apps from your browser. It runs on Android 8 and newer. Glyphbind needs no permission
for your files.

- **The phone layout** (also on any window narrower than 700 points): the page fills the screen;
  the tabs along the bottom open Pages, Highlight, Comment, Edit, Fill & Sign and the other tools. A tool
  opens as a sheet over the lower half, with the page still in sight above it; drag the sheet's
  top edge to make it taller or shorter, or press **Show page** to put it away. The menus are
  under **☰** at the top left, next to the file's name; zoom, fit, rotate and redo are under
  **•••**.
- **Open a PDF** shows Android's own file picker (Recent, Downloads, Drive and the other places
  your phone offers). Every command that needs a file (combine, insert pages, compare, an image,
  a certificate…) uses the same picker. PDFs can also come from other apps: *Open with* →
  Glyphbind, or *Share* → Glyphbind.
- **Save** writes the document back to where it came from. **Save as**, exports and new
  documents open Android's *save to* screen once the file is ready; commands that write several
  files ask for a folder.
- A file from the **recent list** is fetched again from where it came, so you see changes made to
  it elsewhere. Without a connection Glyphbind opens its own copy and says so: check before
  saving that the file was not changed on another device.
- **On a phone** the bar along the bottom has the page list (*Pages*: thumbnails, bookmarks,
  comments, search results), *Highlight*, *Comment*, *Edit*, *Fill & Sign*, and *Tools* for the
  rest, with *Scan a page*, *Select all text*, *Read aloud* and *Word count* first. A tool
  that works on the page (a sticky note, a highlight, a measurement) moves its panel aside; the
  button at the bottom right brings it back. The toolbar's ••• menu has zoom, fit, continuous
  scroll, text selection and rotation; 🔍 opens the search box.
- **Selecting text**: touch a word and hold it until it is marked; move the finger on, or drag the
  two round handles, to select more; a magnifier shows the letters under the finger. The card beside the text copies it, highlights it in one of
  four colours, underlines it, strikes it out, adds a note, selects all, edits the text or reads it
  aloud; *More* finds it in the document, copies it with its citation, looks the word up or marks it
  for redaction. On a page that is a picture the menu offers *Recognize the text (OCR)*.
- **Highlighting**: tap *Highlight* and draw the finger over the words; the bar above the page has
  the colours, underline and strike out. Two fingers move and zoom the page meanwhile.
- **Scan a page** (*Tools*, or *Scan with the camera* on the start screen) takes photos of pages and
  makes a PDF of them with text that can be searched and copied.
- **Moving**: draw a finger over the page to scroll. In *Organize*, tap pages to
  select them, tap again to take one out, hold a page for its menu, and double-tap to open it.
- **Print** uses Android's print screen (printers, *Save as PDF*). Links open in your browser,
  mail or DOI app; copied text goes to Android's clipboard.
- **Back** closes the menu, field, search or tool that is open; with nothing open it leaves the
  app. Pinch with two fingers to zoom.
- **OCR** and **Read page aloud** work as on a computer (the phone's own voice reads).
- Not on Android: e-mail, scanner input, Office and
  web-page conversion, the Library (it indexes folders, which Android does not let apps read)
  and the system certificate store.

### 19.5 iPhone and iPad (test version)

`Glyphbind-ios-unsigned.ipa` is a first test version for iOS and iPadOS 16 and newer. It is not in
the App Store and not signed by Apple: an iPhone or iPad runs it only after you have signed it with
your own Apple account, for example with Xcode on a Mac. It has been tested in Apple's simulator,
not yet on a real device, so keep a copy of the files you change with it.

It has the layout and the tools of the Android app (19.4); *Scan with the camera* uses Apple's
document scanner, which finds the edges of the page. Files open from and are saved to Files
and iCloud Drive; Print, Share, reading aloud and a hardware keyboard work the system's way. What
is missing on Android is missing here too.

### 19.6 What differs between systems

The editor itself is the same everywhere. A few features use helpers from the system:

| Feature | Windows | macOS | Linux |
|---|---|---|---|
| Printing | print dialog | default printer (CUPS) | default printer (`lp`, CUPS) |
| Spelling | Windows spell checker | built in (English), and Hunspell dictionaries you have | built in (English), and Hunspell dictionaries you have |
| Read aloud | Windows voices | the system voice (`say`) | `espeak-ng` |
| Send by e-mail | your mail program | Mail | your mail program (`xdg-email`) |
| Copy an area as a picture, PDF from clipboard | built in | built in | `wl-clipboard` (Wayland) or `xclip` (X11) |
| Signing with certificates from the system store | yes | no (use a .pfx / .p12 file) | no (use a .pfx / .p12 file) |
| PDF from Office files | Microsoft Office, else LibreOffice | LibreOffice | LibreOffice |
| Scanner | yes | no | no |
| Shortcuts | Ctrl | ⌘ (Ctrl+Tab changes tabs) | Ctrl |
| OCR, all scripts | built in | built in | built in |

Settings, plugins and profiles are kept in `%APPDATA%\Glyphbind` (Windows),
`~/Library/Application Support/Glyphbind` (macOS) or `~/.config/Glyphbind` (Linux).
