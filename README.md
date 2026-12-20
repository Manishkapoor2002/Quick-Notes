# Quick Notes (`quicknotes`) — v0.3.0

A fast, offline-first, strictly **zero-AI** sticky and rich-text notes application for **Linux** (Ubuntu, Debian, Linux Mint, Fedora, openSUSE, Arch Linux, plus Flatpak and AppImage), written in Rust with GTK4, Libadwaita, and embedded SQLite (WAL + FTS5).

- **Version:** `0.3.0`
- **Application ID:** `io.github.quicknotes.QuickNotes`
- **License:** `GPL-3.0-or-later`

---

## What's New in v0.3.0

- **Cross-Distribution Linux Compatibility & Packaging:** Added runtime OS/package-manager detection (`notes-desktop::distro`, `--distro-info` CLI flag, and a **Distribution & Installation** guidance panel in *Preferences → Desktop*), desktop-agnostic portal/lock prompts, `.rpm` metadata & `packaging/rpm/quicknotes.spec` (Fedora & openSUSE), Arch `packaging/arch/PKGBUILD`, portable `AppImage` builder (`packaging/appimage/build-appimage.sh`), unified `scripts/build-packages.sh`, and a multi-distro GitHub Actions CI/Release workflow (`.github/workflows/release.yml`).
- **`Rich | MD | Split` Mode Switcher (`Ctrl+Shift+M`):** Unified `.linked` mode pill with monospace syntax-highlighted Raw Markdown (`MD`), side-by-side live rendered `Split` view, GFM table & `[label](url)` link roundtrip, and live Word / Char / Reading-Time status bar.
- **Upgraded Undo/Redo & Trash Toast:** Deferred `DocUndoStack` across title, text, fonts, note/selection colors, lists, checklists, tables, and images, toolbar Undo/Redo buttons with cursor restoration, and `"Moved to Trash [Undo]"` toast.
- **Git-like Commit History (`Ctrl+S`):** 5-minute coalesced auto-checkpoints, explicit **`Commit Version` (`Ctrl+S`)** with custom commit messages, and checkpoint pruning/deletion.
- **Security Hardening:** Polkit (`/usr/bin/pkexec`) gates across locked notes, locked folders (auto-locking on navigation), trashed locked folders, `Browse Notes…` history, and tray `Backup Now`; optional keyed SQLCipher backups (`--features encryption`).

---

## Supported Linux Distributions

Quick Notes targets **GTK 4.18+** and **Libadwaita 1.7+**. For distributions on older LTS library versions, use the **Flatpak** or **AppImage** package.

| Distribution | Package Manager | Package / Method | Minimum Version / Notes |
|---|---|---|---|
| **Ubuntu** | `apt` | `.deb` (or Flatpak on 24.04 LTS) | Ubuntu 25.04+ / 26.04 LTS native `.deb`; Ubuntu 24.04 LTS via Flatpak |
| **Debian** | `apt` | `.deb` (or Flatpak on Bookworm) | Debian 13 (Trixie) / Sid native `.deb`; Debian 12 via Flatpak |
| **Linux Mint** | `apt` | `.deb` or Flatpak | Mint 22+ via Flatpak or `.deb` when GTK 4.18 / Adw 1.7 are present |
| **Fedora** | `dnf` | `.rpm` | Fedora 42+ |
| **openSUSE** | `zypper` | `.rpm` | openSUSE Tumbleweed |
| **Arch Linux** | `pacman` | `PKGBUILD` / AUR | Rolling (`gtk4 >= 4.18`, `libadwaita >= 1.7`) |
| **Other Linux** | Varies | Flatpak / AppImage | Any modern x86_64/aarch64 Linux desktop |

> Check your system's detected distribution and tailored install/dependency commands anytime with:
> ```bash
> quicknotes --distro-info
> ```

---

## Installation, Upgrade & Uninstallation

### Ubuntu / Debian / Linux Mint (`.deb`)
```bash
# Runtime dependencies (if installing binary manually)
sudo apt update && sudo apt install -y libgtk-4-1 libadwaita-1-0 libsqlite3-0 libdbusmenu-gtk3-4

# Install or upgrade
sudo apt install ./notes-ui_0.3.0-1_amd64.deb

# Uninstall (preserves user notes in ~/.local/share/quicknotes)
sudo apt remove notes-ui
```

### Fedora (`.rpm`)
```bash
# Runtime dependencies
sudo dnf install -y gtk4 libadwaita sqlite-libs libdbusmenu-gtk3

# Install or upgrade
sudo dnf install ./quicknotes-0.3.0-1.*.rpm

# Uninstall (preserves user data)
sudo dnf remove quicknotes
```

### openSUSE (`.rpm`)
```bash
# Runtime dependencies
sudo zypper install -y gtk4 libadwaita-1-0 libsqlite3-0 libdbusmenu-gtk3-4

# Install or upgrade
sudo zypper install ./quicknotes-0.3.0-1.*.rpm

# Uninstall (preserves user data)
sudo zypper remove quicknotes
```

### Arch Linux (`PKGBUILD`)
```bash
# Runtime dependencies
sudo pacman -S --needed gtk4 libadwaita sqlite libdbusmenu-gtk3

# Build & install from PKGBUILD (installs and upgrades cleanly)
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
chmod +x target/appimage/QuickNotes-0.3.0-*.AppImage
./target/appimage/QuickNotes-0.3.0-*.AppImage
```

---

## Build from Source & Package Generation

```bash
# Run all workspace tests
cargo test --workspace

# Run the desktop app directly
cargo run -p notes-ui

# Build all available native packages for the current host
./scripts/build-packages.sh

# Optional Cargo features:
#   --features spellcheck   (offline Enchant/Hunspell via libspelling)
#   --features encryption   (SQLCipher + oo7 Secret Service Keyring)
```

### Low-Memory Mode (Cairo Renderer)
For low-RAM setups, launch with GTK4's Cairo renderer to cut resident PSS roughly 2×–3×:
```bash
GSK_RENDERER=cairo quicknotes
```

---

## Desktop Environment Notes & Troubleshooting

- **Wayland (`GNOME`, `KDE Plasma`, `Sway/Hyprland`):** Global shortcuts use `xdg-desktop-portal` (`GlobalShortcuts`). If your compositor does not expose `GlobalShortcuts`, bind `quicknotes --quick-add` in your desktop environment's Keyboard Shortcuts settings.
- **X11 (`Xfce`, `Cinnamon`, `MATE`, `i3`):** Window rendering, system tray (`ksni` StatusNotifierItem), and local shortcuts work out of the box; ensure a StatusNotifier-compatible tray plugin is active on Xfce/MATE if the tray icon is hidden.
- **Missing GTK 4.18 / Libadwaita 1.7 on older LTS distros:** Use the Flatpak manifest (`data/io.github.quicknotes.QuickNotes.yml`) which bundles the `org.gnome.Platform//50` runtime.
- **User Data Location:** Notes, SQLite WAL database, and backups are stored in `$XDG_DATA_HOME/quicknotes/` (default `~/.local/share/quicknotes/`). Uninstalling system packages never deletes your notes.

---

## Zero-AI & Zero-Network Audit
```bash
cargo tree --prefix=none | sort -u
cargo deny check bans
```
