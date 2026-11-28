# Notes for AI agents

- Debugging a drawing that decodes, draws or converts wrongly: read
  [docs/debugging-tools.md](docs/debugging-tools.md) first. `behin-dwg` has
  `find`, `refs`, `trace`, `hatch`, `face`, `stats`, `roundtrip`, `render` and
  `export`, and `tests/viewer-shot.sh` runs the real viewer headless.
- Builds: release for performance work, debug for visual bugs (fast
  rebuilds); details in the same file.
- Layout: `crates/behin-dwg` (decoder, encoder, ACIS, DXF), `crates/behin-dwg-render`
  (scene, shading, SVG/PDF/PNG/GeoJSON/KML writers, no window system),
  `crates/behin-dwg-gl` (retained GL 3.3 / ES 3.0 drawing, no egui), `crates/behin-dwg-viewer` (egui front end over it), `crates/behin-dwg-cli` (`behin-dwg`), `crates/dwg-gdal` + `gdal-plugin/` (read-only GDAL/OGR driver), `crates/dwg-android` (UniFFI/Kotlin bindings) + `android/` (the app).
- Android: read [docs/android.md](docs/android.md) (build, the Waydroid test
  loop, fonts). Test on the user's Waydroid through `adb`; never install or
  start emulators.
- Open work: `docs/next-steps.md`. Format notes: `ERRATA.md`,
  `docs/undecoded.md`.
- Do not commit loose `*.dxf` files in the repo root.

## Agent skills

### Issue tracker

Issues and specs are local markdown files under `.scratch/<feature>/`. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
