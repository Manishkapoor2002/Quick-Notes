# Quick Notes (`quicknotes`) — v0.2.0

A fast, offline-first, strictly **zero-AI** sticky and rich-text notes application for **Ubuntu 26.04 LTS (GNOME 50 Wayland)** (with compatibility for Ubuntu 24.04 LTS / GNOME 46), written in Rust with GTK4, Libadwaita, and embedded SQLite (WAL + FTS5).

- **Version:** `0.2.0`
- **Application ID:** `io.github.quicknotes.QuickNotes`
- **License:** `GPL-3.0-or-later`

---

## What's New in v0.2.0

- **`Rich | MD | Split` Mode Switcher (`Ctrl+Shift+M`):** Unified `.linked` mode pill with monospace syntax-highlighted Raw Markdown (`MD`), side-by-side live rendered `Split` view, GFM table & `[label](url)` link roundtrip, and live Word / Char / Reading-Time status bar.
- **Upgraded Undo/Redo & Trash Toast:** Fixed `Ctrl+Z`/`Ctrl+Y` crash by deferring widget restoration, expanded `DocUndoStack` across title, text, fonts, note/selection colors, lists, checklists, tables, and images (captured editor-wide), added toolbar Undo/Redo buttons with cursor restoration, and added a `"Moved to Trash [Undo]"` toast.
- **Git-like Commit History (`Ctrl+S`):** Coalesces rapid auto-saves into 5-minute checkpoints (eliminating per-keystroke history spam), adds an explicit **`Commit Version` (`Ctrl+S`)** button with custom commit messages, and supports deleting or pruning auto-checkpoints.
- **UI & Sidebar Fixes:** Switched to `AdwOverlaySplitView` so uncollapsing the left sidebar keeps notes & editor visible, preserved folder selection on Polkit unlock, and center-aligned checklist checkboxes.
- **Security Hardening:** Enforced Polkit gates across trashed locked folders, `Browse Notes…` history, and tray `Backup Now`; wired keyed SQLCipher interval/daily backups; and hardened `/usr/bin/pkexec` + UID lookup.

---

## Key Features

- **Unified 3-Pane Workspace & Sticky Windows:** Libadwaita Main Hub (`AdwOverlaySplitView` with `F9` / sidebar toggle) featuring folders, tags, smart views (*All Notes*, *Pinned*, *Checklists*, *Trash*), plus detachable floating Sticky Notes (`AdwWindow`) synced in real time.
- **Rich-Text Editor & `Rich | MD | Split` Modes:** Lossless `RichDoc` AST supporting bold, italic, underline, strikethrough, headings, multi-color text & highlights, clickable hyperlinks (`Ctrl+K`), center-aligned multi-line checklists & lists, interactive Word/Excel-style tables (merge/split cells, row/column resize, TSV copy/paste), embedded images, `Ctrl+V` image paste, and XDG Screenshot capture. Switch cleanly between **`Rich`**, syntax-highlighted **`MD`**, and live side-by-side **`Split`** (`Ctrl+Shift+M`) with GFM table/link roundtrip and a live **Word / Char / Reading-Time** status bar.
- **Full-Document Undo/Redo & Action Toasts:** Toolbar **Undo / Redo** buttons and editor-wide `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` covering title, text, fonts, colors, lists, checklists, tables, and media across Rich, MD, and Split modes, plus a Microsoft To Do–style `"Moved to Trash [Undo]"` toast.
- **Search & Navigation:** Live **Find & Replace** (`Ctrl+F` / `Ctrl+H`) inside the active note and instant **Global FTS5 Search** (`Ctrl+Shift+F`) with BM25 ranking across all unlocked notes.
- **Privacy & System-Password Locking:** Lock individual notes or entire folders behind native **Polkit (`/usr/bin/pkexec`)** system-password authentication; locked folders automatically re-lock when navigating away, trashed locked folders remain protected across Trash/History/Exports, and locked content is excluded from unauthenticated FTS5 search and sticky pop-outs.
- **Trash, Git-Like Version History & Hot Backups:** Soft-delete notes and folders to Trash with one-click Restore or Permanent Delete; browse, diff-compare, and non-destructively restore `note_revisions` and `folder_revisions`; automated dirty-aware SQLite online backups, daily `VACUUM INTO` snapshots (or keyed SQLCipher snapshots under `--features encryption`), GFS pruning, backup preview/delete, and WAL-safe atomic restore.
- **Export:** Export notes to **PDF** (via Cairo), **Markdown**, **Plain Text**, or **ZIP** archives.
- **Desktop Integration:** Pure-Rust `ksni` System Tray (`StatusNotifierItem`, with Polkit-gated `Backup Now`), Wayland `GlobalShortcuts` (`Super+Shift+N`), XDG Autostart, `--quick-add` / `--start-minimized` CLI flags, customizable keyboard shortcuts, and Light/Dark/System themes.

---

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
