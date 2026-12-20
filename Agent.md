# Agent.md — Quick Notes (`quicknotes`) Engineering Guide

> **Release Target:** `v0.3.0` (`io.github.quicknotes.QuickNotes`, `GPL-3.0-or-later`)

---

## 1. App Idea & Product Vision

**`quicknotes`** (`io.github.quicknotes.QuickNotes`) is a **local-first, crash-safe, instantaneous Linux desktop notes application** written in Rust.

It combines:
- **Windows Sticky Notes ergonomics:** Per-note pastel/custom colors, detachable compact floating sticky windows, and instant global quick-capture (`Super+Shift+N` / `ksni` system tray).
- **Structured organization & rich editing:** Folders, Smart Views (*All Notes*, *Pinned*, *Checklists*, *Trash*), Tags, true WYSIWYG rich-text formatting, **`Rich | MD | Split`** modes (`Ctrl+Shift+M`), center-aligned interactive checklists, Word/Excel-style tables, images & XDG Screenshot capture, instant full-text search (SQLite FTS5 + BM25), Find & Replace, PDF/Markdown/ZIP export, and granular typographic controls.

### Four Non-Negotiable Engineering Boundaries
1. **Strict Zero-AI Policy:** Zero AI, LLM, cloud-inference, vector-embedding, or local-model features. Zero AI/ML crates and **zero HTTP/network client crates** (e.g., `reqwest`) may ever be linked (`deny.toml`). Only local Unix sockets (Wayland, session D-Bus) are permitted.
2. **Strictly Offline-First & Private:** All notes, preferences, media (`0600`), and backups live under local XDG directories locked to user-only permissions (`0700` directories, `0600` files). Locked notes/folders are gated behind Polkit (`pkexec`) authentication and excluded from unauthenticated search, stickies, and exports.
3. **Sub-Second Responsiveness & Lean Memory:** Targets sub-second cold startup, non-blocking UI rendering, 400 ms debounced background persistence, and far lower RAM than Electron/WebView apps (with optional `GSK_RENDERER=cairo` low-memory mode).
4. **Zero Data Loss:** ACID SQLite in `WAL` mode (`synchronous = FULL`), single-writer `DbActor` thread, `SCHEMA_V3` immutable version history (`note_revisions`, `folder_revisions`), verified live backups (`rusqlite::backup::Backup` + `VACUUM INTO` with `integrity_check` and `foreign_key_check`), and an atomic WAL-safe restore workflow with automatic rollback.

---

## 2. Confirmed Architectural Decisions

| Area | Implemented Decision |
|---|---|
| **Windowing Model** | Hybrid: Unified Libadwaita Main Hub (`AdwOverlaySplitView` + `AdwToastOverlay`) + **"Pop Out as Sticky"** detached `AdwWindow`s synced in real time via `SyncBus` |
| **Target OS & Desktop** | **Cross-Distribution Linux** (Ubuntu 25.04+/26.04, Debian 13+, Linux Mint, Fedora 42+, openSUSE Tumbleweed, Arch Linux) on Wayland & X11 (GNOME, KDE Plasma, Xfce, Cinnamon), with Flatpak/AppImage for older LTS releases |
| **Editor Paradigm** | True WYSIWYG rich text (`GtkTextView` + `GtkTextTag` + `GtkTextChildAnchor`) backed by a versioned **JSON block-and-span AST (`RichDoc`)**, **`Rich \| MD \| Split`** mode switcher (`Ctrl+Shift+M`) with live Markdown syntax highlighting & GFM table/link roundtrip, editor-wide deferred `DocUndoStack` (`title`, `doc`, `style`, `cursor_offset`), interactive `GtkGrid` tables, and `cairo-rs` PDF export |
| **Database Schema** | `SCHEMA_V1` (notes, folders, tags, FTS5 + triggers), `SCHEMA_V2` (`is_locked` on notes/folders), `SCHEMA_V3` (`note_revisions`, `folder_revisions`), `SCHEMA_V4` (`folders.is_trashed`) |
| **At-Rest Data Security** | Standard SQLite + `0700`/`0600` permissions + `/usr/bin/pkexec` Polkit gating (active + trashed folders, tray backups, history) in v0.2.0; `SQLCipher` + `oo7` GNOME Keyring wired behind optional `--features encryption` (including keyed interval & daily backups) |
| **Auto-Backup Policy** | Dirty-aware hot backups every 30 min (keep 12) + daily `VACUUM INTO` compacted snapshot (keep 7 daily, 4 weekly) in `$XDG_DATA_HOME/quicknotes/backups/` (user-overridable), with preview, delete, and WAL-safe restore |
| **Quick Capture & Tray** | Pure-Rust `ksni` D-Bus tray icon (`StatusNotifierItem`) + `ashpd` `GlobalShortcuts` (`Super+Shift+N`), `Background` autostart, `Screenshot` portal + `--quick-add` / `--start-minimized` CLI flags |
| **Packaging** | `.deb` (`cargo-deb`), `.rpm` (`cargo-generate-rpm` + `packaging/rpm/quicknotes.spec`), Arch `packaging/arch/PKGBUILD`, `AppImage` (`packaging/appimage/build-appimage.sh`), and Flatpak (`data/io.github.quicknotes.QuickNotes.yml`) |

---

## 3. Tech Stack & Workspace Structure

### Cargo Workspace Layout
```text
Cargo.toml                    # Workspace manifest (resolver = "2", edition = "2024", LTO + strip)
crates/
  notes-core/                 # Pure-Rust domain models (Note, Folder, Tag, NoteStyle, ShortcutConfig,
                              # BackupPolicy, RichDoc AST, NoteRevision, FolderRevision), UTF-8 char-offset
                              # helpers, Markdown/TXT/ZIP export & import, FTS5 query sanitizer.
                              # ZERO GUI or DB dependencies.
  notes-db/                   # rusqlite (bundled, backup) + rusqlite_migration, SQL migrations V1-V4,
                              # single-writer DbActor std::thread, 2-tier Backup/Restore engine,
                              # GFS pruner. Optional `encryption` feature (sqlcipher + oo7).
  notes-desktop/              # Cross-distro Linux integration: /etc/os-release distro detection,
                              # ksni SNI tray, pkexec Polkit auth, ashpd GlobalShortcuts/Background/
                              # Screenshot portals, XDG paths.
  notes-ui/                   # Binary crate (`quicknotes`): gtk4 + libadwaita + relm4, Main Hub,
                              # Sticky Windows, GtkTextBuffer <-> RichDoc codec, table_widget,
                              # find_bar, formatting_bar, pdf_export, history_ui, backup_ui,
                              # appearance & shortcut preferences.
data/                         # .desktop file, scalable SVG icon, AppStream .metainfo.xml,
                              # GResource style.css, Flatpak manifest (.yml).
```

### Key Crate Versions
- `gtk4` `0.11` (`v4_18`) & `libadwaita` `0.9` (`v1_7`) & `relm4` `0.11`
- `rusqlite` `0.43` (`bundled`, `backup`) & `rusqlite_migration` `2.9`
- `ksni` `0.3.7` (`async-io`), `ashpd` `0.14` (`async-io`, `gtk4`, `global_shortcuts`, `background`, `screenshot`)
- `oo7` `0.7` (`native_crypto`, `async-std`), `zeroize` `1.8`, `cairo-rs` `0.22` (`pdf`), `zip` `2.2` (`deflate`)
- `serde` / `serde_json` `1.0`, `anyhow` `1.0`, `thiserror` `2.0`, `tracing` `0.1`, `chrono` `0.4`, `uuid` `1.11`

---

## 4. Critical Engineering Invariants (Do Not Violate)

1. **GTK4 Single-Thread Rule:** Never send or access GTK4/GDK widgets off the main thread. All DB, backup, Polkit, and D-Bus I/O runs on worker threads communicating via async channels / `glib::MainContext`.
2. **Wayland & GNOME 50 Realities:**
   - **Never** link `libappindicator` or `tray-icon` GTK3 backend (fatal GTK3/GTK4 symbol collision). Use `ksni` over `zbus`.
   - **Never** add `gtk4-layer-shell` (Mutter does not implement `wlr-layer-shell`).
   - **Never** attempt programmatic `(x, y)` positioning or `gtk_window_set_keep_above`. Persist `sticky_width` / `sticky_height` and `is_sticky_open = 1` instead.
   - **Always** initialize `adw::StyleManager::default().set_color_scheme(...)` strictly inside `GApplication::startup` (after `adw::init()`).
   - For unsandboxed `.deb` `GlobalShortcuts`, **always** install a matching reverse-DNS `.desktop` file (`io.github.quicknotes.QuickNotes.desktop`) and call `ashpd::register_host_app(app_id)` before `BindShortcuts`.
3. **UTF-8 Character-Offset Invariant:** `GtkTextBuffer` offsets count **Unicode codepoints (chars)**, whereas Rust `&str` slices index **UTF-8 bytes**. `RichDoc` span `start`/`end` MUST be stored as character offsets and converted via `notes_core::utf8` helpers to prevent panics on emojis, Devanagari, CJK, or accented text.
4. **Undo Stack Integrity:** Wrap initial note loads into `GtkTextBuffer` in `DocUndoStack` reset / irreversible blocks so `Ctrl+Z` never wipes a freshly opened note, while supporting undo/redo across text, formatting, colors, tables, and images.
5. **SQLite WAL & FTS5 Safety:**
   - Every table declares an explicit `INTEGER PRIMARY KEY` so `VACUUM INTO` never reassigns rowids and desyncs `notes_fts`.
   - **Never** pass raw search text to `notes_fts MATCH ?1`; always use `notes_core::fts::sanitize_fts5_query`.
   - **Never** copy `notes.db` with `cp`/`rsync` for backups; always use `rusqlite::backup::Backup` or `VACUUM INTO` on the single-writer `DbActor`, followed by `PRAGMA integrity_check`, `PRAGMA foreign_key_check`, and `0600` atomic rename.
   - **Never** restore a backup over a live DB while `-wal` / `-shm` / `-journal` files exist; move all DB files together into `pre-restore-<timestamp>/` first and roll back if verification fails.
6. **UI & Security Invariants:**
   - **Never** expose locked notes or notes in active/trashed locked folders without Polkit verification; auto-lock open folders when navigating away, and gate tray `BackupNow`, trashed folder restore, and Preferences `Browse Notes…` consistently.
   - **Never** auto-select a note when switching sidebar sections if no note is selected; display the empty state.
