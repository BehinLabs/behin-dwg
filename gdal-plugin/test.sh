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
for ext in dwg dxf; do
  ogr2ogr -f DWGLIB "$tmp/out.$ext" "$tmp/in.geojson" -a_srs EPSG:32639 -dsco VERSION=R2018
  out=$(ogrinfo -ro -al -if DWGLIB "$tmp/out.$ext")
  for want in "Feature Count: 3" "Layer (String) = roads" "LINESTRING Z" "POLYGON Z" "Text (String) = Hi" "UTM zone 39N"; do
    grep -qF "$want" <<<"$out" || { echo "FAIL ($ext): missing '$want'" >&2; exit 1; }
  done
  echo "ok: $ext"
done
