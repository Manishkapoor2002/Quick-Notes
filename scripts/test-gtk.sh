#!/usr/bin/env bash
# Use a private display and disposable XDG directories, including on desktop hosts.
set -euo pipefail
cd "$(dirname "$0")/.."
runtime=$(mktemp -d)
server=""
cleanup() {
    if [[ -n "$server" ]]; then
        kill "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    rm -rf -- "$runtime"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$runtime" XDG_CONFIG_HOME="$runtime/config"
export XDG_CACHE_HOME="$runtime/cache" XDG_DATA_HOME="$runtime/data"
export GDK_BACKEND=broadway BROADWAY_DISPLAY=:0 GSK_RENDERER=cairo GTK_A11Y=none
export QUICKNOTES_REQUIRE_DISPLAY=1
gtk4-broadwayd --unixsocket="$runtime/http" "$BROADWAY_DISPLAY" &
server=$!
for _ in {1..100}; do
    kill -0 "$server"
    [[ -S "$runtime/http" ]] && break
    sleep 0.05
done
[[ -S "$runtime/http" ]] || { echo "GTK display did not start" >&2; exit 1; }

cargo test --workspace --locked
cargo test --workspace --locked -- --test-threads=1
cargo test -p notes-ui --locked hub::hub_lock_sync_and_restore -- --ignored --exact
cargo test -p notes-ui --locked block_move::tests::reorder -- --ignored --exact
