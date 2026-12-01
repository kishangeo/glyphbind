"""Makes the package icons from assets/logo/glyphbind-icon-512.png:
MSIX tile and logo images (with the scale and target-size variants the Store asks for),
the macOS .icns, the Linux hicolor icons and the Android launcher icons. Run from the project folder:
    python packaging/make_icons.py
Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
"""
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SRC = Image.open(ROOT / "assets/logo/glyphbind-icon-512.png").convert("RGBA")


def icon(size):
    return SRC.resize((size, size), Image.LANCZOS)


def tile(w, h, fill=0.7):
    """The icon centred on a transparent w x h tile, `fill` of the shorter side."""
    t = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    s = max(1, round(min(w, h) * fill))
    t.paste(icon(s), ((w - s) // 2, (h - s) // 2), icon(s))
    return t


def save(img, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    img.save(path)


# MSIX: base sizes at scale 100; 125/150/200/400 variants.
msix = ROOT / "packaging/msix/Assets"
for name, (w, h), fill in [
    ("Square44x44Logo", (44, 44), 1.0),
    ("Square71x71Logo", (71, 71), 0.8),
    ("Square150x150Logo", (150, 150), 0.6),
    ("Wide310x150Logo", (310, 150), 0.6),
    ("Square310x310Logo", (310, 310), 0.55),
    ("StoreLogo", (50, 50), 1.0),
]:
    for scale in (100, 125, 150, 200, 400):
        sw, sh = round(w * scale / 100), round(h * scale / 100)
        save(tile(sw, sh, fill), msix / f"{name}.scale-{scale}.png")
# Taskbar / Start list icons without the plate (unplated), at fixed sizes.
for size in (16, 24, 32, 48, 256):
    save(icon(size), msix / f"Square44x44Logo.targetsize-{size}.png")
    save(icon(size), msix / f"Square44x44Logo.targetsize-{size}_altform-unplated.png")

# macOS: one .icns with every size.
mac = ROOT / "packaging/macos/glyphbind.icns"
mac.parent.mkdir(parents=True, exist_ok=True)
icon(1024 if SRC.width >= 1024 else 512).save(mac, sizes=[(16, 16), (32, 32), (64, 64), (128, 128), (256, 256), (512, 512)])

# Linux: hicolor theme sizes.
for size in (16, 24, 32, 48, 64, 128, 256, 512):
    save(icon(size), ROOT / f"packaging/linux/icons/hicolor/{size}x{size}/apps/glyphbind.png")
# Android: launcher icons per screen density (older Android).
for density, size in (("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)):
    save(icon(size), ROOT / f"crates/glyphbind-android/res/mipmap-{density}/ic_launcher.png")
# Android 8+: an adaptive icon (indigo background + the document as the foreground layer, inside
# the 66 dp safe zone of the 108 dp layer).
def document_only():
    """The logo's document (white page, orange rings, G) with the indigo plate made transparent."""
    im = SRC.copy()
    px = im.load()
    for y in range(im.height):
        for x in range(im.width):
            r, g, b, a = px[x, y]
            if a and b > 180 and r < 140 and g < 130:  # the indigo plate and its lighter half
                px[x, y] = (0, 0, 0, 0)
    return im.crop(im.getbbox())


doc = document_only()
for density, scale in (("mdpi", 1), ("hdpi", 1.5), ("xhdpi", 2), ("xxhdpi", 3), ("xxxhdpi", 4)):
    side = round(108 * scale)
    layer = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    h = round(58 * scale)
    w = round(doc.width * h / doc.height)
    d = doc.resize((w, h), Image.LANCZOS)
    layer.paste(d, ((side - w) // 2, (side - h) // 2), d)
    save(layer, ROOT / f"crates/glyphbind-android/res/mipmap-{density}/ic_launcher_foreground.png")
res = ROOT / "crates/glyphbind-android/res"
(res / "mipmap-anydpi-v26").mkdir(parents=True, exist_ok=True)
(res / "mipmap-anydpi-v26/ic_launcher.xml").write_text("""<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/ic_launcher_background"/>
    <foreground android:drawable="@mipmap/ic_launcher_foreground"/>
    <monochrome android:drawable="@mipmap/ic_launcher_foreground"/>
</adaptive-icon>
""", encoding="utf-8")
(res / "values").mkdir(parents=True, exist_ok=True)
(res / "values/ic_launcher_background.xml").write_text("""<?xml version="1.0" encoding="utf-8"?>
<resources>
    <color name="ic_launcher_background">#4F46E5</color>
</resources>
""", encoding="utf-8")
print("icons written")
