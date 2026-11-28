#!/bin/bash
# Opens a file in the viewer on a virtual X display, saves a screenshot, and
# quits. Needs Xvfb running on the display (default :100), e.g. `Xvfb :100 -ac &`.
#
#   tests/viewer-shot.sh out.png file.dwg [VAR=value ...]
#
# The VAR=value pairs are DWGVIEW_* debug settings (see docs/debugging-tools.md).
# Uses target/release/behin-dwg-view, or $BIN. An existing out.png is replaced.
out=$1; file=$2; shift 2
root=$(cd "$(dirname "$0")/.." && pwd)
rm -f "$out"
env -u WAYLAND_DISPLAY DISPLAY=${XDISPLAY:-:100} "$@" DWGVIEW_SHOT="$out" "${BIN:-$root/target/release/behin-dwg-view}" "$file" >/dev/null 2>&1 &
pid=$!
for _ in $(seq 1 240); do [ -s "$out" ] && break; sleep 1; done
sleep 1; kill $pid 2>/dev/null; wait $pid 2>/dev/null
[ -s "$out" ] || { echo "no screenshot made" >&2; exit 1; }
