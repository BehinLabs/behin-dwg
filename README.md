# behin-dwg

[![CI](https://github.com/BehinLabs/behin-dwg/actions/workflows/ci.yml/badge.svg)](https://github.com/BehinLabs/behin-dwg/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/behin-dwg.svg)](https://crates.io/crates/behin-dwg)
[![docs.rs](https://img.shields.io/docsrs/behin-dwg)](https://docs.rs/behin-dwg)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)
[![MSRV](https://img.shields.io/badge/rustc-1.88%2B-orange.svg)](Cargo.toml)

Read and write AutoCAD `.dwg` files (R13 to R2018, AC1012–AC1032) and DXF in
pure Rust, convert between them, and draw them to SVG, PDF, PNG, GeoJSON and
KML or in a desktop viewer. It is built from the *Open Design Specification
for .dwg files*; where real files differ from the spec, the deviations are
recorded in [ERRATA.md](ERRATA.md).

The project is at version 0.1: the file formats are covered widely (see
below), but the Rust API is not stable yet and may change between minor
releases.

## What it supports

| | Read | Write |
|---|:---:|:---:|
| DWG R13, R14, R2000, R2004, R2007, R2010, R2013, R2018 | yes | yes |
| DWG R11/R12 (AC1009) | yes | no |
| DXF (ASCII and binary) | yes | yes |
| Conversion between DWG versions, and DWG ↔ DXF | yes | yes |
| Objects the spec does not describe (VISUALSTYLE, MATERIAL, ASSOC\*, …) | kept as raw bits | written back unchanged |
| ACIS solids (SAT/SAB) | decoded and drawn as shaded meshes | converted for 99.5 % of the sample set |
| Export: SVG, PDF, PNG, GeoJSON, KML/KMZ | | yes |

Every object type in the spec is decoded and written back; see
[Coverage](#coverage) for what the DXF conversion still leaves out.

## Crates

| Crate | What it is |
|---|---|
| [`behin-dwg`](crates/behin-dwg) | The library: DWG and DXF reader and writer, ACIS, converters |
| [`behin-dwg-render`](crates/behin-dwg-render) | Scenes, shading, text and the SVG/PDF/PNG/GeoJSON/KML writers (no window system) |
| [`behin-dwg-gl`](crates/behin-dwg-gl) | Retained OpenGL 3.3 / ES 3.0 drawing of those scenes |
| [`behin-dwg-cli`](crates/behin-dwg-cli) | The `behin-dwg` command line: inspect, convert, export |
| [`behin-dwg-viewer`](crates/behin-dwg-viewer) | The `behin-dwg-view` desktop viewer (egui) |

Not published on crates.io: `dwg-android` (UniFFI bindings) with the Android
app in [`android/`](android), and `dwg-gdal` with the read-only GDAL/OGR
driver in [`gdal-plugin/`](gdal-plugin).

## Install

```sh
cargo install behin-dwg-cli       # the `behin-dwg` command
cargo install behin-dwg-viewer    # the `behin-dwg-view` viewer
```

From a clone: `cargo build --release -p behin-dwg-cli -p behin-dwg-viewer`.
Rust 1.88 or newer is needed. The Arch Linux package recipe is in
[`packaging/arch`](packaging/arch).

## Library

```rust
// Cargo.toml: behin-dwg = "0.1"
let d = behin_dwg::Drawing::open("drawing.dwg")?;
for e in d.entities() { /* e.type_name, e.common, e.data */ }
d.save("copy.dwg")?;                            // unedited objects stay byte-identical

let dxf = d.to_dxf()?;                          // ASCII DXF bytes
let d2 = behin_dwg::Drawing::from_dxf(&dxf)?;         // DXF → drawing (new containers)
std::fs::write("from_dxf.dwg", d2.to_bytes()?)?;
```

The lower layers can be used on their own:
- `bits`: the bit codes of §2, through one `BitIo` description per structure
  that is used for both reading and writing.
- `container`: the R13, R2004-family and R2007 containers, with LZ77,
  Reed–Solomon and CRC-64.
- `sections`: header, classes, object map, preview, summary info and the other
  auxiliary sections, and DataStorage.
- `objects`: about 80 object types.
- `eed`: extended data.
- `graphics`: proxy graphics.
- `dxf`: the DXF tags, the `DxfIo` descriptions, the reader and the writer.


## Command line

```sh
cargo build --release -p behin-dwg-cli          # → target/release/behin-dwg

behin-dwg convert drawing.dwg drawing.dxf                  # DWG → DXF (same version)
behin-dwg convert drawing.dxf drawing.dwg                  # DXF → DWG
behin-dwg convert drawing.dwg old.dwg --version R2000      # DWG version conversion
behin-dwg convert drawing.dxf out.dwg --version 2018       # DXF → DWG of another version
behin-dwg convert drawing.dwg out.dxf --binary             # binary DXF

behin-dwg info|header|objects|errors drawing.dwg           # inspection
behin-dwg trace drawing.dwg 1F                             # every field read for one object

behin-dwg export drawing.dwg out.svg                       # also .pdf, .png (software renderer), .geojson, .kml, .kmz
behin-dwg export drawing.dwg out.pdf --paper A3 --dark --layers 0,WALLS
behin-dwg export drawing.dwg out.geojson --crs EPSG:32639  # reprojected to WGS 84 (--to-crs, --keep-crs)
behin-dwg export model.dwg view.png --angle 35,25 --width 1600
behin-dwg render model.dwg                                 # shorthand: model.png next to it
behin-dwg face solids.dwg --unsupported                    # ACIS faces drawn as flat patches, by surface type
behin-dwg find drawing.dwg --type HATCH --layer WALLS      # handles by type, layer, text or position (--near X,Y,R)
behin-dwg refs drawing.dwg 7B5A                            # what an object points to, and what points to it
behin-dwg hatch drawing.dwg 7B5A                           # a HATCH's style, pattern and boundary paths
behin-dwg stats drawing.dwg                                # time per stage, triangle counts, heaviest solids
behin-dwg roundtrip drawing.dwg --list                     # write every version and DXF, read back, compare
```

Versions can be given as `R13`, `R14`, `R2000`, `R2004`, `R2007`, `R2010`,
`R2013` or `R2018`, as a year (`2000`), or as `AC1015`. The format is chosen
from the input's contents and the output file's extension. The command prints
a warning for any object it could not convert.


## Viewer

```sh
cargo run --release -p behin-dwg-viewer -- drawing.dwg     # or .dxf; or open one from the window
```

A desktop viewer built on [egui/eframe](https://github.com/emilk/egui)
(pure Rust, Linux/Windows/macOS). It opens DWG and DXF files (told apart by
content, also by drag and drop) and shows:

<details>
<summary>What the viewer shows, and how it draws text</summary>

- the drawing, with eased **zoom** (mouse wheel / pinch / `+` `-`, about the
  cursor), **pan** (drag), **zoom extents** (`F`, `Home`, middle
  double-click) and **zoom to selection** (`Z`); the view glides to its
  target instead of jumping;
- a **right-click menu** on the drawing: copy the coordinates under the
  cursor, save a screenshot of the drawing area as PNG, zoom extents / to the
  selection (right-drag still pans);
- **click to select**: the object's type, handle, layer, colour, linetype,
  lineweight, owner and extents, and all its decoded fields;
- the **layer list**, with visibility toggles, filter, isolate (right-click),
  colour, flags (off, frozen, locked) and object counts;
- an **object tree** (the Objects tab beside Layers; it starts with the
  header: file information, summary, application and all header variables,
  a Statistics group (entities by type, in layouts and in block definitions,
  other objects by type, and extents: the header's EXTMIN/EXTMAX, limits, and
  what is drawn in each layout),
  and has a Resources group with the fonts and how each was resolved, images,
  external references and the file's dependency list): layouts with their
  entities grouped by type, block definitions, symbol tables (layers,
  linetypes, text and dimension styles, views, UCS, viewports, application
  IDs), all other objects (dictionaries, layouts, XRECORDs, ...), and objects
  that could not be decoded. Selecting a row selects the object in the
  drawing as it is (nothing is hidden) and fills the Details panel: an entity
  in a block definition is highlighted wherever it is drawn (in every insert
  of that block), a block highlights all its inserts, and a row in another
  layout shows that layout. Double-clicking a row, or an object in the
  drawing, zooms to it. Rows for objects that are not drawn in the current
  layout are dimmed and cannot be zoomed to; the search box matches type,
  handle, layer and text;
- a **layout switcher** with the real tab names, in tab order; paper spaces
  show model space through their viewports (viewport scale, centre, twist,
  clipping to the window and per-viewport frozen layers; plan views only);
- a **diagnostics panel**: objects that failed to decode, DXF repairs and
  conversion gaps, missing layers or blocks, xrefs, and the entity types the
  viewer does not draw. Entries that name an object select it when clicked.

Text uses the fonts the drawing asks for (a style's font file, or an MTEXT
`\f`/`\F` code, with bold, italic, width factor and oblique), looked up among
the installed fonts: first a font file or family of that name, then a
look-alike of the same class (sans, serif, monospace, script); a common
Windows font gets its metric-compatible twin first (Arial → Liberation Sans,
Times New Roman → Liberation Serif, Courier New → Liberation Mono, Calibri →
Carlito, Cambria → Caladea), so text keeps its length. The Android app also
searches the TrueType fonts it ships (`fonts::add_dirs`). Fonts that are
not installed (AutoCAD's own TrueType fonts, SHX stroke fonts) are listed in
the diagnostics panel with the font that stood in for them.

SHX stroke fonts are drawn from their own glyph data (`shapes 1.0` and
`unifont 1.0` files; vectors, arcs, bulges and subshapes), including the
legacy Persian/Arabic SHX fonts whose text is stored as font-specific
character codes. They are looked up by name in the drawing's folder (top
level, and a `fonts` subfolder), in the folders of `DWGVIEW_SHX_PATH`, in
`~/.local/share/behin-dwg-view/shx` (or the platform's equivalent), and in folders
added with File ▸ Add SHX font folder…, which are remembered; the Android app
also searches the SHX fonts it ships. The exact name is tried first, then one
that differs only in case, `_`, `-` and the like (`Naskh_D` finds
`NASKHD.SHX`). Fonts that are not found are substituted as described above.

Right-to-left scripts are supported: Arabic and Persian letters are joined
into their contextual forms, lines are reordered visually (Unicode bidi, with
bracket mirroring), and a font that covers the script (Arabic, Hebrew, CJK,
Hangul, Thai, Devanagari) is found among the installed ones. Combining marks
(harakat, vowel signs) and scripts with complex clusters are drawn without
mark positioning.

Drawn: lines, circles, arcs, ellipses, (lw)polylines with bulges, 3D/mesh/
polyface polylines, splines, 3DFACE/SOLID/TRACE, text, MTEXT, attributes,
inserts (nested, with arrays), dimensions (through their blocks), leaders,
mlines, hatches (solid and gradient fills, with islands by hatch style; pattern
lines with dashes, generated for the zoom and shown as a tint when finer than
a few pixels), image frames, viewports (with the model seen
through them), points, rays and xlines.
Entity types the viewer does not draw are listed as warnings in its
diagnostics panel.
Linetype patterns (dashes, gaps, dots) are drawn, with LTSCALE, the entity's
scale and PSLTSCALE; patterns too fine to resolve at the current zoom are
drawn solid.
3D drawings can be turned (orbit) and are drawn shaded, with ACIS solids as meshes.

The geometry code is in `crates/behin-dwg-render/src/scene.rs` and does not depend
on the GUI (the `behin-dwg-render` crate also holds the SVG/PDF/GeoJSON/KML/PNG
writers); `crates/behin-dwg-viewer/src/app.rs` is the egui front end.

A progress bar shows the stages of loading (reading, decoding objects with
counts, indexing, building the first layout) while the file loads in the
background.

Keyboard: Ctrl+O open, Ctrl+R reload, Ctrl+Q quit, F / Home / Ctrl+0 zoom
extents, Z zoom to selection, + / - and the wheel zoom, arrow keys pan (Shift:
faster), PageUp / PageDown change layout, Ctrl+F find in the object tree,
Ctrl+1 / Ctrl+2 switch tab, Ctrl+B / Ctrl+I / Ctrl+J toggle the left, Details
and Diagnostics panels, Ctrl+T theme, Ctrl+C copy the selection's properties,
Esc deselect, F11 full screen, F1 or ? the list.

</details>

## Coverage

- **DWG:** every object type in the spec is decoded and written back. Objects
  the spec does not describe (VISUALSTYLE, MATERIAL, ASSOC*, …) are kept as
  raw bits, so they still survive a DWG → DWG write.
- **DXF:** all table records, the common entities (lines, arcs, text,
  attributes, inserts, polylines, splines, hatches, dimensions, leaders,
  mlines, viewports, images, wipeouts, …) and the common objects
  (dictionaries, xrecords, layouts, groups, styles, …). An object with no
  DXF form yet is left out of the conversion, with a warning.


## Testing

```sh
tests/fetch-corpus.sh   # public sample DWG/DXF files (from LibreDWG) into corpus/
cargo test --workspace
```

The corpus tests check:
- Every object in every sample round-trips byte for byte.
- Written files read back unchanged.
- DWG → DXF → DWG keeps every DXF-visible value.
- AutoCAD's DXF of each sample converts to a DWG that holds the same drawing.
- Every sample converts to every version.

The written files have also been checked with LibreDWG (`dwgread`) and
[ezdxf](https://ezdxf.mozman.at/) (DXF audit). For fuzzing, see
[fuzz/README.md](fuzz/README.md).


## Checking the writers against the ODA File Converter

LibreDWG and this crate's own reader accept more than AutoCAD and the ODA do,
so a file that reads back here may still be rejected. `tests/oda-check.sh`
converts the corpus (or given files) to several DWG versions with
`behin-dwg convert` and has the ODA File Converter read every result. Most of the
writer fixes in `ERRATA.md` were found that way: bisect by swapping single
objects into a file the ODA wrote itself, then compare the decoded fields.

Known gaps seen in that check:

- DXF files of R13/R14 (without block records, layouts and plot-style
  dictionary) are converted to DWG without those objects, which the ODA asks to
  recover.
- LIGHT, SUN, VISUALSTYLE, MATERIAL and the section/detail view styles are not
  described in the spec and are not decoded; they are kept as raw data and only
  rewritten for the version they came from.
- Solids need their records to be among those with a known SAT/SAB layout
  (B-reps with planes, cones, spheres, tori, ellipses, intersection curves,
  pcurves and NURBS surfaces convert, 99.5 % of the sample set; skins, sweeps and
  lofts do not, see ERRATA.md). A solid that does not convert
  is left out of DXF before R2013 and reported.

## License

GPL-3.0-or-later; see [LICENSE](LICENSE).

This is an independent project. It is not affiliated with, endorsed by or
sponsored by Autodesk, Inc. or the Open Design Alliance. "AutoCAD" and "DWG"
are trademarks of Autodesk, Inc.; they are used here only to name the file
formats this software reads and writes.

Third-party components and fonts: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
Contributing: [CONTRIBUTING.md](CONTRIBUTING.md). Security reports: [SECURITY.md](SECURITY.md).
