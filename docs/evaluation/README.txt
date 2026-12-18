Supporting information for
"Glyphbind: Experience Building an Offline, Research-Oriented PDF Editor in Rust"
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

Files
  run.py           Benchmark harness: robustness, speed, memory and text agreement
                   (Glyphbind, MuPDF through PyMuPDF, Xpdf pdftotext), one row per file.
  run_fixed.py     Text agreement of another Glyphbind build with MuPDF (the repaired version).
  run_render.py    Agreement of rendered pages between Glyphbind and MuPDF, one page per file.
  run_library.py   Library index: build time, size and query times.
  run_damaged.py   Damaged copies (truncated, random bytes overwritten) of every sixth file:
                   outcome of text extraction and of the benchmark command under a 60 s limit.
                   With "mupdf" in place of GLYPHBIND_EXE it runs MuPDF as the reference.
  analyse.py       Summary statistics (stats.json) and Figures 3 and 4 from the result files.
  results/results.csv
                   Per-file results for Glyphbind 0.3.10. Files are identified by a running
                   number only; the PDF files are under copyright and are not included.
  results/results_fixed.csv, render.csv, library.json, tests.json, static.json
                   Results of the other scripts and the counts used in the text.
  results/damaged.csv, damaged_fixed.csv, damaged_mupdf.csv
                   Damaged-file test with Glyphbind 0.3.10, the repaired development version
                   and MuPDF. Columns: id, damage (cut50, cut90, bytes20, bytes200), text,
                   bench (ok, error, panic or timeout).
  results/stats.json
                   Output of analyse.py; every number of Section 7 comes from this file.

Columns of results.csv
  id, size_mb, pages       running number, file size, page count
  g_bench_exit             exit code of "glyphbind bench" (0 = success)
  g_open_ms, g_render_ms, g_text_ms, g_peak_mb
                           Glyphbind: open, render one page at 150 dpi, text of one page
                           (median of 3 runs over the first 10 pages at most), peak memory
  m_ok, m_open_ms, m_render_ms, m_text_ms
                           the same with MuPDF
  g_text_exit, g_text_s, g_chars    "glyphbind text" on the whole file: exit code, seconds, characters
  x_text_exit, x_text_s, x_chars    the same with pdftotext (Xpdf)
  m_full_s, m_chars                 the same with MuPDF
  f1_g_m, f1_x_m, f1_g_x   word agreement (F1 of word multisets) for each pair of tools
  c5_g_m, c5_x_m, c5_g_x   character agreement (F1 of 5-character pieces without spaces)
  scan                     1 = a picture covers each of the first three pages (scanned paper)
  note                     error text, if any

To repeat the measurement on another collection
  python run.py GLYPHBIND_EXE OUT_DIR APPDATA_DIR FILE_LIST
  python analyse.py OUT_DIR stats.json FIGURES_DIR
To repeat the analysis on the numbers given here
  python analyse.py results stats.json .
FILE_LIST is a text file with one PDF path per line. APPDATA_DIR is an empty folder that
Glyphbind uses for its settings during the run. Needs Python 3.9 or later with PyMuPDF,
numpy, Pillow and matplotlib, and pdftotext on the path.
