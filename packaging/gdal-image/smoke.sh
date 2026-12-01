#!/usr/bin/env bash
# Checks the driver and the CLI inside the image's test stage (Debian with
# gdal-bin only): the driver loads from GDAL's default plugin directory, the
# plugin's own smoke test passes, and a DXF header variable ($PROJECTNAME,
# which downstream exports use as a watermark) survives DXF -> DWG -> DXF.
# Prints a short report on success; any failure exits non-zero.
set -euo pipefail

fail() { echo "smoke: FAIL: $*" >&2; exit 1; }

# Command output is captured before grepping: under pipefail, `cmd | grep -q`
# fails when grep exits early and cmd gets SIGPIPE.
formats=$(ogrinfo --formats)
grep -q '^ *DWGLIB ' <<<"$formats" || fail "GDAL does not list the DWGLIB driver"

# Which driver GDAL picks without -if: DXF for .dxf, DWGLIB for .dwg.
driver_of() {
    local info
    info=$(ogrinfo -ro -so "$1" 2>&1) || fail "ogrinfo could not open $1: $info"
    sed -n "s/.*using driver \`\([^']*\)' successful.*/\1/p" <<<"$info"
}

plugin_dir=/usr/lib/x86_64-linux-gnu/gdalplugins
[ -f "$plugin_dir/gdal_DWGLIB.so" ] || fail "no driver in $plugin_dir"
GDAL_DRIVER_PATH=$plugin_dir /smoke/test.sh >&2 || fail "gdal-plugin/test.sh"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat >"$tmp/in.geojson" <<'JSON'
{"type":"FeatureCollection","features":[
{"type":"Feature","properties":{"Layer":"roads"},"geometry":{"type":"LineString","coordinates":[[0,0],[10,0]]}}]}
JSON
ogr2ogr -f DXF "$tmp/plain.dxf" "$tmp/in.geojson" || fail "GDAL could not write the input DXF"
d=$(driver_of "$tmp/plain.dxf")
[ "$d" = DXF ] || fail ".dxf opened with '$d', not GDAL's DXF driver (drivers.ini order)"

# Put $PROJECTNAME at the start of the HEADER section (GDAL's template has none).
mark="SMOKE-WATERMARK-7f3a"
awk -v mark="$mark" '
    { print }
    !done && $0 ~ /^HEADER\r?$/ { print "  9"; print "$PROJECTNAME"; print "  1"; print mark; done = 1 }
' "$tmp/plain.dxf" >"$tmp/marked.dxf"
grep -q "$mark" "$tmp/marked.dxf" || fail "could not add \$PROJECTNAME to the DXF"

behin-dwg convert "$tmp/marked.dxf" "$tmp/out.dwg" --version R2010 >&2 || fail "DXF -> DWG"
[ "$(head -c 6 "$tmp/out.dwg")" = AC1024 ] || fail "the DWG is not R2010 (AC1024)"
d=$(driver_of "$tmp/out.dwg")
[ "$d" = DWGLIB ] || fail ".dwg opened with '$d', not DWGLIB (drivers.ini order)"
info=$(ogrinfo -ro -so -al "$tmp/out.dwg")
grep -q 'Feature Count: 1' <<<"$info" || fail "the driver does not read the converted DWG"
behin-dwg convert "$tmp/out.dwg" "$tmp/back.dxf" >&2 || fail "DWG -> DXF"
grep -q "$mark" "$tmp/back.dxf" || fail "\$PROJECTNAME did not survive DXF -> DWG -> DXF"

echo "gdal $(gdal-config --version 2>/dev/null || ogrinfo --version)"
echo "driver $plugin_dir/gdal_DWGLIB.so: ok (order: DXF for .dxf, DWGLIB for .dwg)"
echo "behin-dwg convert DXF -> DWG R2010 -> DXF with \$PROJECTNAME: ok"
