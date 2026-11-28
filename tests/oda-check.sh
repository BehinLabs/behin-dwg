#!/usr/bin/env bash
# Check that the ODA File Converter reads the DWG files this crate writes.
# LibreDWG and our own reader accept more than the ODA does, so this is the
# stricter test of the writers. Run manually; needs `oda-file-converter`
# (and a corpus, see fetch-corpus.sh).
#
#   tests/oda-check.sh                 # every corpus drawing, several versions
#   tests/oda-check.sh a.dxf b.dwg     # given files
#
# Each input is converted to every version in VERSIONS with `behin-dwg
# convert`; the ODA then converts the results to DXF. A `.err` file next to
# the output means it could not read the drawing; its text names the object.
set -euo pipefail
cd "$(dirname "$0")/.."
VERSIONS=${VERSIONS:-"R2000 R2004 R2007 R2010 R2018"}
dwgdump=${DWGDUMP:-target/release/behin-dwg}
[ -x "$dwgdump" ] || cargo build -q --release -p behin-dwg-cli
work=$(mktemp -d)
mkdir -p "$work/in" "$work/out"
inputs=("$@")
[ ${#inputs[@]} -eq 0 ] && inputs=(corpus/libredwg/*.dxf corpus/libredwg/*.dwg)
for f in "${inputs[@]}"; do
  b=$(basename "${f%.*}")_${f##*.}
  for v in $VERSIONS; do
    "$dwgdump" convert "$f" "$work/in/${b}_$v.dwg" --version "$v" >/dev/null 2>&1 || true
  done
done
(cd "$work" && QT_QPA_PLATFORM=offscreen oda-file-converter in out ACAD2018 DXF 0 1 "*.DWG" >/dev/null 2>&1) || true
ok=0; bad=0
for f in "$work"/in/*.dwg; do
  n=$(basename "$f" .dwg)
  if [ -f "$work/out/$n.dxf.err" ]; then
    bad=$((bad + 1))
    echo "FAIL $n: $(grep -v '^$' "$work/out/$n.dxf.err" | grep -v 'OdError\|Cannot set' | head -2 | tr '\n' ' ')"
  else
    ok=$((ok + 1))
  fi
done
echo "read by the ODA: $ok, not: $bad  (files in $work)"
