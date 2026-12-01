# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/); until 1.0 a minor release
may change the Rust API.

## [Unreleased]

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

[Unreleased]: https://github.com/BehinLabs/behin-dwg/compare/v0.1.2...HEAD
[0.1.2]: https://github.com/BehinLabs/behin-dwg/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/BehinLabs/behin-dwg/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/BehinLabs/behin-dwg/releases/tag/v0.1.0
