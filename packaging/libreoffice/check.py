"""Tries the LibreOffice extension in a real LibreOffice without a window: installs it, exports a
text with a link and a heading through its macro, and looks for both in the PDF.
    python3 packaging/libreoffice/check.py dist/oxt/Glyphbind.oxt
Needs libreoffice-writer and python3-uno. Run it where nobody uses LibreOffice (a build machine).
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
"""
import pathlib
import re
import subprocess
import sys
import tempfile
import time

import uno
from com.sun.star.beans import PropertyValue

subprocess.run(["unopkg", "add", "--force", "--suppress-license", sys.argv[1]], check=True)
office = subprocess.Popen(["soffice", "--headless", "--norestore", "--accept=pipe,name=glyphbind;urp;"])
try:
    local = uno.getComponentContext()
    resolver = local.ServiceManager.createInstanceWithContext("com.sun.star.bridge.UnoUrlResolver", local)
    for _ in range(60):
        try:
            ctx = resolver.resolve("uno:pipe,name=glyphbind;urp;StarOffice.ComponentContext")
            break
        except Exception:
            time.sleep(1)
    desktop = ctx.ServiceManager.createInstanceWithContext("com.sun.star.frame.Desktop", ctx)
    hidden = PropertyValue("Hidden", 0, True, 0)
    doc = desktop.loadComponentFromURL("private:factory/swriter", "_blank", 0, (hidden,))
    text, cursor = doc.Text, doc.Text.createTextCursor()
    cursor.ParaStyleName = "Heading 1"
    text.insertString(cursor, "Shock veins", False)
    text.insertControlCharacter(cursor, 0, False)
    text.insertString(cursor, "a linked word", True)  # (the cursor now spans it)
    cursor.HyperLinkURL = "https://www.example.org/linked"
    out = pathlib.Path(tempfile.mkdtemp()) / "a b+c.pdf"
    provider = ctx.getValueByName("/singletons/com.sun.star.script.provider.theMasterScriptProviderFactory").createScriptProvider("")
    macro = provider.getScript("vnd.sun.star.script:Glyphbind.Create.Export?language=Basic&location=application")
    # Without a window LibreOffice says nothing about a mistake in a macro: a module that does
    # not compile answers with nothing.
    known = provider.getScript("vnd.sun.star.script:Glyphbind.Create.FilterOf?language=Basic&location=application").invoke((doc,), (), ())[0]
    assert known == "writer_pdf_Export", f"the macros do not run: {known!r}"
    for version in (0, 2):
        macro.invoke((doc, out.as_uri(), version), (), ())
        pdf = out.read_bytes()
        for part in (b"%PDF", b"https://www.example.org/linked", b"/Outlines", b"/StructTreeRoot"):
            assert part in pdf, f"version {version}: no {part} in {len(pdf)} bytes, catalog {re.findall(rb'<<[^>]*/Catalog.{{0,300}}', pdf, re.S)}, links {re.findall(rb'/URI.{{0,80}}', pdf, re.S)}"
    # The two menu entries are there to be found.
    for name in ("CreatePdf", "CreatePdfA"):
        provider.getScript(f"vnd.sun.star.script:Glyphbind.Create.{name}?language=Basic&location=application")
    doc.close(True)
    print("The LibreOffice extension works")
finally:
    office.terminate()
