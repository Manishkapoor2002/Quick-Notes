# Quick Notes (`quicknotes`)

A fast, offline-first, strictly **zero-AI** sticky and rich-text notes application for **Ubuntu 26.04 LTS (GNOME 50 Wayland)**, written in Rust with GTK4 + Libadwaita and embedded SQLite (WAL + FTS5).

## Build & Run

```bash
# Run all headless & UI codec tests
cargo test --workspace

# Run the desktop app
cargo run -p notes-ui

# Optional features:
#   --features spellcheck   (offline Enchant/Hunspell via libspelling)
#   --features encryption   (SQLCipher + oo7 GNOME Keyring)
```

## Low-Memory Mode (Cairo Renderer)
For low-RAM setups, launch with GTK4's Cairo renderer to cut resident PSS roughly 2×–3×:

```bash
GSK_RENDERER=cairo quicknotes
```

## Packaging

### Native `.deb` (via `cargo-deb`)
```bash
cargo auditable build --release -p notes-ui
cargo deb -p notes-ui --no-build
sudo apt install ./target/debian/notes-ui_*.deb
```

### GNOME 50 Flatpak
Manifest located at `data/io.github.quicknotes.QuickNotes.yml` (`org.gnome.Platform//50`).

## Zero-AI & Zero-Network Audit
```bash
cargo tree --prefix=none | sort -u
cargo deny check bans
```
