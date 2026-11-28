# Security policy

`behin-dwg` parses files from untrusted sources, so a crash, a hang or an
unbounded allocation on a crafted `.dwg` or `.dxf` file is a security bug
here, not only a robustness one.

## Reporting a vulnerability

Please do not open a public issue. Report it privately, either through
GitHub's "Report a vulnerability" button on the repository's Security tab or
by email to alireza6677@gmail.com. Include the file that triggers it (or how
to build one), the command or API call, and the version.

You can expect an answer within a week. A fix is released as a patch version
and credited in the changelog unless you prefer otherwise.

## Supported versions

Only the latest release receives fixes while the project is at 0.x.

## Scope

In scope: the `behin-dwg`, `behin-dwg-render`, `behin-dwg-gl`,
`behin-dwg-cli` and `behin-dwg-viewer` crates, the GDAL driver and the Android
bindings, when fed malformed input (panics, out-of-memory, infinite loops,
memory-safety problems in the few `unsafe` blocks).

Out of scope: problems in third-party dependencies (report those upstream),
and output that merely differs from AutoCAD's.

## Hardening already in place

- `#![forbid(unsafe_code)]` across the workspace, except `behin-dwg-gl`
  (OpenGL calls), `dwg-gdal` (the C interface) and the code UniFFI generates
  for `dwg-android`.
- Fuzz targets in [`fuzz/`](fuzz) and a stable-toolchain mutation test
  (`crates/behin-dwg/tests/robustness.rs`) that must never panic.
- `cargo deny` and `cargo audit` on the dependency tree.
