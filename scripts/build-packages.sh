#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

export PATH="$HOME/.cargo/bin:$PATH"

echo "==> Running workspace tests..."
cargo test --workspace --locked

if command -v cargo-deny >/dev/null 2>&1; then
    echo "==> Checking supply-chain bans (deny.toml)..."
    cargo deny check bans
fi

echo "==> Building release binary..."
if command -v cargo-auditable >/dev/null 2>&1; then
    cargo auditable build --release --locked -p notes-ui
else
    cargo build --release --locked -p notes-ui
fi

if command -v cargo-deb >/dev/null 2>&1; then
    echo "==> Building .deb package..."
    cargo deb -p notes-ui --no-build
else
    echo "Skipping .deb: cargo-deb not installed."
fi

if command -v cargo-generate-rpm >/dev/null 2>&1; then
    echo "==> Building .rpm package..."
    cargo generate-rpm -p crates/notes-ui
else
    echo "Skipping .rpm: cargo-generate-rpm not installed (use packaging/rpm/quicknotes.spec with rpmbuild on Fedora/openSUSE)."
fi

if command -v appimagetool >/dev/null 2>&1; then
    echo "==> Building AppImage..."
    "$ROOT_DIR/packaging/appimage/build-appimage.sh"
else
    echo "Skipping AppImage: appimagetool not installed."
fi

echo "==> Done. Artifacts in target/debian/ (and target/generate-rpm/, target/appimage/ if built)."
