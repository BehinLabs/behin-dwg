# GDAL/OGR driver (read only)

`gdal_DWGLIB.so` lets GDAL and OGR open DWG (R13–R2018) and DXF files with this
library: `ogrinfo`, `ogr2ogr`, QGIS, GeoPandas and so on.

```sh
./build.sh                            # builds crates/dwg-gdal, then the plugin
GDAL_DRIVER_PATH=$PWD/build/gdal-$(gdal-config --version) ogrinfo -ro -so -al drawing.dwg
ogr2ogr -f GPKG out.gpkg -oo CRS=EPSG:32639 drawing.dwg
```

`build.sh` builds for the installed GDAL (`gdal-config`) and writes
`build/gdal-<version>/gdal_DWGLIB.so`. To build for another release:

```sh
./build.sh --gdal-version 3.10.3      # downloads that release's source (cached in .cache/)
./build.sh --gdal-src ~/src/gdal-3.9.2 --gdal-version 3.9.2   # or use an unpacked tree
```

For another version the script only configures GDAL's source to generate its
headers (needs CMake and PROJ's development files, and the network the first
time); GDAL itself is not built. Options: `--out DIR`, `--cxx COMPILER`,
`--no-rust` (reuse the existing `libdwg_gdal.a`), `--debug`, `--clean`,
`--help`. `make` and `make GDAL_VERSION=3.10.3` call the script.

A plugin must run in the GDAL minor version it was built for (GDAL does not
check: a mismatch can crash), so rebuild it after a GDAL upgrade. The driver
compiles against GDAL 3.10 to 3.13 (the query methods became `const` in 3.12;
`ogr_dwglib.cpp` handles both). Another driver (for example GDAL's `CAD`) may
claim a `.dwg` first: add `-if DWGLIB`.

## What it gives

One layer, `entities`, with the drawing seen from above, as the viewer draws
it: blocks expanded, layers that are off or frozen left out, geometry type
unknown (mixed), 3D.

| Drawn as | Geometry |
|---|---|
| lines, polylines, arcs, splines, ... | `LINESTRING` (closed polylines are closed lines) |
| hatches, solid fills | `POLYGON` / `MULTIPOLYGON` (with islands) |
| points | `POINT` |
| text, mtext | `POINT` at the insertion point, with `Text`, `Height`, `Rotation` |

Fields: `Layer`, `EntityHandle` (hex), `EntityType`, `Color` (`#rrggbb`, empty
when it follows the layer), `Text`, `Height`, `Rotation` (degrees).

Open option `CRS` (for example `-oo CRS=EPSG:32639`) sets the layer's spatial
reference: DWG files do not carry one.

## Limits

- Lines, polylines and points carry their height (Z). Hatches, fills and text
  sit at Z = 0, and so do splines, leaders and multilines (drawn flat). 3D
  solids appear as their edges only.
- Dimensions, leaders and the like come out as the lines and text they draw.
- Pattern hatches are polygons without the pattern lines.
- Model space only; read only.
- The code is `ogr_dwglib.cpp` over a C interface (`dwg_gdal.h`, implemented
  by `crates/dwg-gdal`).
