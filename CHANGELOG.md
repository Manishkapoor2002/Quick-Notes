# Changelog

All notable changes to **Quick Notes** (`io.github.quicknotes.QuickNotes`) are documented in this file.

## [1.2.1] - 2026-12-29

### Added
- **In-Note Block Reordering (#4):** Added drag-handle and `Alt+Up` / `Alt+Down` block reordering across Main Hub and floating stickies (`block_move.rs`, `RichDoc::move_block`, `BlockMove` cursor/selection mapping, Undo/Redo, and real-time `SyncBus` synchronization) with unit, DB, and GTK regression coverage.
- **Release Benchmark Suite:** Added ignored `--release` benchmark `crates/notes-db/tests/perf_bench.rs` covering summary filters, FTS5 search, tag listing, sticky reopen, content/formatting updates, `RichDoc` serde sizes/throughput, and cold reopen across 2,000 mixed rich-text/checklist/table notes.
- **Headless GTK & Installer Regression CI:** Isolated GLib autosave tests (`crates/notes-ui/tests/autosave.rs`), added headless `gtk4-broadwayd` CI checks (`scripts/test-gtk.sh`), and added disposable fixture tests for the installer (`scripts/test-installer.sh`).

### Changed
- **Performance & Lightness Overhaul:**
  - **Database (`SCHEMA_V6`):** Added denormalized `has_checklist` and 240-char first-line `preview` columns with backfill and 7 targeted indexes (`idx_notes_active_sort`, `idx_notes_folder_sort`, `idx_notes_pinned`, `idx_notes_checklist`, `idx_notes_sticky_open`, `idx_notes_trashed_by_folder`, `idx_note_tags_tag`).
  - **SQLite Tuning:** Enabled `cache_size = -16384` (16 MB), `mmap_size = 67108864` (64 MB), `temp_store = MEMORY`, and `wal_autocheckpoint = 1000` while preserving `synchronous = FULL`, plus `PRAGMA optimize;` on clean shutdown.
  - **Query & Write Hygiene:** Switched hot queries to `prepare_cached`, replaced `json_each` checklist scans with indexed `has_checklist = 1`, switched tag filtering to `INNER JOIN note_tags`, added single-row `is_folder_locked`, gated `note_revisions` blob comparison on `octet_length(body_json)`, skipped FTS5 triggers on formatting-only edits, and eliminated redundant `SELECT` after `create_note`.
  - **Compact `RichDoc` JSON:** Omitted default `TableCell` fields and `Block::indent == 0` (**35.5% smaller JSON**), pre-allocated `to_plain_text()`, and skipped `char_len()` in `validate()` when `spans` is empty.
  - **CSS & Find Bar:** Replaced unbounded per-note display-level `GtkCssProvider` leaks with static preset classes (light + dark `@media`) and single shared deduplicated providers for custom styles; updated `FindBar::refresh` to advance one `TextIter` linearly across sorted matches.
  - **Event-Driven `SyncBus` & Editor Pipeline:** Replaced the 20 ms (50 Hz) save-completion polling timer with event-driven `gio::spawn_blocking` + `Condvar` (keeping synchronous `flush()` semantics), switched `DocUndoStack` from `Vec` (`remove(0)` O(N)) to `VecDeque` (`pop_front()` O(1)), replaced `BTreeSet` in `extract_line_spans` with sorted `Vec`, peeked only 16 chars for list-prefix detection, and counted editor stats directly over blocks without allocating `plain_text`.
  - **Startup I/O:** Version-stamped bundled symbolic SVG icons (skipping 7 `fs::write` calls on subsequent launches), deferred tray and `GlobalShortcuts` portal registration to `glib::idle_add_local_once`, and replaced `Box::leak(app.hold())` with a stored guard.
- **Verified In-Place Installer Upgrades:** Staged each package separately, verified APT transactions with removals disabled, kept `--no-install` runs free of privileged operations, and isolated cleanup.
- **CI Maintenance:** Bumped `actions/checkout`, `upload-artifact`, and `download-artifact` to Node 24 SHA-pinned releases.

### Fixed
- **Trash, Restore & Autosave Data Safety (#9):** Serialized pending edits per note, drained saves before restore, preserved failed drafts for retry, tracked folder trash origin in `SCHEMA_V5` (`notes.trashed_by_folder`), committed revisions atomically with note updates, and improved incremental GTK note-list updates.

### Benchmarks (2,000 notes, `--release`, `perf_bench.rs`)

| Benchmark | Before (`v1.2.0`) | After (`v1.2.1`) | Change |
| --- | ---: | ---: | ---: |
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

---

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
