# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/); until 1.0 a minor release
may change the Rust API.

## [Unreleased]

## [0.2.1] - 2026-12-11

### Changed
- Faster shaded builds of models with very large solids: a solid's
  triangles (over 32,768) are made into the scene's in parallel parts, where
  one thread did them all while the others waited at the end of the build.
  The scene is the same. One model builds in 4.6 s instead of 5.1 s (9%),
  another in 14.0 s instead of 14.5 s.
- A solid's modeller data is found in the R2013+ AcDs section by an index
  instead of a search through every record, and is no longer copied.
- Joining the seams of curved faces uses a faster hash.
- The surface triangles of a shaded build are copied once, into the scene,
  where they were joined into one list and then passed over again to be
  named, moved to the scene's origin and boxed: now all in the one copy,
  which every thread shares. About 100 ms less per 12.5 million triangles
  (shaded builds 4 to 5% faster), with the same scene; peak memory is about
  the same (under 1% more at the median).
- Faster saving: objects are encoded in parallel, and the pages of R2004 to
  R2018 sections are compressed (R2007: packed and RS encoded) in parallel, a
  batch at a time. Saving a large drawing in its own version is 2.8 to 4
  times faster (13.7 s to 3.7 s on one), and saving as R2007 1.1 to 2.8
  times; the files are the same, byte for byte. Peak memory is within 2%,
  except when a model of many solids is saved in an older version (one:
  20% more, and 22% faster).
- SVG and PDF export keep the shapes they write by moving them out of the
  view instead of copying them: peak memory 8 to 10% lower, the same files.
- The world scene of a shaded view no longer decodes the drawing's OLE
  pictures, which it does not keep.
- SHX text: each character's strokes are worked out once per font and
  shared, instead of running the shape's program for every character drawn.
- Survey points: attribute tags are normalised once per point instead of
  once per tag compared, and the points of a layout are read in parallel.
- Viewer: the glyphs of the texts shown are placed in parallel (laying them
  out stays on the UI thread). A view built on a worker (an opened file, a
  slow rebuild) comes with its GPU buffers, built by that worker: the window
  no longer stops to build them when it shows the view (up to 1.2 s on a
  large model).

- Reading DXF (and saving a DWG in another version, which goes through it)
  moves the file's tags into its objects instead of copying them twice: peak
  memory 40% lower on large DXF files (4.3 GB to 2.6 GB on one), and 13 to
  32% lower when saving a large drawing in another version.
- Encoding an object no longer copies its proxy graphics and extended data.

### Fixed
- LWPOLYLINE in DXF: a vertex's optional groups (widths 40/41, bulge 42,
  id 91) are read only from that vertex. A polyline whose bulges were not
  all written (a zero bulge may be left out) took a later vertex's bulge and
  lost the order of its points. This also affected saving a DWG in another
  version, which goes through DXF: 48 of 86 test drawings had such
  polylines, up to 2,704 in one. Reading them was also quadratic in the
  vertex count: saving one drawing as R2007 took 42 s, now 8 s.
- The same kind of fault in three other DXF records, where an optional
  group of one item was taken from a later item:
  - LTYPE: a simple dash took the shape or text, scale, rotation and offset
    of the complex dash after it;
  - HATCH: a spline edge without fit data took the tangents of a later edge
    (and, without a fit-data count, the path's count of boundary objects); a
    polyline path's left-out bulges and a spline edge's left-out weights were
    taken from later vertices;
  - TABLE: a cell without a field took the next cell's field.

### Added
- `ShxFont::glyph_shared`: a character's strokes, worked out once and shared.
- `dxf::read::read_tags_owned`: `read_tags` for tags the caller hands over,
  which are moved into the drawing instead of copied.

## [0.2.0] - 2026-12-10

### Changed (breaking)
- `WorldTri` no longer has the fields `top` and `source`: its `ent` (indices
  into `WorldScene::ids`) names both, and the new `WorldScene::top_of` and
  `WorldScene::source_of` give the handles. A triangle is 144 bytes instead of
  160, and the scene, which sorts and moves every triangle, is that much less
  to move: shaded builds of big models are 3 to 4% faster and peak memory is
  9 to 11% lower (1.1 GB less on one model), with the same output.
- `WorldTri` is 88 bytes instead of 144:
  - `p` is `f32`, relative to the new `WorldScene::origin` (use
    `WorldScene::corners` for drawing coordinates);
  - `base` and `alpha` are one `argb` field, 0xAARRGGBB (`WorldTri::rgb` and
    `WorldTri::alpha` read them);
  - `n` is gone (`WorldTri::normal` gives the face normal).

  Shaded builds of big models are up to 1.3 times faster (one model: 25.0 s
  to 19.1 s, user time down 17%), with no change on another. Peak memory is
  16 to 26% lower (10.5 GB to 7.7 GB on one model). The duplicate check now
  needs no extra pass over the triangles.

  Every part of the build shares an origin: the centre of the saved extents,
  checked against what is drawn. This keeps faces that lie on top of each
  other coincident. A model far from zero keeps its detail.

  Software (PNG) renders change slightly:
  - surfaces lie exactly on top of each other in a different order;
  - smooth surfaces are lit by the mean of their corner normals rather than
    by one normal per facet, so they shade smoothly, as on the GPU.
- `WorldTri` is 64 bytes (one cache line) instead of 88: `vn` holds each
  corner normal as two `i16` (octahedral encoding, within 0.004° of the
  direction) instead of three `f32`. `WorldTri::normals` gives the unit
  normals and `WorldTri::pack_normal` packs one. Peak memory of shaded builds
  of big models is 15 to 18% lower again (2.9 GB to 2.4 GB on one model, 7.5 GB
  to 6.4 GB on another). Software renders differ by at most one colour level,
  except where a scaled block made the old corner normals unequal in length.

### Added
- `WorldScene::top_of` and `WorldScene::source_of`.
- `WorldScene::origin`, `WorldScene::corners`, `WorldTri::rgb`,
  `WorldTri::alpha`, `WorldTri::normal`, `WorldTri::normals` and
  `WorldTri::pack_normal`.
- `NurbsSurface::derivs`: the point and both partial derivatives at
  (u, v), from one pass over the control points.

### Changed
- Faster opening: unaligned bytes and bit fields are read with shifts instead
  of a bit or byte at a time, and the pages of R2004 to R2018 and R2007
  sections are decoded and decompressed in parallel, a batch at a time.
  Opening is 1.2 to 2 times faster; the decoded drawing is unchanged.
- Faster writing of bit fields: up to a byte at a time instead of a bit.
- Faster scene sorting: the scene puts its triangles in spatial order with an
  in-place radix partition, one serial pass over the top bits of the keys and
  the rest in parallel, instead of a parallel sort of the keys and a serial
  in-place permutation. The order is the same; shaded builds of big models are
  1.1 to 1.25 times faster (6.0 s to 4.7 s and 17.8 s to 15.6 s), with no extra
  memory.
- Faster edges of curved solids: a spline edge's points are evaluated without
  allocating, its knot span is found by binary search, a span found flat is not
  tested again in later refinement passes, and an edge shared by two faces is
  worked out once. The points are the same; one model's shaded build is 8%
  faster again (15.1 s to 13.9 s).
- Faster shaded 3D views: the scene's duplicate check, handle slots and
  bounds work per run of an entity's triangles and in parallel, and a model
  made mostly of solids is shared among threads entity by entity, so a few
  heavy solids no longer leave the other threads idle. Shaded builds are 1.1
  to 1.3 times faster, with the same output.
- Faster tessellation of curved solids: a cone's edges that climb it (a
  pipe's mitred end) are no longer split 256 ways, each point of a surface is
  evaluated once with its normal instead of at every triangle that meets it, a
  spline surface keeps the normals it has found, and a torus's normal needs no
  angles. Shaded builds of models with many curved solids are 1.5 to 1.9
  times faster; the pictures differ from before by a few pixels at most.
- `behin-dwg stats`: the heaviest-solids listing reads the triangle counts the
  build kept instead of tessellating every solid again on a big model (the
  whole run 2.8 times faster on one), and whether a solid has surfaces is
  found once per solid.
- Faster shaded 3D scenes and spline faces: the triangles of a duplicate
  entity are dropped by the spatial sort (sorted last and cut off) instead of
  by a pass of their own, the scene's handle slots and box come from passes it
  already made, a fill's strips share the column between them (its edge
  crossings and its points are found once, not by each strip), and a
  spline's points come with their normals from one pass over its control
  points. Shaded builds of big models are 5 to 7% faster and use 4 to 7%
  less CPU, with the same output.

## [0.1.2] - 2026-12-01

### Fixed
- DXF reading: entities on layers the LAYER table does not list (or in a file
  without one, as browser libraries and R12 exporters write) kept no layer
  name and fell back to layer 0, or to no layer at all. The missing layers are
  now created (white, Continuous), as AutoCAD does, with a warning.
- DXF reading: a file without the linetypes ByBlock, ByLayer and Continuous
  (an R12 file without an LTYPE table) gave layers no linetype, and other
  programs (ODA) refused the converted DWG. They are now added when missing.

## [0.1.1] - 2026-12-01

### Added
- GDAL driver: reads and writes through GDAL's virtual file systems
  (`/vsimem/`, `/vsizip/`, `/vsis3/`, ...); new C entry points
  `dwg_ds_open_mem`, `dwg_wr_finish_mem` and `dwg_buf_free`.
- `behin-dwg-render`: `Document::open_bytes` opens a drawing held in memory.
- `packaging/gdal-image`: the driver and the CLI as a FROM-scratch image for
  Debian's GDAL, built, tested and pushed to GHCR by the `GDAL image` workflow.

## [0.1.0]

First public release.

### Added
- `behin-dwg`: reader and writer for DWG R13–R2018 and DXF (ASCII and
  binary), R11/R12 DWG reading, ACIS (SAT/SAB) bodies, conversion between
  versions and between DWG and DXF.
- `behin-dwg-render`: scenes, shading and text, with SVG, PDF, PNG, GeoJSON
  and KML/KMZ writers.
- `behin-dwg-gl`: retained OpenGL 3.3 / ES 3.0 drawing.
- `behin-dwg-cli`: the `behin-dwg` command (inspect, convert, export,
  diagnostics) and a thumbnailer.
- `behin-dwg-viewer`: the `behin-dwg-view` desktop viewer.
- A read-only GDAL/OGR driver (`gdal-plugin/`) and an Android app
  (`android/`), shipped outside crates.io.

[Unreleased]: https://github.com/BehinLabs/behin-dwg/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/BehinLabs/behin-dwg/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/BehinLabs/behin-dwg/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/BehinLabs/behin-dwg/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/BehinLabs/behin-dwg/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/BehinLabs/behin-dwg/releases/tag/v0.1.0
