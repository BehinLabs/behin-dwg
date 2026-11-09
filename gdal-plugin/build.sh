#!/usr/bin/env bash
# Builds the GDAL driver plugin gdal_DWGLIB.so.
#
#   ./build.sh                          for the installed GDAL (gdal-config)
#   ./build.sh --gdal-version 3.10.3    for another GDAL release
#   ./build.sh --gdal-src ~/src/gdal    for an unpacked GDAL source tree
#
# A plugin must run in the GDAL minor version it was built for. For the
# installed GDAL the plugin is compiled against its headers. For another
# version the release's source is downloaded (kept in .cache/) and configured
# only to generate its headers (this needs CMake and PROJ's development files):
# GDAL itself is not built, and the plugin does
# not link libgdal (its symbols are resolved when GDAL loads it).
#
# The result is build/gdal-<version>/gdal_DWGLIB.so; use it with
#   GDAL_DRIVER_PATH=<that directory> ogrinfo -ro drawing.dwg
#
# Options:
#   --gdal-version VER   GDAL release to build for (default: installed)
#   --gdal-src DIR       GDAL source tree to take the headers from (with
#                        --gdal-version naming what it is, if not installed)
#   --out DIR            output directory (default build/gdal-<version>)
#   --cxx COMPILER       C++ compiler (default: $CXX or g++)
#   --no-rust            do not build crates/dwg-gdal first (use the existing
#                        libdwg_gdal.a)
#   --debug              unoptimised build with debug info
#   --clean              remove build/ and .cache/ and stop
#   -h, --help           this text

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")

want=""
src=""
out=""
cxx="${CXX:-g++}"
rust=1
opt="-O2"

usage() { sed -n '2,/^$/p;/^# Options:/,/^$/p' "$0" | sed 's/^# \{0,1\}//'; }
die() { echo "build.sh: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --gdal-version) [ $# -ge 2 ] || die "--gdal-version needs a value"; want=$2; shift 2 ;;
        --gdal-src) [ $# -ge 2 ] || die "--gdal-src needs a value"; src=$2; shift 2 ;;
        --out) [ $# -ge 2 ] || die "--out needs a value"; out=$2; shift 2 ;;
        --cxx) [ $# -ge 2 ] || die "--cxx needs a value"; cxx=$2; shift 2 ;;
        --no-rust) rust=0; shift ;;
        --debug) opt="-O0 -g"; shift ;;
        --clean) rm -rf "$here/build" "$here/.cache"; echo "removed build/ and .cache/"; exit 0 ;;
        -h|--help) usage; exit 0 ;;
        *) die "unknown option $1 (see --help)" ;;
    esac
done

command -v "$cxx" >/dev/null || die "no C++ compiler ($cxx)"

installed=""
if command -v gdal-config >/dev/null; then
    installed=$(gdal-config --version 2>/dev/null || true)
fi

ver=${want:-$installed}
[ -n "$ver" ] || die "no GDAL found (gdal-config is not installed): pass --gdal-version, or --gdal-src with the version"

# Include flags for the GDAL the plugin is built for.
includes=()
if [ -z "$src" ] && [ "$ver" = "$installed" ]; then
    echo "GDAL $ver: the installed headers"
    # shellcheck disable=SC2207
    includes=($(gdal-config --cflags))
else
    if [ -z "$src" ]; then
        command -v cmake >/dev/null || die "cmake is needed to prepare the headers of another GDAL version"
        cache="$here/.cache"
        mkdir -p "$cache"
        tarball="$cache/gdal-$ver.tar.gz"
        src="$cache/gdal-$ver"
        if [ ! -d "$src" ]; then
            if [ ! -f "$tarball" ]; then
                url="https://github.com/OSGeo/gdal/releases/download/v$ver/gdal-$ver.tar.gz"
                echo "GDAL $ver: downloading $url"
                if command -v curl >/dev/null; then
                    curl -fL --retry 3 --progress-bar -o "$tarball.part" "$url" || { rm -f "$tarball.part"; die "cannot download GDAL $ver (is the version right?)"; }
                elif command -v wget >/dev/null; then
                    wget -O "$tarball.part" "$url" || { rm -f "$tarball.part"; die "cannot download GDAL $ver (is the version right?)"; }
                else
                    die "curl or wget is needed to download GDAL"
                fi
                mv "$tarball.part" "$tarball"
            fi
            echo "GDAL $ver: unpacking"
            tar -xzf "$tarball" -C "$cache"
            [ -d "$src" ] || die "the archive did not unpack to $src"
        fi
    else
        [ -d "$src" ] || die "$src is not a directory"
        src=$(cd "$src" && pwd)
        cache="$here/.cache"
        mkdir -p "$cache"
    fi
    # Configure only, for the headers CMake generates (cpl_config.h,
    # gdal_version.h): no optional drivers, no libraries, no programs.
    gen="$cache/gdal-$ver-headers"
    if [ ! -f "$gen/port/cpl_config.h" ] || [ ! -f "$gen/gcore/gdal_version.h" ]; then
        command -v cmake >/dev/null || die "cmake is needed to prepare the headers of another GDAL version"
        echo "GDAL $ver: generating headers"
        cmake -S "$src" -B "$gen" \
            -DCMAKE_BUILD_TYPE=Release \
            -DBUILD_APPS=OFF -DBUILD_TESTING=OFF -DBUILD_PYTHON_BINDINGS=OFF \
            -DBUILD_JAVA_BINDINGS=OFF -DBUILD_CSHARP_BINDINGS=OFF \
            -DGDAL_USE_EXTERNAL_LIBS=OFF -DGDAL_USE_INTERNAL_LIBS=ON \
            -DGDAL_BUILD_OPTIONAL_DRIVERS=OFF -DOGR_BUILD_OPTIONAL_DRIVERS=OFF \
            -DGDAL_ENABLE_ARROW_PARQUET=OFF \
            >"$gen.log" 2>&1 || { tail -20 "$gen.log" >&2; die "CMake could not configure GDAL $ver (log: $gen.log)"; }
    fi
    # gdal_version.h is made by a build target, not by configuring.
    if [ ! -f "$gen/gcore/gdal_version.h" ]; then
        cmake --build "$gen" --target generate_gdal_version_h >>"$gen.log" 2>&1 \
            || { tail -20 "$gen.log" >&2; die "could not generate gdal_version.h for GDAL $ver (log: $gen.log)"; }
    fi
    # The headers must be those of the version asked for, never the installed
    # ones found by accident.
    got=$(sed -n 's/^#\s*define GDAL_VERSION_MAJOR *\([0-9]*\).*/\1/p' "$gen/gcore/gdal_version.h" | head -1).$(sed -n 's/^#\s*define GDAL_VERSION_MINOR *\([0-9]*\).*/\1/p' "$gen/gcore/gdal_version.h" | head -1)
    [ "$got" = "${ver%.*}" ] || die "the headers are for GDAL $got, not $ver"
    includes=("-I$gen/port" "-I$gen/gcore" "-I$gen/ogr" "-I$gen/alg"
              "-I$src/port" "-I$src/gcore" "-I$src/alg" "-I$src/ogr" "-I$src/ogr/ogrsf_frmts" "-I$src/apps")
fi

# The Rust library the driver is a thin layer over.
target="${CARGO_TARGET_DIR:-$root/target}"
lib="$target/release/libdwg_gdal.a"
if [ "$rust" = 1 ]; then
    echo "building crates/dwg-gdal"
    (cd "$root" && cargo build --release -p dwg-gdal)
fi
[ -f "$lib" ] || die "$lib not found: run without --no-rust"

out=${out:-$here/build/gdal-$ver}
mkdir -p "$out"
echo "compiling the driver against GDAL $ver"
# Link libgdal when the installed one is the version built for: hosts that load
# it RTLD_LOCAL (python's osgeo, QGIS) otherwise fail with undefined OGRLayer
# symbols. Other versions resolve them from the host process.
gdal_link=()
if [ "$(gdal-config --version 2>/dev/null)" = "$ver" ]; then
    read -r -a gdal_link <<<"$(gdal-config --libs)"
fi
# shellcheck disable=SC2086
"$cxx" -std=c++17 $opt -fPIC -shared -Wall "${includes[@]}" -I"$here" \
    "$here/ogr_dwglib.cpp" "$lib" "${gdal_link[@]}" -lpthread -ldl -lm -o "$out/gdal_DWGLIB.so"
echo "$ver" >"$out/GDAL_VERSION"

echo
echo "built $out/gdal_DWGLIB.so for GDAL $ver"
echo "use:  GDAL_DRIVER_PATH=$out ogrinfo -ro drawing.dwg"
if [ -n "$installed" ] && [ "$ver" != "$installed" ]; then
    echo "note: the installed GDAL is $installed; this plugin is for $ver"
fi
