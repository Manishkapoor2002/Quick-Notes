# Quick Notes (`quicknotes`) — v1.0.0

A fast, offline-first, strictly **zero-AI** desktop notes and floating sticky-note application for **Linux** (Ubuntu, Debian, Linux Mint, Fedora, openSUSE, Arch Linux, Flatpak, and AppImage), written in Rust with GTK 4, Libadwaita, and embedded SQLite (WAL + FTS5).

- **Version:** `1.0.0`
- **Application ID:** `io.github.quicknotes.QuickNotes`
- **License:** `GPL-3.0-or-later`
- **Latest Release:** [Quick Notes v1.0.0 on GitHub Releases](https://github.com/Manishkapoor2002/Quick-Notes/releases/tag/v1.0.0)

---

## Download (`v1.0.0`)

[![GitHub Release v1.0.0](https://img.shields.io/badge/release-v1.0.0-e95420?style=flat-square&logo=github)](https://github.com/Manishkapoor2002/Quick-Notes/releases/tag/v1.0.0)

| Platform / Format | Download | Install Command |
|---|---|---|
| **Ubuntu / Debian / Linux Mint (`.deb`)** | [notes-ui_1.0.0-1_amd64.deb](https://github.com/Manishkapoor2002/Quick-Notes/releases/download/v1.0.0/notes-ui_1.0.0-1_amd64.deb) | `sudo apt install ./notes-ui_1.0.0-1_amd64.deb` |
| **Fedora / openSUSE (`.rpm`)** | [notes-ui-1.0.0-1.x86_64.rpm](https://github.com/Manishkapoor2002/Quick-Notes/releases/download/v1.0.0/notes-ui-1.0.0-1.x86_64.rpm) | `sudo dnf install ./notes-ui-1.0.0-1.x86_64.rpm` / `sudo zypper install ./notes-ui-1.0.0-1.x86_64.rpm` |
| **Arch Linux (`PKGBUILD`)** | [PKGBUILD](https://github.com/Manishkapoor2002/Quick-Notes/releases/download/v1.0.0/PKGBUILD) &middot; [.SRCINFO](https://github.com/Manishkapoor2002/Quick-Notes/releases/download/v1.0.0/.SRCINFO) | `makepkg -si` |
| **RPM Spec** | [quicknotes.spec](https://github.com/Manishkapoor2002/Quick-Notes/releases/download/v1.0.0/quicknotes.spec) | `rpmbuild -ba quicknotes.spec` |
| **Flatpak Manifest** | [io.github.quicknotes.QuickNotes.yml](https://github.com/Manishkapoor2002/Quick-Notes/releases/download/v1.0.0/io.github.quicknotes.QuickNotes.yml) | `flatpak-builder --user --install --force-clean build-dir io.github.quicknotes.QuickNotes.yml` |
| **Checksums** | [SHA256SUMS](https://github.com/Manishkapoor2002/Quick-Notes/releases/download/v1.0.0/SHA256SUMS) | `sha256sum -c SHA256SUMS` |

All release files are also available on the [v1.0.0 Release Page](https://github.com/Manishkapoor2002/Quick-Notes/releases/tag/v1.0.0).

---

## Release Highlights (`v1.0.0`)

- **Cross-Distribution Linux Support & Packaging:** Runtime OS, desktop-environment, and package-manager detection (`notes-desktop::distro`), headless `--distro-info` CLI flag, a **Distribution & Installation** guidance panel in *Preferences → Desktop*, native `.deb` and `.rpm` metadata (`packaging/rpm/quicknotes.spec`), Arch `PKGBUILD`, portable `AppImage` builder, Flatpak manifest, unified `scripts/build-packages.sh`, and a multi-distribution GitHub Actions release workflow with `SHA256SUMS`.
- **Three-Pane Workspace & Floating Sticky Windows:** Unified `AdwOverlaySplitView` Main Hub (collapsible left navigation sidebar via `F9`, middle searchable note list with color accent strips, right editor with a clean context-aware headerbar that hides note actions on the empty state and restricts **Restore** / **Delete Permanently** to Trash) plus detachable floating sticky windows synchronized in real time via `SyncBus`.
- **Rich Text, Markdown & Split Editing (`Ctrl+Shift+M`):** `Rich | MD | Split` mode switcher backed by a versioned `RichDoc` JSON AST supporting headings, inline formatting, multiple foreground/highlight colors, clickable `http://`/`https://`/`mailto:` hyperlinks (`Ctrl+K`), multi-line lists and checklists, interactive editable tables (row/column add/delete, cell merge/split, alignment, colors, resize, TSV copy/paste capped at `200×50`), embedded images, clipboard image paste (`Ctrl+V`), interactive screenshot capture, text-wrapping toggle, and a live Word / Character / Reading-Time status bar.
- **Tag Management with Note Counts:** Displays the active note count beside every tag in the sidebar, updates counts immediately when notes are tagged, trashed, restored, or permanently deleted, and displays a **Delete** button strictly for unused tags (`note_count == 0`). Database constraints block deleting any tag that still has active notes.
- **Editor-Wide Undo/Redo & Trash Recovery:** Deferred `DocUndoStack` with toolbar Undo/Redo buttons and `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) covering title, text, formatting, colors, lists, checklists, tables, and media across all modes with cursor restoration, plus a *Moved to Trash [Undo]* toast.
- **Auto-Save & Revision History (`Ctrl+S`):** Automatically persists edits as you type (`Ctrl+S` flushes pending changes immediately with a confirmation toast), coalesces continuous edits into 5-minute auto-checkpoints, and provides preview, diff comparison, non-destructive restore, and checkpoint deletion/pruning.
- **System-Password Locking & Fail-Closed Security:** Locks individual notes and folders (including trashed locked folders) behind Polkit (`/usr/bin/pkexec`) authentication, automatically re-locks folders when navigating away, excludes locked content from unauthenticated search and sticky windows, disables Pango markup on dynamic list rows, validates CSS colors/fonts, confines image paths to `media/` (`8192×8192` / `64 MiB` PDF buffer cap), and enforces fail-closed lock-gate checks on database errors.
- **Verified Backups & Atomic Restore:** Dirty-aware interval SQLite online backups, daily compacted snapshots (keyed SQLCipher snapshots when built with `--features encryption`), retention pruning, backup preview/deletion, microsecond-unique `pre-restore-*` directories, and WAL-safe atomic restore with automatic rollback on mid-swap or integrity failure.
- **Search, Import & Export:** Find & Replace within the active note (`Ctrl+F` / `Ctrl+H`), global SQLite FTS5 BM25 search across unlocked notes (`Ctrl+Shift+F`), UTF-8 Markdown/TXT import (`10 MiB` cap), and export to **PDF**, **Markdown**, **Plain Text**, or **ZIP** archives.

---

## Supported Linux Distributions

Quick Notes targets **GTK 4.18+** and **Libadwaita 1.7+**. For distributions providing older library versions in their base repositories, use the **Flatpak** or **AppImage** package.

| Distribution | Package Manager | Package / Method | Minimum Version / Notes |
|---|---|---|---|
| **Ubuntu** | `apt` | `.deb` (or Flatpak on 24.04 LTS) | Ubuntu 25.04+ / 26.04 LTS native `.deb`; Ubuntu 24.04 LTS via Flatpak |
| **Debian** | `apt` | `.deb` (or Flatpak on Bookworm) | Debian 13 (Trixie) / Sid native `.deb`; Debian 12 via Flatpak |
| **Linux Mint** | `apt` | `.deb` or Flatpak | Mint 22+ via Flatpak or `.deb` when GTK 4.18 / Adw 1.7 are present |
| **Fedora** | `dnf` | `.rpm` | Fedora 42+ |
| **openSUSE** | `zypper` | `.rpm` | openSUSE Tumbleweed |
| **Arch Linux** | `pacman` | `PKGBUILD` / AUR | Rolling (`gtk4 >= 4.18`, `libadwaita >= 1.7`) |
| **Other Linux** | Varies | Flatpak / AppImage | Any modern `x86_64` / `aarch64` Linux desktop |

Inspect the detected distribution, desktop environment, and tailored installation commands at any time:
```bash
quicknotes --distro-info
```

---

## Installation, Upgrade & Uninstallation

### Automated Installer (Recommended)
Checks for an existing installation and lets you choose **Remove Current Version Only** (preserves all notes, settings & configs), **Remove Everything (Deep Clean)**, or **Cancel**. Then it detects your Linux distribution and version, builds the native package, and installs Quick Notes automatically:
```bash
./scripts/install.sh
```
Useful flags: `--dry-run` (preview all steps without changing anything), `-y` / `--yes` (non-interactive, defaults to keeping user data), `--skip-tests`, and `--no-install` (build package only).

### Ubuntu / Debian / Linux Mint (`.deb`)
```bash
# Runtime dependencies (if running the binary manually)
sudo apt update && sudo apt install -y libgtk-4-1 libadwaita-1-0 libsqlite3-0 libdbusmenu-gtk3-4

# Install or upgrade
sudo apt install ./notes-ui_1.0.0-1_amd64.deb

# Uninstall (preserves user notes in ~/.local/share/quicknotes)
sudo apt remove notes-ui
```

### Fedora (`.rpm`)
```bash
# Runtime dependencies
sudo dnf install -y gtk4 libadwaita sqlite-libs libdbusmenu-gtk3

# Install or upgrade
sudo dnf install ./quicknotes-1.0.0-1.*.rpm

# Uninstall (preserves user data)
sudo dnf remove quicknotes
```

### openSUSE (`.rpm`)
```bash
# Runtime dependencies
sudo zypper install -y gtk4 libadwaita-1-0 libsqlite3-0 libdbusmenu-gtk3-4

# Install or upgrade
sudo zypper install ./quicknotes-1.0.0-1.*.rpm

# Uninstall (preserves user data)
sudo zypper remove quicknotes
```

### Arch Linux (`PKGBUILD`)
```bash
# Runtime dependencies
sudo pacman -S --needed gtk4 libadwaita sqlite libdbusmenu-gtk3

# Build & install from PKGBUILD
cd packaging/arch
makepkg -si

# Uninstall (preserves user data)
sudo pacman -Rns quicknotes
```

### Universal: Flatpak
```bash
# Build & install locally from manifest (org.gnome.Platform//50)
flatpak-builder --user --install --force-clean build-dir data/io.github.quicknotes.QuickNotes.yml

# Run
flatpak run io.github.quicknotes.QuickNotes

# Uninstall
flatpak uninstall io.github.quicknotes.QuickNotes
```

### Universal: AppImage
```bash
# Build AppImage (requires appimagetool in PATH)
./packaging/appimage/build-appimage.sh

# Run
chmod +x target/appimage/QuickNotes-1.0.0-*.AppImage
./target/appimage/QuickNotes-1.0.0-*.AppImage
```

---

## Build from Source & Package Generation

```bash
# Run all workspace unit and integration tests
cargo test --workspace --locked

# Run the desktop application directly
cargo run -p notes-ui

# Build all native packages available on the current host
./scripts/build-packages.sh

# Optional Cargo features:
#   --features spellcheck   (offline spellcheck support)
#   --features encryption   (SQLCipher + oo7 Secret Service keyring)
```

### Low-Memory Rendering Mode
Launch with GTK 4's Cairo renderer to reduce resident memory usage:
```bash
GSK_RENDERER=cairo quicknotes
```

---

## Desktop Integration & Troubleshooting

- **Wayland (`GNOME`, `KDE Plasma`, `Sway/Hyprland`):** Global shortcuts use `xdg-desktop-portal` (`GlobalShortcuts`). If unavailable, bind `quicknotes --quick-add` in your desktop environment's Keyboard Shortcuts settings.
- **X11 (`Xfce`, `Cinnamon`, `MATE`, `i3`):** Window rendering, system tray (`ksni` StatusNotifierItem), and local shortcuts operate directly; ensure a StatusNotifier-compatible tray plugin is active where required.
- **Polkit Authentication:** System-password locking requires `/usr/bin/pkexec` and a running desktop Polkit agent. It is disabled inside the Flatpak sandbox.
- **Data Storage:** Notes, SQLite WAL database, media (`0600`), and backups reside under `$XDG_DATA_HOME/quicknotes/` (default `~/.local/share/quicknotes/`). Uninstalling system packages never deletes user data.

---

## Zero-AI & Zero-Network Audit
```bash
cargo tree --prefix=none | sort -u
cargo deny check bans
```
