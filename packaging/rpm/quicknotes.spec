Name:           quicknotes
Version:        1.0.0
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
* Sun Dec 20 2026 Quick Notes Maintainers <quicknotes@users.noreply.github.com> - 1.0.0-1
- First major release (v1.0.0) with cross-distribution Linux packaging, security hardening, and tag management

* Sun Dec 20 2026 Quick Notes Maintainers <quicknotes@users.noreply.github.com> - 0.3.0-1
- Cross-distribution Linux compatibility and packaging release
