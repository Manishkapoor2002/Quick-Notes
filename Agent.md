# Agent.md — Quick Notes (`quicknotes`) Engineering Guide

> **Release Target:** `v1.0.0` (`io.github.quicknotes.QuickNotes`, `GPL-3.0-or-later`)

---

## 1. Product Overview

**`quicknotes`** (`io.github.quicknotes.QuickNotes`) is a **local-first, crash-safe, instantaneous Linux desktop notes application** written in Rust.

Core capabilities:
- **Sticky-note & hub workflows:** Per-note customizable pastel/color surfaces, detachable compact floating sticky windows synced via `SyncBus`, and instant global quick-capture (`Super+Shift+N` / `ksni` system tray).
- **Structured organization & rich editing:** Folders, Smart Views (*All Notes*, *Pinned*, *Checklists*, *Trash*), Tags with active note counts and unused-tag deletion, rich-text formatting, **`Rich | MD | Split`** modes (`Ctrl+Shift+M`), center-aligned interactive checklists, editable grid tables (merge/split, resize, styling, TSV copy/paste capped at `200×50`), images & interactive screenshot capture, full-text search (SQLite FTS5 + BM25), Find & Replace, PDF/Markdown/TXT/ZIP export, and typographic controls.

### Four Non-Negotiable Engineering Boundaries
1. **Strict Zero-AI & Zero-Network Policy:** Zero AI, LLM, cloud-inference, vector-embedding, or HTTP/network client crates may be linked (`deny.toml`, enforced in CI). Only local Unix sockets (Wayland, session D-Bus) are permitted.
2. **Offline-First & Private:** All notes, preferences, media (`0600`), and backups reside under user-only XDG directories (`0700` directories, `0600` files). Locked notes and folders are gated behind `/usr/bin/pkexec` Polkit authentication and excluded from unauthenticated search, stickies, and exports.
3. **Responsive & Lean Execution:** Cold startup optimized with release thin-LTO/stripping, non-blocking UI rendering, 400 ms debounced background persistence, and optional `GSK_RENDERER=cairo` rendering.
4. **Durability & Data Integrity:** ACID SQLite in `WAL` mode (`synchronous = FULL`), single-writer `DbActor` thread, `SCHEMA_V4` immutable revision history (`note_revisions`, `folder_revisions`), verified live backups (`rusqlite::backup::Backup` with `integrity_check` and `foreign_key_check`), and atomic WAL-safe restore with microsecond+PID `pre-restore-*` directories and automatic rollback.

---

## 2. Architectural Decisions

| Area | Implemented Decision |
|---|---|
| **Windowing Model** | Hybrid: Unified Libadwaita Main Hub (`AdwOverlaySplitView` + `AdwToastOverlay`) + detached floating `AdwWindow` stickies synced via `SyncBus` |
| **Target OS & Desktop** | **Cross-Distribution Linux** (Ubuntu 25.04+/26.04, Debian 13+, Linux Mint, Fedora 42+, openSUSE Tumbleweed, Arch Linux) on Wayland & X11 (GNOME, KDE Plasma, Xfce, Cinnamon), with Flatpak/AppImage for older LTS releases |
| **Editor Architecture** | Rich-text editor (`GtkTextView` + `GtkTextTag` + `GtkTextChildAnchor`) backed by a versioned JSON block-and-span AST (`RichDoc`), **`Rich \| MD \| Split`** switcher (`Ctrl+Shift+M`) with Markdown syntax highlighting, editor-wide deferred `DocUndoStack` (`title`, `doc`, `style`, `cursor_offset`), interactive `GtkGrid` tables, and `cairo-rs` PDF export |
| **Database Schema** | `SCHEMA_V1` (notes, folders, tags, `note_tags` with `ON DELETE CASCADE`, FTS5 + triggers), `SCHEMA_V2` (`is_locked`), `SCHEMA_V3` (`note_revisions`, `folder_revisions`), `SCHEMA_V4` (`folders.is_trashed`) |
| **Tag Management** | `Tag.note_count` computed in `list_tags` (`COUNT(CASE WHEN n.is_trashed = 0 THEN 1 END)`); `delete_tag` rejects deleting any tag with active notes (`SQLITE_CONSTRAINT`) |
| **At-Rest Data Security** | Standard SQLite + `0700`/`0600` permissions + fail-closed `/usr/bin/pkexec` Polkit gating (active/trashed folders, empty-trash, tray/UI backups, history); optional `--features encryption` enables `SQLCipher` + `oo7` Secret Service keyring |
| **UI & Media Hardening** | `.use_markup(false)` on dynamic `adw::ActionRow` builders; `gdk::RGBA::parse` color validation, `font_family` sanitization, and `6.0..=96.0 pt` clamp before CSS generation; `media_path` canonical confinement to `media_dir()`; `8192×8192` / `64 MiB` PDF RGBA buffer cap; `200×50` TSV paste cap |
| **Auto-Backup Policy** | Dirty-aware hot backups every 30 min (keep 12) + daily compacted snapshot (keep 7 daily, 4 weekly) in `$XDG_DATA_HOME/quicknotes/backups/` (user-overridable), with preview, delete, and atomic WAL-safe restore |
| **Quick Capture & Tray** | Pure-Rust `ksni` D-Bus tray icon (`StatusNotifierItem`) + `ashpd` `GlobalShortcuts` (`Super+Shift+N`), `Background` autostart, `Screenshot` portal + `--quick-add`, `--start-minimized`, and `--distro-info` CLI flags |
| **Packaging & CI** | `.deb` (`cargo-deb`), `.rpm` (`cargo-generate-rpm` + `packaging/rpm/quicknotes.spec`), Arch `packaging/arch/PKGBUILD`, `AppImage` (`packaging/appimage/build-appimage.sh`), Flatpak (`data/io.github.quicknotes.QuickNotes.yml`), SHA-pinned `.github/workflows/release.yml` with `cargo deny check bans` and `SHA256SUMS` |

---

## 3. Tech Stack & Workspace Structure

### Cargo Workspace Layout
```text
Cargo.toml                    # Workspace manifest (resolver = "2", edition = "2024", version = "1.0.0", LTO + strip)
crates/
  notes-core/                 # Pure-Rust domain models (Note, Folder, Tag with note_count, NoteStyle,
                              # ShortcutConfig, BackupPolicy, RichDoc AST, NoteRevision, FolderRevision),
                              # UTF-8 char-offset helpers, Markdown/TXT/ZIP export & import, FTS5 query sanitizer.
                              # Zero GUI or DB dependencies.
  notes-db/                   # rusqlite (bundled, backup) + rusqlite_migration, SQL migrations V1-V4,
                              # single-writer DbActor std::thread, 2-tier Backup/Restore engine with
                              # mid-swap rollback, tag count/delete constraint enforcement.
                              # Optional `encryption` feature (sqlcipher + oo7).
  notes-desktop/              # Cross-distro Linux integration: /etc/os-release distro detection,
                              # ksni SNI tray, fail-closed /usr/bin/pkexec Polkit auth, ashpd
                              # GlobalShortcuts/Background/Screenshot portals, XDG paths.
  notes-ui/                   # Binary crate (`quicknotes`): gtk4 + libadwaita + cairo-rs, Main Hub,
                              # Sticky Windows, GtkTextBuffer <-> RichDoc codec, table_widget,
                              # find_bar, formatting_bar, pdf_export, history_ui, backup_ui,
                              # appearance & shortcut preferences.
data/                         # .desktop file, scalable SVG icon, AppStream .metainfo.xml, Flatpak manifest (.yml).
packaging/                    # rpm/quicknotes.spec, arch/PKGBUILD & .SRCINFO, appimage/build-appimage.sh.
scripts/                      # build-packages.sh (locked test, deny check, release build, native packages).
.github/workflows/            # release.yml (SHA-pinned multi-distro CI + SHA256SUMS release publishing).
```

### Key Crate Versions (`Cargo.toml`)
- `gtk4` `0.11` (`v4_18`), `libadwaita` `0.9` (`v1_7`), `relm4` `0.11` (`libadwaita`, `macros`), `cairo-rs` `0.22` (`pdf`)
- `rusqlite` `0.43` (`bundled`, `backup`), `rusqlite_migration` `2.9`, `flate2` `1.0`, `zip` `2.2` (`deflate`)
- `ksni` `0.3.7` (`async-io`), `ashpd` `0.14` (`async-io`, `gtk4`, `global_shortcuts`, `background`, `screenshot`)
- `oo7` `0.7` (`native_crypto`, `async-std`), `zeroize` `1.8`, `async-io` `2.7`, `futures-util` `0.3`
- `serde` / `serde_json` `1.0`, `anyhow` `1.0`, `thiserror` `2.0`, `tracing` `0.1`, `chrono` `0.4`, `uuid` `1.11`

---

## 4. Critical Engineering Invariants

1. **GTK 4 Single-Thread Rule:** Never access GTK/GDK widgets off the main thread. All DB, backup, Polkit, and D-Bus I/O runs on worker threads communicating via channels and `glib::MainContext`.
2. **Wayland & Desktop Realities:**
   - Do not link `libappindicator` or GTK3 tray backends alongside GTK 4; use `ksni` over `zbus`.
   - Do not assume programmatic `(x, y)` window positioning or keep-above APIs; persist `sticky_width` / `sticky_height` and `is_sticky_open = 1`.
   - Initialize `adw::StyleManager::default().set_color_scheme(...)` inside `GApplication::startup` (after `adw::init()`).
   - Register `ashpd::register_host_app(app_id)` with a matching reverse-DNS `.desktop` file before `BindShortcuts`.
3. **UTF-8 Character-Offset Invariant:** `GtkTextBuffer` offsets count Unicode scalar values (chars) while Rust `&str` slices index bytes. `RichDoc` span `start`/`end` are stored as character offsets and converted via `notes_core::utf8` helpers.
4. **Undo Stack Integrity:** Wrap initial note loads in `DocUndoStack` reset blocks so `Ctrl+Z` never clears a freshly opened note, while capturing deferred snapshots across text, formatting, colors, lists, checklists, tables, and media.
5. **SQLite WAL, FTS5 & Tag Integrity:**
   - Declare explicit `INTEGER PRIMARY KEY` on tables so compaction never desyncs `notes_fts`.
   - Always sanitize search queries with `notes_core::fts::sanitize_fts5_query`.
   - Perform backups via `rusqlite::backup::Backup` on `DbActor`, verify with `integrity_check` and `foreign_key_check`, and roll back `safety_dir` on any restore swap or reopen failure.
   - Enforce `delete_tag` active-note check (`is_trashed = 0`) at the SQLite layer so referenced tags cannot be deleted.
6. **UI & Security Invariants:**
   - Never expose locked notes or notes inside active/trashed locked folders without `/usr/bin/pkexec` verification; fail closed on DB query errors or missing `/usr/bin/pkexec`/`/usr/bin/id`.
   - Always pass `.use_markup(false)` to dynamic `adw::ActionRow` builders, validate colors with `gdk::RGBA::parse`, and confine `BlockType::Image` paths to canonicalized `media_dir()`.
   - Never auto-select a note when switching sidebar sections if no note is selected; display the empty state.
