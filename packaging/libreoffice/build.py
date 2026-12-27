"""Zips the LibreOffice extension (Glyphbind.oxt) into a folder, after checking its files.
    python packaging/libreoffice/build.py dist/stage-x64/office
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
"""
import sys
import xml.dom.minidom
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
MENU = [
    ("Create PDF…", "macro:///Glyphbind.Create.CreatePdf"),
    ("Create PDF/A for archiving…", "macro:///Glyphbind.Create.CreatePdfA"),
    ("Create PDF with all options…", ".uno:ExportToPDF"),
    ("Create PDF and e-mail…", ".uno:SendMailDocAsPDF"),
]


def addons():
    """The Glyphbind menu, and a toolbar with its first entries, for Writer, Calc, Impress and Draw."""
    prop = '<prop oor:name="{}" oor:type="xs:string">{}</prop>'
    title = '<prop oor:name="Title" oor:type="xs:string"><value xml:lang="en-US">{}</value></prop>'
    text = lambda name, v: prop.format(name, f"<value>{v}</value>")

    def items(entries):
        return "".join(f'<node oor:name="m{i}" oor:op="replace">{text("URL", url)}{title.format(name)}{text("Target", "_self")}{text("Context", "")}</node>' for i, (name, url) in enumerate(entries))

    menu = f'<node oor:name="OfficeMenuBar"><node oor:name="in.kishantiwari.glyphbind" oor:op="replace">{title.format("Glyphbind")}{text("Target", "_self")}<node oor:name="Submenu">{items(MENU)}</node></node></node>'
    bar = f'<node oor:name="OfficeToolBar"><node oor:name="in.kishantiwari.glyphbind" oor:op="replace">{items([("Glyphbind PDF", MENU[0][1])])}</node></node>'
    return f'<?xml version="1.0" encoding="UTF-8"?><oor:component-data xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" oor:name="Addons" oor:package="org.openoffice.Office"><node oor:name="AddonUI">{menu}{bar}</node></oor:component-data>'


files = {n: (HERE / n).read_bytes() for n in ("META-INF/manifest.xml", "description.xml", "Glyphbind/script.xlb", "Glyphbind/dialog.xlb", "Glyphbind/Create.xba")}
files["Addons.xcu"] = addons().encode()
for data in files.values():
    xml.dom.minidom.parseString(data)
subs = files["Glyphbind/Create.xba"].decode()
assert all(f"Sub {url.rsplit('.', 1)[1]}\n" in subs.replace("\r", "") for _, url in MENU if url.startswith("macro:")), "a menu entry without its macro"
files["icon.png"] = (HERE.parent.parent / "assets/logo/glyphbind-icon-48.png").read_bytes()
out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(out / "Glyphbind.oxt", "w", zipfile.ZIP_DEFLATED) as z:
    for name, data in files.items():
        z.writestr(name, data)
print("Built", out / "Glyphbind.oxt")
