Name:           quicknotes
Version:        1.2.1
Release:        1%{?dist}
Summary:        Fast, offline-first, zero-AI sticky and rich-text notes for Linux

License:        GPL-3.0-or-later
URL:            https://github.com/Manishkapoor2002/Quick-Notes
Source0:        %{url}/archive/refs/tags/v%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  pkgconf-pkg-config
BuildRequires:  pkgconfig(gtk4) >= 4.18
BuildRequires:  pkgconfig(libadwaita-1) >= 1.7
BuildRequires:  pkgconfig(sqlite3)

Requires:       gtk4 >= 4.18
Requires:       libadwaita >= 1.7
%if 0%{?suse_version}
Requires:       libsqlite3-0
Requires:       libdbusmenu-gtk3-4
%else
Requires:       sqlite-libs
Requires:       libdbusmenu-gtk3
%endif

%description
Quick Notes combines the instant visual utility of sticky notes with structured
folders, tags, interactive checklists, full-text SQLite FTS5 search,
Markdown editing/preview, tables, and verified local backups.
Strictly offline-first and zero-AI.

%prep
%autosetup -n Quick-Notes-%{version}

%build
cargo build --release --locked -p notes-ui

%install
install -Dm755 target/release/quicknotes %{buildroot}%{_bindir}/quicknotes
install -Dm644 data/io.github.quicknotes.QuickNotes.desktop %{buildroot}%{_datadir}/applications/io.github.quicknotes.QuickNotes.desktop
install -Dm644 data/io.github.quicknotes.QuickNotes.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/io.github.quicknotes.QuickNotes.svg
install -Dm644 data/io.github.quicknotes.QuickNotes.metainfo.xml %{buildroot}%{_datadir}/metainfo/io.github.quicknotes.QuickNotes.metainfo.xml

%files
%license LICENSE
%{_bindir}/quicknotes
%{_datadir}/applications/io.github.quicknotes.QuickNotes.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.quicknotes.QuickNotes.svg
%{_datadir}/metainfo/io.github.quicknotes.QuickNotes.metainfo.xml

%changelog
* Tue Dec 29 2026 Quick Notes Maintainers <quicknotes@users.noreply.github.com> - 1.2.1-1
- Major performance optimizations: SCHEMA_V6 indexes, SQLite PRAGMAs, prepare_cached, compact RichDoc JSON (-35.5%), shared CSS providers, linear FindBar tagging, event-driven SyncBus, VecDeque undo stack, and startup icon stamping
- In-note block reordering via drag handles and Alt+Up/Alt+Down in Hub and stickies (#4)
- Serialized autosave queue, retryable failed drafts, schema V5 folder trash origin, and atomic revision updates (#9)
- Verified in-place installer upgrades and headless GTK Broadway CI suite

* Mon Dec 28 2026 Quick Notes Maintainers <quicknotes@users.noreply.github.com> - 1.2.0-1
- Full formatting toolbar, Find & Replace, wrap toggle, status bar, and scroll sync in MD Section Tool (#7)
- Lossless Markdown round-trip for underline, colors, image width, and table metadata (#7)
- 7 custom pure-fill 16x16 symbolic SVG icons for bottom formatting toolbar (#8)
- Code-review cleanups: removed unused dependencies (relm4, tracing, notes-core, thiserror) and applied clippy fixes

* Mon Dec 28 2026 Quick Notes Maintainers <quicknotes@users.noreply.github.com> - 1.1.0-1
- Clean default headerbar, remove obsolete Commit feature, strict Trash-only Restore (#6)
- Independent section-level Markdown toolbar tool with live preview (#2)
- Preserve ![alt](path) image blocks in Markdown roundtrip (#5)
- Hover-overlay image resizing and dark full-screen lightbox viewer (#1)
- Ordered list numbering fix, table Edit popover, Tab/Shift+Tab cell nav, leak fixes (#3)
- Automated 5-stage cross-distribution installer script (scripts/install.sh)
- SchemaTooNew guard and native Libadwaita startup error dialog

* Sun Dec 20 2026 Quick Notes Maintainers <quicknotes@users.noreply.github.com> - 1.0.0-1
- First major release (v1.0.0) with cross-distribution Linux packaging, security hardening, and tag management

* Sun Dec 20 2026 Quick Notes Maintainers <quicknotes@users.noreply.github.com> - 0.3.0-1
- Cross-distribution Linux compatibility and packaging release
