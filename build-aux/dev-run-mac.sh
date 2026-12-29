#!/usr/bin/env bash
#
# Run the locally installed Devel build on macOS with its own D-Bus session
# and isolated XDG directories, so test-DC data never mixes with real data.
# macOS has no session bus by default, and the automation bridge
# (src/automation.rs) is only reachable over one.
#
# Usage:
#   build-aux/dev-run-mac.sh start     # start bus + app, print env file path
#   build-aux/dev-run-mac.sh stop      # stop the app and the bus started here
#   source "$PP_DEV_ROOT/env"          # then use build-aux/dev-drive.sh
#
# Environment:
#   PP_DEV_ROOT  state directory (default /tmp/pp-dev)
#   PP_DEPS      prefix with tdjson and rlottie (default ~/.local/pp-deps)

set -euo pipefail

SRC=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
ROOT="${PP_DEV_ROOT:-/tmp/pp-dev}"
DEPS="${PP_DEPS:-$HOME/.local/pp-deps}"
INST="$SRC/_inst"

case "${1:-start}" in
    start)
        mkdir -p "$ROOT"/{data,cache,config,run}
        # The stock session.conf listens on a launchd socket; give an explicit one.
        addr=$(dbus-daemon --session --fork --address="unix:path=$ROOT/run/bus" \
            --print-address=1 --print-pid=3 \
            3>"$ROOT/bus.pid" | head -n1)
        cat >"$ROOT/env" <<ENV
export DBUS_SESSION_BUS_ADDRESS='$addr'
export XDG_DATA_HOME='$ROOT/data'
export XDG_CACHE_HOME='$ROOT/cache'
export XDG_CONFIG_HOME='$ROOT/config'
export XDG_DATA_DIRS='$INST/share:/opt/homebrew/share'
export GSETTINGS_SCHEMA_DIR='$INST/share/glib-2.0/schemas'
export DYLD_FALLBACK_LIBRARY_PATH='$DEPS/lib:/opt/homebrew/lib'
export CACHE_DIR='$ROOT/cache/automation'
ENV
        # shellcheck disable=SC1091
        source "$ROOT/env"
        # No nohup: /usr/bin/nohup is SIP-protected and would strip DYLD_*.
        "$INST/bin/paper-plane" >"$ROOT/app.log" 2>&1 &
        echo $! >"$ROOT/app.pid"
        disown
        echo "$ROOT/env"
        ;;
    stop)
        for f in app.pid bus.pid; do
            [[ -f "$ROOT/$f" ]] && kill "$(cat "$ROOT/$f")" 2>/dev/null || true
            rm -f "$ROOT/$f"
        done
        ;;
    *)
        echo "usage: $0 start|stop" >&2
        exit 2
        ;;
esac
