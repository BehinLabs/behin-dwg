# GDAL/OGR driver

`gdal_DWGLIB.so` lets GDAL and OGR open DWG (R13–R2018) and DXF files with this
library, and write them: `ogrinfo`, `ogr2ogr`, QGIS, GeoPandas and so on.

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

Files are read and written through GDAL's virtual file systems, so `/vsimem/`,
`/vsizip/`, `/vsis3/` and the like work as local paths do (the name must still
end in `.dwg` or `.dxf`). The whole file is read into memory first.

Open option `CRS` (for example `-oo CRS=EPSG:32639`) sets the layer's spatial
reference. Without it, the layer takes the file's GEODATA coordinate system
when that names an EPSG code (see Writing); most DWG files have none.

## Writing

`ogr2ogr -f DWGLIB out.dwg in.gpkg` (or `out.dxf`) makes a new drawing; the
file is written when the dataset closes. Every layer goes into the one
drawing. There is no update mode: opening an existing file for update fails.

```sh
ogr2ogr -f DWGLIB out.dwg in.gpkg -dsco VERSION=R2018
```

| Feature | Becomes |
|---|---|
| point | `POINT` (with a `Text` value: `TEXT`, using `Height` and `Rotation`) |
| line string | `LWPOLYLINE`; a 3D `POLYLINE` when a point has a height; closed when the first and last points match |
| polygon | solid `HATCH`, holes as islands |
| multi-geometry | one entity per part; curves are linearized first |

Attributes, read by name (any case): `Layer` (the OGR layer name when empty),
`Color` (`#rrggbb`; empty follows the layer), `Text`, `Height`, `Rotation`.
Other fields are dropped.

The spatial reference is stored as GEODATA (the object AutoCAD uses for
georeferencing), when it has an EPSG code (or PROJ can find one) and the
version is R2010 or later; with a CRS the default version is R2010. The
definition written is the name, the axes and the EPSG alias, not the full
projection parameters. Without an EPSG code, or with an older `VERSION`,
the file is written without it and GDAL warns. Reading takes the CRS from the
EPSG alias in the file's GEODATA, so files from AutoCAD that use an EPSG
coordinate system work too; `-oo CRS=` overrides it.
Layer names lose `< > / \ " : ; ? * | = \``.

Creation option `VERSION` (`R13` ... `R2018`, default `R2000`, or `R2010` with a CRS) sets the file
version, for DXF too. True colours exist from R2004; older versions get the
nearest of the 255 indexed colours. A reader of the result: this library, and
`ogr2ogr` back to GPKG; it has not been opened in AutoCAD, so whether AutoCAD accepts the reduced
coordinate system definition is unconfirmed.

## Limits

- Lines, polylines and points carry their height (Z). Hatches, fills and text
  sit at Z = 0, and so do splines, leaders and multilines (drawn flat). 3D
  solids appear as their edges only.
- Dimensions, leaders and the like come out as the lines and text they draw.
- Pattern hatches are polygons without the pattern lines.
- Model space only.
- The code is `ogr_dwglib.cpp` over a C interface (`dwg_gdal.h`, implemented
  by `crates/dwg-gdal`).
