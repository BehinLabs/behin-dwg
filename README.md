# dwg

A Rust library that reads and writes AutoCAD `.dwg` files, versions R13 to
R2018 (AC1012–AC1032). It is built from the *Open Design Specification for
.dwg files*. It also reads and writes DXF and converts between the two
formats. Where real files differ from the spec, the deviations are recorded
in [ERRATA.md](ERRATA.md).

## Command line

```sh
cargo build --release -p dwg-cli          # → target/release/dwgdump

dwgdump convert drawing.dwg drawing.dxf                  # DWG → DXF (same version)
dwgdump convert drawing.dxf drawing.dwg                  # DXF → DWG
dwgdump convert drawing.dwg old.dwg --version R2000      # DWG version conversion
dwgdump convert drawing.dxf out.dwg --version 2018       # DXF → DWG of another version
dwgdump convert drawing.dwg out.dxf --binary             # binary DXF

dwgdump info|header|objects|errors drawing.dwg           # inspection
dwgdump trace drawing.dwg 1F                             # every field read for one object
```

Versions can be given as `R13`, `R14`, `R2000`, `R2004`, `R2007`, `R2010`,
`R2013` or `R2018`, as a year (`2000`), or as `AC1015`. The format is chosen
from the input's contents and the output file's extension. The command prints
a warning for any object it could not convert.

## Library

```rust
let d = dwg::Drawing::open("drawing.dwg")?;
for e in d.entities() { /* e.type_name, e.common, e.data */ }
d.save("copy.dwg")?;                            // unedited objects stay byte-identical

let dxf = d.to_dxf()?;                          // ASCII DXF bytes
let d2 = dwg::Drawing::from_dxf(&dxf)?;         // DXF → drawing (new containers)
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

## Coverage

- **DWG:** every object type in the spec is decoded and written back. Objects
  the spec does not describe (VISUALSTYLE, MATERIAL, ASSOC*, …) are kept as
  raw bits, so they still survive a DWG → DWG write.
- **DXF:** all table records, the common entities (lines, arcs, text,
  attributes, inserts, polylines, splines, hatches, dimensions, leaders,
  mlines, viewports, images, wipeouts, …) and the common objects
  (dictionaries, xrecords, layouts, groups, styles, …). Still missing: tables
  (ACAD_TABLE and its styles), multileaders and their styles, ACIS solids and
  regions, fields, geodata, proxies, and the types the spec does not describe.
  These are left out of the conversion, with a warning.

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

## License

MIT OR Apache-2.0


## Checking the writers against the ODA File Converter

LibreDWG and this crate's own reader accept more than AutoCAD and the ODA do,
so a file that reads back here may still be rejected. `tests/oda-check.sh`
converts the corpus (or given files) to several DWG versions with
`dwgdump convert` and has the ODA File Converter read every result. Most of the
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
  (planar B-reps; cone, sphere, torus, spline surfaces are not converted).
