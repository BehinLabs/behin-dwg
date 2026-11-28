# Contributing

Thanks for helping. Bug reports with a file that shows the problem are the
most useful contribution; code, fixtures and format findings are welcome too.

## Build and test

```sh
cargo build --workspace
tests/fetch-corpus.sh          # optional: public sample drawings into corpus/
cargo test --workspace         # tests that need the corpus are skipped without it
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

Rust 1.88 is the minimum (`rust-version`); CI checks it, so avoid newer
language and library features (for example `if let` guards in `match` arms).
`cargo deny check` must stay green when you touch dependencies.

`dwg-android` needs the Android NDK and `dwg-gdal` needs GDAL to be useful;
neither is needed for the other crates.

## What a good change looks like

- **A test with every fix or feature.** A bug fix has a regression test that
  fails without the fix; a decoder change has a test over a real object.
- **Fixtures come from the repository.** A test never reads files outside the
  repo. If a bug needs part of a drawing, extract just that part into
  `crates/*/tests/data/` (a minimal file or a byte snippet).
- **No third-party drawings.** Do not commit a drawing you do not own, and
  strip names, paths, GUIDs and anything that identifies a person or company
  from fixtures made from your own files.
- **No public API breaks** without discussion. Add a new function instead of
  changing a signature; mark the old one `#[deprecated]`.
- **Small, focused commits** with a message that says why. Commits should be
  signed (`git commit -S`).
- Follow the existing style: `cargo fmt`, no clippy warnings, functions with
  explicit error handling (no swallowed errors), no needless O(N²) loops.

## Format findings

Where a real file differs from the specification, add a row to
[ERRATA.md](ERRATA.md) with the file or snippet that shows it.

## Licence

By contributing you agree that your contribution is licensed under
GPL-3.0-or-later, like the rest of the project. Do not paste code from
projects with an incompatible licence, and do not use the proprietary
Autodesk or ODA libraries or specifications' non-public parts.

## Conduct and security

Be kind: see [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Report vulnerabilities
privately: see [SECURITY.md](SECURITY.md).
