# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/); until 1.0 a minor release
may change the Rust API.

## [Unreleased]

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

[Unreleased]: https://github.com/BehinLabs/behin-dwg/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/BehinLabs/behin-dwg/releases/tag/v0.1.0
