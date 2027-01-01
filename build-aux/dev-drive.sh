#!/usr/bin/env bash
#
# Development automation driver for Strizh (Devel builds only).
#
# Drives the running Devel flatpak over its D-Bus action group and reads back
# artifacts (screenshots, message dumps, the chat list) from the app cache dir.
# This is the host-side counterpart to `src/automation.rs`; together they form a
# headless act -> screenshot -> inspect loop for development.
#
# Usage:
#   build-aux/dev-drive.sh run-headless        # start the app under broadway (no display)
#   build-aux/dev-drive.sh screenshot [OUT]    # capture window -> OUT (default: /tmp/pp-shot.png)
#   build-aux/dev-drive.sh list-chats          # dump loaded chats -> stdout
#   build-aux/dev-drive.sh action NAME [PARAM] # run a widget action, e.g. session.show-preferences;
#                                              # PARAM is GVariant text: "int64 5", "'privacy'", "(int64 1, int64 2)"
#   build-aux/dev-drive.sh action-x NAME ID    # ... with an int64 target, e.g. session.show-gifts 2
#   build-aux/dev-drive.sh action-xx NAME A B  # ... with an (int64, int64) target
#   build-aux/dev-drive.sh action-s NAME TEXT  # ... with a string target, e.g. preferences.open-page privacy
#   build-aux/dev-drive.sh click TARGET        # activate the widget labelled/tooltipped/id'd TARGET in the
#                                              # topmost popover, dialog or window ("Privacy#2" = second match)
#   build-aux/dev-drive.sh type TEXT           # replace the text of the focused (or first) text field there
#   build-aux/dev-drive.sh ui                  # dump the visible widget tree of the topmost dialog -> stdout
#   build-aux/dev-drive.sh back                # pop one page of the topmost navigation view
#   build-aux/dev-drive.sh scroll-page PIXELS  # scroll the topmost dialog's content
#   build-aux/dev-drive.sh close-dialogs       # close every popover, dialog and secondary window
#   build-aux/dev-drive.sh profile CHAT        # open a chat's profile window
#   build-aux/dev-drive.sh click where:LABEL   # press nothing, print the match's place in the window: "ok: X Y W H"
#   build-aux/dev-drive.sh focus               # the focused widget of the topmost window and its ancestors
#   build-aux/dev-drive.sh watch-frames        # from now on: a line `pp-act …` on stderr per frame over 4 ms
#   build-aux/dev-drive.sh menu MSG            # open the context menu of an on-screen message
#   build-aux/dev-drive.sh popover-shot [OUT]  # capture the open popover -> OUT (default: /tmp/pp-popover.png)
#   build-aux/dev-drive.sh resize W H          # give every window WxH logical px, also the ones opened
#                                              # later (0 0 stops); prints the size got and the minimum
#   build-aux/dev-drive.sh shot-scale SCALE    # screenshots as a screen of that density renders the
#                                              # window (2, 2.5, 3; 1 ends it): SCALE times the pixels
#   build-aux/dev-drive.sh measure             # what does not fit the topmost surface: widgets past the
#                                              # edge, min width above the window, targets under 44x44
#   build-aux/dev-drive.sh long-press TARGET   # replay a touch long press on a widget ("message:ID" for a
#                                              # message of the open chat)
#   build-aux/dev-drive.sh scroll PIXELS       # scroll the open chat (negative = older)
#   build-aux/dev-drive.sh double-click MSG    # replay a double click on a message of the open chat
#   build-aux/dev-drive.sh secondary-click MSG # replay a right click on a message (opens its menu the real way)
#   build-aux/dev-drive.sh bench SPEED SECONDS # frame statistics of the main window; SPEED px/s scrolls the
#                                              # open chat (negative = older first), 0 counts idle frames;
#                                              # also the main thread's work per frame and its CPU time
#   build-aux/dev-drive.sh bench-seen SPEED SECONDS SPAN
#                                              # the same, turning round every SPAN px: back and forth over
#                                              # content already shown (the first pass is not counted)
#   build-aux/dev-drive.sh bench-list SPEED SECONDS
#                                              # the same for the chat list on screen
#   build-aux/dev-drive.sh window VERB         # close | hide | minimize | present the main window
#   build-aux/dev-drive.sh startup             # ms from start-up to the first frame and the first chat row
#   build-aux/dev-drive.sh inspect-history     # model, adjustment and realised rows of the open chat
#   build-aux/dev-drive.sh demo-media [DIR]    # make the optional demo media (GIFs, a video, .tgs, .tgv)
#                                              # with ffmpeg and gzip; DIR defaults to the demo cache
#   build-aux/dev-drive.sh list-messages CHAT  # dump newest messages of a chat -> stdout
#   build-aux/dev-drive.sh describe MSG CHAT    # dump a message's full TDLib object -> stdout
#   build-aux/dev-drive.sh new-test-client     # begin a test-DC login
#   build-aux/dev-drive.sh phone NUMBER        # submit phone number (test-DC: e.g. 9996612345)
#   build-aux/dev-drive.sh code CODE           # submit login code   (test-DC: DC digit x5, e.g. 11111)
#   build-aux/dev-drive.sh password PW         # submit 2FA password
#   build-aux/dev-drive.sh open CHAT           # open a chat by id
#   build-aux/dev-drive.sh send CHAT TEXT      # send a text message
#   build-aux/dev-drive.sh react CHAT MSG EMOJI# add a reaction
#
# Environment:
#   APP_ID   application id (default io.github.toxblh.Strizh.Devel)
#   CACHE_DIR  automation output directory (default: the Devel flatpak cache)

set -euo pipefail

APP_ID="${APP_ID:-io.github.toxblh.Strizh.Devel}"
OBJ_PATH="/$(echo "$APP_ID" | tr '.' '/')"
CACHE_DIR="${CACHE_DIR:-$HOME/.var/app/$APP_ID/cache/automation}"
GDBUS="${GDBUS:-gdbus}"

variant_string() {
    local value="${1-}" backslash=$'\\'
    value=${value//"$backslash"/"$backslash$backslash"}
    value=${value//\'/\\\'}
    value=${value//$'\n'/\\n}
    value=${value//$'\r'/\\r}
    value=${value//$'\t'/\\t}
    printf "'%s'" "$value"
}

variant_int64() {
    if [[ ! ${1-} =~ ^-?[0-9]+$ ]]; then
        echo "invalid int64: ${1-}" >&2
        return 1
    fi
    printf 'int64 %s' "$1"
}

activate() {
    # $1 = action name, $2 = GVariant parameter array text (e.g. "[<int64 5>]"), default "[]"
    "$GDBUS" call --session \
        --dest "$APP_ID" \
        --object-path "$OBJ_PATH" \
        --method org.gtk.Actions.Activate \
        "$1" "${2:-[]}" "{}" >/dev/null
}

# Remove an old artifact before activating its producer. Actions may complete
# synchronously, so freshness must be established before the D-Bus call.
request_artifact() {
    # $1 = file, $2 = timeout, $3 = action, $4 = optional parameters
    rm -f -- "$CACHE_DIR/$1"
    activate "$3" "${4:-[]}" || return
    wait_for "$1" "$2"
}

# Wait for an artifact file to be written, then return its path.
wait_for() {
    # $1 = file under CACHE_DIR, $2 = timeout seconds
    local f="$CACHE_DIR/$1" deadline=$(( SECONDS + ${2:-5} ))
    while [ "$SECONDS" -lt "$deadline" ]; do
        [ -f "$f" ] && { echo "$f"; return 0; }
        sleep 0.2
    done
    echo "timed out waiting for $f" >&2
    return 1
}

cmd="${1:-}"; shift || true
case "$cmd" in
    run-headless)
        # Start a headless broadway display and launch the Devel app on it.
        # Requires GTK built with -Dbroadway-backend=true (see the manifest).
        broadwayd :5 &
        sleep 1
        flatpak run \
            --filesystem="$XDG_RUNTIME_DIR" \
            --env=GDK_BACKEND=broadway \
            --env=BROADWAY_DISPLAY=:5 \
            "$APP_ID" &
        echo "app starting under broadway :5 (pid $!)"
        ;;
    screenshot)
        out="${1:-/tmp/pp-shot.png}"
        f=$(request_artifact screenshot.png 8 auto-screenshot)
        cp "$f" "$out"
        echo "$out"
        ;;
    action|action-x|action-xx|action-s)
        # Any widget action; the bridge finds a widget that knows it.
        name=$(variant_string "$1")
        case "$cmd" in
            action)    param="${2-}" ;;
            action-x)  param=$(variant_int64 "$2") ;;
            action-xx) param="($(variant_int64 "$2"), $(variant_int64 "$3"))" ;;
            action-s)  param=$(variant_string "$2") ;;
        esac
        f=$(request_artifact action.txt 5 auto-action "[<($name, $(variant_string "$param"))>]")
        cat "$f"
        grep -q '^ok' "$f"
        ;;
    click)
        f=$(request_artifact click.txt 5 auto-click "[<$(variant_string "$1")>]")
        cat "$f"
        grep -q '^ok' "$f"
        ;;
    type)
        f=$(request_artifact type.txt 5 auto-type "[<$(variant_string "$1")>]")
        cat "$f"
        grep -q '^ok' "$f"
        ;;
    ui)
        f=$(request_artifact ui.txt 5 auto-dump-ui)
        cat "$f"
        ;;
    focus)
        f=$(request_artifact focus.txt 5 auto-focus)
        cat "$f"
        ;;
    back)          activate auto-back ;;
    watch-frames)  activate auto-watch-frames ;;
    close-dialogs) activate auto-close-dialogs ;;
    scroll-page)   activate auto-scroll-top "[<double $1>]" ;;
    shot-scale)    activate auto-shot-scale "[<double $1>]" ;;
    profile)       chat=$(variant_int64 "$1"); activate auto-user-info "[<$chat>]" ;;
    menu)          msg=$(variant_int64 "$1"); activate auto-message-menu "[<$msg>]" ;;
    resize)
        if [[ ! ${1-} =~ ^[0-9]+$ || ! ${2-} =~ ^[0-9]+$ ]]; then
            echo "usage: $0 resize WIDTH HEIGHT" >&2
            exit 2
        fi
        f=$(request_artifact resize.txt 5 auto-resize "[<($1, $2)>]")
        cat "$f"
        ! grep -q '^error' "$f"
        ;;
    measure)
        f=$(request_artifact measure.txt 8 auto-measure)
        cat "$f"
        ;;
    long-press)
        f=$(request_artifact longpress.txt 5 auto-long-press "[<$(variant_string "$1")>]")
        cat "$f"
        grep -q '^ok' "$f"
        ;;
    popover-shot)
        out="${1:-/tmp/pp-popover.png}"
        f=$(request_artifact popover.png 8 auto-screenshot-popover)
        cp "$f" "$out"
        echo "$out"
        ;;
    double-click)
        f=$(request_artifact doubleclick.txt 5 auto-double-click "[<$(variant_string "$1")>]")
        cat "$f"
        grep -q '^ok' "$f"
        ;;
    secondary-click)
        f=$(request_artifact secondaryclick.txt 5 auto-secondary-click "[<$(variant_string "$1")>]")
        cat "$f"
        grep -q '^ok' "$f"
        ;;
    bench|bench-list)
        secs="${2:-10}"
        f=$(request_artifact bench.txt "$(( ${secs%.*} + 8 ))" "auto-$cmd" "[<(double $1, double $secs)>]")
        cat "$f"
        ;;
    bench-seen)
        secs="${2:-10}"
        f=$(request_artifact bench.txt "$(( ${secs%.*} + 8 ))" auto-bench-seen "[<(double $1, double $secs, double ${3:-2400})>]")
        cat "$f"
        ;;
    window)
        f=$(request_artifact window.txt 5 auto-window "[<$(variant_string "$1")>]")
        cat "$f"
        ;;
    startup)
        cat "$CACHE_DIR/startup.txt"
        ;;
    inspect-history)
        f=$(request_artifact history.txt 5 auto-inspect-history)
        cat "$f"
        ;;
    demo-media)
        # Files src/demo/extras.rs picks up when they exist. Run before the app starts.
        dir="${1:-$(dirname "$CACHE_DIR")/demo-media}"
        mkdir -p "$dir"
        clip() {
            # $1 = file, $2 = size, $3 = seconds, $4 = lavfi source
            [[ -f "$dir/$1" ]] || ffmpeg -y -loglevel error -f lavfi -i "$4=size=$2:rate=25" -t "$3" \
                -pix_fmt yuv420p -c:v libx264 -an "$dir/$1"
        }
        clip gif-0.mp4 320x240 3 testsrc2
        clip gif-1.mp4 320x240 3 testsrc
        clip gif-2.mp4 320x240 3 smptebars
        clip gif-3.mp4 320x240 3 mandelbrot
        clip gif-4.mp4 320x240 3 rgbtestsrc
        clip gif-5.mp4 320x240 3 pal75bars
        clip marmot.mp4 480x360 4 testsrc2
        clip clip.mp4 640x360 5 testsrc2
        clip summit.mp4 1280x720 6 mandelbrot
        # A minimal Lottie: a circle that grows and shrinks, and a square that turns.
        lottie() {
            # $1 = file, $2 = shape type (el | rc), $3 = colour
            printf '%s' '{"v":"5.5.2","fr":60,"ip":0,"op":120,"w":512,"h":512,"nm":"demo","ddd":0,"assets":[],"layers":[{"ddd":0,"ind":1,"ty":4,"nm":"s","sr":1,"ks":{"o":{"a":0,"k":100},"r":{"a":1,"k":[{"t":0,"s":[0],"i":{"x":[0.5],"y":[1]},"o":{"x":[0.5],"y":[0]}},{"t":120,"s":[360]}]},"p":{"a":0,"k":[256,256,0]},"a":{"a":0,"k":[0,0,0]},"s":{"a":1,"k":[{"t":0,"s":[60,60,100],"i":{"x":[0.5,0.5,0.5],"y":[1,1,1]},"o":{"x":[0.5,0.5,0.5],"y":[0,0,0]}},{"t":60,"s":[110,110,100],"i":{"x":[0.5,0.5,0.5],"y":[1,1,1]},"o":{"x":[0.5,0.5,0.5],"y":[0,0,0]}},{"t":120,"s":[60,60,100]}]}},"ao":0,"shapes":[{"ty":"gr","it":[{"ty":"'"$2"'","d":1,"s":{"a":0,"k":[300,300]},"p":{"a":0,"k":[0,0]},"r":{"a":0,"k":40},"nm":"p"},{"ty":"fl","c":{"a":0,"k":['"$3"',1]},"o":{"a":0,"k":100},"r":1,"nm":"f"},{"ty":"tr","p":{"a":0,"k":[0,0]},"a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]},"r":{"a":0,"k":0},"o":{"a":0,"k":100},"sk":{"a":0,"k":0},"sa":{"a":0,"k":0},"nm":"t"}],"nm":"g"}],"ip":0,"op":120,"st":0,"bm":0}]}' \
                | gzip -n >"$dir/$1"
        }
        [[ -f "$dir/sticker-anim-0.tgs" ]] || lottie sticker-anim-0.tgs el "0.96,0.62,0.2"
        [[ -f "$dir/sticker-anim-1.tgs" ]] || lottie sticker-anim-1.tgs rc "0.3,0.6,0.95"
        # A .tgv chat pattern: gzip of a small SVG.
        [[ -f "$dir/pattern.tgv" ]] || printf '%s' '<svg xmlns="http://www.w3.org/2000/svg" width="360" height="720" viewBox="0 0 360 720"><g fill="none" stroke="#000" stroke-width="3"><circle cx="60" cy="60" r="28"/><circle cx="240" cy="150" r="40"/><path d="M40 260 l40 -60 l40 60 z"/><path d="M200 330 q40 -70 80 0 t80 0"/><rect x="60" y="400" width="70" height="50" rx="10"/><circle cx="270" cy="500" r="24"/><path d="M50 600 l30 -40 l30 40 l30 -40 l30 40"/><circle cx="300" cy="660" r="34"/></g></svg>' \
            | gzip -n >"$dir/pattern.tgv"
        ls -l "$dir" | grep -E 'mp4|tgs|tgv'
        ;;
    scroll)
        # Scroll the open chat by PIXELS (negative = towards older messages).
        activate auto-scroll-by "[<double $1>]"
        ;;
    list-chats)
        f=$(request_artifact chats.txt 5 auto-list-chats)
        cat "$f"
        ;;
    list-messages)
        chat=$(variant_int64 "$1")
        f=$(request_artifact messages.txt 8 auto-list-messages "[<$chat>]")
        cat "$f"
        ;;
    describe)
        msg=$(variant_int64 "$1"); chat=$(variant_int64 "$2")
        f=$(request_artifact message.txt 8 auto-describe-message "[<($chat, $msg)>]")
        cat "$f"
        ;;
    new-test-client) activate auto-new-test-client ;;
    phone)    value=$(variant_string "$1"); activate auto-submit-phone "[<$value>]" ;;
    code)     value=$(variant_string "$1"); activate auto-submit-code "[<$value>]" ;;
    password) value=$(variant_string "$1"); activate auto-submit-password "[<$value>]" ;;
    open)     chat=$(variant_int64 "$1"); activate auto-open-chat "[<$chat>]" ;;
    send)
        chat=$(variant_int64 "$1"); text=$(variant_string "$2")
        activate auto-send-text "[<($chat, $text)>]"
        ;;
    react)
        chat=$(variant_int64 "$1"); msg=$(variant_int64 "$2"); emoji=$(variant_string "$3")
        activate auto-react "[<($chat, $msg, $emoji)>]"
        ;;
    *)
        grep '^#' "$0" | sed 's/^# \{0,1\}//'
        exit 1
        ;;
esac
