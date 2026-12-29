# Quick Notes

A fast, offline-first, strictly **zero-AI** desktop notes and floating sticky-note application for Linux, built with Rust, GTK 4, Libadwaita, and embedded SQLite.

[![Release v1.2.1](https://img.shields.io/badge/release-v1.2.1-e95420?style=flat-square&logo=github)](https://github.com/Manishkapoor2002/Quick-Notes/releases/tag/v1.2.1)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
[![Platform: Linux](https://img.shields.io/badge/platform-Linux-222222?style=flat-square&logo=linux)](https://github.com/Manishkapoor2002/Quick-Notes)
[![Zero AI / Zero Network](https://img.shields.io/badge/privacy-offline--only%20%7C%20zero--AI-1f883d?style=flat-square)](#overview)

---

## Overview

**Quick Notes** (`io.github.quicknotes.QuickNotes`) gives Linux desktop users a single lightweight application for both quick floating sticky notes and organized, long-form notes.

- **Problem it solves:** Most note apps either require cloud accounts and background telemetry, consume heavy browser-engine memory, or split quick capture and structured organization across separate tools.
- **Who it is for:** Developers, writers, students, and Linux users who want instant local startup, dependable offline storage, system-password privacy locking, and native desktop integration across major Linux distributions.
- **Privacy boundary:** Strictly **zero-AI and zero-network** — no HTTP clients, no cloud sync, no telemetry, and no ML crates (enforced by `deny.toml` and CI). All notes, media, and backups stay in user-only XDG directories (`0700` dirs, `0600` files).

---

## Features

### Workspace & Organization
- **Three-Pane Main Hub:** Collapsible navigation sidebar (`F9`), searchable note list with color accent strips, and a clean context-aware editor headerbar that hides note-specific controls when no note is selected.
- **Floating Sticky Windows:** Pop out any note as a lightweight floating sticky window synced in real time via `SyncBus`, or capture a new sticky immediately with `--quick-add` / `Super+Shift+N`.
- **Folders, Smart Views & Trash:** Organize notes into folders, filter by **All Notes**, **Pinned**, **Checklists**, or **Trash**, move notes between folders using the dedicated Move action, and restore or permanently delete trashed notes and folders strictly inside **Trash**.
- **Counted Tags:** Displays active note counts beside every tag in the sidebar and allows deleting only unused tags (`note_count == 0`).

### Rich Editing & Media
- **Rich-Text Editor:** Headings (`H1–H3`), bold, italic, underline, strikethrough, inline code, multiple foreground and highlight colors, clickable hyperlinks (`Ctrl+K`), multi-line bulleted and numbered lists (consecutive auto-numbering), interactive checklists, text-wrapping toggle, and a live Word / Character / Reading-Time status bar.
- **Independent Section-Level Markdown Tool (`Ctrl+Shift+M`):** Click **MD** on the formatting toolbar to open a split syntax-highlighted Markdown editor with live rendered preview. Insert or replace just the selected snippet without converting unrelated parts of the note.
- **Images, Resizing & Lightbox Viewer:** Insert images from disk, paste from clipboard (`Ctrl+V`), or capture screenshots. Embedded images stay borderless at rest; hovering reveals floating zoom/full-screen controls and a right-edge resize handle (aspect-ratio preserved, `120–1400 px`, width saved in the note). Double-clicking or clicking Full Screen opens a dark-scrim lightbox viewer with zoom (`10%–500%`), `Fit`/`100%` toggle, `Ctrl + Scroll` zoom, and `Esc` close.
- **Compact Editable Tables:** Insert grid tables with a single top-right **Edit** popover (grouped 4 per row) for row/column add/delete, cell merge/split, styling, alignment, resizing, and TSV copy/paste. Press **`Tab`** / **`Shift+Tab`** to jump directly between cells.
- **In-Note Block Reordering (#4):** Reorder blocks cleanly via drag handles or **`Alt+Up`** / **`Alt+Down`** in both Main Hub and floating stickies, preserving cursor/selection offsets, Undo/Redo, and real-time `SyncBus` sync.
- **Editor-Wide Undo/Redo & Auto-Save:** Deferred `DocUndoStack` (`Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z`, O(1) `VecDeque` eviction) covering text, formatting, colors, lists, checklists, tables, and media. Edits serialize per note with retryable failed drafts and event-driven completion (`Ctrl+S` flushes immediately with a confirmation toast).

### Search, Privacy, Backups & Export
- **Search & Find/Replace:** Instant full-text SQLite FTS5 BM25 search across unlocked notes (`Ctrl+Shift+F`), plus in-note Find & Replace (`Ctrl+F` / `Ctrl+H`).
- **System-Password Locking:** Lock individual notes or entire folders behind Polkit (`/usr/bin/pkexec`). Locked items automatically re-lock when navigating away and stay excluded from unauthenticated search, sticky windows, and exports.
- **Verified Backups & Safe Restore:** Dirty-aware interval SQLite online backups, daily compacted snapshots, retention pruning, preview/delete controls, and atomic WAL-safe restore with automatic rollback on failure.
- **Schema & Startup Safety:** Refuses to open databases from newer schema versions (`DbError::SchemaTooNew`) without silently downgrading, and displays a native Libadwaita error dialog on startup failures.
- **Import & Export:** Import UTF-8 Markdown/TXT (`10 MiB` cap) and export notes to **PDF**, **Markdown** (preserving `![alt](path)` image blocks), **Plain Text**, or **ZIP** archives.

---

## Performance Benchmarks (`v1.2.0` → `v1.2.1`)

Measured in `--release` on a 2,000-note SQLite database (mixed rich text, checklists, tables, folders, and tags) using `cargo test --release -p notes-db --test perf_bench -- --ignored --nocapture`:

| Benchmark | Before (`v1.2.0`) | After (`v1.2.1`) | Change |
|---|---:|---:|---:|
| `summaries/Checklists` | 49.212 ms | **1.200 ms** *(0.958 ms best)* | **~41×–51× faster** |
| `summaries/Folder` | 1.405 ms | **0.298 ms** *(0.229 ms best)* | **~4.7×–6.1× faster** |
| `summaries/Pinned` | 0.272 ms | **0.074 ms** | **~3.7× faster** |
| `summaries/Trash` | 0.253 ms | **0.079 ms** | **~3.2× faster** |
| `list_notes/Checklists` | 14.110 ms | **3.330 ms** | **~4.2× faster** |
| `summaries/All` | 7.280 ms | **3.420 ms** | **~2.1× faster** |
| `update_content (fmt)` | 0.187 ms | **0.085 ms** | **~2.2× faster** |
| `list_tags` | 1.455 ms | **0.828 ms** | **~1.8× faster** |
| `search_notes` | 11.020 ms | **10.186 ms** *(7.472 ms best)* | faster |
| `RichDoc JSON size` | 4,349 B | **2,804 B** | **35.5% smaller** |
| `RichDoc::to_plain_text` | 0.430 µs | **0.160 µs** | **~2.7× faster** |
| `RichDoc::from_json` | 11.840 µs | **6.900 µs** | **~1.7× faster** |
| `RichDoc::to_json` | 5.140 µs | **3.640 µs** | **~1.4× faster** |
| Total bench suite runtime | 1.73 s | **0.63 s** | **~2.7× faster** |

Additional non-DB wins in `v1.2.1`: unbounded per-note global `GtkCssProvider` leaks replaced with static preset CSS + single shared deduplicated provider, 20 ms (50 Hz) `SyncBus` polling replaced with event-driven wakeup (0 Hz idle polling), linear `FindBar` tag application, and version-stamped bundled SVG icons (0 icon `fs::write` calls after first launch).

---

## Technology Stack

| Layer | Technologies |
|---|---|
| **Language** | Rust (edition 2024) |
| **UI & Graphics** | GTK 4 (`v4_18`), Libadwaita (`v1_7`), `cairo-rs` (PDF export) |
| **Storage & Search** | `rusqlite` (bundled SQLite + online backup + FTS5/BM25), `rusqlite_migration` |
| **Linux Integration** | `ksni` (StatusNotifierItem tray), `ashpd` (Wayland GlobalShortcuts / Background / Screenshot portals), `/usr/bin/pkexec` (Polkit) |
| **Optional Encryption** | `sqlcipher` + `oo7` Secret Service keyring (`--features encryption`) |
| **Packaging & Audits** | `cargo-deb`, `cargo-generate-rpm`, Arch `PKGBUILD`, Flatpak, AppImage, `cargo-deny`, `cargo-auditable` |

---

## System Requirements

- **OS:** Modern Linux desktop (`x86_64` or `aarch64`), Wayland or X11.
- **Core Libraries:** GTK `4.18+`, Libadwaita `1.7+`, `libdbusmenu-gtk3` (SQLite is bundled).

| Distribution | Package Manager | Recommended Format | Notes |
|---|---|---|---|
| **Ubuntu** | `apt` | `.deb` | Ubuntu 25.04+ / 26.04 native `.deb`; Ubuntu 24.04 LTS via Flatpak |
| **Debian** | `apt` | `.deb` | Debian 13 (Trixie) / Sid native `.deb`; Debian 12 via Flatpak |
| **Linux Mint** | `apt` | `.deb` / Flatpak | Use Flatpak when base GTK is older than `4.18` |
| **Fedora** | `dnf` | `.rpm` | Fedora 42+ |
| **openSUSE** | `zypper` | `.rpm` | openSUSE Tumbleweed |
| **Arch Linux** | `pacman` | `PKGBUILD` | Rolling (`gtk4 >= 4.18`, `libadwaita >= 1.7`) |
| **Other Linux** | Varies | Flatpak / AppImage | Any modern Linux desktop |

Inspect your detected distro and tailored commands at any time:
```bash
quicknotes --distro-info
```

---

## Installation Guide

### Option A: Download and Install (`v1.2.1`)

Download the matching package from the [Quick Notes v1.2.1 Releases page](https://github.com/Manishkapoor2002/Quick-Notes/releases/tag/v1.2.1) and verify checksums with `sha256sum -c SHA256SUMS`:

| Format | Package | Install Command |
|---|---|---|
| **Ubuntu / Debian / Mint** | `notes-ui_1.2.1-1_amd64.deb` | `sudo apt install ./notes-ui_1.2.1-1_amd64.deb` |
| **Fedora** | `notes-ui-1.2.1-1.x86_64.rpm` | `sudo dnf install ./notes-ui-1.2.1-1.x86_64.rpm` |
| **openSUSE** | `notes-ui-1.2.1-1.x86_64.rpm` | `sudo zypper install --allow-unsigned-rpm ./notes-ui-1.2.1-1.x86_64.rpm` |
| **Arch Linux** | `PKGBUILD` + `.SRCINFO` | `makepkg -si` |
| **Flatpak** | `io.github.quicknotes.QuickNotes.yml` | `flatpak-builder --user --install --force-clean build-dir io.github.quicknotes.QuickNotes.yml` |

Launch from your application menu or run `quicknotes`.

### Option B: Build and Install Locally

#### Automated Cross-Distribution Installer (Recommended)
```bash
git clone https://github.com/Manishkapoor2002/Quick-Notes.git
cd Quick-Notes
./scripts/install.sh
```

The installer checks dependencies, runs the workspace tests and builds a fresh package under `target/installer/run.*/`. On Ubuntu and Debian it verifies the Debian package and simulates the APT transaction with removals disabled. If Quick Notes is running, quit it from the tray when prompted so pending saves finish. The installer upgrades the package in place and checks the installed version, executable and launcher.

- `--no-install` builds and verifies only. Install the build tools first. This mode never invokes sudo.
- `--dry-run` prints the planned steps without building or installing.
- `--yes` accepts installation prompts and stops if Quick Notes is still running.
- `--skip-tests` skips workspace tests. User data is preserved by default and `--keep-data` remains accepted.

Before the first launch of an upgrade, close Quick Notes and keep a verified copy of the entire data directory, including SQLite sidecars and media. The first launch can upgrade the database schema. If a package transaction fails, inspect the package manager status before retrying. Older builds may be unable to read a migrated database.

To reproduce the desktop checks, run `./scripts/test-gtk.sh` with `gtk4-broadwayd` installed. Run `./scripts/test-installer.sh` for the sandboxed installer tests.

#### Manual Build Commands
```bash
# Run tests & supply-chain ban check
cargo test --workspace --locked
cargo deny check bans

# Build release binary & run directly
cargo build --release --locked -p notes-ui
./target/release/quicknotes

# Optional Cargo features:
#   --features spellcheck   (offline spellcheck support)
#   --features encryption   (SQLCipher + oo7 Secret Service keyring)

# Build native packages available on the current host
./scripts/build-packages.sh
```

---

## Usage Guide

### Common CLI Flags
```bash
quicknotes                    # Open the Main Hub window
quicknotes --quick-add        # Open a new floating sticky note
quicknotes --start-minimized  # Start minimized to the system tray
quicknotes --distro-info      # Print detected distro & install guidance
GSK_RENDERER=cairo quicknotes # Run in low-memory Cairo renderer mode
```

### Key Shortcuts
| Shortcut | Action |
|---|---|
| `Ctrl+N` | Create a new note |
| `Ctrl+S` | Flush pending edits immediately |
| `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) | Undo / Redo across text, formatting, lists, tables & media |
| `Ctrl+F` / `Ctrl+H` | Find / Find & Replace within the current note |
| `Ctrl+Shift+F` | Global full-text search across unlocked notes |
| `Ctrl+Shift+M` | Open independent **MD** section editor with live preview |
| `Alt+Up` / `Alt+Down` | Reorder current block up / down |
| `Ctrl+K` | Insert or edit hyperlink |
| `Tab` / `Shift+Tab` | Indent/outdent text, or jump between table cells |
| `F9` | Collapse / expand left navigation sidebar |
| `Super+Shift+N` | Global quick-add sticky note (via Wayland portal) |

All shortcuts can be customized in **Preferences → Shortcuts**.

---

## Project Structure

```text
Quick-Notes/
├── Cargo.toml                  # Workspace manifest (v1.2.1, edition 2024)
├── deny.toml                   # Zero-AI / zero-network dependency bans
├── crates/
│   ├── notes-core/             # Pure-Rust domain models, RichDoc AST, Markdown/ZIP export/import, FTS5 sanitizer
│   ├── notes-db/               # Bundled SQLite (WAL/FTS5), migrations V1–V6, DbActor, backup/restore engine
│   ├── notes-desktop/          # Distro detection, ksni tray, Polkit auth, ashpd portals, XDG paths
│   └── notes-ui/               # GTK 4 + Libadwaita app: Main Hub, stickies, editor, tables, PDF export, settings
├── data/                       # .desktop entry, SVG icon, AppStream metainfo, Flatpak manifest
├── packaging/                  # Arch PKGBUILD/.SRCINFO, RPM spec, AppImage builder, Flathub assets
├── scripts/
│   ├── install.sh              # Verified in-place installer
│   └── build-packages.sh       # Local test, deny check, build, and packaging script
└── .github/workflows/
    └── release.yml             # Multi-distro CI (.deb, .rpm, Arch) + GitHub Release publishing
```

---

## Troubleshooting

- **App fails silently from the desktop menu:** Run `quicknotes` from a terminal. Starting in `v1.1.0`, database/startup errors also display a native error dialog with a **Copy Details** button.
- **Database schema version mismatch:** If a database was created by a newer build, Quick Notes refuses to downgrade it automatically (`DbError::SchemaTooNew`). Restore a compatible backup from `~/.local/share/quicknotes/backups/` or install the matching version.
- **Old window appears after rebuilding:** Quick Notes is single-instance (`io.github.quicknotes.QuickNotes`). Quit Quick Notes from its tray menu and let it finish saving before launching the new binary.
- **Wayland global shortcut not registering:** Confirm `xdg-desktop-portal` is running, or bind `quicknotes --quick-add` in your desktop environment's Keyboard Shortcuts settings.
- **System-password locking unavailable:** Requires `/usr/bin/pkexec` and a running desktop Polkit agent (disabled inside Flatpak sandboxes).
- **Where user data lives:** `${XDG_DATA_HOME:-$HOME/.local/share}/quicknotes/` (database, `media/`, `backups/`). Package upgrades and removals preserve this directory. The separate interactive command `./scripts/install.sh --deep-clean` permanently deletes local notes, media, backups and settings after confirmation. It leaves installed packages in place.

---

## Contributing

1. Fork the repository and create a feature or fix branch from `dev`.
2. Keep changes minimal and preserve the zero-AI / zero-network policy (`cargo deny check bans`).
3. Run `cargo test --workspace --locked` before opening a pull request.
4. Target pull requests against `dev`.

---

## License

Quick Notes is licensed under the **GNU General Public License v3.0 or later** (`GPL-3.0-or-later`). See [LICENSE](LICENSE) for details.

---

## Support & Feedback

- **Bug reports & feature requests:** [GitHub Issues](https://github.com/Manishkapoor2002/Quick-Notes/issues)
- **Releases & changelog:** [GitHub Releases](https://github.com/Manishkapoor2002/Quick-Notes/releases) · [CHANGELOG.md](CHANGELOG.md)
