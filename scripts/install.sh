#!/usr/bin/env bash
set -Eeuo pipefail

# Build and validate a new package before touching the installed application.
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

export PATH="$HOME/.cargo/bin:$PATH"

APP_ID="io.github.quicknotes.QuickNotes"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/quicknotes"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/quicknotes"
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/quicknotes"
AUTOSTART_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/${APP_ID}.desktop"
USER_DESKTOP_FILE="${XDG_DATA_HOME:-$HOME/.local/share}/applications/${APP_ID}.desktop"
USER_BIN="$HOME/.local/bin/quicknotes"

DRY_RUN=false
ASSUME_YES=false
SKIP_TESTS=false
NO_INSTALL=false
KEEP_DATA=false
DEEP_CLEAN=false

usage() {
    cat <<'EOF'
Usage: ./scripts/install.sh [OPTIONS]

Build and verify Quick Notes, then upgrade in place. Existing data is preserved.

Options:
  -y, --yes         Accept installation prompts (never authorizes data deletion)
      --dry-run     Print the plan without changing anything
      --keep-data   Preserve user data (default, accepted for compatibility)
      --skip-tests  Skip workspace tests
      --no-install  Build and verify only, without sudo or dependency installation
      --deep-clean  Separate interactive reset of local Quick Notes data only
  -h, --help        Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -y|--yes)       ASSUME_YES=true ;;
        --dry-run)      DRY_RUN=true ;;
        --keep-data)    KEEP_DATA=true ;;
        --skip-tests)   SKIP_TESTS=true ;;
        --deep-clean)   DEEP_CLEAN=true ;;
        --no-install)   NO_INSTALL=true ;;
        -h|--help)      usage; exit 0 ;;
        *)
            echo "Unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done

STAGE="startup"
trap 'echo "Quick Notes failed during $STAGE (line $LINENO)." >&2' ERR

step() {
    STAGE="$1"
    printf '\n==> %s\n' "$STAGE"
}

fail() {
    echo "Quick Notes failed during $STAGE. $*" >&2
    exit 1
}

confirm() {
    local prompt="$1"
    if [[ "$ASSUME_YES" == true || "$DRY_RUN" == true ]]; then
        return 0
    fi
    local reply=""
    read -r -p "$prompt [y/N] " reply
    [[ "$reply" =~ ^[Yy]([Ee][Ss])?$ ]]
}

# Identify the native package manager.
OS_ID=""
OS_ID_LIKE=""
OS_PRETTY="Linux"

if [[ -r /etc/os-release ]]; then
    while IFS='=' read -r k v; do
        v="${v#\"}"; v="${v%\"}"
        v="${v#\'}"; v="${v%\'}"
        case "$k" in
            ID)          OS_ID="$v" ;;
            ID_LIKE)     OS_ID_LIKE="$v" ;;
            PRETTY_NAME) OS_PRETTY="$v" ;;
            NAME)        [[ "$OS_PRETTY" == "Linux" ]] && OS_PRETTY="$v" ;;
        esac
    done < /etc/os-release
fi

detect_ecosystem() {
    local tokens=" ${OS_ID,,} ${OS_ID_LIKE,,} "
    if [[ "$tokens" =~ \ (ubuntu|debian|linuxmint|pop|elementary|zorin|kali|parrot|raspbian)\  ]]; then
        echo "debian"; return
    fi
    if [[ "$tokens" =~ \ (fedora|rhel|centos|rocky|almalinux|nobara)\  ]]; then
        echo "fedora"; return
    fi
    if [[ "$tokens" =~ \ (opensuse|opensuse-tumbleweed|opensuse-leap|suse|sles)\  ]]; then
        echo "opensuse"; return
    fi
    if [[ "$tokens" =~ \ (arch|manjaro|endeavouros|garuda|cachyos|artix)\  ]]; then
        echo "arch"; return
    fi
    if command -v apt-get >/dev/null 2>&1; then echo "debian"; return; fi
    if command -v dnf >/dev/null 2>&1; then echo "fedora"; return; fi
    if command -v zypper >/dev/null 2>&1; then echo "opensuse"; return; fi
    if command -v pacman >/dev/null 2>&1; then echo "arch"; return; fi
    echo "unknown"
}

ECOSYSTEM="$(detect_ecosystem)"

# Never kill a running instance. It may have a dirty draft or a pending save.
require_closed() {
    local status=0
    pgrep -x quicknotes >/dev/null || status=$?
    if (( status == 0 )); then
        echo "Quit Quick Notes from its tray menu so it can save pending edits."
        if [[ "$ASSUME_YES" == true || ! -t 0 ]]; then
            fail "Quick Notes is still running."
        fi
        read -r -p "Press Enter after quitting. "
        pgrep -x quicknotes >/dev/null || status=$?
    fi
    (( status != 0 )) || fail "Quick Notes is still running."
    (( status == 1 )) || fail "Could not check running processes."
}

if [[ "$DEEP_CLEAN" == true ]]; then
    step "Local data reset"
    if [[ "$ASSUME_YES" == true || "$KEEP_DATA" == true || "$NO_INSTALL" == true ]]; then
        fail "Use --deep-clean separately, without --yes, --keep-data or --no-install."
    fi
    paths=("$DATA_DIR" "$CONFIG_DIR" "$CACHE_DIR" "$AUTOSTART_FILE" "$USER_DESKTOP_FILE")
    printf 'Permanently delete all notes, backups, media and settings under:\n'
    printf '  %s\n' "${paths[@]}"
    [[ "$DRY_RUN" == false ]] || exit 0
    [[ -t 0 ]] || fail "An interactive terminal is required."
    read -r -p "Type DELETE to confirm: " answer
    [[ "$answer" == DELETE ]] || { echo "Cancelled."; exit 0; }
    require_closed
    rm -rf -- "${paths[@]}"
    echo "Local data reset. Installed packages were left in place."
    exit 0
fi

step "Distribution and existing installation"
echo "$OS_PRETTY ($ECOSYSTEM)"
installed=""
case "$ECOSYSTEM" in
    debian)
        if [[ "$(dpkg-query -W -f='${Status}' notes-ui 2>/dev/null || true)" == "install ok installed" ]]; then
            installed=$(dpkg-query -W -f='${Version}' notes-ui)
        fi
        ;;
    fedora|opensuse)
        if ! installed=$(rpm -q --qf '%{VERSION}-%{RELEASE}' notes-ui 2>/dev/null); then
            installed=""
        fi
        ;;
    arch) installed=$(pacman -Q quicknotes 2>/dev/null || true) ;;
    *) installed=$(flatpak info --user --show-version "$APP_ID" 2>/dev/null || true) ;;
esac
echo "Installed version: ${installed:-none detected}"
if [[ -x "$USER_BIN" ]]; then
    echo "Warning: $USER_BIN may override the system launcher. It will be preserved."
fi

if [[ "$DRY_RUN" == true ]]; then
    [[ "$SKIP_TESTS" == true ]] || echo "[dry-run] cargo test --workspace --locked"
    echo "[dry-run] Build and verify a fresh $ECOSYSTEM package in an isolated directory."
    if [[ "$NO_INSTALL" == false ]]; then
        echo "[dry-run] Check that Quick Notes is closed, upgrade in place and verify the installation."
    fi
    exit 0
fi

step "Build dependencies"
ensure_tool() {
    local tool="$1"
    command -v "$tool" >/dev/null && return 0
    [[ "$NO_INSTALL" == false ]] || fail "Missing $tool. Install it before running --no-install."
    confirm "Install $tool using Cargo?" || fail "Missing $tool."
    cargo install "$tool" --locked
}

if [[ "$ECOSYSTEM" != unknown ]]; then
    command -v cargo >/dev/null || fail "Install Rust and Cargo first."
fi
case "$ECOSYSTEM" in
    debian)
        missing=()
        for pkg in build-essential pkg-config libgtk-4-dev libadwaita-1-dev libdbusmenu-gtk3-4 dpkg-dev; do
            if [[ "$(dpkg-query -W -f='${Status}' "$pkg" 2>/dev/null || true)" != "install ok installed" ]]; then
                missing+=("$pkg")
            fi
        done
        if (( ${#missing[@]} )); then
            [[ "$NO_INSTALL" == false ]] || fail "Missing build dependencies: ${missing[*]}"
            confirm "Install ${missing[*]} with APT?" || fail "Missing dependencies."
            sudo apt-get update
            sudo apt-get --no-remove install -y "${missing[@]}"
        fi
        ensure_tool cargo-deb
        ;;
    fedora|opensuse)
        if [[ "$NO_INSTALL" == false ]] && confirm "Install/verify RPM build dependencies?"; then
            if [[ "$ECOSYSTEM" == fedora ]]; then
                sudo dnf install -y gcc pkgconf-pkg-config gtk4-devel libadwaita-devel sqlite-devel libdbusmenu-gtk3
            else
                sudo zypper install -y gcc pkg-config gtk4-devel libadwaita-devel sqlite3-devel libdbusmenu-gtk3-4
            fi
        fi
        ensure_tool cargo-generate-rpm
        ;;
    arch)
        if [[ "$NO_INSTALL" == false ]] && confirm "Install/verify Pacman build dependencies?"; then
            sudo pacman -S --needed base-devel rust gtk4 libadwaita sqlite libdbusmenu-gtk3
        fi
        ;;
    *) command -v flatpak-builder >/dev/null || fail "Unsupported distribution. Install flatpak-builder." ;;
esac

if [[ "$ECOSYSTEM" != unknown ]]; then
    if [[ "$SKIP_TESTS" == false ]]; then
        step "Workspace tests"
        cargo test --workspace --locked
    fi
    step "Release build"
    pkg_id=$(cargo pkgid --locked -p notes-ui)
    version=${pkg_id##*#}
    version=${version##*@}
    [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Unexpected workspace version: $version"
    if command -v cargo-auditable >/dev/null; then
        cargo auditable build --release --locked -p notes-ui
    else
        cargo build --release --locked -p notes-ui
    fi
fi

step "Package build"
out="$ROOT_DIR/target/installer"
mkdir -p "$out"
stage=$(mktemp -d "$out/run.XXXXXXXX")
desktop="usr/share/applications/$APP_ID.desktop"
case "$ECOSYSTEM" in
    debian)
        arch=$(dpkg --print-architecture)
        revision="$version-1"
        artifact="$stage/notes-ui_${revision}_${arch}.deb"
        # cargo-deb clears older packages in its target/debian even with -o.
        # Give it a private target and the binary that was just built.
        install -Dm755 "${CARGO_TARGET_DIR:-target}/release/quicknotes" "$stage/release/quicknotes"
        CARGO_TARGET_DIR="$stage" cargo deb --locked -p notes-ui --no-build -o "$artifact"

        step "Debian package validation"
        [[ -s "$artifact" ]] || fail "No new Debian package."
        [[ "$(dpkg-deb -f "$artifact" Package)" == notes-ui ]] || fail "Wrong package name."
        [[ "$(dpkg-deb -f "$artifact" Version)" == "$revision" ]] || fail "Wrong package version."
        [[ "$(dpkg-deb -f "$artifact" Architecture)" == "$arch" ]] || fail "Wrong package architecture."
        dpkg-deb -x "$artifact" "$stage/check"
        [[ -x "$stage/check/usr/bin/quicknotes" && -s "$stage/check/$desktop" ]] || fail "Missing binary or launcher."
        # Keep only the artifact after validation. Both directories belong to this run.
        rm -rf -- "$stage/check" "$stage/release"
        if [[ -n "$installed" ]] && dpkg --compare-versions "$installed" gt "$revision"; then
            fail "Refusing to downgrade $installed to $revision."
        fi
        apt_args=(--no-remove install -y)
        if [[ "$installed" == "$revision" ]]; then
            apt_args+=(--reinstall)
        fi
        step "APT simulation"
        simulation=$(LC_ALL=C apt-get -s "${apt_args[@]}" "$artifact") || fail "APT could not resolve the package."
        printf '%s\n' "$simulation"
        if grep -Eq '^(Remv|Purg) ' <<< "$simulation"; then
            fail "APT proposed package removals."
        fi
        install_cmd=(sudo apt-get "${apt_args[@]}" "$artifact")
        ;;
    fedora|opensuse)
        artifact="$stage/notes-ui-$version.rpm"
        cargo generate-rpm -p crates/notes-ui -o "$artifact"
        step "RPM package validation"
        [[ -s "$artifact" ]] || fail "No new RPM package."
        [[ "$(rpm -qp --qf '%{NAME} %{VERSION} %{ARCH}' "$artifact")" == "notes-ui $version $(uname -m)" ]] ||
            fail "Unexpected RPM name, version or architecture."
        revision=$(rpm -qp --qf '%{VERSION}-%{RELEASE}' "$artifact")
        rpm -qpl "$artifact" >"$stage/files"
        grep -Fxq /usr/bin/quicknotes "$stage/files" || fail "Missing executable."
        grep -Fxq "/$desktop" "$stage/files" || fail "Missing launcher."
        if [[ "$ECOSYSTEM" == fedora ]]; then
            action=install
            if [[ "$installed" == "$revision" ]]; then action=reinstall; fi
            install_cmd=(sudo dnf "$action" -y "$artifact")
        else
            install_cmd=(sudo zypper install -y --allow-unsigned-rpm)
            if [[ "$installed" == "$revision" ]]; then install_cmd+=(--force); fi
            install_cmd+=("$artifact")
        fi
        ;;
    arch)
        # Package this checkout. The release PKGBUILD otherwise downloads the tagged source.
        src="$stage/src/Quick-Notes-$version"
        mkdir -p "$src"
        install -Dm755 "${CARGO_TARGET_DIR:-target}/release/quicknotes" "$src/target/release/quicknotes"
        cp -r data "$src/"
        sed -n '/^source=/,$!p; /^package()/,$p' packaging/arch/PKGBUILD >"$stage/PKGBUILD"
        (cd "$stage" && PKGDEST="$stage" makepkg --noextract)
        step "Arch package validation"
        packages=()
        for file in "$stage"/quicknotes-*.pkg.tar*; do
            [[ "$file" == *.sig ]] || packages+=("$file")
        done
        [[ ${#packages[@]} == 1 && -s "${packages[0]}" ]] || fail "Expected one new Arch package."
        artifact=${packages[0]}
        revision=$(pacman -Qp "$artifact")
        [[ "$revision" == "quicknotes $version-"* ]] || fail "Unexpected Arch package."
        pacman -Qqlp "$artifact" >"$stage/files"
        grep -Fxq /usr/bin/quicknotes "$stage/files" || fail "Missing executable."
        grep -Fxq "/$desktop" "$stage/files" || fail "Missing launcher."
        install_cmd=(sudo pacman -U)
        if [[ "$ASSUME_YES" == true ]]; then install_cmd+=(--noconfirm); fi
        install_cmd+=("$artifact")
        ;;
    *)
        artifact="$stage/app"
        flatpak-builder "$artifact" "data/$APP_ID.yml"
        [[ -x "$artifact/files/bin/quicknotes" && -s "$artifact/files/share/applications/$APP_ID.desktop" ]] ||
            fail "Flatpak build lacks the binary or launcher."
        install_cmd=(flatpak-builder --export-only --user --install "$artifact" "data/$APP_ID.yml")
        ;;
esac

echo "Verified package: $artifact"
if [[ "$NO_INSTALL" == true ]]; then
    echo "Build only. No installation requested."
    exit 0
fi

step "In-place installation"
if ! confirm "Install the verified package and preserve your notes?"; then
    echo "Installation cancelled. The package is available at $artifact"
    exit 0
fi
require_closed
if ! "${install_cmd[@]}"; then
    case "$ECOSYSTEM" in
        debian) dpkg-query -W notes-ui || true ;;
        fedora|opensuse) rpm -q notes-ui || true ;;
        arch) pacman -Q quicknotes || true ;;
        *) flatpak info --user "$APP_ID" || true ;;
    esac
    fail "Check package manager status before retrying. Package retained at $artifact"
fi

step "Installation verification"
case "$ECOSYSTEM" in
    debian)
        [[ "$(dpkg-query -W -f='${Status} ${Version}' notes-ui)" == "install ok installed $revision" ]] ||
            fail "The expected Debian version is not configured."
        ;;
    fedora|opensuse)
        [[ "$(rpm -q --qf '%{VERSION}-%{RELEASE}' notes-ui)" == "$revision" ]] || fail "RPM version mismatch."
        ;;
    arch) [[ "$(pacman -Q quicknotes)" == "$revision" ]] || fail "Pacman version mismatch." ;;
    *)
        flatpak info --user "$APP_ID" >/dev/null
        echo "Quick Notes is installed. Launch with flatpak run $APP_ID"
        exit 0
        ;;
esac
[[ -x /usr/bin/quicknotes && -s "/$desktop" ]] || fail "Missing system executable or launcher."
echo "Quick Notes is installed. Launch with /usr/bin/quicknotes"
