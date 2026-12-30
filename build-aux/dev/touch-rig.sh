#!/usr/bin/env bash
#
# A touch test rig: the phone build of Strizh running in the Lima VM under
# a headless wlroots compositor (sway), with a multitouch touchscreen made with
# uinput. Real wl_touch events reach GTK, so finger drags, flicks, long presses
# and swipes behave as on the phone. See docs/dev-touch-rig.md.
#
# Usage (run on the Mac):
#   build-aux/dev/touch-rig.sh up [W H]        # compositor + touchscreen + container (default 432 889)
#   build-aux/dev/touch-rig.sh build           # sync the tree and build it (build-phone.sh build), under the build lock
#   build-aux/dev/touch-rig.sh run [ENV=VAL..] # (re)start the demo app from a private copy of the last build
#   build-aux/dev/touch-rig.sh stop            # stop the app
#   build-aux/dev/touch-rig.sh size W H        # change the logical screen size (360 673 = PinePhone Pro)
#   build-aux/dev/touch-rig.sh tap X Y
#   build-aux/dev/touch-rig.sh double-tap X Y
#   build-aux/dev/touch-rig.sh long-press X Y [MS]            # default 700 ms
#   build-aux/dev/touch-rig.sh swipe X1 Y1 X2 Y2 MS [HOLD_BEFORE_MS [HOLD_AFTER_MS]]
#                                              # no hold after = a flick (kinetic), a hold after = a drag that stops
#   build-aux/dev/touch-rig.sh path MS X Y X Y [X Y ...]      # one finger through the points, MS per segment
#   build-aux/dev/touch-rig.sh down X Y | move X Y [MS] | lift  # one finger, step by step
#   build-aux/dev/touch-rig.sh mouse-move X Y | mouse-click | mouse-off
#                                              # a mouse plugged in for a while: the first command makes it,
#                                              # mouse-off unplugs it (the seat is touch only again)
#   build-aux/dev/touch-rig.sh shot OUT.png    # compositor screenshot (grim), what the screen shows
#   build-aux/dev/touch-rig.sh drive ARGS...   # build-aux/dev-drive.sh ARGS inside the rig (automation bridge)
#   build-aux/dev/touch-rig.sh cat FILE        # a file of the rig directory (app.log, scroll.log, ...) to stdout
#   build-aux/dev/touch-rig.sh logs [N]        # the last N lines of the app log (default 40)
#   build-aux/dev/touch-rig.sh status
#   build-aux/dev/touch-rig.sh sh 'COMMAND'    # a shell command in the rig container, with the app's environment
#   build-aux/dev/touch-rig.sh image           # re-make the runtime image from the build container
#   build-aux/dev/touch-rig.sh down-rig        # stop everything of this rig ("down" with no arguments does the same)
#
# Coordinates are logical pixels of the screen, (0,0) top left.
#
# Environment:
#   RIG_NAME   which rig (default "main"). Every name is a separate compositor,
#              touchscreen, container and copy of the build, so two agents can
#              work at the same time: export RIG_NAME=<your name> once.
#   VM         Lima instance (default phosh-super)
#   RIG_GSK    GSK_RENDERER for the app (default cairo: the VM has no GPU)
#   RIG_SCALE  output scale (default 2)

set -euo pipefail

SRC=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
VM="${VM:-phosh-super}"
CTR_BUILD="${CTR:-pp-build}"
RIG_NAME="${RIG_NAME:-main}"
RIG_GSK="${RIG_GSK:-cairo}"
RIG_SCALE="${RIG_SCALE:-2}"
IMAGE=localhost/pp-rig:latest
CTR="pp-rig-$RIG_NAME"
APP_ID=io.github.toxblh.Strizh.Devel
LOCK=/tmp/pp-dev/rig.lock

case "$RIG_NAME" in *[!a-z0-9]*|"") echo "RIG_NAME: lower-case letters and digits only" >&2; exit 2 ;; esac

vm() { limactl shell "$VM" -- "$@"; }
# Run a script from stdin in the VM with the rig's variables set.
vm_sh() {
    { cat <<EOF
set -eu
NAME=$RIG_NAME CTR=$CTR CTR_BUILD=$CTR_BUILD IMAGE=$IMAGE APP_ID=$APP_ID
D=\$HOME/pp-build/rig/\$NAME
WL="env XDG_RUNTIME_DIR=\$D/run WAYLAND_DISPLAY=wayland-1"
EOF
      cat; } | vm sh -s -- "$@"
}

# Only one sync + build at a time: they share one source copy and one build
# directory in the VM. The lock is held for the build only.
with_build_lock() {
    mkdir -p "$(dirname "$LOCK")"
    local n=0
    until mkdir "$LOCK" 2>/dev/null; do
        if [ -f "$LOCK/pid" ] && ! kill -0 "$(cat "$LOCK/pid")" 2>/dev/null; then
            rm -rf "$LOCK"; continue
        fi
        [ $((n % 15)) = 0 ] && echo "waiting for the build lock ($LOCK, held by $(cat "$LOCK/owner" 2>/dev/null || echo ?))" >&2
        n=$((n + 1)); sleep 2
    done
    echo $$ > "$LOCK/pid"; echo "$RIG_NAME" > "$LOCK/owner"
    trap 'rm -rf "$LOCK"' EXIT
    "$@"
    rm -rf "$LOCK"; trap - EXIT
}

do_image() {
    vm_sh <<'EOF'
podman start $CTR_BUILD >/dev/null
# Fonts for the app; the build container has none.
podman exec $CTR_BUILD sh -c 'rpm -q fonts-ttf-dejavu xkeyboard-config >/dev/null 2>&1 || { apt-get update >/dev/null; apt-get install -y fonts-ttf-dejavu fonts-ttf-google-noto-emoji fonts-otf-adobe-source-sans-pro xkeyboard-config >/dev/null; }'
podman rmi -f $IMAGE >/dev/null 2>&1 || true
podman commit -q $CTR_BUILD $IMAGE >/dev/null
echo "runtime image $IMAGE made from $CTR_BUILD"
EOF
}

do_up() {
    local w="${1:-432}" h="${2:-889}"
    vm_sh "$w" "$h" "$RIG_SCALE" <<'EOF'
W=$1 H=$2 SCALE=$3
for p in sway grim seatd python3-evdev; do
    rpm -q $p >/dev/null 2>&1 || sudo dnf install -y --setopt=install_weak_deps=False sway grim seatd python3-evdev >/dev/null
done
mkdir -p $D/run $D/home $D/prefix; chmod 700 $D/run
pgrep -x seatd >/dev/null || { sudo sh -c "nohup seatd -u $USER >/tmp/seatd.log 2>&1 &"; sleep 1; }

# A product id per rig, so that each compositor listens to its own touchscreen only.
PID_HEX=$(printf %s "$NAME" | cksum | awk '{printf "%04x", $1 % 65000 + 16}')
PRODUCT=$((0x$PID_HEX))

cat > $D/touchd.py <<'PY'
#!/usr/bin/env python3
"""uinput multitouch touchscreen for the touch rig, driven over a unix socket."""
import os, socket, sys, time
from evdev import AbsInfo, UInput, ecodes as e

MAX = 32767
STEP = 0.008  # seconds between motion events (about 120 Hz)

def serve(sock_path, name, product):
    caps = {
        e.EV_KEY: [e.BTN_TOUCH],
        e.EV_ABS: [
            (e.ABS_X, AbsInfo(0, 0, MAX, 0, 0, 0)),
            (e.ABS_Y, AbsInfo(0, 0, MAX, 0, 0, 0)),
            (e.ABS_MT_SLOT, AbsInfo(0, 0, 4, 0, 0, 0)),
            (e.ABS_MT_TRACKING_ID, AbsInfo(0, 0, 65535, 0, 0, 0)),
            (e.ABS_MT_POSITION_X, AbsInfo(0, 0, MAX, 0, 0, 0)),
            (e.ABS_MT_POSITION_Y, AbsInfo(0, 0, MAX, 0, 0, 0)),
        ],
    }
    ui = UInput(caps, name=name, vendor=0x1234, product=product, version=1,
                input_props=[e.INPUT_PROP_DIRECT])
    state = {"w": 432.0, "h": 889.0, "x": 0.0, "y": 0.0, "down": False, "id": 0}
    mouse = {"ui": None}

    def mouse_dev():
        # An absolute pointer (as a VM tablet), made on first use.
        if mouse["ui"] is None:
            mouse["ui"] = UInput({
                e.EV_KEY: [e.BTN_LEFT, e.BTN_RIGHT],
                e.EV_ABS: [(e.ABS_X, AbsInfo(0, 0, MAX, 0, 0, 0)),
                           (e.ABS_Y, AbsInfo(0, 0, MAX, 0, 0, 0))],
            }, name=name.replace("pp-touch", "pp-mouse"), vendor=0x1234,
                product=product + 1, version=1)
            time.sleep(0.7)  # the compositor has to find it
        return mouse["ui"]

    def mouse_move(x, y):
        m = mouse_dev()
        dx, dy = dev(x, y)
        # Two steps: a device that never moved reports no motion for its first place.
        for ox in (1, 0):
            m.write(e.EV_ABS, e.ABS_X, max(0, dx - ox))
            m.write(e.EV_ABS, e.ABS_Y, dy)
            m.syn()
            time.sleep(0.02)

    def mouse_click():
        m = mouse_dev()
        m.write(e.EV_KEY, e.BTN_LEFT, 1); m.syn()
        time.sleep(0.06)
        m.write(e.EV_KEY, e.BTN_LEFT, 0); m.syn()

    def mouse_off():
        if mouse["ui"] is not None:
            mouse["ui"].close()
            mouse["ui"] = None

    def dev(x, y):
        return (int(max(0, min(1, x / state["w"])) * MAX),
                int(max(0, min(1, y / state["h"])) * MAX))

    def down(x, y):
        state["id"] += 1
        dx, dy = dev(x, y)
        ui.write(e.EV_ABS, e.ABS_MT_SLOT, 0)
        ui.write(e.EV_ABS, e.ABS_MT_TRACKING_ID, state["id"] % 65535)
        ui.write(e.EV_ABS, e.ABS_MT_POSITION_X, dx)
        ui.write(e.EV_ABS, e.ABS_MT_POSITION_Y, dy)
        ui.write(e.EV_KEY, e.BTN_TOUCH, 1)
        ui.write(e.EV_ABS, e.ABS_X, dx)
        ui.write(e.EV_ABS, e.ABS_Y, dy)
        ui.syn()
        state.update(x=x, y=y, down=True)

    def to(x, y):
        dx, dy = dev(x, y)
        ui.write(e.EV_ABS, e.ABS_MT_POSITION_X, dx)
        ui.write(e.EV_ABS, e.ABS_MT_POSITION_Y, dy)
        ui.write(e.EV_ABS, e.ABS_X, dx)
        ui.write(e.EV_ABS, e.ABS_Y, dy)
        ui.syn()
        state.update(x=x, y=y)

    def move(x, y, ms):
        x0, y0 = state["x"], state["y"]
        n = max(1, int(ms / 1000.0 / STEP))
        start = time.monotonic()
        for i in range(1, n + 1):
            f = i / n
            to(x0 + (x - x0) * f, y0 + (y - y0) * f)
            wait = start + i * STEP - time.monotonic()
            if wait > 0 and ms > 0:
                time.sleep(wait)

    def up():
        if not state["down"]:
            return
        ui.write(e.EV_ABS, e.ABS_MT_SLOT, 0)
        ui.write(e.EV_ABS, e.ABS_MT_TRACKING_ID, -1)
        ui.write(e.EV_KEY, e.BTN_TOUCH, 0)
        ui.syn()
        state["down"] = False

    def run(a):
        c, n = a[0], [float(v) for v in a[1:]]
        if c == "mouse-move":
            mouse_move(n[0], n[1])
        elif c == "mouse-click":
            mouse_click()
        elif c == "mouse-off":
            mouse_off()
        elif c == "size":
            state["w"], state["h"] = n[0], n[1]
        elif c == "tap":
            down(n[0], n[1]); time.sleep(0.06); up()
        elif c == "double-tap":
            down(n[0], n[1]); time.sleep(0.05); up(); time.sleep(0.09)
            down(n[0], n[1]); time.sleep(0.05); up()
        elif c == "long-press":
            down(n[0], n[1]); time.sleep((n[2] if len(n) > 2 else 700) / 1000.0); up()
        elif c == "swipe":
            down(n[0], n[1])
            if len(n) > 5: time.sleep(n[5] / 1000.0)
            move(n[2], n[3], n[4])
            if len(n) > 6: time.sleep(n[6] / 1000.0)
            up()
        elif c == "path":
            ms, pts = n[0], n[1:]
            down(pts[0], pts[1])
            for i in range(2, len(pts) - 1, 2):
                move(pts[i], pts[i + 1], ms)
            up()
        elif c == "down":
            down(n[0], n[1])
        elif c == "move":
            move(n[0], n[1], n[2] if len(n) > 2 else 0)
        elif c == "up":
            up()
        else:
            raise ValueError("unknown command " + c)

    if os.path.exists(sock_path):
        os.unlink(sock_path)
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(sock_path)
    srv.listen(4)
    while True:
        conn, _ = srv.accept()
        try:
            line = conn.makefile().readline().split()
            run(line)
            conn.sendall(b"ok\n")
        except Exception as err:  # report, keep serving
            try: conn.sendall(("error: %s\n" % err).encode())
            except OSError: pass
        finally:
            conn.close()

def send(sock_path, args):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(sock_path)
    s.sendall((" ".join(args) + "\n").encode())
    reply = s.makefile().readline().strip()
    if reply != "ok":
        sys.exit(reply or "no reply from the touch daemon")

if __name__ == "__main__":
    if sys.argv[1] == "serve":
        serve(sys.argv[2], sys.argv[3], int(sys.argv[4]))
    else:
        send(sys.argv[2], sys.argv[3:])
PY

# Touchscreen first, so that the compositor finds it when it starts.
if ! [ -S $D/touch.sock ] || ! pgrep -f "touchd.py serve $D/touch.sock" >/dev/null; then
    rm -f $D/touch.sock
    nohup python3 $D/touchd.py serve $D/touch.sock pp-touch-$NAME $PRODUCT >$D/touchd.log 2>&1 &
    for i in $(seq 1 50); do [ -S $D/touch.sock ] && break; sleep 0.1; done
    [ -S $D/touch.sock ] || { echo "touch daemon did not start:"; cat $D/touchd.log; exit 1; }
    sleep 0.5
fi

cat > $D/sway.conf <<CFG
default_border none
default_floating_border none
focus_follows_mouse no
output HEADLESS-1 mode $((W * SCALE))x$((H * SCALE)) scale $SCALE bg #101010 solid_color
# Only this rig's touchscreen is on the seat: no pointer (so no hover, as on
# a phone) and no other rig's touchscreen. The mouse is there only between
# "mouse-move" and "mouse-off".
seat seat0 fallback false
seat seat0 attach "4660:$PRODUCT:pp-touch-$NAME"
input "4660:$PRODUCT:pp-touch-$NAME" map_to_output HEADLESS-1
seat seat0 attach "4660:$((PRODUCT + 1)):pp-mouse-$NAME"
input "4660:$((PRODUCT + 1)):pp-mouse-$NAME" map_to_output HEADLESS-1
CFG
if ! pgrep -f "sway -c $D/sway.conf" >/dev/null; then
    rm -f $D/run/wayland-1 $D/run/wayland-1.lock $D/run/sway-ipc.*
    start_sway() {
        XDG_RUNTIME_DIR=$D/run LIBSEAT_BACKEND=seatd WLR_BACKENDS=headless,libinput WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
            nohup sway -c $D/sway.conf >$D/sway.log 2>&1 &
        for i in $(seq 1 50); do [ -S $D/run/wayland-1 ] && break; sleep 0.1; done
    }
    start_sway
    if ! [ -S $D/run/wayland-1 ] && grep -q "failed to open seat" $D/sway.log; then
        # A seatd takes one compositor on its seat and refuses the next
        # ("seat is VT-bound and has an active client"), and its socket path
        # is fixed. So another rig's compositor has it: start one more seatd
        # for this rig. It takes over the path; the other compositor keeps
        # its connection to the older one.
        sudo sh -c "nohup seatd -u $USER >/tmp/seatd-$NAME.log 2>&1 & echo \$! > $D/seatd.pid"
        sleep 1
        start_sway
    fi
    [ -S $D/run/wayland-1 ] || { echo "sway did not start:"; tail -20 $D/sway.log; exit 1; }
    sleep 0.5
else
    swaymsg -s $(ls $D/run/sway-ipc.*.sock | head -1) output HEADLESS-1 mode $((W * SCALE))x$((H * SCALE)) scale $SCALE >/dev/null
fi
python3 $D/touchd.py send $D/touch.sock size $W $H
echo "$W $H" > $D/size

podman image exists $IMAGE || { echo "no runtime image: run '$0 image' first" >&2; exit 1; }
# The build container's install prefix: where ~/pp-build/prefix is mounted.
PREFIX=$(podman inspect -f '{{range .Mounts}}{{println .Source .Destination}}{{end}}' $CTR_BUILD | awk '$1 ~ /\/pp-build\/prefix$/ {print $2; exit}')
[ -n "$PREFIX" ] || { echo "cannot find the install prefix mount of $CTR_BUILD" >&2; exit 1; }
echo "$PREFIX" > $D/prefix-path
if ! podman container exists $CTR; then
    podman run -d --name $CTR --security-opt label=disable --network none \
        -v $D:/rig -v $D/prefix:$PREFIX -v $HOME/pp-build/src:/pp/src:ro $IMAGE sleep infinity >/dev/null
fi
podman start $CTR >/dev/null
podman exec $CTR sh -c 'pgrep -x dbus-daemon >/dev/null || { rm -f /rig/run/bus; dbus-daemon --session --address=unix:path=/rig/run/bus --fork --nopidfile; }'
touch_ok=$(swaymsg -s $(ls $D/run/sway-ipc.*.sock | head -1) -t get_inputs | grep -c "pp-touch-$NAME" || true)
echo "rig '$NAME' up: ${W}x${H} logical, scale $SCALE, touchscreen seen by sway: $([ "$touch_ok" -gt 0 ] && echo yes || echo NO)"
EOF
}

# The app's environment inside the rig container, as "export" lines.
app_env() {
    cat <<EOF
P=\$(cat /rig/prefix-path)
export HOME=/rig/home XDG_RUNTIME_DIR=/rig/run WAYLAND_DISPLAY=wayland-1 GDK_BACKEND=wayland
export DBUS_SESSION_BUS_ADDRESS=unix:path=/rig/run/bus
export XDG_DATA_HOME=/rig/home/data XDG_CACHE_HOME=/rig/home/cache XDG_CONFIG_HOME=/rig/home/config
export LD_LIBRARY_PATH=\$P/lib GSETTINGS_SCHEMA_DIR=\$P/share/glib-2.0/schemas
export XDG_DATA_DIRS=\$P/share:/usr/local/share:/usr/share
export GSK_RENDERER=$RIG_GSK RUST_BACKTRACE=1 GSETTINGS_BACKEND=memory
export APP_ID=$APP_ID CACHE_DIR=/rig/home/cache/automation
EOF
}

ctr_sh() { { app_env; cat; } | vm podman exec -i "$CTR" sh -s -- "$@"; }

do_stop() {
    ctr_sh <<'EOF'
pkill -x strizh 2>/dev/null || true
for i in 1 2 3 4 5 6 7 8 9 10; do pgrep -x strizh >/dev/null || break; sleep 0.2; done
pkill -9 -x strizh 2>/dev/null || true
EOF
}

do_run() {
    do_stop
    # A private copy of the build: a later build must not replace the files of
    # a running app.
    vm_sh <<'EOF'
rsync -a --delete $HOME/pp-build/prefix/ $D/prefix/
EOF
    local extra=""
    for kv in "$@"; do extra="$extra export $(printf '%q' "$kv");"; done
    ctr_sh <<EOF
glib-compile-schemas \$P/share/glib-2.0/schemas
mkdir -p \$XDG_DATA_HOME \$XDG_CACHE_HOME \$XDG_CONFIG_HOME/gtk-4.0
# As a phone shell does: no window buttons in header bars.
printf '[Settings]\ngtk-decoration-layout=:\n' > \$XDG_CONFIG_HOME/gtk-4.0/settings.ini
rm -f /rig/scroll.log
export PAPER_PLANE_DEMO=1
$extra
nohup \$P/bin/strizh >/rig/app.log 2>&1 &
for i in \$(seq 1 150); do
    gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.NameHasOwner $APP_ID 2>/dev/null | grep -q true && break
    sleep 0.2
done
pgrep -x strizh >/dev/null || { echo "the app exited:"; tail -30 /rig/app.log; exit 1; }
sleep 2
echo "app running (demo mode)"
EOF
}

touch_cmd() { vm_sh "$@" <<'EOF'
python3 $D/touchd.py send $D/touch.sock "$@"
EOF
}

cmd="${1:-help}"; shift || true
case "$cmd" in
    up)        do_up "$@" ;;
    image)     do_image ;;
    build)     with_build_lock "$SRC/build-aux/dev/build-phone.sh" build ;;
    run)       do_run "$@" ;;
    stop)      do_stop ;;
    size)      do_up "$@" ;;
    tap|double-tap|long-press|swipe|path|move|up-finger)
               [ "$cmd" = up-finger ] && cmd=up
               touch_cmd "$cmd" "$@" ;;
    down)      if [ $# -ge 2 ]; then touch_cmd down "$@"; else "$0" down-rig; fi ;;
    lift)      touch_cmd up ;;
    mouse-move|mouse-click|mouse-off)
               touch_cmd "$cmd" "$@" ;;
    shot)      out="${1:?shot OUT.png}"
               vm_sh > "$out" <<'EOF'
$WL grim -
EOF
               echo "$out" ;;
    drive)     { app_env; echo 'exec bash /pp/src/build-aux/dev-drive.sh "$@"'; } | vm podman exec -i "$CTR" sh -s -- "$@" ;;
    cat)       vm_sh "${1:?cat FILE}" <<'EOF'
cat "$D/$1"
EOF
               ;;
    logs)      vm_sh "${1:-40}" <<'EOF'
tail -n "$1" $D/app.log
EOF
               ;;
    sh)        ctr_sh <<EOF
$*
EOF
               ;;
    status)    vm_sh <<'EOF'
echo "rig: $NAME   size: $(cat $D/size 2>/dev/null || echo ?)"
pgrep -f "sway -c $D/sway.conf" >/dev/null && echo "sway: running" || echo "sway: not running"
pgrep -f "touchd.py serve $D/touch.sock" >/dev/null && echo "touchscreen: running" || echo "touchscreen: not running"
podman exec $CTR pgrep -x strizh >/dev/null 2>&1 && echo "app: running" || echo "app: not running"
EOF
               ;;
    down-rig)  vm_sh <<'EOF'
podman rm -f -t 1 $CTR >/dev/null 2>&1 || true
pkill -f "sway -c $D/sway.conf" 2>/dev/null || true
pkill -f "touchd.py serve $D/touch.sock" 2>/dev/null || true
rm -f $D/touch.sock
# The seatd started for this rig alone, if there was need of one.
[ -f $D/seatd.pid ] && { sudo kill "$(cat $D/seatd.pid)" 2>/dev/null || true; rm -f $D/seatd.pid; }
echo "rig '$NAME' down"
EOF
               ;;
    *) sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
