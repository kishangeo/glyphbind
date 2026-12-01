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
# Android: launcher icons per screen density.
for density, size in (("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)):
    save(icon(size), ROOT / f"crates/glyphbind-android/res/mipmap-{density}/ic_launcher.png")
print("icons written")
