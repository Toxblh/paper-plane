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
#   build-aux/dev/build-phone.sh gtk        # build the distro's GTK (and Pango) with the
#                                           # performance patches into the prefix; see
#                                           # "Patched GTK" below
#   build-aux/dev/build-phone.sh gtk-versions
#                                           # GTK / Pango source packages of the container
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
#   $PREFIX/bin/strizh-run          wrapper: library path, schemas, data dirs
#   $PREFIX/bin/strizh-run --demo   PAPER_PLANE_DEMO=1 with its own data and
#                                        cache under $PREFIX/demo-home
#   ~/.local/share/applications/io.github.toxblh.Strizh.Devel{,.Demo}.desktop
#   ~/.local/share/icons/hicolor/...     the app icon
#   The real and the demo launcher share one application id, so only one of
#   them runs at a time: close one before starting the other.
#
# Pinned native dependencies (build-aux/io.github.toxblh.Strizh.Devel.json):
#   TDLib  $TD_COMMIT (1.8.66; the Rust bindings are generated for exactly this
#          schema, a distro tdlib of another version must not be used)
#   rlottie fork $RLOTTIE_COMMIT
# The manifest's patched GTK is not built; the distro GTK is used, unless:
#
# Patched GTK (opt-in, PP_PATCHED_GTK=1):
#   The phone's own GTK version is built once more, from the distro's source
#   package (upstream tarball plus the distro's patches, prepared by rpm's own
#   %prep) with build-aux/patches/gtk on top, and only libgtk-4.so.1* is taken:
#   it goes to $PREFIX/lib/patched, which the launcher puts in front of the
#   library path. It is configured for the system prefix, so it loads the
#   system's GTK modules and data; nothing outside $PREFIX is touched.
#     PP_PATCHED_GTK=1 build-aux/dev/build-phone.sh gtk      # once; -j3 in the VM
#     PP_PATCHED_GTK=1 build-aux/dev/build-phone.sh deploy   # ships lib/patched too
#   The version built must be the phone's. Ask the phone (not done from here):
#     rpm -q --qf '%{SOURCERPM}\n' libgtk4 libpango
#   and compare with "build-phone.sh gtk-versions". If they differ, update the
#   phone or pass the phone's answer as PP_GTK_SRPM / PP_PANGO_SRPM (the
#   container's other libraries are then newer than the phone's: riskier).
#   The launcher itself refuses a stale build: when the system has no file
#   named like the patched one (libgtk-4.so.1.2400.2), the system GTK is used.
#   A patch that does not apply stops the build; nothing is installed then.
#   Way back, any of:
#     - deploy without PP_PATCHED_GTK=1 (removes $PREFIX/lib/patched on the phone)
#     - on the phone: rm -rf $PREFIX/lib/patched
#     - one run: PP_SYSTEM_GTK=1 $PREFIX/bin/strizh-run
#   PP_PATCHED_PANGO=1 (with PP_PATCHED_GTK=1) also builds libpango*-1.0 with
#   build-aux/patches/pango. Off by default: it replaces a library that every
#   text-drawing library in the process shares.
#
# Trying things on the phone without rebuilding: $PREFIX/run.env, when it
# exists, is read by the launcher before it starts the app (also from the app
# grid), one VAR=value per line, for example
#     PAPER_PLANE_FRAME_STATS=1
#     PAPER_PLANE_STALL_STATS=1
#     GSK_RENDERER=ngl
#
# Environment:
#   PHONE_SSH   ssh command prefix for the phone
#   VM          Lima instance name (default phosh-super)
#   PP_JOBS     cargo jobs (default 6)
#   SMOKE_WAIT  seconds "smoke" lets the app run before the screenshot (default 15)
#   PP_PATCHED_GTK, PP_PATCHED_PANGO, PP_GTK_SRPM, PP_PANGO_SRPM
#               see "Patched GTK" above
#   PP_GTK_PATCHES    numbers of the GTK patches to apply (default "0001 0002 0004
#               0005 0006 0007 0008 0009 0010 0011 0012 0013 0014 0015 0016 0017 0018 0019 0020 0021 0022 0023 0024 0025 0026 0027 0028"; 0003 changes the Vulkan swapchain while the
#               window is resized, which on a phone is every time the keyboard
#               opens: left out). 0005-0010, 0012, 0013 and 0015-0017 can also be turned off in a running
#               build: PP_GTK_PATCHES_OFF="0006 0007" in the app's environment
#               (run.env), see build-aux/patches/README.md
#   PP_GTK_JOBS ninja jobs for GTK and Pango (default 3: the VM is shared)
#   ALT_SRPMS   where the distro's source packages are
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
# The directory keeps the pre-rename name: TDLib and rlottie in the build
# container are configured for this prefix.
PREFIX=/home/$PHONE_USER/.local/opt/paper-plane
PHONE_SSH="${PHONE_SSH:-ssh -o BatchMode=yes -o ConnectTimeout=15 -o ConnectionAttempts=4 -o ServerAliveInterval=4 -o ServerAliveCountMax=8 ${PHONE_HOSTKEY_ALIAS:+-o HostKeyAlias=$PHONE_HOSTKEY_ALIAS} $PHONE_HOST}"
PP_JOBS="${PP_JOBS:-6}"
PP_STRIP="${PP_STRIP:-1}"
PP_PATCHED_GTK="${PP_PATCHED_GTK:-0}"
PP_PATCHED_PANGO="${PP_PATCHED_PANGO:-0}"
PP_GTK_PATCHES="${PP_GTK_PATCHES:-0001 0002 0004 0005 0006 0007 0008 0009 0010 0011 0012 0013 0014 0015 0016 0017 0018 0019 0020 0021 0022 0023 0024 0025 0026 0027 0028}"
PP_GTK_JOBS="${PP_GTK_JOBS:-3}"
ALT_SRPMS="${ALT_SRPMS:-https://ftp.altlinux.org/pub/distributions/ALTLinux/Sisyphus/files/SRPMS}"
APP_ID=io.github.toxblh.Strizh.Devel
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
ls -la $PREFIX/bin/strizh
EOF
}

# Only build-aux/patches: all the GTK step needs, and it leaves a tree that
# an app build may be compiling right now alone.
do_sync_patches() {
    vm mkdir -p pp-build/src/build-aux/patches
    rsync -a --delete -e "ssh -F $HOME/.lima/$VM/ssh.config" \
        "$SRC/build-aux/patches/" "lima-$VM:pp-build/src/build-aux/patches/"
}

# The source packages the container's GTK and Pango were built from.
do_gtk_versions() {
    ensure_container
    vm podman exec "$CTR" rpm -q --qf '%{SOURCERPM}\n' libgtk4 libpango
}

# Fetches a distro source package on the Mac (the container has no downloader)
# and puts it into the VM's work directory.
fetch_srpm() { # name.src.rpm
    local cache="${TMPDIR:-/tmp}/pp-srpm"
    mkdir -p "$cache"
    [ -s "$cache/$1" ] || curl -fsSL --retry 3 -o "$cache/$1" "$ALT_SRPMS/$1"
    vm sh -c "mkdir -p ~/pp-build/work/gtk-patched && cat > ~/pp-build/work/gtk-patched/$1" < "$cache/$1"
}

# Builds the distro's GTK (and Pango) with build-aux/patches into
# $PREFIX/lib/patched. See "Patched GTK" at the top.
do_gtk() {
    ensure_container
    local gtk_srpm pango_srpm=""
    gtk_srpm="${PP_GTK_SRPM:-$(vm podman exec "$CTR" rpm -q --qf '%{SOURCERPM}' libgtk4)}"
    fetch_srpm "$gtk_srpm"
    if [ "$PP_PATCHED_PANGO" = 1 ]; then
        pango_srpm="${PP_PANGO_SRPM:-$(vm podman exec "$CTR" rpm -q --qf '%{SOURCERPM}' libpango)}"
        fetch_srpm "$pango_srpm"
    fi
    echo "patched GTK from $gtk_srpm, patches: $PP_GTK_PATCHES${pango_srpm:+; Pango from $pango_srpm}"
    ctr_sh <<EOF
set -eu
W=/pp/work/gtk-patched
PATCHES=/pp/src/build-aux/patches
OUT=$PREFIX/lib/patched
apt-get install -y rpm-build glslc sassc libxkbcommon-devel wayland-protocols \
    libwayland-client-devel libwayland-cursor-devel libwayland-egl-devel libEGL-devel \
    libvulkan-devel libepoxy-devel libgraphene-devel libfribidi-devel iso-codes-devel \
    libtiff-devel libjpeg-devel libdrm-devel libharfbuzz-devel libcairo-gobject-devel \
    libgdk-pixbuf-devel fontconfig-devel libXdamage-devel libXcursor-devel libXext-devel \
    libXfixes-devel libXi-devel libXinerama-devel libXrandr-devel libXrender-devel \
    libXft-devel libthai-devel libcups-devel libcolord-devel libcloudproviders-devel \
    'pkgconfig(gstreamer-player-1.0)' 'pkgconfig(gstreamer-gl-1.0)' \
    'pkgconfig(gstreamer-allocators-1.0)' 'pkgconfig(sysprof-capture-4)' >/dev/null
apt-get clean

# rpm's own %prep: the upstream tarball with the distro's patches, exactly as
# the system library was built from. Prints the source directory.
prep() { # name.src.rpm
    T=\$W/rpm-\${1%.src.rpm}
    rm -rf \$T; mkdir -p \$T/SOURCES \$T/SPECS
    # Digests only: the container has no keyring for the packagers' keys. The
    # download itself is over HTTPS from the distro's server.
    rpm -K --nosignature \$W/\$1 >&2
    (cd \$T/SOURCES && rpm2cpio \$W/\$1 | cpio -idm --quiet && mv *.spec ../SPECS/)
    chown -R 0:0 \$T
    # The macro packages the spec is written with (rpm-macros-meson, rpm-build-xdg, ...).
    apt-get install -y \$(sed -n 's/^.*BuildRequires(pre): *//p' \$T/SPECS/*.spec | tr ' ' '\\n' | grep '^rpm-' | sort -u) >/dev/null
    rpmbuild -bp --nodeps --define "_allow_root_build 1" --define "_topdir \$T" \$T/SPECS/*.spec >\$T/prep.log 2>&1 \
        || { cat \$T/prep.log >&2; exit 1; }
    ls -d \$T/BUILD/*/ | head -1
}
# Applies one of our patches, or stops: never a half-patched tree.
apply() { # patch
    git apply --check -p1 "\$1" || { echo "PATCH DOES NOT APPLY: \$1 (nothing installed)" >&2; exit 1; }
    git apply -p1 "\$1"
    echo "applied \$(basename \$1)"
}
LIBDIR=\$(pkg-config --variable=libdir gtk4)
rm -rf \$OUT.new; mkdir -p \$OUT.new

if [ -n "$pango_srpm" ]; then
    S=\$(prep $pango_srpm); cd \$S
    for p in \$PATCHES/pango/*.patch; do apply \$p; done
    rm -rf \$W/pango-build
    meson setup \$W/pango-build . --prefix=/usr --libdir=\$LIBDIR --buildtype=debugoptimized \
        -Dintrospection=disabled -Ddocumentation=false -Dman-pages=false \
        -Dbuild-testsuite=false -Dbuild-examples=false >\$W/pango-setup.log
    ninja -C \$W/pango-build -j$PP_GTK_JOBS
    find \$W/pango-build/pango -maxdepth 1 \\( -type f -o -type l \\) -name 'libpango*-1.0.so.*' -exec cp -a {} \$OUT.new/ \\;
fi

S=\$(prep $gtk_srpm); cd \$S
V=\$(sed -n "s/^ *version *: *'\([0-9.]*\)'.*/\1/p" meson.build | head -1)
SERIES=\${V%.*}
for n in $PP_GTK_PATCHES; do
    # A patch rebased for this series wins over the original.
    p=\$(ls \$PATCHES/gtk/\$n-*.gtk-\$SERIES.patch 2>/dev/null | head -1)
    [ -n "\$p" ] || p=\$(ls \$PATCHES/gtk/\$n-*.patch | grep -v '\.gtk-[0-9.]*\.patch\$' | head -1)
    apply \$p
done
rm -rf \$W/gtk-build
# The distro's configuration (the %meson call of its spec): the media and
# print backends are compiled into libgtk-4 itself, so a build without them
# would play no video. Only introspection, documentation and tests are left out.
[ -z "$pango_srpm" ] || export LD_LIBRARY_PATH=\$OUT.new LIBRARY_PATH=\$OUT.new
meson setup \$W/gtk-build . --prefix=/usr --libdir=\$LIBDIR --buildtype=debugoptimized \
    -Dx11-backend=true -Dwayland-backend=true -Dbroadway-backend=true -Dvulkan=enabled \
    -Dintrospection=disabled -Ddocumentation=false -Dman-pages=false \
    -Dmedia-gstreamer=enabled -Dprint-cups=enabled -Dcolord=enabled -Dcloudproviders=enabled \
    -Dsysprof=enabled -Dtracker=disabled -Daccesskit=disabled -Dbuild-demos=false -Dbuild-examples=false -Dbuild-tests=false \
    -Dbuild-testsuite=false >\$W/gtk-setup.log
LIB=libgtk-4.so.1.\$(echo \$V | cut -d. -f2)00.\$(echo \$V | cut -d. -f3)
ninja -C \$W/gtk-build -j$PP_GTK_JOBS gtk/\$LIB
cp -a \$W/gtk-build/gtk/libgtk-4.so.1 \$W/gtk-build/gtk/\$LIB \$OUT.new/
strip --strip-debug \$OUT.new/*.so.*[0-9] 2>/dev/null || true
# The same exported symbols and the same libraries as the system's, or it is
# not a drop-in replacement.
for f in \$OUT.new/lib*.so.*.*; do
    sys=\$LIBDIR/\$(basename \$f)
    [ -e \$sys ] || { echo "the container has no \$sys: another GTK version than was built" >&2; exit 1; }
    for what in "nm -D --defined-only" "objdump -p"; do
        key='{print \$NF}'; [ "\$what" = "objdump -p" ] && key='/NEEDED|SONAME/{print \$2}'
        if ! diff <(\$what \$sys | awk "\$key" | sort -u) <(\$what \$f | awk "\$key" | sort -u) >\$W/abi.diff; then
            echo "\$(basename \$f) differs from the system library (\$what):" >&2
            head -20 \$W/abi.diff >&2; exit 1
        fi
    done
done
echo "exported symbols and needed libraries match the system's"
{
    echo "GTK \$V from $gtk_srpm with patches $PP_GTK_PATCHES"
    [ -z "$pango_srpm" ] || echo "Pango from $pango_srpm with build-aux/patches/pango"
    echo "system libdir: \$LIBDIR"
} > \$OUT.new/README
echo "\$LIBDIR" > \$OUT.new/system-libdir
rm -rf \$OUT; mv \$OUT.new \$OUT
cat \$OUT/README; ls -la \$OUT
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
# The patched GTK only when asked for: a plain deploy goes back to the system's.
if [ "$PP_PATCHED_GTK" = 1 ]; then
    [ -d lib/patched ] || { echo "no $PREFIX/lib/patched: run '$0 gtk' first" >&2; exit 1; }
    cp -a lib/patched \$S/lib/
fi
[ "$PP_STRIP" = 1 ] && strip --strip-debug \$S/bin/strizh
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
    # Unpack into a staging directory and swap the files in only when the whole
    # archive is out; flock keeps a retry (the link drops mid-command) from
    # running next to an unpack that is still going on the phone.
    phone "flock /tmp/pp-deploy.lock sh -c 'set -e; [ -f /tmp/pp-prefix.tar.gz ] || exit 0; [ \"\$(sha256sum /tmp/pp-prefix.tar.gz | cut -d\" \" -f1)\" = $sum ]; S=$PREFIX.new; rm -rf \$S; mkdir -p \$S $PREFIX; tar -xzf /tmp/pp-prefix.tar.gz -C \$S; rm -f $PREFIX/bin/strizh $PREFIX/lib/*.so*; cp -a \$S/. $PREFIX/; rm -rf \$S /tmp/pp-prefix.tar.gz'"
    cat > "$tmp/install.sh" <<EOF
set -eu
P=$PREFIX
D=\$HOME/.local/share
cat > \$P/bin/strizh-run <<'WRAP'
#!/bin/sh
# Launcher for the bundled Strizh Devel build. "--demo" as the first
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
# The patched GTK (build-phone.sh gtk), unless PP_SYSTEM_GTK=1 or the system
# has moved on to another version since it was built.
if [ -d "\$P/lib/patched" ] && [ "\${PP_SYSTEM_GTK:-0}" != 1 ]; then
    sys=\$(cat "\$P/lib/patched/system-libdir" 2>/dev/null)
    ok=1
    for f in "\$P"/lib/patched/lib*.so.*.*; do
        [ -e "\$f" ] && [ -e "\$sys/\$(basename "\$f")" ] || ok=0
    done
    if [ "\$ok" = 1 ]; then
        export LD_LIBRARY_PATH="\$P/lib/patched:\$LD_LIBRARY_PATH"
    else
        echo "strizh-run: \$P/lib/patched does not match the system GTK, not used" >&2
    fi
fi
# Settings to try without a rebuild, one VAR=value per line (GSK_RENDERER=ngl,
# PAPER_PLANE_FRAME_STATS=1, PAPER_PLANE_STALL_STATS=1, ...): also applies
# when started from the app grid.
if [ -r "\$P/run.env" ]; then
    while IFS= read -r line; do
        case "\$line" in
            [A-Za-z_]*=*) export "\$line" ;;
        esac
    done < "\$P/run.env"
fi
exec "\$P/bin/strizh" "\$@"
WRAP
chmod +x \$P/bin/strizh-run
glib-compile-schemas \$P/share/glib-2.0/schemas
mkdir -p \$D/applications \$D/icons/hicolor/scalable/apps \$D/icons/hicolor/symbolic/apps
cp \$P/share/icons/hicolor/scalable/apps/$APP_ID.svg \$D/icons/hicolor/scalable/apps/
cp \$P/share/icons/hicolor/symbolic/apps/$APP_ID-symbolic.svg \$D/icons/hicolor/symbolic/apps/
sed -e "s|^Exec=.*|Exec=\$P/bin/strizh-run %u|" \
    \$P/share/applications/$APP_ID.desktop > \$D/applications/$APP_ID.desktop
cat > \$D/applications/$APP_ID.Demo.desktop <<DESK
[Desktop Entry]
Name=Strizh (Demo)
Comment=Strizh with a made-up account, no network and no login
Type=Application
Exec=\$P/bin/strizh-run --demo
Terminal=false
Categories=GNOME;GTK;Chat;Network;InstantMessaging;
Icon=$APP_ID
StartupNotify=true
StartupWMClass=$APP_ID
X-Purism-FormFactor=Workstation;Mobile;
DESK
update-desktop-database \$D/applications 2>/dev/null || true
# A cache made before this icon was copied hides it: GTK trusts a cache that
# is not older than the theme directory itself.
gtk4-update-icon-cache -q -t -f \$D/icons/hicolor 2>/dev/null || true
missing=\$(LD_LIBRARY_PATH=\$P/lib ldd \$P/bin/strizh | grep 'not found' || true)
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
    echo "Strizh ($APP_ID) is already running on the phone; close it first"
    touch \$P/demo-home/smoke.done; exit 1
fi
\$P/bin/strizh-run --demo > \$L 2>&1 &
pid=\$!
sleep $((${SMOKE_WAIT:-15} - 3))
act() { timeout 10 gdbus call --session --dest $APP_ID --object-path /io/github/toxblh/Strizh/Devel \\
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
    gtk)       do_sync_patches; do_gtk ;;
    gtk-versions) do_gtk_versions ;;
    sync)      do_sync ;;
    build)     do_sync; do_build ;;
    deploy)    do_deploy ;;
    smoke)     do_smoke "$@" ;;
    shell)     ensure_container; limactl shell "$VM" -- podman exec -it "$CTR" bash ;;
    bootstrap) do_bootstrap ;;
    *) sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
