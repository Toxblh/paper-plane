#!/usr/bin/env bash
# Fast compile check against the native macOS dependency prefix.
# Usage: build-aux/dev/check.sh [check|clippy|test|build] [extra cargo args]
set -euo pipefail
SRC=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
DEPS="${PP_DEPS:-$HOME/.local/pp-deps}"
export PKG_CONFIG_PATH="$DEPS/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LIBRARY_PATH="$DEPS/lib"
export DYLD_FALLBACK_LIBRARY_PATH="$DEPS/lib:/opt/homebrew/lib"
export PAPER_PLANE_CONFIG_RS="$SRC/_build/src/config.rs"
cmd="${1:-check}"; shift || true
case "$cmd" in
    clippy) set -- "$@" -- -D warnings ;;
esac
exec cargo "$cmd" --manifest-path "$SRC/Cargo.toml" --target-dir "$SRC/_build/src" "$@"
