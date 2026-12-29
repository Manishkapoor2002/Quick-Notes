#!/usr/bin/env bash
# Exercise the installer in a disposable checkout. No host package or process actions.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/home" XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export XDG_CACHE_HOME="$tmp/cache" CALLS="$tmp/calls" SYSTEM="$tmp/system"
mkdir -p "$tmp/bin" "$tmp/scripts" "$tmp/target/debian" "$tmp/target/release" \
    "$XDG_DATA_HOME/quicknotes" "$HOME" "$SYSTEM"
mkdir -p "$tmp/packaging/arch"
cp packaging/arch/PKGBUILD "$tmp/packaging/arch/"
cp -r data "$tmp/"
printf 'ID=ubuntu\n' > "$tmp/os-release"
echo original > "$XDG_DATA_HOME/quicknotes/notes.db"
echo old > "$tmp/target/debian/notes-ui_0.9.0-1_amd64.deb"
echo binary > "$tmp/target/release/quicknotes"
# Redirect only the OS probe and post-install filesystem verification.
sed -e "s|/etc/os-release|$tmp/os-release|g" \
    -e 's|-x /usr/bin/quicknotes|-x "$SYSTEM/usr/bin/quicknotes"|' \
    -e 's|-s "/$desktop"|-s "$SYSTEM/$desktop"|' scripts/install.sh > "$tmp/scripts/install.sh"
cat > "$tmp/bin/stub" <<'STUB'
#!/usr/bin/env bash
set -eu
tool=${0##*/}
echo "$tool $*" >> "$CALLS"
case "$tool" in
    dpkg-query)
        if [[ "$*" != *notes-ui* ]]; then
            [[ "$CASE" != missing-deps ]] || exit 1
            echo "install ok installed"
        elif [[ "$*" == *'Status} $'* ]]; then
            [[ "$CASE" != bad-status ]] || exit 1
            echo "install ok installed 1.2.1-1"
        elif [[ "$CASE" == fresh ]]; then
            exit 1
        elif [[ "$*" == *Status* ]]; then
            echo "install ok installed"
        elif [[ "$CASE" == same ]]; then
            echo 1.2.1-1
        elif [[ "$CASE" == newer ]]; then
            echo 2.0.0-1
        else
            echo 1.1.0-1
        fi ;;
    cargo)
        case "$1" in
            test) [[ "$CASE" != tests ]] ;;
            pkgid) echo 'path+file:///fixture/notes-ui#1.2.1' ;;
            auditable|build) [[ "$CASE" != build ]] ;;
            deb)
                [[ "$CASE" != package ]] || exit 1
                [[ "$CASE" != stale ]] || exit 0
                [[ "${!#}" == "$CARGO_TARGET_DIR"/*.deb ]]
                echo fresh > "${!#}" ;;
            generate-rpm) echo rpm > "${!#}" ;;
            *) exit 2 ;;
        esac ;;
    rpm)
        case "$1" in
            -q) exit 1 ;;
            -qp)
                if [[ "$*" == *ARCH* ]]; then
                    echo "notes-ui 1.2.1 $(uname -m)"
                else
                    echo 1.2.1-1
                fi ;;
            -qpl) printf '/usr/bin/quicknotes\n/usr/share/applications/io.github.quicknotes.QuickNotes.desktop\n' ;;
            *) exit 2 ;;
        esac ;;
    makepkg)
        [[ "$1" == --noextract && -x src/Quick-Notes-1.2.1/target/release/quicknotes ]]
        grep -q '^package()' PKGBUILD
        if grep -q '^source=' PKGBUILD; then exit 1; fi
        echo archive > "$PKGDEST/quicknotes-1.2.1-1-x86_64.pkg.tar.zst" ;;
    pacman)
        case "$1" in
            -Q) exit 1 ;;
            -Qp) echo "quicknotes 1.2.1-1" ;;
            -Qqlp) printf '/usr/bin/quicknotes\n/usr/share/applications/io.github.quicknotes.QuickNotes.desktop\n' ;;
            *) exit 2 ;;
        esac ;;
    dpkg-deb)
        [[ "$(cat "$2")" == fresh ]]
        if [[ "$1" == -x ]]; then
            mkdir -p "$3/usr/bin" "$3/usr/share/applications"
            cp target/release/quicknotes "$3/usr/bin/quicknotes"
            if [[ "$CASE" != bad-binary ]]; then chmod +x "$3/usr/bin/quicknotes"; fi
            if [[ "$CASE" != bad-launcher ]]; then
                echo desktop > "$3/usr/share/applications/io.github.quicknotes.QuickNotes.desktop"
            fi
            exit 0
        fi
        case "$3" in
            Package) if [[ "$CASE" == bad-name ]]; then echo other; else echo notes-ui; fi ;;
            Architecture) if [[ "$CASE" == bad-arch ]]; then echo other; else dpkg --print-architecture; fi ;;
            Version) if [[ "$CASE" == bad-version ]]; then echo 0; else echo 1.2.1-1; fi ;;
        esac ;;
    apt-get)
        [[ "$1" == -s && "$*" == *--no-remove* && "$(cat "${!#}")" == fresh ]]
        [[ "$CASE" != simulation ]] || exit 1
        if [[ "$CASE" == removals ]]; then echo "Remv notes-ui"; fi ;;
    pgrep) [[ "$CASE" == running ]] ;;
    sudo)
        [[ "$1" == apt-get && "$*" == *--no-remove* && "$*" == *install* ]]
        [[ "$CASE" != apt-failed ]] || exit 1
        [[ "$(cat "${!#}")" == fresh ]]
        mkdir -p "$SYSTEM/usr/bin" "$SYSTEM/usr/share/applications"
        install -m755 target/release/quicknotes "$SYSTEM/usr/bin/quicknotes"
        echo desktop > "$SYSTEM/usr/share/applications/io.github.quicknotes.QuickNotes.desktop" ;;
    *) exit 9 ;;
esac
STUB
chmod +x "$tmp/bin/stub"
for tool in dpkg-query dpkg-deb cargo cargo-deb cargo-auditable cargo-generate-rpm rpm makepkg pacman apt-get pgrep pkill sudo flatpak; do
    ln -s stub "$tmp/bin/$tool"
done

run_case() {
    local name=$1 expected=$2 rc=0
    shift 2
    : > "$CALLS"
    CASE="$name" PATH="$tmp/bin:$PATH" bash "$tmp/scripts/install.sh" "$@" >"$tmp/log" 2>&1 || rc=$?
    if [[ "$expected" == pass && "$rc" != 0 || "$expected" == fail && "$rc" == 0 ]]; then
        cat "$tmp/log" "$CALLS" >&2
        echo "Unexpected result for $name ($rc)" >&2
        exit 1
    fi
    [[ "$(cat "$XDG_DATA_HOME/quicknotes/notes.db")" == original ]]
    [[ "$(cat "$tmp/target/debian/"*.deb)" == old ]]
    if grep -Eq '^pkill | (purge|remove|uninstall) ' "$CALLS"; then exit 1; fi
    case "$name" in
        fresh|upgrade|same)
            grep -q 'Quick Notes is installed' "$tmp/log"
            grep -q '^sudo apt-get --no-remove install ' "$CALLS"
            if [[ "$name" == same ]]; then grep -q '^sudo .*--reinstall' "$CALLS"; fi ;;
        apt-failed|bad-status)
            grep -q '^sudo apt-get ' "$CALLS"
            if grep -q 'Quick Notes is installed' "$tmp/log"; then exit 1; fi ;;
        *)
            if grep -q '^sudo ' "$CALLS" || grep -q 'Quick Notes is installed' "$tmp/log"; then exit 1; fi ;;
    esac
    if [[ "$expected" == fail && "$name" != apt-failed && "$name" != bad-status && "$name" != running ]]; then
        if grep -q '^pgrep ' "$CALLS"; then exit 1; fi
    fi
    if [[ "$name" == dry ]]; then
        if grep -Eq '^(cargo|apt-get|pgrep) ' "$CALLS"; then exit 1; fi
    elif [[ "$name" == build-only ]]; then
        grep -q '^apt-get -s ' "$CALLS"
        if grep -q '^pgrep ' "$CALLS"; then exit 1; fi
    fi
    echo "PASS $name"
}

run_case dry pass --dry-run
run_case build-only pass --no-install
run_case missing-deps fail --no-install
run_case reset fail --deep-clean --yes
for failure in tests build package stale bad-name bad-version bad-arch bad-binary bad-launcher \
               simulation removals newer running apt-failed bad-status; do
    run_case "$failure" fail --yes
done
for mode in fresh upgrade same; do run_case "$mode" pass --yes; done
for distro in fedora opensuse arch; do
    echo "ID=$distro" > "$tmp/os-release"
    run_case "$distro" pass --no-install
    grep -q 'Verified package:' "$tmp/log"
    if grep -q '^pgrep ' "$CALLS"; then exit 1; fi
done
