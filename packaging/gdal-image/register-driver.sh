#!/bin/sh
# Places DWGLIB in GDAL's driver order (drivers.ini), right after DXF and
# before CAD. A plugin missing from drivers.ini is registered before every
# other driver, so without this DWGLIB would take .dxf files from GDAL's DXF
# driver; after CAD, the CAD driver (libopencad) would take R2000 .dwg files.
#
#   register-driver.sh [drivers.ini]
#
# Default: Debian's /usr/lib/<multiarch>/gdalplugins/drivers.ini. Idempotent.
set -eu

ini=${1:-/usr/lib/x86_64-linux-gnu/gdalplugins/drivers.ini}

[ -f "$ini" ] || { echo "register-driver: $ini not found" >&2; exit 1; }
if grep -qx 'DWGLIB' "$ini"; then
    echo "register-driver: DWGLIB already in $ini"
    exit 0
fi
grep -qx 'DXF' "$ini" || { echo "register-driver: no DXF entry in $ini" >&2; exit 1; }
sed -i '/^DXF$/a DWGLIB' "$ini"
grep -qx 'DWGLIB' "$ini" || { echo "register-driver: could not edit $ini" >&2; exit 1; }
echo "register-driver: DWGLIB added after DXF in $ini"
