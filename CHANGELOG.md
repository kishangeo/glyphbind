# Release notes

Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

Each version: `## X.Y.Z - YYYY-MM-DD`, then one line per change starting with `- `. The website's
"Release notes" section and the GitHub release page are made from this file.

## 0.8.0 - 2027-01-01
- Word count in the status bar, as in Word: the words of the document, and "39 of 518 words" while text is selected. It counts by itself after every change.
- Phones and tablets, selecting text: touch and hold a word to select it, drag the two round handles to widen it, and use the card above it (copy, highlight in four colours, underline, strike out, note, select all, edit the text, read aloud, look up). Before, only the menu of the right mouse button came.
- Phones and tablets: a magnifier over your finger shows the word and the letters you are choosing, and the two handles lean away from the text, so a short word in small print stays visible.
- Phones and tablets: the bar at the bottom has six tabs (Pages, Highlight, Comment, Edit, Fill & Sign, Tools), and Tools begins with "Scan a page", "Select all text", "Read aloud" and "Word count". Two fingers move and zoom the page while a drawing or highlighting tool is on, and a short buzz tells that a word was taken. A plain highlight no longer asks for your name first; a note still does.
- Phones: "Scan with the camera" makes a PDF with searchable text from photos of pages (on the iPhone and iPad with Apple's document scanner, which finds the edges). Photos taken sideways are turned upright.
- Recognize text: **All scans** also reads pages again whose hidden text came with the scan; the new text replaces the old one (recognizing a page twice used to double its words). Pages in a script that needs its own language (Russian, Korean, Arabic …) are noticed, and the list of languages opens. On the command line: `ocr --again`.
- Computers: double click selects a word, triple click a line, Ctrl+A the text of the page. The page menu has "Recognize text (OCR)" for a page that is a picture.
- Selecting and copying over two columns no longer takes the page number, the running head or the copyright line along. In 22 of 48 papers checked one of them stood between the columns, often in the middle of a sentence; the text export and reading aloud had it there too.
- Text in other scripts and languages, tested on 390 open papers of 390 publishers in more than 20 languages: Greek, Cyrillic, Korean and Chinese fonts without a letter table, old TeX files with bitmap fonts, and doubled letters of "Microsoft Print to PDF" are read right. Arabic, Persian and Hebrew are copied, found and exported in reading order, and Word paragraphs run from right to left.
- Text in two columns above references in four (Frontiers, for example) is read column by column.
- Reference lists: headings in other languages ("Bibliografía", "Список литературы", "参考文献"), and more styles: medicine, humanities, engineering, Chinese journals, IOP, numbers with a dash ("2-Stravynski"), and the labels of mathematicians ("[Zim89]"). Entries are told apart by their indents and the gaps between them, not only by their authors, and a list ends at "Manuscript received …" or a table.
- Reference lists: misspelt headings, lists that end at "Notes" or "Endnotes", papers whose sheet is cut to the page, and Italian, Portuguese, Indonesian and other styles of the humanities are read with their titles, journals, volumes and pages.
- Check the references: citations with pages and sections ("[24, с. 654]", "[6, Section 4.2]"), numbered lists that the text cites by name, and raised numbers behind a space are understood. Powers, isotopes and addresses ("R²", "10⁵", "⁴⁰Ar") are no longer taken for citations.
- Figures and tables with captions in other languages ("Рис. 3", "Tabela 2", "Şekil 1", "図4") are found, exported and checked like English ones, and sheets of the Excel file carry their names.
- **Excel export, corrected values:** numbers with a decimal comma ("1,234" in a German, Polish or Brazilian table) and with dots for thousands ("1.234.567") are read as the paper means them. Before, such a value could come out up to 1000 times too large or too small. **If you exported tables from such papers, export them again.**
- Excel export: captions after a short line, headings set tight over the numbers and grouped numbers ("1 234.50") are read right, and numbered lists are no longer taken for tables.
- **Compare two versions** goes word by word: each change shows what was taken out and put in, with a few words around it. Before, it went line by line and page by page, so one paragraph added on page 1 could list hundreds of changed lines behind it. Text that only moved to another line, column or page is no change any more, and a manuscript can be compared with its typeset version. The visual comparison lays pages over each other that belong together, also after a page was added or removed.
- Compare: the open document is the newer version and the file you pick the earlier one, in the list, the report and on the page alike; the three did not agree before.
- Excel export: "12.5%" is a number with a percent sign that Excel calculates with; it came as text.
- Reference lists: the Russian standard ("Title // Журнал. 2011. Т. 56, № 3. С. 412–418"), books "Town: Publisher" behind a year, and names of authors in which the title was caught ("Monteiro and A Frente Polar Atlântica …") are read right, as are titles and journals in „…” (Polish, German).
- Arabic, Persian and Hebrew tables come out in reading order in Excel, Word and the other table files, with their captions.
- Recognized scans in Arabic, Persian and Hebrew are read from the first line to the last, with the Latin words and numbers in their places. They were read from the last line up, and the Latin words stood in lines of their own.
- Arabic, Persian and Hebrew papers: Find finds every word, whichever way the file draws it, and text selected over several lines runs from right to left.
- Spelling check: a passage in another language, such as a French abstract or the title of a German paper, is left out, and the app says how many words that were. A paper in Spanish gave thousands of "mistakes".
- **Reference lists in the Brazilian style (ABNT), corrected:** "Energy, v. 27, n. 8, p. 739-755, 2002" gave the journal "Energy, v. 27, n." with the issue as its volume; journal, volume and pages are right now. Books ("São Paulo: Atlas, 2013") get their publisher. Notes such as "Accessed 3 May 2020", "Acesso em", "Revisado el" or "Дата обращения" no longer end up as a journal or a year. **If you exported a list from such a paper, export it again.**
- Title of a paper (file name, citation lookup, library): journal names and labels such as "Original papers", "HEAD TO HEAD" or "Artigo de Revisão" are no longer taken for the title. Checked against the true titles of 390 papers: 36 more are right.
- Damaged PDFs, and downloads that broke off, open by themselves with every page that is still in the file. The app says how many pages were found and whether any are missing, and Save asks for a new name so the damaged file stays as it is.
- **PDF/A and Embed fonts, corrected letters:** in papers that use standard fonts without including them, "fi", "fl", "–" and accented letters could turn into other signs after converting. They stay as they are now. **If you converted such a paper with an earlier version, convert the original again.**
- PDF/A and Embed fonts: papers whose fonts number their letters in their own way, with one unusual name among them, kept the look of each letter but not its place, so words ran into each other.
- Pages taken out of a tagged paper (split, extract, delete): only their own tags, alternative texts and links go along. Before, the new file still held those of all other pages, hidden but readable.
- Pictures, lines and letters in press colours (CMYK) keep their look in picture export, grayscale and smaller files; they came out too dark.
- Merged and smaller files hold equal fonts and pictures once. Merging parts of one paper made files up to 14 times too large.
- Scale bars, corrected lengths: a bar cut in two by its label in the data strip of a micrograph ("|— 10 µm —|", FEI and Thermo Fisher microscopes) was sometimes measured by one half, so every length came out more than twice too large. The whole bar counts now. **If you measured on such a picture, check the length of the bar again.**
- Scale bars, corrected units: "µm" in the blocky letters of some microscopes was read as "mm" or "nm". It is read as µm now, or not at all when in doubt.
- Scale bars: concentrations over the panels of a figure ("25 µM", "10 nM") are no longer taken for lengths, and equal thin bars in panels one above another are all found; three or more of them were taken for the ticks of an axis.
- Scale bars: labels typed on the page are matched to their bar in more figures: with the bar tight under the label, panels side by side, white bars on coloured maps, black bars on dark micrographs, and gray bars with a white outline.
- Scale bars: where two bars stand close together, each label gets its own (a "3 mm" label could get the 6 mm bar of the photo below). Fraction lines, table rules and the depth lines of a plot ("12.7 km") are no bars.
- Text of pages with two columns above references in three (Elements, for example): the two columns are read one after the other, in Find, Word and all other exports.
- Acknowledgments in a narrow column beside the references (journals of the AGU) are read apart from them.
- Link web addresses, DOIs and e-mails: a DOI broken over two or more lines is linked whole, also over the end of a page, and no longer joined with what stands below it (ISSN, page number, next reference). A hyphen that only divides an address at the line's end is left out ("creativecom-mons.org"). An address whose end is not found gets no link. Search & Redact finds the same whole addresses.
- Reference list (BibTeX, reference check, Zotero): where a paper prints no DOI but links to it ("[CrossRef]" in MDPI's journals), the DOI is taken from the link. Older DOIs with "<…>" in them (Geology, GSA Bulletin) and Springer's with a hyphen at the line end are read whole, and the last lines of a list that stand in a column of their own go to the right entry.
- Reference list (BibTeX, reference check, Zotero): a second list after the Methods, as in Nature's journals, is read together with the first; only one of the two was. Lists in three narrow columns (GSA) are no longer mixed. More books, theses, meetings, editors and teams of authors come with their own fields, and "shocked L6 chondrite" no longer names an editor.
- Spelling check of the page text: it knows 1,300 terms of the earth and planetary sciences and suggests them ("wadslyite": wadsleyite), accepts British and American spelling as the paper uses them, and no longer reports pieces of divided words, footnote letters or words that stand close together in a justified line ("phaseboundary"). In 41 papers it now reports 7 words per paper (median) instead of 36, most of them real mistakes.
- Words divided at the end of a line, in Word and the other exports, quotes, figure captions and references: a hyphen of the word's own stays ("high-pressure", "olivine-bearing", "partially-melted", "Fe-rich"). It was dropped; about 85 of 100 such hyphens are now kept. "NaAl-SiO4" over two lines is one formula, "J.-Y." one pair of initials.
- Word export: the foot lines of journals and stamps such as "Downloaded from … by …" up the margin are left out, and a paragraph that a figure, a table or the end of a page cuts in two is joined again.
- Web page, RTF and e-book exports: headings, whole paragraphs, tables and figures, as in Word; they were lines of text one under the other. A contents list keeps one entry per line, also in Word ("2. History … 128").
- Headings in 25 languages ("Introducción", "Материалы и методы", "Sonuç"), with Roman numbers ("III. RESULTS") and in capitals become headings in Word, web page, RTF and e-book.
- Raised and lowered letters stay so in Word, web page, RTF and e-book: "SiO₂", "Fe³⁺", "cm⁻¹", numbers of references.
- Signs of the publishers' own fonts are read as printed, in Find, Word and all other exports: "<" and ">" came out as "b" and "N", "μm" as "mm", and "δ", "Δ", "±" or "−" as other letters or not at all. Bars and accents drawn over a letter go with it ("R3̄c", "Stöffler", "Štípská"), and Find finds such words with or without them.
- First pages of journals with a narrow column beside the abstract (Elsevier, AGU, MDPI): "Article info" and "Key Points" are read first and the abstract whole after them; in about a quarter of Elsevier's papers the two were mixed. A sign set in a larger font ("μ", "<", "°", "Σ") no longer lands in the line beside it ("Fe3+/ΣFe", "1200 °C").
- Check the manuscript and the references: a citation that goes on after the foot of a page or a table counts, table captions under a journal's running head are found, and "fig. 14 in van der Molen and Paterson" is a figure of theirs.
- LaTeX: while the compiler is still writing the PDF, the last complete version stays on the screen.
- Find form fields: photos, plots and the ruled lines of a paper no longer become fields; lines with a label above, and the last line of a block, are found.
- Several pages per sheet, booklets, posters, one long page and pages cut in pieces keep their links and bookmarks.
- Turn sideways pages: a page of plots with upright axis titles stays as it is.

## 0.7.1 - 2026-12-30
- Reference lists as BibTeX (Zotero, JabRef, LaTeX): books, chapters with their book, editors and publisher, conference abstracts, theses and articles in press now come with their own fields; before, they were a note without author and title. Lists with the year at the end ("in: Eds (Eds.), Book, Publisher, Town, 2006, pp. 19–52"; "in Origin of the Earth (eds …) 231–249") are read as well. Articles with numbers in their title ("the last 530,000 years"), with article numbers ("e1501725") or with "no. 1–2" are read too. Over 296 papers, entries without any field went from 16 % to 1.4 %. Pages printed as "22,199 – 22,207" no longer come out as page 22, and "McSween Jr., H.Y." keeps his initials. A journal's running header no longer ends up inside a reference. The printed text always stays with the entry.
- Export tables: a table printed as a picture is read too, with **Read from the picture** (the command line does it by itself). The document stays as it is, and the table carries a note that its numbers should be checked.
- Text recognition: lowered digits come out as "TiO2", not as "TiO_{2".
- Check references: where the text says "Chen et al. 1996" and the list has 1996a and 1996b, it says so instead of calling both never cited.
- Scale bars: a thin gray bar between two strokes in the data strip of a micrograph is found.
- Tablets: every tool panel is as narrow as it can be (Comment, Fill & Sign and Export took up to two fifths of the screen), and a wide one no longer leaves the next one wide, also on computers.
- Turning a tablet, resizing the window or opening a panel keeps the line at the top of the page; before, the page moved half a screen each time.
- Text of American Mineralogist and the GSA's journals: "flows", "significant" and "first" come out whole, not as "fl ows" and "signifi cant". They are now found by Find, read right in Word and the other exports, and blacked out by Redact; before, in some papers more than half of such words were missed there.
- PDF/A: the files of many journals (Elsevier's among them) did not pass the check after converting, because of an empty form, an empty list of attachments, old LZW compression or a print profile. They do now. Only a file with a font that is missing from it and from your computer still fails, and the report names it.
- Turn sideways pages: a scanned paper with "Downloaded from ..." printed up its margin was turned on its side. That line no longer counts.
- Making a file smaller, and cleaning a scan: micrographs with a colour profile of their own came out darker. They keep the profile and look the same.
- Remove pictures, and flatten layers: a drawing or a layer that had the same internal name as a picture or a hidden layer on another page was removed too.
- File name from the title: ": " and "/" become a dash ("H5/6" was "H5 6"), a long title does not end in "for the", and the titles of manuscripts with line numbers, of scans, and with raised digits (226Ra) are read right.

## 0.7.0 - 2026-12-30
- iPhone and iPad: a first test version (`Glyphbind-ios-unsigned.ipa`), with the pages, comments, measuring, editing, signing and text recognition of the Android app. Files open from and go back to Files and iCloud Drive; Share, Print, reading aloud and a hardware keyboard work the system's way. It is not in the App Store and not signed by Apple, so it must be signed with your own Apple account before an iPhone or iPad runs it. It has been tested in Apple's simulator, not yet on a real device.
- Opening: a file opens faster (its DOI and title are looked up when they are needed, not before the first page shows), and on Windows the window opens in the middle of its screen at once instead of jumping there.
- Check the manuscript reported many things that were no mistakes: figures of other papers, supplementary figures, captions it had not recognized, abbreviations explained in other words, headings, names of samples and instruments. On published papers it now reports about 0.5 points per paper instead of 10. A figure out of order is reported once, and a unit written in two ways with both spellings. Also on the command line: `glyphbind check-manuscript`.
- Faster text: Find, Check references, the BibTeX list and the exports as text, HTML, RTF and Excel take about half the time or less on journal papers, and the Word export about a third less, with the same result. Several pages are read at once.
- Faster pages: fonts are read once for a file, not for every page, when scrolling, printing, exporting pictures and comparing.
- Android: what another app or the keyboard sends arrives at once.
- Phones and tablets: a file opened from the recent list is fetched again first, so saving no longer undoes changes made to it elsewhere (on a computer, through Drive or iCloud). Documents from a cloud are fetched beside the app, which no longer stands still meanwhile, and one that breaks off half way no longer replaces the copy on the phone. Saving back to Drive or iCloud also runs beside the app and is tried again when it fails, even after the app was closed; a copy with changes that have not arrived is never replaced. Copies of files that are no longer in the recent list are removed after 30 days, unless they hold unsaved changes.
- Phones and tablets: the page you were on is kept when the system closes the app in the background, and the start page shows the files read last right under *Open a PDF*.
- Tablets held upright: the page panel makes way while a tool is open; the page had shrunk to a sliver between the two.
- Grain sizes: grains that touch are parted at their necks, shown as dark lines in the preview (switch: "Part touching grains"). On test images with known grains the mean size is now right to about 1 %, where touching grains made it 20 to 40 % too large before. The noise of an image no longer counts as area or puts holes into grains, and 16-bit images that use only 12 bits are read at full depth.
- Digitize a plot: the axes are read from the tick marks themselves, not from the middle of the numbers beside them, and labels such as 10⁴ and 10⁻² are understood. Open symbols keep the colour of their outline, so series no longer run together. Plots made with matplotlib keep the colours of their markers, and their minus signs, which are drawn as shapes, are read: an axis from −4 to 0 was read as 4 to 0. A point on the frame of the plot is no longer left out, axes in powers of ten are read, and a logarithmic axis is read against its long ticks, not the small ones between them. Where a journal draws the axis numbers as shapes, not text, they are read from the look of the page. A symbol whose fill and outline are drawn one after the other counts once, not twice. Circles, squares, diamonds, triangles, stars, "+" and "×" of the same colour are series of their own, and so are several lines of one colour; "+" and "×" were left out before. Numbers with thousands commas and numbers printed sideways are read, numbers that stand close together are no longer run together, and the box you drag snaps to the frame of the plot, so a loose drag gives the same axes as an exact one.
- Scale bars: a strip of the picture showing under the white box of a label, the edge of a picture, or the frame of a map, is no longer taken for the bar; gray bars and bars with their label set into them ("—— 100 m ——") are found.
- Count grains: every counted grain is outlined on the micrograph; the marks were drawn off the page before. Because of the same mistake, grain sizes stayed in millimetres of the page after *Find scale bar*; they are now in the unit of the bar. The perimeter is that of the outline, not of a circle of the same area.
- Citations from Crossref: "Meteoritics & Planetary Science" instead of "Meteoritics &amp; Planetary Science"; papers without page numbers get their article number, and titles their subtitle. APA with more than 20 authors, groups as authors, proceedings in BibTeX and citation keys of names such as Şengör are right too.
- Library search by value ("20-25 GPa") also finds "1,200 K", "22 ± 2 GPa", "18, 20 and 22 GPa" and "between 20 and 25 GPa"; "um" finds µm.
- References: "Dyar et al. 1993a, b" (also "1993a,b", "1993a–c", "1993a and b") cites both papers, on the page and in the check of the reference list; a name divided at a line's end counts too. The line numbers of a manuscript no longer break its reference list into pieces. Most of the "never cited" reports in published papers came from this. "Trønnes" in the text is "Trönnes" in the list.
- Scale bars: the scale of Hitachi microscopes, a row of eleven dots above its label, is read. The edge of the picture above it was taken for the bar, which made the scale several times too large.
- Scale bars: "20 micron" over a short thick bar, and labels whose box holds the bar as well, are read; the frame of a drawing is no longer taken for a bar.
- Scale bars: the dark strip between white letters and their white bar, the axis of a graph under a label such as "4 cm⁻¹", and the edge of a panel are no longer taken for a bar.
- Text on pages of three columns (Science, Geology, GSA Bulletin, Current Science) is read column by column. Two of the three were read across, line by line, in copying, Find, Word and the other exports, and in the checks. The same is mended for the few lines of two-column text under a large figure or table, and for the narrow column beside the abstract (AGU journals, MDPI).
- Scale bars: the bar of a label on a light grey ground was measured up to 13 % too long where its end met the white page; it now ends where its own shade does. A checkered bar is measured over all its fields, not one of them.
- Tables: columns of numbers printed only a space apart ("10 28.29 12") are parted.
- Word and the other exports, figure captions and notes: a hyphen that belongs to its word stays where a line ends at it ("major- and minor-element", "NWA-7034", "Fe-Ni"); it was dropped, or a space came after it.
- Check the manuscript: "Table 3 (continued)" is no mention of the table, "Fig. 2.6b" is one of Figure 2.6, and compass directions such as NNW-SSE are no abbreviations.
- Scale bars found that were missed before: the eleven small squares a Hitachi microscope writes over the picture itself, lengths such as 12, 15 and 350 µm, short thick bars under a long label, and small print such as "3000 nm".
- Text: a superscript printed over a subscript is read one after the other, "+0.58−0.43" and "K₀T′", where the letters and digits of both were mixed before ("+–00..5483"). This also holds for Find, Word, Excel and the other exports.
- Reference lists: papers downloaded from Science give their whole list (the added licence sheet was taken for it), and in manuscripts without hanging indents an entry whose authors fill more than a line stays one entry.
- Excel export of a whole paper: tables keep their columns, sideways tables are read (each row was one cell before), and lines that nearly touch are no longer mixed letter by letter. "14,15" stays a list of references instead of becoming 1415, "0012" keeps its zeros, and 20.0 is shown as 20.0.
- Redaction: a redacted phrase is also removed from the hidden texts of the file (alternative texts, bookmarks, title and properties), where other programs could still read it.
- Find: "crystals" no longer matches "crystal structure", which redaction by phrase then removed as well.
- Text: accented letters and signs that a font gives only by name (Å, ø, ł, ½, ∂, ∑) are read, and small capitals come out as printed ("Figure", not "FIgurE").
- Maps: distances and areas are worked out on the WGS 84 ellipsoid (up to 0.5 % more exact), and coordinates such as "S 12.5, W 45" or "45 W, 12.5 S" are read right.
- Straighten a photographed page: the page gets its true proportions, not those of its sides in the picture.
- Convert to grayscale: lines of text on the first page of many journal papers were lost, shaded areas of plots turned black, and some CMYK pictures came out as negatives. All three are right now, and pictures with a palette and spot colours turn gray too. The same loss of lines is mended in CMYK conversion, removing pictures, hidden layers, hairlines and spot colours.
- Invert colours: the text of most papers stayed black on the black page. High contrast colours: shaded tables, plots and captions were covered by blocks in the text colour; light shades now stay near the background.
- Embedding fonts (also in PDF/A): in papers that rely on the standard fonts, "fi" and "fl" ran into the letters after them ("difficulty").
- Saved files are smaller: their lists of objects are compressed. A paper with many comments or links could come out larger than it was, even from Optimize.
- CMYK pictures (JPEG) keep their colours when they are saved as pictures, made smaller or redacted.
- Installers downloaded for an update are deleted once they are installed (about 100 MB each).
- Pictures printed in a single ink (black as a spot colour, common in some journals): making a file smaller, blacking out part of such a picture, or saving it as a file turned it into a negative or left it out. They now keep their look.
- Turn sideways and upside-down pages: takes a second or two instead of up to a minute for papers with real text; only scans are still read page by page.
- Find scale bar is faster on scanned pages of text, with the same bars found.
- Black-and-white scans: a scanned page with a photo or a coloured figure on it keeps its colours; the figure had become black blobs.

## 0.6.0 - 2026-12-27
- Links in a PDF can be clicked: a web or mail address opens in your browser or mail program, a link inside the file goes to its place, with a way back. Pointing at one shows where it leads. Until now links were kept in the file but did nothing on the page. Links to programs and files are never opened.
- Bookmarks and links go to the exact place they name, such as a heading or one entry of the reference list, not only to the top of its page.
- Find goes to the match itself, not only to its page: Enter searches and goes to the first match, Enter or F3 again to the next (with Shift to the previous), and a click on a result to that one, in the middle of the view and outlined. The yellow marks keep to "Whole words" and "Match case".
- One page at a time: links, bookmarks and results open at their place on a zoomed page as well. So do LaTeX lines, redaction marks, articles, map coordinates and the entries of other lists that name a place.
- Combining files: the links inside the second and later files keep working and their bookmarks are kept, each file's under one with its name, and so are its own page numbers. Links there led nowhere, or into the first file where both came from the same publisher. Pages fitted to A4 or Letter keep their links and bookmarks too.
- Combining and inserting pages: form fields stay fillable (a name both files use gets a number, so one box does not fill the other), hidden layers stay hidden, and each page keeps its printed number. Combined files also keep their attachments and their tags (alternative texts, reading order).
- Deleting, extracting and moving pages: the pages left keep their own printed numbers, and the bookmarks and form values of deleted pages go with them. A page inserted after 60 is 60a.
- A Glyphbind tab in Word, Excel and PowerPoint (Windows): create a PDF of the open document with its links, bookmarks and tags, attach it to an e-mail, make one PDF per record of a mail merge, make it small or PDF/A, and bring a reviewer's comments from a PDF into Word, each on the words it marks. Also File: Save as Glyphbind PDF. The installer adds it; so does Help: Office and printing.
- A "Glyphbind PDF" printer (Windows), in the Print window of every program. It uses the PDF driver that is part of Windows and asks where to save.
- A Glyphbind menu for LibreOffice on Windows, macOS and Linux: an extension in Glyphbind's folder, added from Help: Office and printing.
- PDFs made from Word files get bookmarks from the headings, and web and mail addresses typed as plain text become links. Converting a PowerPoint file no longer closes a PowerPoint you have open.
- Command line: `from-office`, `office-addin` and `printer`.
- Comments carry your own name. Before the first one, the app asks for the name to put on them (or none); until now they said "Kishan Tiwari", the author of Glyphbind, unless the name had been changed in the Comment tool. The name and e-mail of a new digital ID, and the text for Add text, start empty too. If comments you made earlier carry that name, it is still in those files.
- Export figures finds more of them: a caption beside its figure, above it, on the facing page or beginning beside the figure and ending under it, a caption with arrows to the next page, and captions such as "FIGURE 2, Thermal", "Fig. I." or a scan's "Frg.2.".
- Figures are cut out better: two figures side by side are no longer joined, a figure is no longer cut off at its axis numbers, the head of the page and the journal's logo are left out, and so are tables that stand over the figure or beside it. The page number and the publisher's line at the foot no longer end up in a caption.
- Captions set side by side in two columns are read one after the other, not mixed line by line.
- Text: a number or symbol that a scan set a little smaller stays in its sentence ("Fig. 1. Dependence", "where Vm is") instead of standing on a line of its own; this holds for copying, searching and every export.
- Text of older journals: the joined letters ff, fi and fl are read as such ("effect", not "eVect"), and two lines printed almost on top of each other are no longer mixed letter by letter, nor is the copyright line across the page of accepted manuscripts mixed into the text.
- Export tables finds more: tables made of text between ruled lines, tables beside each other under centred captions, and those whose caption stands close to the next text column. Heads set tightly side by side each go over their own column.
- References: lists with the initials first ("N.M. Abreu, A.J. Brearley"), numbered without a full stop, or with initials without full stops ("Bodinier JL") were read as one single reference and are now taken apart; so is another work of the same author, printed as "——— (1993)", which was joined to the one before. This helps Check references, the BibTeX export and the reference shown at a citation.
- BibTeX: many more references get author, title, journal, volume and pages. New are the styles of Copernicus journals (DOI before the year), Annual Reviews, Chinese and Indian journals ("J Geophys Res, 1998, 103: 20813", "Geosci. Front. 7 265-271"), of "J Pet 1986;27:745-50" and of older issues of the Journal of Geophysical Research, journals without page numbers, names with "Jr", and "ibid.". Titles of two sentences stay whole ("... silicate glasses. III. Raman intensities"), where the second one was taken for the journal.
- Names in Meteoritics & Planetary Science and other Wiley journals are read with their accents: "Stöffler", not "St€offler"; search, copy and all exports find them.
- The file's name at the top no longer runs over the menus when it is long: it ends in "…", and the mark of unsaved changes stays visible.

## 0.5.1 - 2026-12-26
- Android: the on-screen keyboard comes up, and stays, in every field. On phones without a button bar at the bottom the field lost its focus as soon as the keyboard came, and the keyboard went again; tapping the field also brings back a keyboard that was put away. The field typed in is scrolled above the keyboard.
- Android: the page panel has a close button that can be seen and tapped (it was squeezed to a sliver at the edge), and opening the panel no longer jumps to another page.
- Android: a phone held sideways gets the phone's layout, with the tool beside the page, and nothing lies under the camera's hole or the button bar at the side. Long button labels are no longer cut off, and names in the command list no longer overlap.
- Android: the app no longer freezes when the text size or language of the phone is changed, when a foldable is opened, or when the app is put in split screen.
- Scale bars: more are found, and fewer strokes are taken for one. Bars with ragged edges, under a figure's last row, beside a label the first reading missed, or with a bright crack near the label are found; the ground under the letters "µm", the edge of the label's box and scratches in the picture are left out.
- DOIs broken over two lines in a reference list ("10.1016/j.pepi." / "2010.02.002") are read whole. They were cut short or not seen, so Check references and the BibTeX export missed them.
- Tables: entries set close together in groups are rows of their own again; two or three of them were put into one row.
- Columns set close together (scans, some older journals) are read one after the other also where a line reaches almost to the next column; text, Word export, references and figure captions ran across both there.
- BibTeX: the number of a reference ("[1]", "8.") no longer becomes part of the first author's name, and initials such as "C. M. O'D.", "H-K." and "HStC" are told from the surname.
- Figures: those of scans stored in strips, of scans whose hidden text is stretched past the page, those that fill the page before or after their caption, and drawn ones beside their caption are exported. On scans the figure is cut out, where the whole page was exported before.
- Tables: a heading set over the middle of a wide column no longer makes an empty column of its own, so long lists with such heads become one table; words of the next text column are kept out of tables in scans.
- References printed with the initials first ("D. E. Cox") get the surname in BibTeX keys and in Check references; "We thank …" among the numbered notes is no longer taken for a reference, nor the text after the list for part of the last one.
- The command box (Ctrl+K) finds figures, Word export, highlights and scale bars; the "Use" buttons beside the scale bars found are no longer cut off.

## 0.5.0 - 2026-12-26
- New: Export → Export tables finds the tables of a paper by itself, shows each one, and saves those you tick to Excel, Word or CSV. When a table is missing or cut, type the pages it is on and it is read there.
- Tables keep their format: caption, heads over several columns as merged cells, bold and italic, raised and lowered letters, ruled lines and notes. In Excel, numbers are numbers and show the decimals printed (38.20 stays 38.20).
- More tables are found and cells land in the right columns, also in tables printed sideways and in one column of a page: in 209 papers, 591 of 611 captioned tables are found, and all 45 sideways ones (1 before). A table that goes on over several pages becomes one, also when the next pages do not repeat its caption.
- Tables set side by side, or one under the other with heads of their own, are read apart; one with a heading line between its rows stays whole. Plot labels, running text and garbled text are left out.
- Tables printed as a picture are named, with the hint to recognize their text first.
- Words set letter by letter ("a b s t r a c t", "F I G U R E 2") are read as words, so such figure and table captions are found too.
- Export to Word: equations set on their own line look as printed, with their fractions, roots and small letters: each is a picture with its number, and the text read from it as its description. (They came out as loose letters.)
- Export to Word: subheadings printed no larger than the text, in bold or italics, are headings. (In 40 papers tried, 12 have such heads.)
- Scale bars: the length is right in many figures where it was not. An uneven edge of a bar was taken for a shorter bar, and the box around a label or the edge of a panel for a longer one, so lengths came out a third too large or up to three times off. Measured something from a scale bar found by an earlier version? Please check that the marked bar was the right one.
- Scale bars labelled "60 µm", with the label beside the bar as in a microscope's data bar, or short under a long label are found too.
- Reference lists in Springer papers: DOIs printed with gaps ("https:// doi. org/ 10. 1016/j. gca") are read whole. Before, Check references could not look them up for retractions, and the BibTeX list came without them.
- The page strip opens at the page shown; it used to open one page down.

## 0.4.0 - 2026-12-24
- Citations broken over two lines of a column ("Floran et / al., 1978") can be clicked. In 170 papers tried, about one citation in six was broken like this.
- Citations of authors with short or two-part names (Ma, Hu, El Goresy, De Carli) can be clicked, and Check references calls fewer references "never cited" that are cited after all.
- Number ranges whose dash some journals' fonts store as "e" or "^" ("[8e11]") are read as citations.
- The DOI of a paper: reports in Science and letters in Nature no longer take the DOI of the article printed before them, older PNAS papers have theirs found, and a DOI in a poster's or abstract's own references is not taken for the paper's.
- Export figures: plots drawn as lines and figures on scanned pages are exported with their picture, not only photos. (In 60 papers, 174 of 446 figures came without one; now 12.) Mentions such as "Fig. 8). In fact" are no longer listed as figures.
- Reference list as BibTeX: articles printed with the year after the authors get their author, title, journal, volume and pages as fields, also without the internet. DOIs broken by a line end or a comma are read whole.
- Reference lists with the year at the end (Nature, Science, AIP, Elsevier's numbered lists) are read into BibTeX fields too: in 60 papers, 2826 of 3629 entries now have author, title or journal as fields, 2114 before.
- Signs in publishers' symbol fonts are read as printed: "5 μm" was "5 lm" in about one paper in ten, "−0.0041" was "20.0041" in some, and ±, °, ∼, × and Greek letters were lost or became other characters. This goes for copying, searching, exports and measured values.
- Earth and Planetary Science Letters and other Elsevier papers of 2000 to 2004 read "∼100 μm" and "≤1%" as printed ("V100 Wm" and "91%" before), with their "fi" and "ff"; so do Nature papers with "°C" ("8C" before). Brackets, ticks and bullets of slides and OpenOffice formulas are read too.
- Accents that a paper draws as signs of their own join their letters: "Stöffler", "Mössbauer" and "magnesiowüstite" were "Sto¨ffler", "M¨ossbauer" and "magnesiowu¨stite" in one paper in four. Search finds such names with or without the accent.
- Search finds "-0.15", "µm" and "don't" also where the paper prints a true minus, the other µ or a curly apostrophe, and words broken at a line end ("ringwood-" / "ite"). The list of results, the marks on the page and a folder's search now match the same way, and the Library too finds names with or without the accent.
- Maths letters ("𝑇", "𝜇") are read as plain ones, so they are found by typing T or µ.
- "∼", "≡", "∝" and other signs show in search results, comments and lists instead of an empty box.
- Pages whose visible part is smaller than their paper keep their shape: they were drawn stretched, by up to 9%, in about one paper in twenty.
- Papers whose crop box is larger than the paper (many of Elsevier's from 2000 to 2004): search marks, highlights, redaction marks and measured points sit where you put them. They were up to 4% of the page's height off, so a mark could land on the next line, and upright lengths came out up to 4% too long.
- Library: papers indexed by an earlier version are read once more, so that these corrections reach its search too.
- Tables: SiO2 and other formulas stay in one cell, negative numbers are numbers in Excel, and running text, reference lists, equations and the numbers along a plot are no longer exported as tables.
- Export figures: a sentence that starts with "Fig. 6." is no longer listed as a caption, and figures numbered by chapter keep their whole number ("Figure 15.6").
- Numbered reference lists in scans are read whole when a bracket was misread ("(5]").
- Papers saved from Wiley's web reader, whose pages are pictures with only a "Downloaded from" stamp as text, are seen as needing OCR. (Glyphbind took the stamp for the page's text and skipped them.)
- The OCR panel no longer slows Glyphbind down with long papers. (It looked at every page again for every frame: over a second each with 60 pages.)
- Rename from the title finds the title more often: right for 402 of 415 papers tried, 320 before. Journal names, "doi:…" and enlarged first letters are no longer taken for it, and formulas keep their digits (MgSiO3).
- Small digits stay on their line when text is copied, searched or exported: "KAlSi3O8" was split over two lines in many papers. Powers keep their value ("10⁻⁶", not "10-6"), and are found by typing 10-6 too.
- Tables beside a column of text, or with a note under them, are exported whole more often, instead of in pieces. (In 370 papers, 225 tables were in pieces, 404 before.)
- Text that a cropped figure hides is no longer read. Some papers' figures bring along the rest of the page they were cut from, unseen: whole paragraphs were copied, searched and exported with hidden text mixed in. (8 of 497 papers.) Redaction still finds and removes such hidden text.
- Tables: chart labels, book indexes, numbered equations and bulleted lists are no longer exported as tables; rows joined by a tall brace stay apart; tables with sums printed between their rows are found; and the same paper always gives the same file.
- Tables: columns of numbers set close together are separate cells ("5.48 (1.43) 32.5" was one), and program listings are no longer exported as tables.
- Export figures: the numbers, titles and panel letters around a picture are exported with it. Many graphs came without their axes. What is cropped away from a picture no longer counts, so its figure isn't exported with the paragraph above it.
- Export to Word: tables become Word tables, and figures come as pictures above their captions; both were lost or turned into loose lines before. Section names (Introduction, Results, References…) and numbered heads (2.1 Samples) are headings; text in large print no longer is. The text runs on from column to column and page to page, without the page numbers and repeated headers and footers.
- Export figures: takes about a third less time, as each page is drawn once and several at a time. The journal's running head is no longer part of a figure at the top of a page, figures on scanned pages end before their caption, and wide ones are no longer cut to the width of a short caption.
- Discard hidden pictures leaves a picture that shows through or beside the one over it (cropped, see-through or rotated).
- Text typed or rewritten in a standard font keeps minus signs, µ and powers ("10^-6") instead of "?".
- Android: the tool sheet can be pulled up by its handle, and opens tall enough to show the whole Recognize text button.

## 0.3.16 - 2026-12-22
- OCR of Russian, Ukrainian, Greek, Hindi, Bengali, Arabic, Persian and Korean needs nothing installed or downloaded any more: Tesseract and these languages come with Glyphbind, on every system, now including Android.
- Hindi OCR reads the digit 1. (Tesseract's Hindi file leaves it out: 1911 became 9.) Korean OCR reads whole pages, and its words can be searched. (Tesseract took pages for vertical writing and put a space after every syllable.)
- Spelling works on macOS, Linux and Android without installing anything: the checker and British and American English come with Glyphbind. Other installed Hunspell dictionaries are used too.
- Saving keeps the undo steps. (A second after each save the file was read in again as "changed on disk", and Undo was empty.)
- macOS: a PDF opened from the Finder (double-click, Open With, dropped on the Dock icon) is shown. (Glyphbind started without it.) glyphbind:// links work too.
- macOS and Linux: installed fonts are found, for embedding missing fonts; Liberation, Arimo and Nimbus fonts stand in for Arial, Times New Roman and Courier New.
- Office files become PDFs with LibreOffice where Microsoft Office is not installed, on every system.
- macOS: Chrome or Edge is found for saving web pages as PDF; shortcuts are shown with ⌘.
- Linux: the .deb brings every library it needs, and the AppImage carries the one that some desktops lack. (Glyphbind stopped at its start without libxkbcommon-x11.) When no file window can be shown, or printing or reading aloud needs a package, Glyphbind says which.
- Text recognition on computers uses the larger PP-OCRv6 model: on 30 scanned pages it read 95.5 % of the words and 83 % of the numbers right (94 % and 78 % before). Android keeps the small, fast one.
- Scanner commands are shown on Windows only, where they work.

## 0.3.15 - 2026-12-22
- Android: the app opens again. (Since 0.3.2 every Android version closed at once.) A release now waits until the app has started and been walked through on an Android phone emulator.
- Text recognition (OCR) is built in, on every system including Android: nothing to install, and nothing leaves the device. On one page from each of 30 papers it found more words than Tesseract (96 % against 94 %), more numbers (84 % against 75 %), and Greek letters, in less time. Tesseract is still used for Russian, Hindi, Arabic and other scripts, on computers where it is installed.
- Turning sideways and upside-down pages, checking recognised text, Batch OCR, scale bars and grain sizes no longer need Tesseract. On 18 figure pages the built-in reader found 42 scale bars, Tesseract 26.
- A scale bar whose first digit was cut off is no longer read ten times too long ("0.2 mm" as "2 mm").
- Android: the on-screen keyboard works in every field, with swipe typing, accents and µ, and the page makes room for it.
- Android: Back closes what is open (menu, tool, search), then leaves the app. Unsaved work is kept when you switch to another app.
- Android: Read page aloud uses the phone's voice.
- Phones: rows of buttons that ran off the right edge in Edit, Comment, Fill & Sign, Production and Export go on to the next line; long menus scroll; OCR comes first in the Scan & OCR panel.
- Android: commands that cannot work on a phone (spelling, watched folders, folder search, Windows certificates) are no longer shown. If Glyphbind stops unexpectedly, the next start says why.

## 0.3.14 - 2026-12-22
- Android: from this version the app is signed with Glyphbind's permanent key, so later versions install over it as updates. Earlier Android versions each had a different test key: uninstall the old Glyphbind once before installing 0.3.14.
- Android: a finger drawn over the page scrolls it. (Only the scroll bar moved the page before.) The page thumbnails scroll the same way; reorder pages with Move to start / Move to end, or Cut and Paste when you hold a page.
- Android: in Organize, tap pages to select several. A tap can no longer rotate or delete a page by accident.
- Android: small buttons are high enough for a finger, instructions say "tap" and no longer ask for keys, and menus no longer list keyboard shortcuts.
- Phones and narrow windows: the hint above the page grid wraps, and the grid's last column is no longer cut off.
- The title found for a conference abstract no longer runs on into its authors.

## 0.3.13 - 2026-12-21
- A scale bar typed or printed as "1,000 nm" is read as 1000 nm. (It was read as 1 nm, so lengths came out 1000 times too small.) Numbers can be typed as 0.5, 0,5 or 1,000.
- Very small values are shown and exported in full: values under 0.000001 read off a plot were saved as 0.
- Reading curves from a plot keeps a curve that runs past the axis limits, and reads open triangle and diamond markers.
- The digitizer says which tick to correct when the four ticks cannot make an axis.
- The grain summary CSV has a name for every column, and tables saved as CSV show µm and accented letters correctly in Excel.
- A library whose drive is not connected keeps its index. (It was replaced by an empty one.) Names such as Åkermanite are found in any case.
- One measurement can be removed from the list, a cleared list can be brought back, and buttons in the Measure, Library and Redact panels are no longer cut off while a page tool is in use.
- The map tools in the Measure panel no longer need a measurement first.
- A damaged settings file is kept beside the new one.
- Redacting or replacing a word on a scanned page removes only that word. (In 0.3.12 and earlier the whole page picture was erased, and a scan stored with two filters could keep its original. Redact such files again before sharing them.)
- A highlight or note is kept when a redaction touches another line of it, and a longer replacement word shrinks to fit before the next word.
- Text of large scanned books is read several times faster, and fewer words are joined or split in scans and in Times and ligature text.
- Scale bars: frames and box edges are no longer taken for bars, a label is paired with its own bar, and "100 m" on a micrograph is not read as metres.
- Reference lists are found in many more papers: PNAS, Nature and Science style lists (also with the numbers set apart), run-in and centred headings, lists without a heading, two-column lists with hanging indents and scanned lists.
- A paper's title is found without the journal's banner, an article label or a DOI line, and a conference abstract no longer takes the DOI of a paper it cites. DOIs ending in ")" keep it, and supplement links give the paper's DOI.

## 0.3.12 - 2026-12-20
- Continuous scrolling moves steadily from one page to the next, down and up. (The view snapped to the top of each page that came into sight.)
- After zooming in, the view stays on the spot you zoomed at. Fit page keeps one zoom when pages differ in size, and a page turned in the single-page view opens at its top.
- Page Up and Page Down scroll by a screen, so no text is skipped, and the up and down arrows scroll a little. The left and right arrows still turn pages, by pairs in the two-page view (they were stuck on the first pair).
- A tab you return to, another page view and a file opened again are at the same spot of the page, not just on the same page.
- Long documents use less memory: only the pages near the view are kept as pictures.
- Unsaved work is safer: every new document has its own recovery copy, a copy that cannot be opened is kept until you discard it, and a crash inside Glyphbind no longer deletes the copies.
- A background task that crashes says so in the status bar (it stayed at "Exporting…"), and exports report a full disk or a folder that cannot be written.
- CBZ, EPUB and video exports no longer freeze the window.
- Scale bars found on a page are listed in panel order (a, b, c, d), and pointing at one in the list highlights it on the page.
- Error, success and warning texts are easier to read in both themes.

## 0.3.11 - 2026-12-18
- Find scale bar reads the data bar of electron-microscope pictures (a small "10 µm" between tick marks), and it reads the pictures of a page in parallel.
- A scale read from a bar holds in that bar's picture only, in its own panel when one picture holds several. A length drawn elsewhere is given in millimetres of the page, with a warning. (One scale used to apply to the whole page.)
- The scale-bar search shows how many pictures are done, and Stop ends it and keeps what was found.
- Page tools (measure, sticky note, text box, shapes, pencil, redaction) work in the scrolling and two-page views. (Starting one switched to the single-page view at the top of the page, so the spot you aimed at moved.)
- The tool panel no longer widens while a page tool is in use, so at Fit width the page keeps its size between two measurements.
- Text boxes have a white background; clicking a citation scrolls to its reference; Escape closes About.
- Copied and exported text keeps word spaces on tightly justified lines, and text in some Type 3, Identity-H and Type 1 fonts is no longer garbled.
- A damaged file that puts a letter far outside the page no longer makes reading its text hang.
- Command line: `scale-bars` says which picture each scale holds in.

## 0.3.10 - 2026-12-09
- The Text box tool works without preparing anything: click the page, type the text there, and click the page or press Ctrl+Enter to place it (Esc cancels). (A click did nothing unless "Comment text" in the panel was filled first; only the status bar said so.) Callouts are typed the same way.
- Text boxes can be read: a light colour such as the highlighter's yellow, the default, is written in black. (The text was yellow on white paper.)
- "Highlight with a note" on selected words opens the note for typing in the comment list. (The note was filled with the quoted words, which the card shows anyway.)
- A text box still being typed is placed when you save or pick another tool, so it is not lost.

## 0.3.9 - 2026-12-09
- Scrolling is smoother: the view no longer stalls each time a new page comes into sight. (The whole text of every page scrolled past was read, and so were its citations when the pointer was on the page.)
- Pages a screen above and below the view are rendered ahead, so they are there when you reach them.
- The mouse wheel moves the page further per notch (100 points instead of 40), in every scrolling list as well.
- No white flash when zooming in and out quickly: each page keeps its old image, stretched, until the sharper one is ready. The same after an edit such as adding a highlight.

## 0.3.8 - 2026-12-09
- Comment list: each card says where the comment belongs. A highlight, underline or strike-out card quotes the words it marks, and on a line-numbered manuscript the title gives the lines ("Highlight · page 2 · L52").
- Comment list: a click on a card's title brings that comment to the middle of the page and outlines it; resting the pointer on a card outlines its comment on the page.
- A click on a comment on the page picks its card in the list (accent border, scrolled into view).
- Sticky notes: after placing a note, its text box opens in the comment list for typing (an empty note used to be left with no way to fill it). Edit on a card, or a double-click on the comment on the page, changes a comment later.
- Opening a damaged or incomplete PDF says so plainly, in the app and on the command line.
- Start screen: the tagline says what Glyphbind is for (read, cite, comment, measure and edit, offline); the workspace box reads "All" instead of a cut-off name.

## 0.3.7 - 2026-12-08
- Comment: the Comment panel opens on files with long comments. (One long comment ran on a single line and pushed the whole panel off the window, so the Comment button seemed to do nothing.) Comments wrap in the list, in the panel and in the sidebar.
- Point at a highlight, sticky note or any other comment on the page to read who wrote it and what it says.
- A tool panel can no longer be pushed out of the window by one wide row: past its widest allowed size the row scrolls sideways.
- Citations: a click in continuous scrolling jumps to the reference, and Back returns to the exact spot. Superscript citations, "ref. 37", "refs 43-45" (also split over two lines) and the numbers in a table's References column are recognised.
- Reading order: two columns under a full-width title and abstract are read one after the other, and an article-information sidebar is read apart from the abstract beside it (no more false "never cited" findings).
- Scale bars: labels stamped by the microscope (JEOL-style dotted digits, slashed zeros) are read; axis ticks and graph curves are no longer taken for scale bars.
- Digitize a plot: the four axis ticks are marked x1, x2, y1, y2 and data points as dots; clicking on another page starts over, and so does opening another paper.
- Search panel: the options and results sit right under the search box in a short window (they were pushed out of sight).
- Peer review: the manuscript check no longer flags "Fig.1." captions, table captions on their own line or oxide formulas; the online reference check says what it checked; results stay with their own document.
- Response to reviewers: the editor's sign-off is not counted as a reviewer point.
- Library: a hit's page line and snippet open the paper. Ctrl+K finds the research tools.

## 0.3.6 - 2026-12-08
- Status bar messages name the file instead of its whole path, so the message is no longer cut off (opened, saved, created, converted, signed, a recent file that is gone).
- Opening a file that is not a PDF says so plainly ("notes.txt is not a PDF file.") instead of a PDF engine error.
- About Glyphbind shows the licence (MIT), that it works offline with no account and no telemetry, and links to the website and the privacy statement.

## 0.3.5 - 2026-12-07
- Tabs share the bar as in Acrobat: they narrow (names cut short, full path on hover) as more files open, up to 14 at a time; past that, ◀ ▶ arrows move along them instead of a scroll bar that covered the tabs. Choosing a tab out of view brings it into view.
- Open several recent files together: tick them on the start screen, or in File → Open recent → Choose several… (Select all, Shift-click for a run), and each opens in its own tab. The recent list now keeps 30 files.
- The blue tool banner cuts a long prompt short (…, full text on hover) instead of running it into the Done button in a narrow window.
- Side panels keep their width: the Bookmarks, Search and named-destination panels no longer widen by themselves every frame and push the page aside (since 0.3.2), and the page and split panels can no longer be dragged wider than part of the window.
- Files opened together in Explorer (or while Glyphbind is minimized, busy or still starting) all open as tabs in one window instead of some opening windows of their own. The window now answers from the moment it starts, each launch leaves its own request, and the window comes to the front even from minimized.

## 0.3.4 - 2026-12-07
- Hold Space and drag to move the page (the hand tool for a moment, whatever tool is chosen), as in Acrobat.
- Area measurement (and polygons, polylines, clouds): close the outline by clicking its first point, double-clicking, or pressing Enter, and see the area at once; Backspace takes back a point. An unfinished outline is dropped when the tool is closed, so it no longer joins on to the next one.
- Zoom follows you: Ctrl+wheel and pinch zoom around the pointer; the zoom keys and box zoom around the last spot clicked on the page while it is in view, else the middle of the window.
- Single-page view: a page zoomed wider than the window can be scrolled all the way to its left edge (its left part was out of reach).
- Organize: the pages after the one under the pointer no longer jump left and cover it (the rotate and delete buttons pushed them).

## 0.3.3 - 2026-12-07
- Hand tool (✋ on the toolbar, View → Reading tools, Ctrl+K "hand"): drag the page to move it after zooming in, in continuous scrolling as well as single pages.
- Continuous scrolling has a scroll bar along the bottom: zoomed in past the window's width, the sides of the page can be reached (they used to be cut off); zooming keeps the middle of the view sideways too.
- Organize: page thumbnails already shown in the page panel no longer draw too large and overlap their neighbours (also when the Size slider is moved); a thumbnail shown larger than before is rendered again sharp.

## 0.3.2 - 2026-12-06
- The manual's contents (bookmarks) list grain sizes, digitize a plot, read all curves, response to reviewers, Zotero and compare papers as sections of their own.
- `glyphbind bench`: open, render and text times per page on your PDFs, peak memory, and the accuracy of grain sizes and plot reading on test inputs with known values, as CSV (for papers and bug reports).
- Faster edits on big files: an edit copies the document once instead of twice (the page renderer hands its copy back for undo), and the copy runs on several threads. On a 750 MB binder an edit pauses the window about 0.3 s instead of 1.4 s; autosave no longer pauses it every two minutes.
- `GLYPHBIND_FRAME_LOG=file`: writes every moment the window took longer than 50 ms, with the last action, for slowness reports.
- Equation to LaTeX (Local AI): drag a box around an equation to get its LaTeX; also `glyphbind equation-latex`.
- The interface library is updated (egui 0.38): smoother scrolling and text, current accessibility support.
- One window: a PDF opened from Explorer while Glyphbind is open becomes a tab in that window (which comes to the front) instead of a second window, and a file that is already open just shows its tab, however its path is written.
- Continuous scrolling is the default view; Glyphbind remembers if you switch to single pages.
- Changing the zoom in continuous scrolling (the zoom list, fit width or page, Ctrl+wheel, + and −) stays on the page you are reading; it used to jump to another page.
- Phones and narrow windows: tools open as a sheet along the bottom with the page still in sight (drag its edge to resize); the menus fold into one ☰ menu so the file's name fits; icons that drew as empty boxes on some screens now use symbols the bundled fonts have.
- Windows: `glyphbind.exe` is now a small launcher for the command line inside `glyphbind-app.exe`, so the PDF engine ships once: the installed program is 35 MB smaller and the download about 13 MB smaller.

## 0.3.1 - 2026-12-06
- The built-in user manual (F1) now describes grain sizes of a folder, response to reviewers and compare papers.

## 0.3.0 - 2026-12-05
- Library → Local AI → Compare papers: the papers a Library search found (up to 20) in one table, with the columns you choose (sample, method, pressure, phases …) filled in by the local model; each value names its page, is checked against that page (its numbers must be printed there) and opens it on a click; saved as CSV or as Markdown linked to the pages. Also `glyphbind compare-papers`.
- Comment → Response to reviewers: paste the decision letter (or use the comments reviewers left in the PDF) and get a point-by-point response letter, each comment quoted and numbered (E.1, R1.1, R2.1) with the lines it refers to and Response / Changes to fill in, as Word or text. Also `glyphbind response-letter`.
- Measure → Grain sizes of a folder: every micrograph in a folder (TIFF, PNG, JPEG, BMP), with the scale read from the microscope's data in the file (Zeiss, FEI / Thermo Fisher, Tescan) or the scale bar, the data bar left out, a preview of what counts as grain, and per image and overall count, mean ± sd, median, D10, D90 and area per cent; saved as CSV. Also `glyphbind grains FOLDER`.

## 0.2.4 - 2026-12-03
- Reflow view can be left again: choosing Reflow a second time (a pinned button or Ctrl+K) returns to single pages, and the reflow screen has a "Back to page view" button. The same works for Continuous scroll and Two pages.

## 0.2.3 - 2026-12-03
- Books with many bookmarks open about twice as fast (a 46 MB Springer book: 1.2 s before, now 0.5 s); links and the Destinations panel that use named destinations are faster in the same way.
- Glyphbind is on the Microsoft Store, for x64 and ARM64 PCs; the Store keeps it up to date.
- Help → About: the author's name links to the author's website (kishangeo.github.io).
- GLYPHBIND_STARTUP_LOG=1 prints how long each startup step takes (for bug reports about slow starts).

## 0.2.2 - 2026-12-02
- Help → Check for updates: finds a newer version on GitHub and installs it (Windows installer, Android APK) or opens the download page; optional check at start, off by default and never in offline mode.
- Library → Literature map: which of your papers cite which, and the papers they cite that are missing from the folder (most cited first); copy their DOIs or save every citation as CSV.
- Library search: value ranges with units ("ringwoodite 20-25 GPa", "5 to 10 µm") and year filters ("year:2010-2020"); the index updates itself once a session; one click indexes Zotero's PDFs.
- Digitize → Read all curves: the lines and markers of a vector plot, one series per colour, straight from the PDF (exact values), as CSV through the calibrated axes.
- Ask your library (local AI): pages ranked by how many of the question's words they contain, longer passages, and clickable [n] sources.
- Peer review → Check the manuscript: figures and tables without captions, never mentioned or out of order; undefined abbreviations; units written two ways; word count.
- Reference → Zotero: adds the reference to the open Zotero library. Reading notes can be kept in a folder (e.g. Obsidian), written each time you save.
- Images can be placed see-through (opacity), to overlay a map on the micrograph of the same area.
- A new robustness test opens, reads and draws 240 damaged copies of a paper.
- Read all curves needs no clicks: the axes (linear or log) are read from the plot's tick numbers.
- Library search: author:name and journal:name filters.
- Reference: citation styles APA 7, Nature, Elsevier (EPSL, GCA) and Vancouver.
- Line up an overlay from two features clicked on it and on the image underneath.

## 0.2.1 - 2026-12-02

- Android: Open a PDF uses Android's own file picker, and Save writes back to where the file came from; new files go through Android's "save to" screen. No file permission is needed any more.
- Android: every command that needs a file (combine, insert pages, compare, images, certificates…) works, through the same picker.
- Android: "Open with" and "Share" work while Glyphbind is already open.
- Phones: a bottom bar (Pages, Comment, Edit, Fill & Sign, Tools), a toolbar that fits the screen, the page list and search results over the page, and tool panels that step aside for tools used on the page.
- Android: Print uses the system print screen, links open in other apps, copied text reaches the clipboard; commands that cannot work on Android are no longer shown.
- Status messages no longer run into the page details; text fields and check boxes have a visible border; the command palette fits narrow screens.

## 0.2.0 - 2026-12-01

- Peer review: a reviewer report from your comments, each tied to the manuscript's own line numbers (L42–45), with major and minor points.
- Reference check: references never cited in the text and, online, DOIs Crossref does not know and retracted papers.
- The reference list as BibTeX for Zotero, JabRef and LaTeX, filled in from Crossref.
- Measure: count grains on a micrograph (sizes, statistics, histogram, CSV) and digitize plots into CSV.
- Reference lists in line-numbered manuscripts are read correctly.
- An offline-only build (`--features offline-only`) that can never use the internet.
- Install with winget (manifests ready to submit) and Homebrew (a cask).
- Windows installer: uninstalling takes Glyphbind out of PATH again; Installed apps shows support and update links.
- Phones: the status bar no longer draws text over its message; the Android library is smaller (packed relocations).

## 0.1.3 - 2026-12-01

- Right-click a page thumbnail to insert (from a file, the clipboard or a blank page), extract, replace, delete, rotate, cut, copy, paste or print pages, and to see a page's size.
- Right-click selected text to copy it with formatting, edit it, save it to a file, make it a bookmark or a link, or look up a word.
- Right-click a page to add a bookmark, text or an image, print, find, or open the document properties.
- The page panel on the left can be folded away with « and brought back with ».

## 0.1.2 - 2026-12-01

- Android: Glyphbind is offered in "Open with" and "Share" for PDF files, and opens the PDF it is given.
- Windows: the installer now really adds Glyphbind to "Open with" for PDF files (for everyone when installed as administrator), and lists it in Settings, Default apps.
- Android: the download is about half the size (ARM64 phones and tablets only), with an adaptive launcher icon and larger, finger-sized controls.
- Microsoft Store package: no separate copy of the manual (it is built into the app).

## 0.1.1 - 2026-12-01

- Phones and narrow windows get their own layout: a one-column start screen, tool panels across the whole width with Show page to look at the document, and a toolbar that scrolls sideways.
- Android: the app stays clear of the status bar and the navigation bar or tablet taskbar.
- Android: the file browser is a clear, full-width list; long folder paths no longer push it off the screen.
- Windows: the window can be made as small as 360 x 480.

## 0.1.0 - 2026-12-01

- First release, for Windows (x64 and ARM64), macOS (Apple Silicon and Intel), Linux (x86_64 and ARM64) and Android.
- Read, comment, edit and organise PDFs; forms and certificate signatures with time stamps; redaction with an audit report and Bates numbers.
- OCR with Tesseract, accessibility tagging and checks, PDF/A, PDF/X and PDF/E, preflight and print checks.
- Compare versions, search a whole folder of PDFs, references from DOIs, measurement on micrographs, LaTeX SyncTeX.
- Command palette (Ctrl+K), a built-in searchable user manual, and a command-line tool with the same engine.
- Works offline: no account, no telemetry.
