#!/usr/bin/env bash
# Exercise the native XFWM shortcuts in a disposable X session. The app must
# load its embedded UI without using a source tree or the developer's profile.
set -euo pipefail
umask 077
bin=${VECTOCODE_DESKTOP_BIN:-"$PWD/target/release/vectocode-desktop"}
ui=$PWD/ui/dist
test -x "$bin"
test -d "$ui/assets"
profile=$(mktemp -d)
trap 'rm -rf -- "$profile"' EXIT
cp "$bin" "$profile/vectocode-desktop"
cd "$profile"
unset VECTOCODE_UI_DIR DBUS_SESSION_BUS_ADDRESS
export HOME="$profile" XDG_CONFIG_HOME="$profile/config" XDG_DATA_HOME="$profile/share"
export XDG_CACHE_HOME="$profile/cache" XDG_RUNTIME_DIR="$profile/runtime"
export VECTOCODE_DATA_DIR="$profile/db" VECTOCODE_TEST_ADAPTER=1
export GDK_BACKEND=x11 WEBKIT_DISABLE_DMABUF_RENDERER=1 LIBGL_ALWAYS_SOFTWARE=1
mkdir "$XDG_RUNTIME_DIR"

dbus-run-session -- xvfb-run -a -s '-screen 0 1490x920x24' bash -eu <<'SESSION'
xfwm4 --compositor=off >wm.log 2>&1 &
wm=$!
sleep 1
xmessage -buttons OK:0 -title "Reference window" -geometry 500x450 "Second application" &
other=$!
./vectocode-desktop >desktop.log 2>&1 &
app=$!
trap 'kill "$app" "$other" "$wm" 2>/dev/null || true' EXIT
for i in $(seq 1 100); do
    kill -0 "$app" || { cat desktop.log; exit 1; }
    win=$(xdotool search --onlyvisible --name '^VectoCode' | tail -1)
    if test -n "$win"; then break; fi
    sleep .5
done
test -n "$win"
sleep 10
xdotool windowactivate --sync "$win" key Escape
right=$(xdotool search --onlyvisible --name '^Reference window' | tail -1)
test -n "$right"
tile() {
    local id=$1 shortcut=$2 size=$3
    for attempt in 1 2 3; do
        xdotool windowactivate --sync "$id"
        sleep .6
        xdotool key --clearmodifiers "$shortcut"
        sleep 1
        if xdotool getwindowgeometry "$id" | grep -q "Geometry: $size$"; then
            xdotool getwindowgeometry "$id"
            return 0
        fi
    done
    xdotool getwindowgeometry "$id"
    return 1
}
# A successful snap alone can hide stale media rules in WebKitGTK. With the
# fresh dark theme the lower-right area contains a solid silver Send circle
# (over 800 bright pixels). No dot or label alone can satisfy this bound.
measure_composer() {
    import -window "$win" -depth 8 rgb:- | python3 -c '
import sys
width, height = map(int, sys.argv[1:])
pixels = sys.stdin.buffer.read()
if len(pixels) != width * height * 3:
    sys.exit("Unexpected client size")
def lit(y, start, end, threshold):
    return sum(min(pixels[i:i+3]) > threshold
               for i in range((y*width + start)*3, (y*width + end)*3, 3))
rows = [(y, lit(y, width-80, width-8, 170)) for y in range(180, height-8)]
if sum(n for _, n in rows) < 650:
    sys.exit("Send control missing or cut off at %s x %s" % (width, height))
# A 44px Send could pass the area check even when WebKit placed the left
# group on a different row. Locate the solid circle and check both leading
# glyphs at its center line in this fixed-scale, empty profile.
band = [y for y, n in rows if n >= 17]
if not 24 <= len(band) <= 35:
    sys.exit("Expected the compact Send control at %s x %s" % (width, height))
mid = (band[0] + band[-1]) // 2
for x in (20, 58):
    if sum(lit(y, x, x+36, 115) for y in range(mid-8, mid+9)) < 10:
        sys.exit("Composer controls do not share a row at %s x %s" % (width, height))' "$1" "$2"
}
# Window geometry changes before WebKit has painted. Wait for a matching
# frame without resizing again or changing the pixel threshold.
check_composer() {
    for attempt in 1 2 3 4 5 6; do
        if measure_composer "$@" 2>frame.log; then
            echo "Composer aligned at $1 x $2 on sample $attempt"
            return 0
        fi
        sleep .25
    done
    cat frame.log >&2
    return 1
}
tile "$right" super+KP_Right 735x886
tile "$win" super+KP_Left 735x886
xpos() { xdotool getwindowgeometry --shell "$1" | sed -n 's/^X=//p'; }
test $(( $(xpos "$win") + 735 )) -le "$(xpos "$right")"
check_composer 735 886
tile "$win" alt+F10 1490x896
xdotool key alt+F10
sleep 1
xdotool windowminimize "$win"
sleep .5
xdotool windowactivate --sync "$win"
sleep 1
xdotool search --onlyvisible --name '^VectoCode' | grep -Fx "$win"
tile "$win" super+KP_Home 735x426
check_composer 735 426
xdotool windowsize "$win" 480 360
sleep 1
check_composer 480 360
xdotool key Escape
sleep .5
xdotool key alt+f
sleep .5
xdotool key End Return
for i in $(seq 1 20); do
    if ! kill -0 "$app" 2>/dev/null; then break; fi
    sleep .5
done
if kill -0 "$app" 2>/dev/null; then echo "Quit failed"; exit 1; fi
wait "$app"
SESSION
diff -qr "$ui/assets" "$profile/db/ui-dist/assets"
echo "PASS  native halves, maximize, minimize and restore, quarter, quit and bundled assets"
