#!/usr/bin/env bash
# Smoke test of the built plugin with the installed ogr2ogr/ogrinfo: writes a
# DWG and a DXF from GeoJSON and checks what reads back. Run ./build.sh first.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
# GDAL_DRIVER_PATH, when set, names where the built driver is (the release
# image's test stage); otherwise it is ./build.sh's output.
export GDAL_DRIVER_PATH="${GDAL_DRIVER_PATH:-$here/build/gdal-$(gdal-config --version)}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/in.geojson" <<'JSON'
{"type":"FeatureCollection","features":[
{"type":"Feature","properties":{"Layer":"roads","Color":"#ff0000"},"geometry":{"type":"LineString","coordinates":[[0,0,1],[10,0,2]]}},
{"type":"Feature","properties":{"Layer":"lots"},"geometry":{"type":"Polygon","coordinates":[[[0,0],[20,0],[20,20],[0,0]]]}},
{"type":"Feature","properties":{"Layer":"labels","Text":"Hi","Height":2.5},"geometry":{"type":"Point","coordinates":[3,4]}}]}
JSON
# Writes `$1` and checks what reads back from `$2` (the same file, or another
# path to it).
check() {
  local dst=$1 src=$2
  ogr2ogr -f DWGLIB "$dst" "$tmp/in.geojson" -a_srs EPSG:32639 -dsco VERSION=R2018
  out=$(ogrinfo -ro -al -if DWGLIB "$src")
  for want in "Feature Count: 3" "Layer (String) = roads" "LINESTRING Z" "POLYGON Z" "Text (String) = Hi" "UTM zone 39N"; do
    grep -qF "$want" <<<"$out" || { echo "FAIL ($src): missing '$want'" >&2; exit 1; }
  done
  echo "ok: $src"
}
for ext in dwg dxf; do
  check "$tmp/out.$ext" "$tmp/out.$ext"
  # Through GDAL's virtual file systems: written into a zip, read from it.
  check "/vsizip/$tmp/out-$ext.zip/out.$ext" "/vsizip/$tmp/out-$ext.zip/out.$ext"
  # Read through a VSI path the C library cannot open.
  size=$(stat -c %s "$tmp/out.$ext")
  out=$(ogrinfo -ro -so -al -if DWGLIB "/vsisubfile/0_$size,$tmp/out.$ext")
  grep -qF "Feature Count: 3" <<<"$out" || { echo "FAIL (/vsisubfile/ $ext)" >&2; exit 1; }
  echo "ok: /vsisubfile/ $ext"
done
