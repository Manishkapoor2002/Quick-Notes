# Agent.md — Quick Notes (`quicknotes`) Engineering Guide

> **Canonical Reference:** Derived from [docs/Rust Ubuntu Quick Notes Plan.pdf](docs/Rust%20Ubuntu%20Quick%20Notes%20Plan.pdf) and confirmed architectural decisions.

---

## 1. App Idea & Product Vision

**`quicknotes`** (Application ID: `io.github.<your-handle>.QuickNotes` — *placeholder until user handle is confirmed*) is a **local-first, crash-safe, instantaneous Ubuntu desktop notes application** written in Rust.

It combines:
- **Windows Sticky Notes** ergonomics: per-note pastel/custom colors, detachable compact floating sticky windows, and instant global quick-capture (`Super+Shift+N` / system tray).
- **Apple Notes** structure & polish: Folders, Smart Views (All Notes, Pinned, Checklists, Trash), Tags, true WYSIWYG rich-text formatting, interactive inline checklists, instant full-text search (SQLite FTS5 + BM25), and granular typographic controls (any system font, font size, line-height multiplier, paragraph spacing, margins).

### Four Non-Negotiable Engineering Boundaries
1. **Strict Zero-AI Policy:** Zero AI, LLM, cloud-inference, vector-embedding, or local-model features. Zero AI/ML crates and **zero HTTP/network client crates** (e.g., `reqwest`) may ever be linked. Only local Unix sockets (Wayland, session D-Bus) are permitted.
2. **Strictly Offline-First & Private:** All notes, preferences, and backups live under local XDG directories locked to user-only permissions (`0700` directories, `0600` files).
3. **Sub-Second Responsiveness & Lean Memory:** Targets sub-second cold startup, non-blocking UI rendering, 400 ms debounced background persistence, and far lower RAM than Electron/WebView apps (with optional `GSK_RENDERER=cairo` low-memory mode).
4. **Zero Data Loss:** ACID SQLite in `WAL` mode (`synchronous = FULL`), single-writer DB Actor thread, verified live backups (`rusqlite::backup::Backup` + `VACUUM INTO` with `integrity_check` and `foreign_key_check`), and an atomic WAL-safe restore workflow.

---

## 2. Confirmed Architectural Decisions

| Area | Confirmed Decision |
|---|---|
| **Windowing Model** | Hybrid: Unified Libadwaita Main Hub (`AdwNavigationSplitView`) + **"Pop Out as Sticky"** detached `AdwWindow`s synced in real time |
| **Target OS & Desktop** | **Ubuntu 26.04 LTS (GNOME 50, Wayland-only)** primary, with graceful fallback on Ubuntu 24.04 LTS (GNOME 46) |
| **Editor Paradigm** | True WYSIWYG rich text (`GtkTextView` + `GtkTextTag` + `GtkTextChildAnchor`) backed by a versioned **JSON block-and-span AST (`RichDoc`)**, with lossless Markdown/HTML export & import |
| **At-Rest Data Security** | Standard SQLite + `0700`/`0600` permissions in v1; `SQLCipher` + `oo7` Keyring wired as an **optional Cargo feature flag** in Phase 5 |
| **Spellcheck** | `libspelling-sys` (Enchant/Hunspell) wired as an **optional Cargo feature flag** in Phase 3 |
| **Auto-Backup Policy** | Dirty-aware hot backups every 30 min (keep 12) + daily `VACUUM INTO` compacted snapshot (keep 7 daily, 4 weekly) in `$XDG_DATA_HOME/quicknotes/backups/` (user-overridable directory) |
| **Quick Capture & Tray** | Pure-Rust `ksni` D-Bus tray icon (`StatusNotifierItem`) + `ashpd` `GlobalShortcuts` portal (`Super+Shift+N`) + `--quick-add` / `--start-minimized` single-instance CLI flags |
| **Packaging** | Native `.deb` via `cargo-deb` (primary) + GNOME 50 Flatpak manifest (`org.gnome.Platform//50`) |

---

## 3. Tech Stack & Workspace Structure

### Cargo Workspace Layout
```text
Cargo.toml                    # Workspace manifest (resolver = "2", LTO + strip release profile)
crates/
  notes-core/                 # Pure-Rust domain models (Note, Folder, Tag, NoteStyle, RichDoc AST),
                              # UTF-8 char-offset helpers, Markdown/HTML export & import, FTS5 sanitizer.
                              # ZERO GUI or DB dependencies.
  notes-db/                   # rusqlite (bundled, backup) + rusqlite_migration, SQL migrations,
                              # single-writer DB Actor std::thread, 2-tier Backup/Restore engine,
                              # GFS pruner. Optional `encryption` feature (bundled-sqlcipher + oo7).
  notes-desktop/              # Ubuntu/Linux integration: ksni SNI tray, ashpd GlobalShortcuts +
                              # register_host_app, XDG paths (path-lib), XDG Autostart manager.
  notes-ui/                   # Binary crate (`quicknotes`): relm4 + gtk4 + libadwaita, Main Hub,
                              # Sticky Windows, GtkTextBuffer <-> RichDoc codec, per-note CssProvider,
                              # Preferences & Backup Manager dialogs. Optional `spellcheck` feature.
data/                         # .desktop file, scalable SVG icon, AppStream .metainfo.xml,
                              # GResource style.css, Flatpak manifest (.yml).
specs/                        # Phase-by-phase implementation specifications (phase-1 .. phase-6).
```

### Key Crate Versions (2026 Target)
- `gtk4` `0.11.5` (`gnome_50`, or `gnome_46` compat)
- `libadwaita` `0.9.2` (`v1_9`, or `v1_6` compat)
- `relm4` `0.11.0` (`libadwaita`, `macros`)
- `rusqlite` `0.44.0` (`bundled`, `backup`; optional `bundled-sqlcipher`)
- `rusqlite_migration` `2.9.0`
- `ksni` `0.3.7` (`default-features = false`, `features = ["async-io"]`)
- `ashpd` `0.14.3` (`default-features = false`, `features = ["async-io", "gtk4", "global_shortcuts"]`)
- `oo7` `0.7.0` (optional, `native_crypto` / `async-io`)
- `serde` / `serde_json` `1.x`, `path-lib` `1.1.1`, `anyhow` `1.x`, `thiserror` `2.x`, `tracing` `0.1.x`
- `libspelling-sys` `0.5.0` (optional)

---

## 4. Critical Engineering Invariants (Do Not Violate)

1. **GTK4 Single-Thread Rule:** Never send or access GTK4/GDK widgets off the main thread. All DB, backup, and D-Bus I/O runs on worker threads communicating via async channels / Relm4 messages.
2. **Wayland & GNOME 50 Realities:**
   - **Never** link `libappindicator` or `tray-icon` GTK3 backend (fatal GTK3/GTK4 symbol collision). Use `ksni` over `zbus`.
   - **Never** add `gtk4-layer-shell` (Mutter does not implement `wlr-layer-shell`).
   - **Never** attempt programmatic `(x, y)` positioning or `gtk_window_set_keep_above` (removed in GTK4/Wayland). Persist `sticky_width` / `sticky_height` and `is_sticky_open = 1` instead.
   - **Always** initialize `adw::StyleManager::default().set_color_scheme(...)` strictly inside `GApplication::startup` (after `adw::init()`), never before `gtk::init()`.
   - For unsandboxed `.deb` `GlobalShortcuts`, **always** install a matching reverse-DNS `.desktop` file and call `ashpd::register_host_app(app_id)` before `BindShortcuts`.
3. **UTF-8 Character-Offset Invariant:** `GtkTextBuffer` offsets count **Unicode codepoints (chars)**, whereas Rust `&str` slices index **UTF-8 bytes**. `RichDoc` span `start`/`end` MUST be stored as character offsets and converted strictly via `.chars()` / char-index helpers to prevent panics on emojis, Devanagari, CJK, or accented text.
4. **Undo Stack Integrity:** Wrap initial note loads into `GtkTextBuffer` in `begin_irreversible_action()` / `end_irreversible_action()` so `Ctrl+Z` never wipes a freshly opened note.
5. **SQLite WAL & FTS5 Safety:**
   - Every table declares an explicit `INTEGER PRIMARY KEY` so `VACUUM INTO` never reassigns rowids and desyncs `notes_fts`.
   - **Never** pass raw search text to `notes_fts MATCH ?1`; always use the FTS5 query sanitizer (split whitespace, escape `"`, wrap tokens in quotes, append `*` to final token).
   - **Never** copy `notes.db` with `cp`/`rsync` for backups; always use `rusqlite::backup::Backup` or `VACUUM INTO` on the single-writer DB Actor, followed by `PRAGMA integrity_check`, `PRAGMA foreign_key_check`, and `0600` atomic rename.
   - **Never** restore a backup over a live DB while `-wal` / `-shm` / `-journal` files exist; move all DB files together into `pre-restore-<timestamp>/` first.

---

## 5. Phased Development & Git Workflow

This project is built in **6 vertical phases**, each ending in a runnable, testable artifact.

| Phase | Spec File | Focus |
|---|---|---|
| **Phase 1** | [specs/phase-1-core-storage-backup.md](specs/phase-1-core-storage-backup.md) | Workspace, `notes-core` AST & UTF-8 helpers, `notes-db` WAL/FTS5/Actor & 2-tier Backup/Restore |
| **Phase 2** | [specs/phase-2-gtk4-shell-workspace.md](specs/phase-2-gtk4-shell-workspace.md) | `notes-ui` Relm4 + Libadwaita Main Hub, Folders/Tags, live FTS5 search, 400 ms debounced autosave |
| **Phase 3** | [specs/phase-3-rich-text-checklists-customization.md](specs/phase-3-rich-text-checklists-customization.md) | `GtkTextBuffer <-> RichDoc` codec, formatting bar, inline checklists, Appearance Popover & Preferences, optional `libspelling` |
| **Phase 4** | [specs/phase-4-sticky-windows-wayland-integration.md](specs/phase-4-sticky-windows-wayland-integration.md) | Detachable Sticky Windows, `ksni` tray, `ashpd` GlobalShortcuts (`Super+Shift+N`), CLI flags, XDG Autostart |
| **Phase 5** | [specs/phase-5-backup-ui-export-encryption.md](specs/phase-5-backup-ui-export-encryption.md) | Backup Manager UI, Markdown/TXT/ZIP Export & Import, optional `SQLCipher + oo7` encryption |
| **Phase 6** | [specs/phase-6-packaging-profiling-hardening.md](specs/phase-6-packaging-profiling-hardening.md) | `cargo-deb` `.deb` + GNOME 50 Flatpak manifest, `smem` memory profiling, 5 Release Gates |
| **Feature: Private Notes** | [specs/feature-private-notes.md](specs/feature-private-notes.md) | System-password-protected private notes (`is_locked`, native Polkit auth, masked previews) |
| **Feature: Pin Todo Notes** | [specs/feature-pin-todo-notes.md](specs/feature-pin-todo-notes.md) | Quick-pin on Todo cards, Checklists pinned-first sorting, Sticky Pin sync |

### Git Commit Rule
**After completing and verifying each phase**, commit all changes for that phase with a clear, descriptive conventional commit message, for example:
- Initial setup: `docs: add Agent.md and phase 1-6 specifications`
- Phase 1: `feat(core,db): implement RichDoc AST, SQLite WAL/FTS5 actor, and two-tier backup engine`
- Phase 2: `feat(ui): scaffold Relm4/Libadwaita main hub with FTS5 search and debounced autosave`
- Phase 3: `feat(editor): add RichDoc codec, formatting toolbar, inline checklists, and appearance customization`
- Phase 4: `feat(desktop): add detachable sticky windows, ksni tray, Wayland global shortcuts, and autostart`
- Phase 5: `feat(backup,security): add Backup Manager UI, MD/TXT/ZIP export-import, and optional SQLCipher`
- Phase 6: `chore(packaging): add cargo-deb, GNOME 50 Flatpak manifest, and release gate verification`
