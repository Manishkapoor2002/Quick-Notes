# Changelog

All notable changes to **Quick Notes** (`io.github.quicknotes.QuickNotes`) are documented in this file.

## [1.2.0] - 2026-12-28

### Added
- **Full-Featured Markdown Section Tool (#7):** Added a compact formatting toolbar (reusing bundled `qn-*-symbolic` icons) with Undo/Redo, Bold, Italic, Underline, Strikethrough, Inline Code, `H1`/`H2`, Checklist, Bullet, Numbered, Highlight, Font Color, Hyperlink, Code Block, Table template, Image picker, Text Wrap toggle, built-in `FindBar` (`Ctrl+F` / `Ctrl+H`), live Words/Chars/Read-time status bar, `Esc` close, and proportional Source → Live Preview scroll sync.
- **Lossless Markdown Round-Trip Parity (#7):** Preserves `Mark::Underline` (`<u>...</u>`), `span.fg` (`<span style="color:...">`), `span.bg` (`<mark style="background:...">`), `block.media_width` (`<!-- qn-width:NNN -->`), and non-default table styling/merge/sizing metadata (`<!-- qn-table:{json} -->`) with unit test `markdown_rich_features_roundtrip`.
- **Custom Pure-Fill Toolbar Symbolic Icons (#8):** Bundled 7 `16×16` pure-fill symbolic SVG icons (`qn-code-symbolic`, `qn-highlight-symbolic`, `qn-text-color-symbolic`, `qn-wrap-text-symbolic`, `qn-table-symbolic`, `qn-markdown-symbolic`, `qn-clear-format-symbolic`) embedded via `include_str!` and registered on GTK 4's `IconTheme` for crisp Light/Dark rendering across desktop themes; resolved duplicate `color-select-symbolic` conflict with headerbar Note Appearance.

### Changed
- **Dependency & Code-Quality Cleanup:** Removed unused workspace dependencies (`relm4`, `tracing` in `notes-db`, `notes-core` and `thiserror` in `notes-desktop`), applied 43 `cargo clippy --fix` cleanups (0 compiler warnings across the workspace), and ignored local `Agent.md`, `CLAUDE.md`, and `graphify-out/` in `.gitignore`.

### Known Limitations
- Issue **#4** (OneNote-style 2D free-form canvas repositioning) remains open.

---

## [1.1.0] - 2026-12-28

### Added
- **Independent Section-Level Markdown Tool (#2):** Added an **MD** button on the formatting toolbar (`Ctrl+Shift+M`) opening a split syntax-highlighted Markdown editor with live rendered preview that inserts or replaces only the selected snippet without changing unrelated note content.
- **Modern Image Resizing & Full-Screen Lightbox Viewer (#1):** Added optional `Block.media_width` persistence (backward-compatible, no DB migration), hover-revealed floating zoom/full-screen controls, a right-edge resize grip (`ew-resize`, aspect-ratio preserved, `120–1400 px`) with live drag width badge, and a dark-scrim full-screen lightbox viewer with `Fit`/`100%` toggle, `Ctrl + Scroll` zoom (`10%–500%`), and `Esc` close preserving editor state.
- **Automated Cross-Distribution Installer (`scripts/install.sh`):** 5-stage installer that detects existing installations (offering *Remove Current Version Only*, *Remove Everything — Deep Clean*, or *Cancel*), safely parses `/etc/os-release`, checks only missing build dependencies (tolerant of broken unrelated APT repos), builds the native package, and installs automatically.
- **Startup Safety (`notes-db`, `notes-ui`):** Added `DbError::SchemaTooNew { found, supported }` guard preventing silent downgrades of newer databases, plus a native Libadwaita startup error dialog (with **Copy Details** and **Close**) for `Terminal=false` launches.

### Changed
- **Default Headerbar Cleanup (#6):** Added `set_editor_header_for_state()` hiding all note-specific headerbar controls on the default empty state, removed the obsolete **Commit Version** UI (`Ctrl+S` flushes pending edits with a `"Saved"` toast), removed the global `Rich | MD | Split` mode switcher from the headerbar, updated the Move icon to `folder-drag-accept-symbolic`, and aligned `README.md`.
- **Compact Table Edit Popover (#3):** Replaced the wide permanent 16-button table toolbar with a single top-right **Edit** `MenuButton` opening all table actions grouped 4 per row.
- **Security Hardening:** Re-verified `is_confined_media_path()` inside `show_fullscreen_image_viewer()` and replaced `source /etc/os-release` in `scripts/install.sh` with a plain key/value parser.

### Fixed
- **Markdown Image Roundtrip (#5):** Added standalone `![alt](path)` parsing (normalizing `file://` URIs) in `markdown_body_to_rich_doc()` with regression test coverage.
- **Restore Button Visibility (#6):** Restricted headerbar **Restore** / **Delete Permanently** and note-card **Restore** buttons strictly to trashed notes inside **Trash**.
- **Ordered List Numbering (#3):** Replaced global `idx + 1` numbering in `load_rich_doc()` with a consecutive `ordered_counter` resetting on non-`Ordered` blocks.
- **Table `Tab` / `Shift+Tab` Navigation (#3):** Guarded `attach_editor_shortcuts()` with `tv.is_focus()` so parent `CAPTURE`-phase `Tab` no longer shifts the whole table, and added `CAPTURE`-phase `Tab` / `Shift+Tab` cycling across table cell `Entry` widgets.
- **Stability & Leak Fixes (#3):** Pruned destroyed entries from `TABLE_REGISTRY` via `outer.connect_destroy`, replaced deprecated `provider.load_from_data()` with `load_from_string()`, and cached display `CssProvider` instances (`STYLE_PROVIDERS`, `CARD_PROVIDERS`).

### Known Limitations
- Issue **#4** (OneNote-style 2D free-form canvas repositioning) is **not** included in `v1.1.0` and remains open.

---

## [1.0.0] - 2026-12-20

### Added
- First major release with cross-distribution Linux packaging (`.deb`, `.rpm`, Arch `PKGBUILD`, Flatpak manifest, AppImage builder), runtime distro detection (`--distro-info`), and SHA-pinned GitHub Actions release workflow with `SHA256SUMS`.
- Three-pane Main Hub (`AdwOverlaySplitView`) and detachable floating sticky windows synchronized via `SyncBus`.
- Rich-text editor backed by versioned `RichDoc` JSON AST, interactive checklists, editable grid tables, images/screenshots, editor-wide `DocUndoStack`, FTS5 BM25 global search, Find & Replace, PDF/Markdown/TXT/ZIP export, and verified SQLite online backups with atomic WAL-safe restore.
- Tag management with active note counts and unused-tag deletion.
- System-password locking via Polkit (`/usr/bin/pkexec`) with fail-closed security hardening.
