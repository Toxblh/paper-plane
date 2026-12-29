#!/usr/bin/env bash
#
# Build the Devel profile for an aarch64 ALT Linux phone and install it there.
# Run from the Mac. Nothing is compiled on the phone and nothing there needs
# root: the app lives in ~/.local/opt/paper-plane with its own libtdjson and
# librlottie, GTK/libadwaita/libshumate come from the phone's distro.
#
# Usage:
#   build-aux/dev/build-phone.sh            # sync + build + deploy (minutes when incremental)
#   build-aux/dev/build-phone.sh sync       # copy the source tree into the VM
#   build-aux/dev/build-phone.sh build      # sync, then build and install into the prefix
#   build-aux/dev/build-phone.sh deploy     # copy the prefix to the phone, write launchers
#   build-aux/dev/build-phone.sh smoke [OUT.png]
#                                           # start the demo on the phone for ~15 s, take the
#                                           # automation screenshot, quit; prints the log.
#                                           # The phone sleeps with its screen off, so this
#                                           # can take many minutes: unlock it first
#   build-aux/dev/build-phone.sh shell      # a shell in the build container
#   build-aux/dev/build-phone.sh bootstrap  # once: create the container, build TDLib and rlottie
#
# How it is put together:
#   Mac  --rsync-->  Lima VM ($VM, ~/pp-build)  --podman-->  container "$CTR"
#   (ALT Sisyphus, the phone's distro, so the binary links against the same
#   library versions the phone has)  --tar over ssh-->  phone.
#
#   ~/pp-build/src      the synced source tree (no .git, no _build)
#   ~/pp-build/prefix   mounted in the container at $PREFIX, the same absolute
#                       path as on the phone: PKGDATADIR and LOCALEDIR are
#                       compiled into the binary
#   ~/pp-build/work     TDLib and rlottie sources, app-build (meson + cargo
#                       target dir and cargo home; keep it, it is what makes
#                       rebuilds incremental)
#
# On the phone:
#   $PREFIX/bin/paper-plane-run          wrapper: library path, schemas, data dirs
#   $PREFIX/bin/paper-plane-run --demo   PAPER_PLANE_DEMO=1 with its own data and
#                                        cache under $PREFIX/demo-home
#   ~/.local/share/applications/app.drey.PaperPlane.Devel{,.Demo}.desktop
#   ~/.local/share/icons/hicolor/...     the app icon
#   The real and the demo launcher share one application id, so only one of
#   them runs at a time: close one before starting the other.
#
# Pinned native dependencies (build-aux/app.drey.PaperPlane.Devel.json):
#   TDLib  $TD_COMMIT (1.8.66; the Rust bindings are generated for exactly this
#          schema, a distro tdlib of another version must not be used)
#   rlottie fork $RLOTTIE_COMMIT
# The manifest's patched GTK is not built; the distro GTK is used.
#
# Environment:
#   PHONE_SSH   ssh command prefix for the phone
#   VM          Lima instance name (default phosh-super)
#   PP_JOBS     cargo jobs (default 6)
#   SMOKE_WAIT  seconds "smoke" lets the app run before the screenshot (default 15)
#   PP_STRIP    1 (default) strips debug info from the deployed binary; symbol
#               names stay, so RUST_BACKTRACE still names frames. 0 keeps the
#               line tables (a much bigger binary).

set -euo pipefail

SRC=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
VM="${VM:-phosh-super}"
CTR="${CTR:-pp-build}"
IMAGE="${IMAGE:-registry.altlinux.org/sisyphus/alt:latest}"
# Device addresses live in build-aux/dev/devices.env (local, not in git):
#   PHONE_HOST=user@address  PHONE_USER=user  PHONE_HOSTKEY_ALIAS=name (optional)
if [ -f "$SRC/build-aux/dev/devices.env" ]; then . "$SRC/build-aux/dev/devices.env"; fi
: "${PHONE_HOST:?set PHONE_HOST in build-aux/dev/devices.env}"
PHONE_USER="${PHONE_USER:-${PHONE_HOST%%@*}}"
PREFIX=/home/$PHONE_USER/.local/opt/paper-plane
PHONE_SSH="${PHONE_SSH:-ssh -o BatchMode=yes -o ConnectTimeout=15 -o ConnectionAttempts=4 -o ServerAliveInterval=4 -o ServerAliveCountMax=8 ${PHONE_HOSTKEY_ALIAS:+-o HostKeyAlias=$PHONE_HOSTKEY_ALIAS} $PHONE_HOST}"
PP_JOBS="${PP_JOBS:-6}"
PP_STRIP="${PP_STRIP:-1}"
APP_ID=app.drey.PaperPlane.Devel
TD_COMMIT=022d60202e446ad1287b9fb68e687c8a0760788b
RLOTTIE_COMMIT=1dd47cec7eb8e1f657f02dce9c497ae60f7cf8c5

vm() { limactl shell "$VM" -- "$@"; }
# Run a script from stdin in the container.
ctr_sh() { vm podman exec -i "$@" "$CTR" sh -s; }

# The phone suspends whenever its screen is off and wakes only now and then, so
# a connection can fail or drop at any time: repeat while ssh itself fails (255).
# Stdin, if any, must be a file ("< file") so that every attempt can read it.
phone() {
    local n rc
    for n in $(seq 1 "${PHONE_TRIES:-40}"); do
        rc=0
        $PHONE_SSH "$@" < "${PHONE_STDIN:-/dev/null}" || rc=$?
        [ "$rc" = 255 ] || return "$rc"
        echo "phone not reachable (asleep?), retry $n" >&2
        sleep 10
    done
    return 255
}

ensure_container() {
    vm sh -c "podman start $CTR >/dev/null 2>&1 || { echo 'no container $CTR: run $0 bootstrap' >&2; exit 1; }"
}

do_bootstrap() {
    vm sh -c "mkdir -p ~/pp-build/src ~/pp-build/prefix ~/pp-build/work ~/pp-build/shim
        podman container exists $CTR || podman run -d --name $CTR --security-opt label=disable \
            --network host -v \$HOME/pp-build:/pp -v \$HOME/pp-build/prefix:$PREFIX \
            $IMAGE sleep infinity"
    ensure_container
    ctr_sh <<EOF
set -eu
apt-get update >/dev/null
apt-get install -y libgtk4-devel libadwaita-devel libshumate-devel meson ninja-build cmake \
    gperf gcc-c++ libssl-devel zlib-devel rust rust-cargo blueprint-compiler git-core \
    glib2-devel libgio-devel desktop-file-utils gettext-tools clang clang-devel patchelf \
    binutils file
apt-get clean
fetch() { # dir url commit
    [ -d "\$1/.git" ] && return 0
    git init -q "\$1" && cd "\$1" && git remote add origin "\$2" \
        && git fetch -q --depth 1 origin "\$3" && git checkout -q FETCH_HEAD && cd ..
}
mkdir -p /pp/work && cd /pp/work
if [ ! -e $PREFIX/lib/librlottie.so ]; then
    fetch rlottie https://github.com/paper-plane-developers/rlottie $RLOTTIE_COMMIT
    meson setup rlottie/build rlottie --prefix=$PREFIX --libdir=lib --buildtype=release \
        -Dexample=false -Dwerror=false
    ninja -C rlottie/build
    meson install -C rlottie/build
    rm -rf rlottie/build
fi
if [ ! -e $PREFIX/lib/libtdjson.so ]; then
    fetch td https://github.com/tdlib/td.git $TD_COMMIT
    mkdir -p td/build && cd td/build
    cmake -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=$PREFIX \
        -DCMAKE_INSTALL_LIBDIR=lib ..
    # Only tdjson, and three jobs: a TDLib compile unit can take 1.5 GB.
    cmake --build . --target tdjson -j3
    # "cmake --install" wants every target, so install the one library by hand.
    mkdir -p $PREFIX/lib/pkgconfig $PREFIX/include/td/telegram
    cp -a libtdjson.so libtdjson.so.1.8.66 $PREFIX/lib/
    strip --strip-unneeded $PREFIX/lib/libtdjson.so.1.8.66
    cp ../td/telegram/td_json_client.h ../td/telegram/td_log.h td/telegram/tdjson_export.h \
        $PREFIX/include/td/telegram/
    cp pkgconfig/tdjson.pc $PREFIX/lib/pkgconfig/
    cd /pp/work && rm -rf td/build
fi
EOF
}

do_sync() {
    # The Devel profile asks git for its version suffix; .git is not copied, so
    # the two answers travel in a file and a small "git" stand-in reads them.
    local vcs
    vcs="$(git -C "$SRC" rev-list --count HEAD 2>/dev/null || echo 0) $(git -C "$SRC" rev-parse --short HEAD 2>/dev/null || echo unknown)"
    rsync -a --delete \
        --exclude /_build --exclude /_inst --exclude /.git --exclude /docs/screens \
        --exclude /target --exclude /.cargo --exclude /_build_flatpak \
        --exclude /build-aux/dev/tg-api.env \
        -e "ssh -F $HOME/.lima/$VM/ssh.config" \
        "$SRC/" "lima-$VM:pp-build/src/"
    vm sh -c "mkdir -p ~/pp-build/shim && echo '$vcs' > ~/pp-build/src-vcs && cat > ~/pp-build/shim/git && chmod +x ~/pp-build/shim/git" <<'EOF'
#!/bin/sh
case "$*" in
    "rev-list --count HEAD") cut -d' ' -f1 /pp/src-vcs ;;
    "rev-parse --short HEAD") cut -d' ' -f2 /pp/src-vcs ;;
    *) exec /usr/bin/git "$@" ;;
esac
EOF
    echo "synced $SRC ($vcs)"
}

do_build() {
    ensure_container
    # Telegram refuses QR login for the sample api id in meson_options.txt
    # (API_ID_PUBLISHED_FLOOD). Own credentials from https://my.telegram.org
    # come from the environment or from build-aux/dev/tg-api.env (kept local,
    # never synced into docs or logs):  PP_TG_API_ID=...  PP_TG_API_HASH=...
    if [ -f "$(dirname "$0")/tg-api.env" ]; then . "$(dirname "$0")/tg-api.env"; fi
    TG_OPTS=""
    if [ -n "${PP_TG_API_ID:-}" ] && [ -n "${PP_TG_API_HASH:-}" ]; then
        TG_OPTS="-Dtg_api_id=$PP_TG_API_ID -Dtg_api_hash=$PP_TG_API_HASH"
        echo "using own Telegram api id"
    else
        echo "WARNING: sample Telegram api id; QR login will be refused"
    fi
    ctr_sh <<EOF
set -eu
export PATH=/pp/shim:\$PATH
export PKG_CONFIG_PATH=$PREFIX/lib/pkgconfig LIBRARY_PATH=$PREFIX/lib LD_LIBRARY_PATH=$PREFIX/lib
export CARGO_BUILD_JOBS=$PP_JOBS CARGO_TERM_COLOR=never
B=/pp/work/app-build
if [ -f \$B/build.ninja ]; then
    meson setup --reconfigure \$B /pp/src $TG_OPTS >/dev/null
else
    meson setup \$B /pp/src --prefix=$PREFIX --libdir=lib -Dprofile=development $TG_OPTS
fi
meson compile -C \$B
meson install -C \$B --no-rebuild >/dev/null
ls -la $PREFIX/bin/paper-plane
EOF
}

do_deploy() {
    ensure_container
    # Pack in the container (strip a copy, not the installed binary), unpack on
    # the phone. --unlink-first lets a running instance keep its old binary.
    local tmp
    tmp=$(mktemp -d /tmp/pp-phone.XXXXXX)
    ctr_sh > "$tmp/prefix.tar.gz" <<EOF
set -eu
S=/tmp/pp-stage; rm -rf \$S; mkdir -p \$S/lib
cd $PREFIX
cp -a bin share \$S/
cp -a lib/*.so* \$S/lib/
[ "$PP_STRIP" = 1 ] && strip --strip-debug \$S/bin/paper-plane
tar -czf - -C \$S .
rm -rf \$S
EOF
    # Upload first, resumably (the link to the phone can be slow and lossy),
    # and replace the installed files only once the whole archive is there
    # and its checksum matches: a broken transfer must leave the old build.
    local sum n
    sum=$(shasum -a 256 "$tmp/prefix.tar.gz" | cut -d' ' -f1)
    for n in $(seq 1 "${PHONE_TRIES:-40}"); do
        rsync --partial --inplace --timeout=40 -e "${PHONE_SSH% *}" \
            "$tmp/prefix.tar.gz" "${PHONE_SSH##* }:/tmp/pp-prefix.tar.gz" && break
        echo "upload interrupted, retry $n" >&2
        sleep 8
    done
    phone "set -e; [ \"\$(sha256sum /tmp/pp-prefix.tar.gz | cut -d' ' -f1)\" = $sum ]; mkdir -p $PREFIX; rm -f $PREFIX/bin/paper-plane $PREFIX/lib/*.so*; tar -xzf /tmp/pp-prefix.tar.gz -C $PREFIX; rm /tmp/pp-prefix.tar.gz"
    cat > "$tmp/install.sh" <<EOF
set -eu
P=$PREFIX
D=\$HOME/.local/share
cat > \$P/bin/paper-plane-run <<'WRAP'
#!/bin/sh
# Launcher for the bundled Paper Plane Devel build. "--demo" as the first
# argument starts the made-up demo account with its own data and cache.
P=$PREFIX
export LD_LIBRARY_PATH="\$P/lib\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}"
export GSETTINGS_SCHEMA_DIR="\$P/share/glib-2.0/schemas\${GSETTINGS_SCHEMA_DIR:+:\$GSETTINGS_SCHEMA_DIR}"
export XDG_DATA_DIRS="\$P/share:\${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export RUST_BACKTRACE="\${RUST_BACKTRACE:-1}"
if [ "\${1:-}" = "--demo" ]; then
    shift
    export PAPER_PLANE_DEMO=1
    export XDG_DATA_HOME="\$P/demo-home/data" XDG_CACHE_HOME="\$P/demo-home/cache"
    mkdir -p "\$XDG_DATA_HOME" "\$XDG_CACHE_HOME"
fi
exec "\$P/bin/paper-plane" "\$@"
WRAP
chmod +x \$P/bin/paper-plane-run
glib-compile-schemas \$P/share/glib-2.0/schemas
mkdir -p \$D/applications \$D/icons/hicolor/scalable/apps \$D/icons/hicolor/symbolic/apps
cp \$P/share/icons/hicolor/scalable/apps/$APP_ID.svg \$D/icons/hicolor/scalable/apps/
cp \$P/share/icons/hicolor/symbolic/apps/$APP_ID-symbolic.svg \$D/icons/hicolor/symbolic/apps/
sed -e "s|^Exec=.*|Exec=\$P/bin/paper-plane-run %u|" \
    \$P/share/applications/$APP_ID.desktop > \$D/applications/$APP_ID.desktop
cat > \$D/applications/$APP_ID.Demo.desktop <<DESK
[Desktop Entry]
Name=Paper Plane (Demo)
Comment=Paper Plane with a made-up account, no network and no login
Type=Application
Exec=\$P/bin/paper-plane-run --demo
Terminal=false
Categories=GNOME;GTK;Chat;Network;InstantMessaging;
Icon=$APP_ID
StartupNotify=true
StartupWMClass=$APP_ID
X-Purism-FormFactor=Workstation;Mobile;
DESK
update-desktop-database \$D/applications 2>/dev/null || true
missing=\$(LD_LIBRARY_PATH=\$P/lib ldd \$P/bin/paper-plane | grep 'not found' || true)
[ -z "\$missing" ] || { echo "MISSING LIBRARIES:"; echo "\$missing"; exit 1; }
echo "deployed: \$(du -sh --exclude=demo-home \$P | cut -f1) in \$P, no missing libraries"
EOF
    PHONE_STDIN="$tmp/install.sh" phone sh -s
    rm -rf "$tmp"
}

do_smoke() {
    local out="${1:-$SRC/docs/screens/oneplus/demo-smoke.png}" tmp n
    mkdir -p "$(dirname "$out")"
    tmp=$(mktemp -d /tmp/pp-phone.XXXXXX)
    # The test runs on the phone as a transient unit of the user's systemd (a
    # plain background job dies with the ssh session), so it survives a dropped
    # connection; its seconds only pass while the phone is awake.
    cat > "$tmp/smoke.sh" <<EOF
P=$PREFIX
export XDG_RUNTIME_DIR=/run/user/\$(id -u) WAYLAND_DISPLAY=wayland-0
export DBUS_SESSION_BUS_ADDRESS=unix:path=\$XDG_RUNTIME_DIR/bus
mkdir -p \$P/demo-home
R=\$P/demo-home/smoke.result; L=\$P/demo-home/smoke.log
shot=\$P/demo-home/cache/automation/screenshot.png
rm -f "\$shot" \$P/demo-home/smoke.done
exec > \$R 2>&1
if gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \\
        --method org.freedesktop.DBus.NameHasOwner $APP_ID | grep -q true; then
    echo "Paper Plane ($APP_ID) is already running on the phone; close it first"
    touch \$P/demo-home/smoke.done; exit 1
fi
\$P/bin/paper-plane-run --demo > \$L 2>&1 &
pid=\$!
sleep $((${SMOKE_WAIT:-15} - 3))
act() { timeout 10 gdbus call --session --dest $APP_ID --object-path /app/drey/PaperPlane/Devel \\
    --method org.gtk.Actions.Activate "\$1" "[]" "{}" >/dev/null; }
act auto-screenshot || echo "automation bridge not reachable"
sleep 3
kill -0 \$pid 2>/dev/null && echo "still running after ${SMOKE_WAIT:-15} s: yes" || echo "still running after ${SMOKE_WAIT:-15} s: NO (exited)"
[ -f "\$shot" ] && echo "screenshot: yes" || echo "screenshot: NO"
rm -f \$P/demo-home/cache/automation/chats.txt
act auto-list-chats; sleep 1
echo "loaded chats: \$(wc -l < \$P/demo-home/cache/automation/chats.txt 2>/dev/null || echo none)"
echo "screen: bl_power=\$(cat /sys/class/backlight/*/bl_power 2>/dev/null | head -1) (0 = lit)"
act quit 2>/dev/null; sleep 2
kill \$pid 2>/dev/null; sleep 1; kill -9 \$pid 2>/dev/null
echo "--- app log ---"; cat \$L
touch \$P/demo-home/smoke.done
EOF
    PHONE_STDIN="$tmp/smoke.sh" phone "export XDG_RUNTIME_DIR=/run/user/\$(id -u); systemctl --user is-active -q pp-smoke 2>/dev/null && exit 0; mkdir -p $PREFIX/demo-home && cat > $PREFIX/demo-home/smoke.sh && systemd-run --user --quiet --collect --unit=pp-smoke sh $PREFIX/demo-home/smoke.sh"
    for n in $(seq 1 60); do
        phone "test -f $PREFIX/demo-home/smoke.done" && break
        sleep 5
    done
    phone "cat $PREFIX/demo-home/smoke.result"
    PHONE_TRIES=40 phone "cat $PREFIX/demo-home/cache/automation/screenshot.png" > "$tmp/shot.png" \
        && [ -s "$tmp/shot.png" ] && cp "$tmp/shot.png" "$out" && echo "$out"
    rm -rf "$tmp"
}

cmd="${1:-all}"; shift || true
case "$cmd" in
    all)       do_sync; do_build; do_deploy ;;
    sync)      do_sync ;;
    build)     do_sync; do_build ;;
    deploy)    do_deploy ;;
    smoke)     do_smoke "$@" ;;
    shell)     ensure_container; limactl shell "$VM" -- podman exec -it "$CTR" bash ;;
    bootstrap) do_bootstrap ;;
    *) sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
