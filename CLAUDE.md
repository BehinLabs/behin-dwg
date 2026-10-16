# Notes for AI agents

- Debugging a drawing that decodes, draws or converts wrongly: read
  [docs/debugging-tools.md](docs/debugging-tools.md) first. `dwgdump` has
  `find`, `refs`, `trace`, `hatch`, `face`, `stats`, `roundtrip`, `render` and
  `export`, and `tests/viewer-shot.sh` runs the real viewer headless.
- Layout: `crates/dwg` (decoder, encoder, ACIS, DXF), `crates/dwg-render`
  (scene, shading, SVG/PDF/PNG/GeoJSON/KML writers, no window system),
  `crates/dwg-viewer` (egui/GL front end), `crates/dwg-cli` (`dwgdump`), `crates/dwg-gdal` + `gdal-plugin/` (read-only GDAL/OGR driver).
- Open work: `docs/next-steps.md`. Format notes: `ERRATA.md`,
  `docs/undecoded.md`.
- Do not run `cargo fmt`. Do not commit loose `*.dxf` files in the repo root.
