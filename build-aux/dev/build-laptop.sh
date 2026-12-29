#!/usr/bin/env bash
#
# Build the Devel Flatpak on the x86_64 laptop (ALT Atomic: read-only /usr, no
# root) and install it there for the user. Run from the Mac. The laptop does
# the compiling, niced, inside the GNOME 50 SDK sandbox.
#
# Usage:
#   build-aux/dev/build-laptop.sh            # sync + build + install + launchers
#                                            # (a few minutes when incremental)
#   build-aux/dev/build-laptop.sh sync       # copy the source tree to the laptop
#   build-aux/dev/build-laptop.sh build      # sync, then build and install the Flatpak
#   build-aux/dev/build-laptop.sh launchers  # (re)write the Demo launcher
#   build-aux/dev/build-laptop.sh smoke [OUT.png]
#                                            # start the demo in the laptop's session
#                                            # for ~20 s, take the automation
#                                            # screenshot, quit; prints the log
#   build-aux/dev/build-laptop.sh clean-cache  # drop the cargo cache (full rebuild next)
#   build-aux/dev/build-laptop.sh uninstall  # remove the app, launchers, build state
#                                            # and the source copy; user data stays
#
# How it is put together:
#   Mac --rsync--> laptop ~/git/paper-plane (a throwaway copy with its own local
#   git repository: the Devel profile asks git for a version suffix)
#   --flatpak-builder (org.flatpak.Builder, GNOME 50 SDK)--> user installation.
#
#   ~/git/paper-plane/build-aux/local.json   the manifest really built: generated
#       here from app.drey.PaperPlane.Devel.json on every build. Differences:
#       - no llvm20 SDK extension, no clang/mold linker (the extension cannot
#         be installed on that laptop); bindgen (rlottie-sys) gets libclang from
#         the PyPI "libclang" wheel, unpacked into /app/lib/libclang by a module
#         of its own and cleaned up, so it is not shipped
#       - the app module runs meson by hand with its cargo target dir and cargo
#         home on /run/ccache/pp, which flatpak-builder keeps between builds:
#         that is what makes rebuilds incremental
#       - the manifest's test run (cargo test, clippy, rustfmt) is skipped
#   ~/git/.pp-fb/state   flatpak-builder state: sources, the cached dependency
#       modules (rlottie, blueprint-compiler, patched GTK, TDLib, protobuf-c,
#       libshumate), ccache and the cargo cache (state/ccache/pp)
#   ~/git/.pp-fb/app     the build directory
#   Editing a dependency module in the manifest rebuilds it and all after it
#   (TDLib alone is about an hour at four jobs).
#
# On the laptop:
#   app.drey.PaperPlane.Devel   the Flatpak, user installation; "Paper Plane" in
#       the app grid, real login; data in ~/.var/app/app.drey.PaperPlane.Devel
#   ~/.local/share/applications/app.drey.PaperPlane.Devel.Demo.desktop
#       "Paper Plane (Demo)": PAPER_PLANE_DEMO=1 with its own data and cache in
#       ~/.var/app/app.drey.PaperPlane.Devel/demo, never the real account's
#       (set inside the sandbox: Flatpak ignores --env for the XDG directories)
#   Both share one application id, so only one of them runs at a time.
#   Automation artifacts (build-aux/dev-drive.sh): .../cache/automation for the
#   real one, .../demo/cache/automation for the demo.
#
# Environment:
#   LAPTOP_SSH  ssh destination (from build-aux/dev/devices.env, local)
#   PP_JOBS     cargo jobs (default 6); the C/C++ modules always get 4
#   PP_TG_API_ID, PP_TG_API_HASH
#               your own Telegram API credentials (https://my.telegram.org) for
#               -Dtg_api_id/-Dtg_api_hash. Without them the build has the
#               published TDLib sample id from meson_options.txt, and Telegram
#               answers a login with it with API_ID_PUBLISHED_FLOOD (seen for
#               the QR login). They end up in local.json on the laptop only
#   SMOKE_WAIT  seconds "smoke" lets the app run before the screenshot (default 20)

set -euo pipefail

SRC=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
_DEV_ENV="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/devices.env"
if [ -f "$_DEV_ENV" ]; then . "$_DEV_ENV"; fi
: "${LAPTOP_SSH:?set LAPTOP_SSH in build-aux/dev/devices.env}"
PP_JOBS="${PP_JOBS:-6}"
SMOKE_WAIT="${SMOKE_WAIT:-20}"
APP_ID=app.drey.PaperPlane.Devel
LIBCLANG_URL=https://files.pythonhosted.org/packages/1d/fc/716c1e62e512ef1c160e7984a73a5fc7df45166f2ff3f254e71c58076f7c/libclang-18.1.1-py2.py3-none-manylinux2010_x86_64.whl
LIBCLANG_SHA256=c533091d8a3bbf7460a00cb6c1a71da93bffe148f172c7d03b1c31fbf8aa2a0b

SSH=(ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=8 "$LAPTOP_SSH")
# Run a bash script from stdin on the laptop; arguments become $1... (ssh joins
# them with spaces: none may be empty or contain blanks).
laptop() { "${SSH[@]}" bash -s -- "$@"; }

do_sync() {
    rsync -a --delete \
        --exclude /_build --exclude /_inst --exclude /.git --exclude /docs/screens \
        --exclude /target --exclude /.cargo --exclude /_build_flatpak \
        --exclude /build-aux/dev/tg-api.env \
        --exclude /build-aux/local.json \
        -e "ssh -o BatchMode=yes" "$SRC/" "$LAPTOP_SSH:git/paper-plane/"
    laptop <<'EOF'
set -eu
cd ~/git/paper-plane
[ -d .git ] || git init -q
# local.json carries the Telegram api hash: never in a snapshot.
git rm -q --cached --ignore-unmatch build-aux/local.json
git add -A
git -c user.name=local -c user.email=local@localhost -c commit.gpgsign=false \
    commit -q -m "local snapshot" || true
echo "synced, snapshot $(git rev-list --count HEAD) $(git rev-parse --short HEAD)"
EOF
}

do_build() {
    # Own Telegram api credentials, kept only on the Mac (see build-phone.sh).
    if [ -f "$(dirname "$0")/tg-api.env" ]; then . "$(dirname "$0")/tg-api.env"; fi
    laptop "$PP_JOBS" "$LIBCLANG_URL" "$LIBCLANG_SHA256" \
        "${PP_TG_API_ID:--}" "${PP_TG_API_HASH:--}" <<'EOF'
set -eu
cd ~/git/paper-plane
python3 -I - "$@" <<'PY'
import json, sys
jobs, url, sha, api_id, api_hash = sys.argv[1:6]
m = json.load(open("build-aux/app.drey.PaperPlane.Devel.json"))
m["sdk-extensions"] = [e for e in m["sdk-extensions"] if "llvm" not in e]
m["build-options"]["append-path"] = "/usr/lib/sdk/rust-stable/bin:/app/bin"
m["build-options"]["env"] = {"CARGO_REGISTRIES_CRATES_IO_PROTOCOL": "sparse"}
app = m["modules"].pop()
assert app["name"] == "paper-plane", app["name"]
opts = " ".join(app.get("config-opts", []))
if api_id != "-" and api_hash != "-":
    opts += " -Dtg_api_id=%d -Dtg_api_hash=%s" % (int(api_id), api_hash)
m["modules"].append({
    "name": "libclang",
    "buildsystem": "simple",
    "build-commands": [
        "unzip -j libclang.zip '*/libclang.so' -d /app/lib/libclang"
    ],
    "cleanup": ["*"],
    "sources": [{"type": "file", "url": url, "sha256": sha,
                 "dest-filename": "libclang.zip"}],
})
m["modules"].append({
    "name": "paper-plane",
    "buildsystem": "simple",
    "build-options": {"env": {
        "LIBCLANG_PATH": "/app/lib/libclang",
        "CARGO_BUILD_JOBS": jobs,
        "CARGO_TERM_COLOR": "never",
    }},
    "build-commands": [
        # Cargo's output (<builddir>/src/debug) and cargo home live in the
        # builder's persistent cache; the libclang wheel has no compiler
        # headers of its own, gcc's stddef.h and friends do for a C header.
        "mkdir -p /run/ccache/pp/debug /run/ccache/pp/cargo-home _flatpak_build/src"
        " && ln -s /run/ccache/pp/debug _flatpak_build/src/debug"
        " && ln -s /run/ccache/pp/cargo-home _flatpak_build/cargo-home"
        " && meson setup _flatpak_build --prefix=/app --libdir=lib " + opts,
        "export BINDGEN_EXTRA_CLANG_ARGS=\"-isystem $(gcc -print-file-name=include)\""
        " && meson compile -C _flatpak_build",
        "meson install -C _flatpak_build --no-rebuild",
    ],
    "sources": app["sources"],
})
json.dump(m, open("build-aux/local.json", "w"), indent=2)
PY
S=$HOME/git/.pp-fb
# A failed build leaves its directory behind; a finished one does not.
rm -rf $S/state/build/paper-plane* $S/state/build/libclang*
nice -n 15 flatpak run --command=flatpak-builder org.flatpak.Builder --user --install \
    --ccache --jobs=4 --state-dir=$S/state --force-clean $S/app build-aux/local.json
# The builder is a Flatpak itself and writes its own /app/bin/flatpak into the
# exported launcher; installing again with the host's flatpak puts that right.
flatpak install --user --reinstall -y --noninteractive \
    "$(flatpak info --user -o app.drey.PaperPlane.Devel)" app.drey.PaperPlane.Devel >/dev/null
grep -q '^Exec=/usr/bin/flatpak ' \
    ~/.local/share/flatpak/exports/share/applications/app.drey.PaperPlane.Devel.desktop \
    || echo "WARNING: the exported launcher does not start /usr/bin/flatpak" >&2
flatpak info --user app.drey.PaperPlane.Devel | grep -E '^ *(Version|Commit|Installed|Date|Runtime):'
EOF
}

do_launchers() {
    laptop "$APP_ID" <<'EOF'
set -eu
APP_ID=$1
D=$HOME/.local/share/applications
DEMO=$HOME/.var/app/$APP_ID/demo
mkdir -p "$D" "$DEMO/data" "$DEMO/cache"
cat > "$D/$APP_ID.Demo.desktop" <<DESK
[Desktop Entry]
Name=Paper Plane (Demo)
Comment=Paper Plane with a made-up account, no network and no login
Type=Application
Exec=flatpak run --env=PAPER_PLANE_DEMO=1 --command=sh $APP_ID -c "XDG_DATA_HOME=$DEMO/data XDG_CACHE_HOME=$DEMO/cache exec paper-plane"
Terminal=false
Categories=GNOME;GTK;Chat;Network;InstantMessaging;
Icon=$APP_ID
StartupNotify=true
StartupWMClass=$APP_ID
X-Purism-FormFactor=Workstation;Mobile;
DESK
update-desktop-database "$D" 2>/dev/null || true
E=$HOME/.local/share/flatpak/exports/share
ls "$E/applications/$APP_ID.desktop" "$D/$APP_ID.Demo.desktop"
grep -E '^(Name|Exec|Icon)=' "$E/applications/$APP_ID.desktop"
ls "$E"/icons/hicolor/*/apps/$APP_ID* >/dev/null
EOF
}

do_smoke() {
    local out="${1:-$SRC/docs/screens/laptop/demo-smoke.png}"
    mkdir -p "$(dirname "$out")"
    laptop "$APP_ID" "$SMOKE_WAIT" <<'EOF'
APP_ID=$1; WAIT=$2
export XDG_RUNTIME_DIR=/run/user/$(id -u) WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-wayland-0}
export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
DEMO=$HOME/.var/app/$APP_ID/demo
L=$DEMO/smoke.log; shot=$DEMO/cache/automation/screenshot.png
mkdir -p "$DEMO/data" "$DEMO/cache"
if gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.NameHasOwner $APP_ID | grep -q true; then
    echo "Paper Plane ($APP_ID) is already running on the laptop; close it first"; exit 1
fi
rm -f "$shot" "$DEMO/cache/automation/chats.txt"
flatpak run --env=PAPER_PLANE_DEMO=1 --command=sh $APP_ID \
    -c "XDG_DATA_HOME=$DEMO/data XDG_CACHE_HOME=$DEMO/cache exec paper-plane" > "$L" 2>&1 &
sleep $((WAIT - 3))
act() { timeout 10 gdbus call --session --dest $APP_ID --object-path "/$(echo $APP_ID | tr . /)" \
    --method org.gtk.Actions.Activate "$1" "[]" "{}" >/dev/null; }
act auto-screenshot || echo "automation bridge not reachable"
sleep 3
flatpak ps --columns=application | grep -qx $APP_ID \
    && echo "still running after $WAIT s: yes" || echo "still running after $WAIT s: NO (exited)"
[ -f "$shot" ] && echo "screenshot: yes" || echo "screenshot: NO"
act auto-list-chats; sleep 1
echo "loaded chats: $(wc -l < "$DEMO/cache/automation/chats.txt" 2>/dev/null || echo none)"
act quit 2>/dev/null; sleep 2
flatpak kill $APP_ID 2>/dev/null && echo "had to kill it: the quit action left it running"
echo "--- app log ---"; cat "$L"
EOF
    "${SSH[@]}" "cat .var/app/$APP_ID/demo/cache/automation/screenshot.png" > "$out.tmp" \
        && [ -s "$out.tmp" ] && mv "$out.tmp" "$out" && echo "$out" || { rm -f "$out.tmp"; return 1; }
}

do_uninstall() {
    laptop "$APP_ID" <<'EOF'
APP_ID=$1
flatpak kill $APP_ID 2>/dev/null
flatpak uninstall --user -y $APP_ID $APP_ID.Debug 2>/dev/null
rm -f ~/.local/share/applications/$APP_ID.Demo.desktop
update-desktop-database ~/.local/share/applications 2>/dev/null
rm -rf ~/git/.pp-fb ~/git/paper-plane
echo "removed. User data is still in ~/.var/app/$APP_ID (rm -rf it to drop the login and the demo)."
EOF
}

cmd="${1:-all}"; shift || true
case "$cmd" in
    all)         do_sync; do_build; do_launchers ;;
    sync)        do_sync ;;
    build)       do_sync; do_build ;;
    launchers)   do_launchers ;;
    smoke)       do_smoke "$@" ;;
    clean-cache) laptop <<<'rm -rf ~/git/.pp-fb/state/ccache/pp; echo "cargo cache dropped"' ;;
    uninstall)   do_uninstall ;;
    *) sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
