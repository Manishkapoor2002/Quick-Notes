#!/usr/bin/env bash
set -euo pipefail

# Quick Notes — Fully Automated Cross-Distribution Installer
# Workflow:
#   1. Check for existing installation
#   2. Prompt to deep-clean existing installation (or abort cleanly on "No")
#   3. Detect Linux distribution and version
#   4. Build native package for the detected distribution
#   5. Install the newly built package automatically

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

usage() {
    cat <<'EOF'
Usage: ./scripts/install.sh [OPTIONS]

Automated cross-distribution installer for Quick Notes:
  1. Checks for an existing installation.
  2. Prompts to deep-clean the existing install (exits cleanly if you choose No).
  3. Detects your Linux distribution and version.
  4. Builds the native package for your distribution.
  5. Installs the newly built package automatically.

Options:
  -y, --yes         Proceed without interactive confirmation prompts
      --dry-run     Inspect and print actions without making any changes
      --keep-data   Preserve notes/backups under ~/.local/share/quicknotes during clean
      --skip-tests  Skip running `cargo test --workspace --locked`
      --no-install  Build the package only; skip installing it
  -h, --help        Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -y|--yes)       ASSUME_YES=true ;;
        --dry-run)      DRY_RUN=true ;;
        --keep-data)    KEEP_DATA=true ;;
        --skip-tests)   SKIP_TESTS=true ;;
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

step() {
    echo ""
    echo "================================================================"
    echo "  $1"
    echo "================================================================"
}

run_cmd() {
    if [[ "$DRY_RUN" == true ]]; then
        echo "[dry-run] $*"
    else
        echo "==> $*"
        "$@"
    fi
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

# ── Detect Linux distribution first (used by both clean & build stages) ──────
OS_ID=""
OS_ID_LIKE=""
OS_PRETTY="Linux"
OS_VERSION=""

if [[ -r /etc/os-release ]]; then
    while IFS='=' read -r k v; do
        v="${v#\"}"; v="${v%\"}"
        v="${v#\'}"; v="${v%\'}"
        case "$k" in
            ID)          OS_ID="$v" ;;
            ID_LIKE)     OS_ID_LIKE="$v" ;;
            PRETTY_NAME) OS_PRETTY="$v" ;;
            NAME)        [[ "$OS_PRETTY" == "Linux" ]] && OS_PRETTY="$v" ;;
            VERSION_ID)  OS_VERSION="$v" ;;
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

# ── Stage 1: Check Existing Installation ─────────────────────────────────────
step "1/5  Checking for existing Quick Notes installation"

FOUND_ANY=false
FOUND_DEB=false
FOUND_RPM_NAME=""
FOUND_PACMAN=false
FOUND_FLATPAK=false
FOUND_BIN=""
FOUND_RESIDUALS=()

if command -v dpkg-query >/dev/null 2>&1 && dpkg-query -W -f='${Status}' notes-ui 2>/dev/null | grep -q "install ok installed"; then
    VER="$(dpkg-query -W -f='${Version}' notes-ui 2>/dev/null || echo unknown)"
    echo "  • APT package found: notes-ui ($VER)"
    FOUND_DEB=true
    FOUND_ANY=true
fi

if command -v rpm >/dev/null 2>&1; then
    for pkg in quicknotes notes-ui; do
        if rpm -q "$pkg" >/dev/null 2>&1; then
            VER="$(rpm -q "$pkg" 2>/dev/null || echo unknown)"
            echo "  • RPM package found: $VER"
            FOUND_RPM_NAME="$pkg"
            FOUND_ANY=true
            break
        fi
    done
fi

if command -v pacman >/dev/null 2>&1 && pacman -Qi quicknotes >/dev/null 2>&1; then
    VER="$(pacman -Q quicknotes 2>/dev/null || echo unknown)"
    echo "  • Pacman package found: $VER"
    FOUND_PACMAN=true
    FOUND_ANY=true
fi

if command -v flatpak >/dev/null 2>&1 && flatpak info "$APP_ID" >/dev/null 2>&1; then
    echo "  • Flatpak app found: $APP_ID"
    FOUND_FLATPAK=true
    FOUND_ANY=true
fi

if command -v quicknotes >/dev/null 2>&1; then
    FOUND_BIN="$(command -v quicknotes)"
    echo "  • Binary found: $FOUND_BIN"
    FOUND_ANY=true
elif [[ -x "$USER_BIN" ]]; then
    FOUND_BIN="$USER_BIN"
    echo "  • User binary found: $FOUND_BIN"
    FOUND_ANY=true
fi

for path in "$DATA_DIR" "$CONFIG_DIR" "$CACHE_DIR" "$AUTOSTART_FILE" "$USER_DESKTOP_FILE"; do
    if [[ -e "$path" ]]; then
        echo "  • Residual path found: $path"
        FOUND_RESIDUALS+=("$path")
        FOUND_ANY=true
    fi
done

if pgrep -x quicknotes >/dev/null 2>&1; then
    echo "  • Running process detected: quicknotes"
    FOUND_ANY=true
fi

# ── Stage 2: Handle Existing Installation (Deep Clean or Abort) ──────────────
if [[ "$FOUND_ANY" == true ]]; then
    step "2/5  Existing installation detected"
    if [[ "$DRY_RUN" == true ]]; then
        echo "  Options (interactive):"
        echo "    1) Remove Current Version Only (keep notes, settings, configs)"
        echo "    2) Remove Everything — Deep Clean (delete notes, configs, cache, residuals)"
        echo "    3) Cancel (make no changes)"
        if [[ "$KEEP_DATA" == true ]]; then
            CLEAN_MODE="app-only"
            echo "[dry-run] Selected mode: 1) Remove Current Version Only (--keep-data)"
        else
            CLEAN_MODE="deep"
            echo "[dry-run] Showing deep-clean commands (user data is never deleted without explicit choice)."
        fi
    elif [[ "$ASSUME_YES" == true ]]; then
        if [[ "$KEEP_DATA" == true ]]; then
            CLEAN_MODE="app-only"
        else
            # Never destructively delete user data in non-interactive mode without explicit flag
            CLEAN_MODE="app-only"
            echo "  Non-interactive mode (-y): defaulting to 'Remove Current Version Only' (preserving user data)."
        fi
    else
        echo ""
        echo "  Choose how to handle the existing installation:"
        echo "    1) Remove Current Version Only  — preserve all notes, settings, configs & backups"
        echo "    2) Remove Everything (Deep Clean) — delete app + ALL notes, configs, cache & residuals"
        echo "    3) Cancel — stop installation without making any changes"
        echo ""
        choice=""
        read -r -p "  Enter choice [1/2/3]: " choice
        case "$choice" in
            1)
                CLEAN_MODE="app-only"
                echo "==> Selected: Remove Current Version Only (user data will be preserved)."
                ;;
            2)
                echo ""
                echo "  WARNING: Deep Clean will PERMANENTLY DELETE all saved notes, backups,"
                echo "           configurations, settings, cache, and residual files."
                if ! confirm "  Are you absolutely sure you want to delete ALL Quick Notes data?"; then
                    echo "Installation cancelled by user. No changes were made."
                    exit 0
                fi
                CLEAN_MODE="deep"
                echo "==> Selected: Remove Everything (Deep Clean)."
                ;;
            3|*)
                echo "Installation cancelled by user. No changes were made."
                exit 0
                ;;
        esac
    fi

    # Stop running app cleanly before removing files
    if pgrep -x quicknotes >/dev/null 2>&1; then
        run_cmd pkill -x quicknotes || true
    fi

    # Remove installed packages (without unrelated autoremove)
    if [[ "$FOUND_DEB" == true ]]; then
        if [[ "$CLEAN_MODE" == "deep" ]]; then
            run_cmd sudo apt-get purge -y notes-ui
        else
            run_cmd sudo apt-get remove -y notes-ui
        fi
    fi
    if [[ -n "$FOUND_RPM_NAME" ]]; then
        if [[ "$ECOSYSTEM" == "opensuse" ]] && command -v zypper >/dev/null 2>&1; then
            run_cmd sudo zypper remove -y "$FOUND_RPM_NAME"
        elif command -v dnf >/dev/null 2>&1; then
            run_cmd sudo dnf remove -y "$FOUND_RPM_NAME"
        else
            run_cmd sudo rpm -e "$FOUND_RPM_NAME"
        fi
    fi
    if [[ "$FOUND_PACMAN" == true ]]; then
        run_cmd sudo pacman -R --noconfirm quicknotes
    fi
    if [[ "$FOUND_FLATPAK" == true ]]; then
        if [[ "$CLEAN_MODE" == "deep" ]]; then
            run_cmd flatpak uninstall -y --delete-data "$APP_ID"
        else
            run_cmd flatpak uninstall -y "$APP_ID"
        fi
    fi

    # Remove unmanaged local binary if still present
    if [[ -n "$FOUND_BIN" && "$FOUND_BIN" == "$USER_BIN" ]]; then
        run_cmd rm -f "$USER_BIN"
    fi

    # Delete data/config/cache/residuals ONLY when user explicitly chose Deep Clean
    if [[ "$CLEAN_MODE" == "deep" ]]; then
        for path in "${FOUND_RESIDUALS[@]}"; do
            run_cmd rm -rf "$path"
        done
        echo "==> Deep clean complete (application and all user data removed)."
    else
        echo "==> Current version removed. All user notes, settings, and configs were preserved."
    fi
else
    step "2/5  No existing installation found — proceeding with fresh install"
fi

# ── Stage 3: Detect Linux Distribution & Version ─────────────────────────────
step "3/5  Detecting Linux distribution and version"
echo "  • Distribution : $OS_PRETTY"
echo "  • ID / Like    : ${OS_ID:-unknown} / ${OS_ID_LIKE:-none}"
echo "  • Version      : ${OS_VERSION:-rolling / unspecified}"
echo "  • Ecosystem    : $ECOSYSTEM"

ensure_rust() {
    if ! command -v cargo >/dev/null 2>&1; then
        echo "ERROR: Rust toolchain (cargo) is not installed." >&2
        echo "Install it via: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
        if [[ "$DRY_RUN" == true ]]; then
            echo "[dry-run] Would require Rust toolchain before building."
            return 0
        fi
        exit 1
    fi
    echo "  • Rust         : $(cargo --version)"
}

build_release_binary() {
    if [[ "$SKIP_TESTS" == false ]]; then
        run_cmd cargo test --workspace --locked
    fi
    if command -v cargo-auditable >/dev/null 2>&1; then
        run_cmd cargo auditable build --release --locked -p notes-ui
    else
        run_cmd cargo build --release --locked -p notes-ui
    fi
}

# ── Stages 4 & 5: Build & Install for Detected Ecosystem ─────────────────────
case "$ECOSYSTEM" in
    debian)
        DEPS=(build-essential pkg-config libgtk-4-dev libadwaita-1-dev libdbusmenu-gtk3-4)
        step "4/5  Building .deb package (Ubuntu / Debian / Linux Mint)"
        MISSING_DEPS=()
        for pkg in "${DEPS[@]}"; do
            if ! dpkg-query -W -f='${Status}' "$pkg" 2>/dev/null | grep -q "install ok installed"; then
                MISSING_DEPS+=("$pkg")
            fi
        done
        if [[ ${#MISSING_DEPS[@]} -eq 0 ]]; then
            echo "  • All APT build & runtime dependencies are already installed."
        else
            echo "  • Missing APT packages: ${MISSING_DEPS[*]}"
            if confirm "Install missing APT build dependencies with sudo?"; then
                if [[ "$DRY_RUN" == true ]]; then
                    echo "[dry-run] sudo apt-get update"
                else
                    echo "==> sudo apt-get update"
                    sudo apt-get update || echo "WARNING: Some unrelated APT repositories failed to update; continuing..."
                fi
                run_cmd sudo apt-get install -y "${MISSING_DEPS[@]}"
            fi
        fi
        ensure_rust
        if ! command -v cargo-deb >/dev/null 2>&1; then
            echo "==> Installing cargo-deb..."
            run_cmd cargo install cargo-deb --locked
        fi
        build_release_binary
        run_cmd cargo deb -p notes-ui --no-build

        step "5/5  Installing .deb package"
        if [[ "$NO_INSTALL" == true ]]; then
            echo "==> Skipping install (--no-install). Package: target/debian/"
            exit 0
        fi
        if [[ "$DRY_RUN" == true ]]; then
            echo "[dry-run] sudo apt-get install -y ./target/debian/notes-ui_*.deb"
        else
            DEB_FILE="$(ls -1t "$ROOT_DIR"/target/debian/notes-ui_*.deb 2>/dev/null | head -n 1 || true)"
            if [[ -z "$DEB_FILE" ]]; then
                echo "ERROR: No .deb artifact found in target/debian/." >&2
                exit 1
            fi
            run_cmd sudo apt-get install -y "$DEB_FILE"
        fi
        ;;

    fedora)
        DEPS=(gcc pkgconf-pkg-config gtk4-devel libadwaita-devel sqlite-devel libdbusmenu-gtk3)
        step "4/5  Building .rpm package (Fedora / RHEL family)"
        echo "  • Build & runtime dependencies: ${DEPS[*]}"
        if confirm "Install/verify DNF build dependencies with sudo?"; then
            run_cmd sudo dnf install -y "${DEPS[@]}"
        fi
        ensure_rust
        if ! command -v cargo-generate-rpm >/dev/null 2>&1; then
            echo "==> Installing cargo-generate-rpm..."
            run_cmd cargo install cargo-generate-rpm --locked
        fi
        build_release_binary
        run_cmd cargo generate-rpm -p crates/notes-ui

        step "5/5  Installing .rpm package"
        if [[ "$NO_INSTALL" == true ]]; then
            echo "==> Skipping install (--no-install). Package: target/generate-rpm/"
            exit 0
        fi
        if [[ "$DRY_RUN" == true ]]; then
            echo "[dry-run] sudo dnf install -y ./target/generate-rpm/*.rpm"
        else
            RPM_FILE="$(ls -1t "$ROOT_DIR"/target/generate-rpm/*.rpm 2>/dev/null | head -n 1 || true)"
            if [[ -z "$RPM_FILE" ]]; then
                echo "ERROR: No .rpm artifact found in target/generate-rpm/." >&2
                exit 1
            fi
            run_cmd sudo dnf install -y "$RPM_FILE"
        fi
        ;;

    opensuse)
        DEPS=(gcc pkg-config gtk4-devel libadwaita-devel sqlite3-devel libdbusmenu-gtk3-4)
        step "4/5  Building .rpm package (openSUSE)"
        echo "  • Build & runtime dependencies: ${DEPS[*]}"
        if confirm "Install/verify Zypper build dependencies with sudo?"; then
            run_cmd sudo zypper install -y "${DEPS[@]}"
        fi
        ensure_rust
        if ! command -v cargo-generate-rpm >/dev/null 2>&1; then
            echo "==> Installing cargo-generate-rpm..."
            run_cmd cargo install cargo-generate-rpm --locked
        fi
        build_release_binary
        run_cmd cargo generate-rpm -p crates/notes-ui

        step "5/5  Installing .rpm package"
        if [[ "$NO_INSTALL" == true ]]; then
            echo "==> Skipping install (--no-install). Package: target/generate-rpm/"
            exit 0
        fi
        if [[ "$DRY_RUN" == true ]]; then
            echo "[dry-run] sudo zypper install -y --allow-unsigned-rpm ./target/generate-rpm/*.rpm"
        else
            RPM_FILE="$(ls -1t "$ROOT_DIR"/target/generate-rpm/*.rpm 2>/dev/null | head -n 1 || true)"
            if [[ -z "$RPM_FILE" ]]; then
                echo "ERROR: No .rpm artifact found in target/generate-rpm/." >&2
                exit 1
            fi
            run_cmd sudo zypper install -y --allow-unsigned-rpm "$RPM_FILE"
        fi
        ;;

    arch)
        DEPS=(base-devel rust gtk4 libadwaita sqlite libdbusmenu-gtk3)
        step "4/5  Building Arch package via PKGBUILD"
        echo "  • Build & runtime dependencies: ${DEPS[*]}"
        if confirm "Install/verify Pacman build dependencies with sudo?"; then
            run_cmd sudo pacman -S --needed "${DEPS[@]}"
        fi
        if [[ "$NO_INSTALL" == true ]]; then
            run_cmd bash -c "cd '$ROOT_DIR/packaging/arch' && makepkg -s"
        else
            step "5/5  Building & installing Arch package with makepkg -si"
            run_cmd bash -c "cd '$ROOT_DIR/packaging/arch' && makepkg -si"
        fi
        ;;

    *)
        step "4/5  Unrecognized distribution — attempting Flatpak fallback"
        if command -v flatpak-builder >/dev/null 2>&1; then
            step "5/5  Building & installing Flatpak bundle"
            run_cmd flatpak-builder --user --install --force-clean build-dir "data/${APP_ID}.yml"
        else
            echo "ERROR: Unsupported/unrecognized distribution and flatpak-builder is not installed." >&2
            echo "Install flatpak-builder (or Rust + GTK 4.18 / Libadwaita 1.7 dev libraries) and retry." >&2
            exit 1
        fi
        ;;
esac

echo ""
echo "================================================================"
echo "  Quick Notes is installed and ready!"
echo "  Launch with: quicknotes"
echo "================================================================"
