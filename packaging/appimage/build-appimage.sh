#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)"
ARCH="$(uname -m)"
APPDIR="$ROOT_DIR/target/appimage/QuickNotes.AppDir"
OUT_DIR="$ROOT_DIR/target/appimage"

echo "==> Building release binary for AppImage (v${VERSION}, ${ARCH})..."
cargo build --release --locked -p notes-ui

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" \
         "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/scalable/apps" \
         "$APPDIR/usr/share/metainfo"

install -Dm755 target/release/quicknotes "$APPDIR/usr/bin/quicknotes"
install -Dm644 data/io.github.quicknotes.QuickNotes.desktop \
    "$APPDIR/usr/share/applications/io.github.quicknotes.QuickNotes.desktop"
install -Dm644 data/io.github.quicknotes.QuickNotes.desktop \
    "$APPDIR/io.github.quicknotes.QuickNotes.desktop"
install -Dm644 data/io.github.quicknotes.QuickNotes.svg \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps/io.github.quicknotes.QuickNotes.svg"
install -Dm644 data/io.github.quicknotes.QuickNotes.svg \
    "$APPDIR/io.github.quicknotes.QuickNotes.svg"
install -Dm644 data/io.github.quicknotes.QuickNotes.metainfo.xml \
    "$APPDIR/usr/share/metainfo/io.github.quicknotes.QuickNotes.metainfo.xml"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export PATH="${HERE}/usr/bin:${PATH}"
export XDG_DATA_DIRS="${HERE}/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
exec "${HERE}/usr/bin/quicknotes" "$@"
EOF
chmod +x "$APPDIR/AppRun"

if command -v appimagetool >/dev/null 2>&1; then
    mkdir -p "$OUT_DIR"
    APPIMAGE_OUT="$OUT_DIR/QuickNotes-${VERSION}-${ARCH}.AppImage"
    ARCH="$ARCH" appimagetool "$APPDIR" "$APPIMAGE_OUT"
    echo "==> Created $APPIMAGE_OUT"
else
    echo "appimagetool not found in PATH."
    echo "AppDir prepared at: $APPDIR"
    echo "Install appimagetool and run: ARCH=${ARCH} appimagetool \"$APPDIR\" \"$OUT_DIR/QuickNotes-${VERSION}-${ARCH}.AppImage\""
    exit 1
fi
