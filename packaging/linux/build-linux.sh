#!/bin/sh
# Builds Glyphbind for Linux (x86_64 or aarch64, whatever this machine is) and packages it as
#   dist/Glyphbind-<version>-linux-<arch>.tar.gz    unpack anywhere, run ./install.sh for menus
#   dist/glyphbind_<version>_<debarch>.deb           Debian / Ubuntu
#   dist/Glyphbind-<version>-<arch>.AppImage         any distribution (needs appimagetool on PATH,
#                                                   or APPIMAGETOOL=/path/to/appimagetool)
# Run from the project folder:   sh packaging/linux/build-linux.sh
# Build needs: Rust, a C++ compiler, cmake, git, curl, pkg-config. Run time needs: libxkbcommon, libGL or Vulkan,
# Wayland or X11 (all present on desktop systems).
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -eu
cd "$(dirname "$0")/../.."
VERSION=$(tr -d '\r' < Cargo.toml | sed -n 's/^version *= *"\(.*\)"/\1/p' | head -n 1)
ARCH=$(uname -m)
case "$ARCH" in x86_64) DEBARCH=amd64 ;; aarch64) DEBARCH=arm64 ;; *) DEBARCH=$ARCH ;; esac
OUT=dist
mkdir -p "$OUT"

cargo build --release --locked -p glyphbind-app -p glyphbind-cli
[ -f "$OUT/tesseract-linux/tesseract" ] || sh packaging/tesseract/build.sh linux "$OUT/tesseract-linux"

# A /usr-style tree shared by every package.
ROOT="$OUT/linux-root"
rm -rf "$ROOT"
install -Dm755 target/release/glyphbind-app "$ROOT/usr/bin/glyphbind-app"
install -Dm755 target/release/glyphbind "$ROOT/usr/bin/glyphbind"
mkdir -p "$ROOT/usr/lib/glyphbind" "$ROOT/usr/share/doc/glyphbind"
cp -R "$OUT/tesseract-linux" "$ROOT/usr/lib/glyphbind/tesseract"
mv "$ROOT/usr/lib/glyphbind/tesseract/LICENSES.txt" "$ROOT/usr/share/doc/glyphbind/LICENSES-tesseract.txt"
install -Dm644 packaging/linux/glyphbind.desktop "$ROOT/usr/share/applications/glyphbind.desktop"
install -Dm644 packaging/linux/in.kishantiwari.glyphbind.metainfo.xml "$ROOT/usr/share/metainfo/in.kishantiwari.glyphbind.metainfo.xml"
for d in packaging/linux/icons/hicolor/*; do
  install -Dm644 "$d/apps/glyphbind.png" "$ROOT/usr/share/icons/hicolor/$(basename "$d")/apps/glyphbind.png"
done
install -Dm644 assets/logo/glyphbind-icon.svg "$ROOT/usr/share/icons/hicolor/scalable/apps/glyphbind.svg"
for f in docs/*.pdf; do [ -f "$f" ] && install -Dm644 "$f" "$ROOT/usr/share/doc/glyphbind/$(basename "$f")"; done
install -Dm644 assets/fonts/LICENSE-Inter.txt "$ROOT/usr/share/doc/glyphbind/LICENSE-Inter.txt"

python3 packaging/libreoffice/build.py "$ROOT/usr/share/glyphbind"

# 1. tar.gz with a per-user installer.
TAR="Glyphbind-$VERSION-linux-$ARCH"
rm -rf "$OUT/$TAR"
mkdir -p "$OUT/$TAR"
cp -R "$ROOT/usr" "$OUT/$TAR/"
cat > "$OUT/$TAR/install.sh" <<'EOF'
#!/bin/sh
# Installs Glyphbind for this user (~/.local), with menu entry, icons and PDF association.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dest="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$HOME/.local/bin" "$dest"
cp "$here/usr/bin/glyphbind-app" "$here/usr/bin/glyphbind" "$HOME/.local/bin/"
mkdir -p "$HOME/.local/lib"
cp -R "$here/usr/lib/glyphbind" "$HOME/.local/lib/"
cp -R "$here/usr/share/icons" "$here/usr/share/applications" "$here/usr/share/glyphbind" "$dest/"
sed -i "s|^Exec=glyphbind-app|Exec=$HOME/.local/bin/glyphbind-app|" "$dest/applications/glyphbind.desktop"
update-desktop-database "$dest/applications" 2>/dev/null || true
if ! /sbin/ldconfig -p 2>/dev/null | grep -q libxkbcommon-x11.so.0; then
  echo "Install libxkbcommon-x11 with your package manager first (libxkbcommon-x11-0 on Debian and Ubuntu)."
fi
gtk-update-icon-cache -f -t "$dest/icons/hicolor" 2>/dev/null || true
xdg-mime default glyphbind.desktop x-scheme-handler/glyphbind 2>/dev/null || true
echo "Installed. Start Glyphbind from the applications menu, or run glyphbind-app."
EOF
chmod +x "$OUT/$TAR/install.sh"
tar -C "$OUT" -czf "$OUT/$TAR.tar.gz" "$TAR"
rm -rf "$OUT/$TAR"

# 2. .deb
if command -v dpkg-deb >/dev/null; then
  DEB="$OUT/deb"
  rm -rf "$DEB"
  cp -R "$ROOT" "$DEB"
  mkdir -p "$DEB/DEBIAN"
  SIZE=$(du -sk "$DEB/usr" | cut -f1)
  cat > "$DEB/DEBIAN/control" <<EOF
Package: glyphbind
Version: $VERSION
Section: graphics
Priority: optional
Architecture: $DEBARCH
Maintainer: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
Installed-Size: $SIZE
Depends: libc6, libxkbcommon0, libxkbcommon-x11-0, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrender1, libwayland-client0, libwayland-egl1
Homepage: https://glyphbind.vercel.app
Recommends: xdg-desktop-portal | zenity, espeak-ng, cups-client, xdg-utils, wl-clipboard | xclip
Suggests: libreoffice
Description: PDF editor for research documents
 Read, edit, annotate, sign, redact, OCR and check PDF files. Everything runs locally.
EOF
  find "$DEB" -type d -exec chmod 755 {} +
  dpkg-deb --root-owner-group --build "$DEB" "$OUT/glyphbind_${VERSION}_${DEBARCH}.deb"
  rm -rf "$DEB"
fi

# 3. AppImage
TOOL="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [ -n "$TOOL" ]; then
  APPDIR="$OUT/Glyphbind.AppDir"
  rm -rf "$APPDIR"
  cp -R "$ROOT" "$APPDIR"
  cp packaging/linux/glyphbind.desktop "$APPDIR/glyphbind.desktop"
  # Not on every desktop, and without it the app stops at its start on X11: taken along, and
  # used only where the system has none.
  mkdir -p "$APPDIR/usr/lib/fallback"
  for l in libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
    p=$(ldconfig -p | grep -m1 "$l" | sed 's/.*=> //')
    [ -n "$p" ] || { echo "$l is needed to build the AppImage"; exit 1; }
    cp -L "$p" "$APPDIR/usr/lib/fallback/$l"
  done
  cp packaging/linux/icons/hicolor/256x256/apps/glyphbind.png "$APPDIR/glyphbind.png"
  cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
if ! /sbin/ldconfig -p 2>/dev/null | grep -q libxkbcommon-x11.so.0; then
  export LD_LIBRARY_PATH="$here/usr/lib/fallback${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
exec "$here/usr/bin/glyphbind-app" "$@"
EOF
  chmod +x "$APPDIR/AppRun"
  ARCH="$ARCH" "$TOOL" --no-appstream "$APPDIR" "$OUT/Glyphbind-$VERSION-$ARCH.AppImage"
  rm -rf "$APPDIR"
fi
rm -rf "$ROOT"
(cd "$OUT" && sha256sum Glyphbind-* glyphbind_* 2>/dev/null > SHA256SUMS-linux-$ARCH.txt || true)
ls -l "$OUT"
