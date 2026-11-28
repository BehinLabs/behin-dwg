# Third-party notices

The project's own code is GPL-3.0-or-later ([LICENSE](LICENSE)). It includes
or links the components below under their own licences. Anyone who
redistributes a binary (the viewer, the Android app, the Arch package) must
keep these notices with it.

## Fonts

| Font | Used by | Licence | Text |
|---|---|---|---|
| Liberation Sans, Serif, Mono 2.1.5 | Android app and renderer tests (metric twins of Arial, Times New Roman, Courier New) | SIL OFL 1.1 | [android/licenses/OFL-Liberation.txt](android/licenses/OFL-Liberation.txt) |
| Carlito (Regular, Bold) | the same (twin of Calibri) | SIL OFL 1.1 | [android/licenses/OFL-Carlito.txt](android/licenses/OFL-Carlito.txt) |
| Caladea (4 styles) | the same (twin of Cambria) | SIL OFL 1.1 | [android/licenses/OFL-Caladea.txt](android/licenses/OFL-Caladea.txt) |
| Vazirmatn (4 weights) | Android app (Persian UI font) | SIL OFL 1.1 | [android/licenses/OFL-Vazirmatn.txt](android/licenses/OFL-Vazirmatn.txt) |
| Hack Regular | desktop viewer, through egui's `epaint_default_fonts` | MIT, Bitstream Vera licence for the Vera-derived parts | [epaint_default_fonts](https://github.com/emilk/egui/tree/master/crates/epaint_default_fonts/fonts) |
| Ubuntu Light | desktop viewer (same crate) | Ubuntu Font Licence 1.0 | same folder, `UFL.txt` |
| Noto Emoji | desktop viewer (same crate) | SIL OFL 1.1 | same folder, `OFL.txt` |
| emoji-icon-font | desktop viewer (same crate) | MIT | same folder, `emoji-icon-font-mit-license.txt` |

The source, version and SHA-256 of each Android font are in
[android/app/fonts-free/SOURCES.md](android/app/fonts-free/SOURCES.md). The
fonts are used unmodified. Reserved font names of the OFL fonts are not used
for any modified version.

## Rust dependencies

The workspace links crates from crates.io (egui/eframe, glow, winit, UniFFI,
and others). Every one is under a permissive or weak-copyleft licence that is
compatible with GPL-3.0-or-later (MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0,
Unicode-3.0, CC0, Unlicense, BSL-1.0, OFL-1.1, Ubuntu-font-1.0); the allow-list
is enforced in CI by [`deny.toml`](deny.toml). The full list with licences:

```sh
cargo metadata --format-version 1 | jq -r '.packages[] | "\(.name) \(.version) \(.license)"'
```

For a binary release, `cargo about` or `cargo deny list` can generate the
complete licence texts to ship with it. The MPL-2.0 crates are used
unmodified; their source is available from crates.io.

## Android app dependencies

The Android app uses AndroidX, Jetpack Compose, JNA and other libraries under
the Apache-2.0 and similar licences, resolved by Gradle; see
`android/app/build.gradle.kts` for the exact list.

## Not included

- **The Open Design Specification for .dwg files** (Open Design Alliance) is
  the reference the code was written from. It is not part of this repository
  and not redistributed.
- **AutoCAD's own and SHX fonts** are not shipped. The viewer looks them up
  in the user's folders; the Android build can bundle SHX fonts the builder
  supplies (`android/app/fonts.zip`, git-ignored), and their licensing is the
  builder's responsibility.
- **Sample drawings.** `tests/fetch-corpus.sh` downloads LibreDWG's public
  test files (under that project's licence) into the
  git-ignored `corpus/` for local testing. The fixtures under
  `crates/*/tests/data/` are small extracts with names and identifiers
  removed.

## Trademarks

"AutoCAD" and "DWG" are trademarks of Autodesk, Inc.; "DXF" is a trademark of
Autodesk, Inc.; "Open Design Alliance" and "ODA" belong to the Open Design
Alliance. They are used only to name the file formats this software reads and
writes. This project is independent and not affiliated with, endorsed by or
sponsored by Autodesk or the Open Design Alliance.
