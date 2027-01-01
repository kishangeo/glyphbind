"""Builds docs/USER_MANUAL.pdf from docs/USER_MANUAL.md (via Word: python-docx + Word export).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

Usage: python docs/build_manual.py   (needs python-docx and Microsoft Word)
"""
import os
import re
import subprocess
import sys

import docx
from docx.enum.table import WD_TABLE_ALIGNMENT
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Pt, RGBColor, Cm

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, "USER_MANUAL.md")
DOCX = os.path.join(HERE, "USER_MANUAL.docx")
PDF = os.path.join(HERE, "USER_MANUAL.pdf")
LOGO = os.path.join(HERE, "..", "assets", "logo", "glyphbind-wordmark.png")


PICTO = r"[←-⯿🀀-🫿■-◿]"


def _symbol_cmap():
    try:
        from fontTools.ttLib import TTFont
        return TTFont(os.path.join(os.environ.get("WINDIR", r"C:\Windows"), "Fonts", "seguisym.ttf")).getBestCmap()
    except Exception:
        return None


SYMBOLS = _symbol_cmap()


def plain(par, text, bold=False, italic=False):
    """Text, with pictographs in the monochrome Segoe UI Symbol (Word would otherwise
    embed the 4 MB colour emoji font). Pictographs that font lacks are left out, since any
    one of them pulls in the whole emoji font."""
    if SYMBOLS is not None:
        text = "".join(c for c in text if not re.match(PICTO, c) or ord(c) in SYMBOLS).replace("  ", " ")
    for chunk in re.split(f"({PICTO}+)", text):
        if not chunk:
            continue
        r = par.add_run(chunk)
        r.bold = bold or None
        r.italic = italic or None
        if re.match(PICTO, chunk):
            rpr = r._element.get_or_add_rPr()
            fonts = OxmlElement("w:rFonts")
            for a in ("w:ascii", "w:hAnsi", "w:eastAsia", "w:cs"):
                fonts.set(qn(a), "Segoe UI Symbol")
            rpr.append(fonts)


def runs(par, text):
    """Adds text with **bold**, *italic* and `code` spans."""
    for part in re.split(r"(\*\*[^*]+\*\*|`[^`]+`|(?<![*\w])\*(?![*\s])[^*]+\*(?![*\w]))", text):
        if not part:
            continue
        if part.startswith("**"):
            plain(par, part[2:-2], bold=True)
        elif part.startswith("`"):
            par.add_run(part[1:-1])
        elif part.startswith("*") and len(part) > 2 and part.endswith("*"):
            plain(par, part[1:-1], italic=True)
        else:
            plain(par, part)


def shade(cell, hex_fill):
    tcpr = cell._tc.get_or_add_tcPr()
    shd = OxmlElement("w:shd")
    shd.set(qn("w:val"), "clear")
    shd.set(qn("w:color"), "auto")
    shd.set(qn("w:fill"), hex_fill)
    tcpr.append(shd)


def build():
    d = docx.Document()
    sec = d.sections[0]
    sec.page_width, sec.page_height = Cm(21.0), Cm(29.7)
    for side in ("left_margin", "right_margin"):
        setattr(sec, side, Cm(2.2))
    sec.top_margin = sec.bottom_margin = Cm(2.0)
    # Times New Roman, black: the title and the main headings 14 pt, everything else 12 pt.
    for name, size in (("Normal", 12), ("Title", 14), ("Heading 1", 14), ("Heading 2", 14), ("Heading 3", 12)):
        font = d.styles[name].font
        font.name, font.size, font.color.rgb = "Times New Roman", Pt(size), RGBColor(0, 0, 0)
        fonts = d.styles[name].element.rPr.rFonts
        for a in ("asciiTheme", "hAnsiTheme", "eastAsiaTheme", "cstheme"):
            fonts.attrib.pop(qn("w:" + a), None)  # (the theme's font would win)
        for a in ("w:eastAsia", "w:cs"):
            fonts.set(qn(a), "Times New Roman")
        if name != "Normal":
            font.bold, font.italic = True, name == "Heading 3"

    lines = open(SRC, encoding="utf-8").read().splitlines()
    i = 0
    first_title = True
    while i < len(lines):
        line = lines[i]
        if line.startswith("```"):
            j = i + 1
            code = []
            while j < len(lines) and not lines[j].startswith("```"):
                code.append(lines[j])
                j += 1
            p = d.add_paragraph()
            p.add_run("\n".join(code))
            p.paragraph_format.left_indent = Cm(0.5)
            i = j + 1
            continue
        if line.startswith("|"):
            rows = []
            while i < len(lines) and lines[i].startswith("|"):
                cells = [c.strip() for c in lines[i].strip().strip("|").split("|")]
                if not all(re.fullmatch(r":?-+:?", c) for c in cells):
                    rows.append(cells)
                i += 1
            t = d.add_table(rows=len(rows), cols=len(rows[0]))
            t.style = "Table Grid"
            t.alignment = WD_TABLE_ALIGNMENT.CENTER
            for r_i, row in enumerate(rows):
                for c_i, text in enumerate(row[: len(rows[0])]):
                    cell = t.cell(r_i, c_i)
                    cell.text = ""
                    runs(cell.paragraphs[0], text.replace("\\|", "|"))
                    for run in cell.paragraphs[0].runs:
                        if r_i == 0:
                            run.bold = True
                    if r_i == 0:
                        shade(cell, "E0E7FF")
            d.add_paragraph()
            continue
        m = re.match(r"^(#{1,3}) (.*)", line)
        if m:
            level, text = len(m.group(1)), m.group(2)
            if level == 1 and first_title:
                if os.path.exists(LOGO):
                    d.add_picture(LOGO, width=Cm(12))
                h = d.add_heading(text, 0)
                first_title = False
            else:
                d.add_heading(text, level)
            i += 1
            continue
        if re.match(r"^(\s*[-*]|\d+\.) ", line):
            while i + 1 < len(lines) and re.match(r"^ +(?![-*] )\S", lines[i + 1]):
                i += 1
                line += " " + lines[i].strip()
        if re.match(r"^\s*[-*] ", line):
            p = d.add_paragraph(style="List Bullet")
            runs(p, re.sub(r"^\s*[-*] ", "", line))
        elif re.match(r"^\d+\. ", line):
            # Numbers written as typed (Word's list numbering would continue across sections).
            num, rest = line.split(". ", 1)
            p = d.add_paragraph()
            p.paragraph_format.left_indent = Cm(0.63)
            p.paragraph_format.first_line_indent = Cm(-0.63)
            runs(p, f"{num}.	{rest}")
        elif line.strip() == "":
            pass
        else:
            # Join wrapped lines of one paragraph.
            text = line
            while i + 1 < len(lines) and lines[i + 1].strip() and not re.match(r"^(#|\||- |\* |\d+\. |```)", lines[i + 1]):
                i += 1
                text += " " + lines[i].strip()
            runs(d.add_paragraph(), text)
        i += 1

    cp = d.core_properties
    cp.author = "kishan tiwari"
    cp.last_modified_by = "kishan tiwari"
    cp.title = cp.subject = cp.keywords = cp.comments = ""
    d.save(DOCX)


def to_pdf():
    # (Started by a script, Word stays hidden; one already in use is neither hidden nor closed.)
    ps = (
        "$w = New-Object -ComObject Word.Application; "
        f"$d = $w.Documents.Open('{DOCX}', $false, $true); "
        # 17 = wdExportFormatPDF; bookmarks from headings (1 = wdExportCreateHeadingBookmarks)
        f"$d.ExportAsFixedFormat('{PDF}', 17, $false, 0, 0, 0, 0, 0, $true, $true, 1, $true, $true, $false); "
        "$d.Close($false); if ($w.Documents.Count -eq 0) { $w.Quit() }"
    )
    subprocess.run(["powershell", "-NoProfile", "-Command", ps], check=True)
    # File properties: author "kishan tiwari", title empty.
    import pikepdf
    with pikepdf.open(PDF, allow_overwriting_input=True) as pdf:
        with pdf.open_metadata(set_pikepdf_as_editor=False) as meta:
            meta["dc:creator"] = ["kishan tiwari"]
            meta["dc:title"] = ""
        pdf.docinfo["/Author"] = "kishan tiwari"
        pdf.docinfo["/Title"] = ""
        for k in ("/Subject", "/Keywords"):
            if k in pdf.docinfo:
                del pdf.docinfo[k]
        pdf.save(PDF)


if __name__ == "__main__":
    build()
    to_pdf()
    print("Wrote", PDF)
