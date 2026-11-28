# Notes for AI agents

- Debugging a drawing that decodes, draws or converts wrongly: read
  [docs/debugging-tools.md](docs/debugging-tools.md) first. `behin-dwg` has
  `find`, `refs`, `trace`, `hatch`, `face`, `stats`, `roundtrip`, `render` and
  `export`, and `tests/viewer-shot.sh` runs the real viewer headless.
- Layout: `crates/behin-dwg` (decoder, encoder, ACIS, DXF), `crates/behin-dwg-render`
  (scene, shading, SVG/PDF/PNG/GeoJSON/KML writers, no window system),
  `crates/behin-dwg-viewer` (egui/GL front end), `crates/behin-dwg-cli` (`behin-dwg`), `crates/dwg-gdal` + `gdal-plugin/` (read-only GDAL/OGR driver).
- Open work: `docs/next-steps.md`. Format notes: `ERRATA.md`,
  `docs/undecoded.md`.
- Do not commit loose `*.dxf` files in the repo root.
