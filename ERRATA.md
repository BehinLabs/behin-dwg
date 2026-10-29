# Spec deviations and open questions

This file records every place where the implementation departs from, or must
interpret, the *Open Design Specification for .dwg files*. List the sample file that
shows each deviation once one is confirmed.

## Open: to verify against real files

| Topic | Spec says | Current implementation | Notes |
|---|---|---|---|
| `DWGCODEPAGE` numbering (§3.2.5) | Only says it's a raw short | Index table in `text.rs` (30 = ANSI_1252) | Numbering follows AutoCAD/LibreDWG convention. DOS codepages (437, 850, …) and Johab fall back to windows-1252 because encoding_rs lacks them. |

| ACIS silhouettes, R2013+ | (see the R2013+ layout under confirmed deviations) | Some silhouettes start with 3 bits and no viewport id, or 27 bits, instead of `B` 0 + `BL` id; their bodies stay opaque. | 415 3DSOLIDs in 5 drawings (`CaCaçamba.dwg` 0x3A, 3rd silhouette) |

## Confirmed deviations

| Topic | Spec says | Reality | Evidence |
|---|---|---|---|
| ACIS entities, R2013+ (§20.4.41) | Not described (the modeller data moved to AcDsPrototype_1b) | `B` empty (1); wireframe with no presence bit (`B` point present, [`3BD`], `BL` isolines, `B` isolines present, wires, `BL` silhouettes, each `B` 0, `BL` viewport, 3×`3BD`, `B` perspective, `B` has wires, [wires]); second block (`B` empty, else an inline SAB: 121 SURFACEs of `full purgado.dwg` keep one there, the modeller data being in DataStorage); `BL` n and n×(`BL` material handle value, `BL`); `B` flag and revision GUID (`BL`, `BS`, `BS`, 8 bytes; zeros when the flag is 0); `BL` 0. Handles: materials, then history (3DSOLID/BODY). Wires as before R2013. | REGION 0x176 / 0x37D in `example_2013.dwg`; 27,939 of 28,354 bodies in 280 drawings decode to the last bit |
| SURFACE and the procedural surfaces (not in the spec) | — | A 3DSOLID body without a history handle, then `BS` u isolines and `BS` v isolines (AcDbSurface). EXTRUDEDSURFACE, REVOLVEDSURFACE, ... follow with their own data (1,400–2,600 bits, not decoded). The same before R2013, after the pre-R2013 body. | 9,500 SURFACEs (R2007, R2018), 56 EXTRUDEDSURFACEs, 14 REVOLVEDSURFACEs |
| `BLL` length prefix (§2.4) | A `3B` (1–3 bits) byte count | A fixed 3-bit byte count (0–7), as LibreDWG reads it. | `REQUIREDVERSIONS` in the R2013/R2018 headers |
| `T`/`TU` string terminator | Not stated | It depends on the writer. AutoCAD R14 and R2000 files count a trailing NUL in the length; `example_r13.dwg` doesn't. The R2010+ samples don't terminate `TU`. `Ctx::t_nul` records which style each section uses so it can be written back unchanged. | `example_r13.dwg` vs `example_r14.dwg` / `example_2000.dwg`; R2010+ header and classes |
| Object map chunk size (§23.1) | "cut off at a maximum length of 2032" | AutoCAD closes a chunk after the pair that takes the pairs past 2030 bytes, so chunks hold 2031–2033 bytes of pairs. | All four R13–R2000 samples |
| R13 header tail (§9) | The four "unknown short" fields are listed as R14+ | `example_r13.dwg` has 84 bits after the last listed variable, probably those shorts. They're kept as opaque trailing bits. | `example_r13.dwg` |
| `MENUNAME` (§9) | R13–R18 only | Present in every version (R2010 and R2018 files have it) | `example_2010.dwg`, `sample_2018.dwg` |
| R14+ trailing header shorts (§9) | Four `BS` "unknown short (type 5/6 only)" for R14+ | Present in R14–R2004, absent in R2010+. With them dropped, the R2010+ data stream is consumed to the exact bit. | R2010–R2018 samples |
| Entity `Nolinks` bit (§20.2, §20.4.1) | Present for all versions ("for R2004+ this always has value 1") | Not stored in R2004+ files. Reading it misaligns every R2004+ entity by one bit. | All R2004–R2018 samples |
| Entity flags order, R2007+ (§20.4.1) | Ltype flags BB, plotstyle flags BB, (R2007+) material flags BB, shadow flags RC | R2007+: ltype flags, material flags, shadow flags, then plotstyle flags. (An earlier reading here took the plot-style handle for an undocumented "shadow" handle.) | ODA File Converter's DXF of `example_2007.dwg`: LWPOLYLINE 8F's handle is a MATERIAL (347), SEQEND 41B's is the plot style placeholder (390) |
| SPLINE scenario, R2013+ (§20.4.40) | The scenario selects the layout | From R2013 the layout follows the spline flags (bit 0 → fit data) and the knot parameter (15 → control data). The stored scenario can disagree (1 stored, fit data present). | SPLINE 0x366 in `example_2013.dwg` |
| DICTIONARYWDFLT in R13/R14 (§20.4.45) | "Same as DICTIONARY" (R14: an unknown `RC`) | Uses the R2000 layout (`BS` cloning, `RC` hard owner) in R13/R14 too. LibreDWG misreads it. | `example_r14.dwg` handle 0xE (same 172-bit body as in `example_2000.dwg`) |
| MTEXT R2018 annotative bit (§20.4.46) | "Is NOT annotative B; IF MTEXT is not annotative …" | The column block is present when the bit is 1. | All R2018 MTEXTs |
| Table record flags, R2007+ (§20.4.52–70) | Name, 64-flag `B`, xref index `BS`, xref-dependent `B` | R2007+ store only the name and the xref index `BS` | LAYER 0x10 and others in all R2007+ samples |
| DIMSTYLE_CONTROL, R2000+ (§20.4.67) | Entry count and entry handles | Also an `RC` count after the entry count, and that many extra handles after the entries (they point at the DIMSTYLEs, as LibreDWG's `morehandles`) | All R2000+ samples |
| DIMSTYLE colours, R2004+ (§20.4.68) | DIMCLRD/E/T as `BS` | Full `CMC` colours, which are a plain `BS` before R2004 | DIMSTYLE 0x27 in R2004+ samples |
| LAYOUT viewport count, R2004+ (§20.4.84) | `RL` | `BL` | All LAYOUTs in the R2004+ samples |
| MLEADER tail, R2010+ (§20.4.48) | Arrow-head list, block-label list, text-direction/IPE/justification/scale, then R2010+ attachments | The arrow-head list exists only up to R2007; from R2010 the block-label list follows the annotative bit directly. LibreDWG misreads this too (top attachment 32, bottom 4786). | MULTILEADER 0x640 in the R2010–R2018 samples (attachments come out as 9/9, exactly consumed) |
| MLEADERSTYLE in pre-R2010 files (§20.4.87) | New format if R2010+ or `ACAD_MLEADERVER` EED | Confirmed: R2000–R2007 files written by newer AutoCAD carry that EED (one 1070 value 2) and use the new layout. R2013+ adds a trailing `B` (text extended). | MLEADERSTYLE 0x2AF in all samples |
| ACIS silhouettes (§20.4.41) | Listed after the wires | The silhouette count is present whenever wireframe data is, even with no isolines | R13 REGIONs (`isolines present` = 0, then a `BL` 0) |
| ACIS history handle, R2007+ (§20.4.41) | All three types | 3DSOLID only (BODY assumed the same); REGION has none | REGIONs in the R2007/R2010 samples |
| `TC` colours (§2, §20.4.101) | "Same format as CMC in R2004+" | Always the R2004+ form, even in R13–R2000 files (cell styles, content formats). TABLESTYLE's `CMC` colours also use it there, since the object dates from R2004. | TABLESTYLE / CELLSTYLEMAP / TABLECONTENT in `example_r14.dwg` |
| Value strings, R2007+ (§20.4.99) | Type 4: `TV` | A `BL` byte count and raw UTF-16LE in the data stream (like type 512) | TABLECONTENT 0xBF2 in `example_2007.dwg` (`"test"` + NUL = 10 bytes) |
| Pre-R24 TABLE cell text (§20.4.96.1) | Text cells: `TV` if the field handle is null | Not stored in R2007; the text is in the cell value | ACAD_TABLE 0x4F2 in `example_2007.dwg` (string stream runs out otherwise) |
| R24 TABLE (§20.4.96.2) | Common entity data, then the R2010+ unknowns | The INSERT fields (insertion point, scale, rotation, extrusion, attributes) still come first | ACAD_TABLE 0x4F2 in the R2010–R2018 samples |
| R24 TABLESTYLE (§20.4.101.2) | Each listed cell style: style fields, ID, class, name | Each is preceded by an extra `BL` | TABLESTYLE 0x29B in the R2010–R2018 samples |
| String terminators within one object | — | Can be mixed: `example_r13.dwg` TABLECONTENT 0x1059 has unterminated names and a NUL-terminated value string. Objects keep a per-string log when needed. | TABLECONTENT 0x1059 in `example_r13.dwg` |
| Second file header (§26) | `L`/`S` fields, 4 records, `RC 0x18,0x78,0x01,0x04/05` | Addresses and sizes are `BL`; the handle count is `BS`. There is one record per file-header locator. The marker run is variable (AutoCAD: `10 84 74 78 01 06`; another writer: `14 64 78 01 06`). The stream is padded to a byte boundary before the CRC. The CRC-8 (seed 0xC0C1) covers the size field through the padding, and the size field is the offset of the end sentinel. | All four R13–R2000 samples round-trip |
| Reed-Solomon byte order (§5.13) | RS(255,k), primitive polynomial coefficients (1,0,0,1,0,1,1,0) / (1,0,1,1,1,0,0,0), roots α¹… | Polynomials 0x169 / 0x11D as stated. The data block is treated as lowest-degree-first (byte 0 is fed last into the divider), and the parity is stored lowest degree first. | File header (3 blocks) and a 78-block data page in `example_2007.dwg` match exactly |
| R2007 CRCs (§5.2–5.4) | Partly described | Header data: normal CRC-64, `UpdateSeed2(0, len)`. Compressed header data: normal, `UpdateSeed2(0, len)`. Checking sequence: normal, `UpdateSeed1(0, 16)`. System pages: mirrored, `UpdateSeed1(seed, len)` over the uncompressed and compressed data. Data pages: checksum = R21 page checksum (seed) over the decompressed data, CRC = mirrored `UpdateSeed1(seed, len)` over the compressed data. | Every value in `example_2007.dwg` |
| R2007 data pages (§5.4) | RS encoding is "interleaved (value 4) or not (value 1)" | Encoding-1 pages (SummaryInfo, Preview, AppInfo…) are not interleaved: the padded data comes first and the parity of each 251-byte block follows it, then zeros to 0x20; padding the data to whole codewords puts the parity where the ODA does not look for it. Encoding-4 pages are compressed (R21 LZ77, when that is shorter) and interleaved over full codewords. | `example_2007.dwg`; ODA-written R2007 files |
| R2007 files the ODA accepts | — | Our uncompressed system pages and a raw file header (negative `ComprLen`) are valid by the spec but the ODA rejects such files ("Invalid input"); it needs compressed pages like AutoCAD's and its own. Also: data page ids start at 3, two ids stay unused between the section maps and the page maps, pages follow the stream order of §5.1 rather than the section map's, and meta data offset 0x30 holds the address of the AppInfoHistory page. | ODA File Converter reading our output |
| R2004 LZ77 opcodes 0x10–0x1F (§4.7) | `compressedBytes = (opcode & 0x0F) + 2`, offset + 0x3FFF | Bit 3 of the opcode is an offset bit (0x4000), so the length is `(opcode & 7) + 2`. Pages are at most 0x7400 bytes, so AutoCAD files never use bit 3; an encoder that does decodes wrongly in the ODA. | ODA File Converter reading our output |
| AppInfo, R21 form (§16.2) | Leading `RL` (ODA writes 2) … then an app-info version string | AutoCAD writes 3 and omits the trailing version string. R2004 files written by AutoCAD use this form too. | AppInfo in the R2004–R2018 samples |
| ObjFreeSpace, R2007+ (§21) | Only the "until R18" layout is given | From R2007 the zero, object-count and value fields are 64-bit, and there is no objects-offset field (89 bytes: 8 + 8 + 8 + 1 + 4×16) | ObjFreeSpace in the R2007–R2018 samples |
| DataStorage data index local offset (§24.2.2.2) | Relative to the file segment's start | Relative to the end of the 48-byte segment header | All R2013+ samples |
| DataStorage data start marker (§24.2.2.3) | Just after the list of record headers | At segment start + (object data alignment << 4). The gap is padded with 0x62 bytes. | `sample_2018.dwg` (1 header, 12 padding bytes) |
| DataStorage contents (§24) | ACIS data only | LAYOUT objects also store a PNG thumbnail record | `example_2013/2018.dwg`, `sample_2018.dwg` |
| DataStorage schemas (§24.2.2.5–6) | Schema index: "unknown properties" then property entries; schema data: unknown properties, schemas, names | The first list of the schema index locates the schemas, the second the attribute instances (8 bytes each: size 8, flag); local offsets count from the end of the segment header; the name lists start at the system data alignment, padded with 0x73. A schema's index list and its `AcDbDs::ID` values are attribute instance numbers (TreatedAsObjectData, Legacy on the schema; Indexable, HandleAttribute on the ID). The HandleAttribute property has flags 8, a trailing `UInt32` 1 and one byte value 0. The instance and schema order varies from file to file. | `example_2013.dwg` (our writer's schema segments match it byte for byte) |
| DataStorage blob01 segment (§24.2.2.4) | Header size = segment size | The header's size field is 0x30 and its unknown 1 is 1; the segment index has the real size. | 48 blob pages in the samples |
| DataStorage layout of a fresh save | — | Segment 0 unused, 1 segidx, 2 datidx, 3 the first `_data_`, 4 schidx, 5 schdat, then further `_data_`/blob01 in filling order, search last; no prvsav or freesp. Records over 0x40000 bytes are blobs, pages of at most 0xFFFB0 bytes; a data segment ends past about 2 MB. The search segment lists, per schema with records, its data index entries in ascending order and its (handle, entry) pairs by handle. | 110 of 129 R2013+ sections; AutoCAD-saved files add prvsav, freesp and freed (zero) entries |
| Preview image codes (§14.2) | 1 header, 2 BMP, 3 WMF | R2013+ stores the thumbnail as code 6, a PNG. Entry addresses are absolute file positions in every version, counted from the image seeker at 0x0D (the start sentinel), including R2004+ where the preview is a paged section. | All samples |
| Proxy graphics framing (§29) | Chunks of `RL size, RL type, data` | The blob starts with `RL total size, RL chunk count`, and each chunk's size includes its own 8-byte size/type header | All 47 graphics blobs in the corpus |
| Proxy graphics string padding (§29) | PS/PUS strings padded to 4 bytes | The padding is not always zero (e.g. an empty big-font name padded with `00 0a 00`), so it is kept for exact output | TEXT2 chunks in ARC_DIMENSION/ACAD_TABLE graphics |
| Proxy graphics type 51 | Not listed | Occurs in MULTILEADER graphics with 4 zero bytes; kept raw | `example_2000.dwg` and later |
| Template, R2007+ (§22) | Description length in bytes | From R2007 the description is UTF-16 and the length counts characters including the NUL (`01 00 00 00 01 00` = empty description, MEASUREMENT 1) | Template in the R2007–R2018 samples; MEASUREMENT matches AutoCAD's DXF |
| CMC colour, R2004+ (§2.11) | Colour index BS | The BS index is 0; the ACI colour is in the RGB word's method byte: 0xC0 BYLAYER, 0xC1 BYBLOCK, 0xC2 true colour, 0xC3 ACI (low byte) | `CECOLOR` = 0xC0000000 is AutoCAD's `$CECOLOR 256` |
| LAYER flags (§20.4.54) | R13–R14 "On" bit; R2000+ `values` bit 1 = on | The bit means *off* in both forms | All layers of the samples (AutoCAD's DXF shows them on) |
| View mode (§20.4.60/64) | "4 bits: 0123" | Read order: perspective, front clip, back clip, front clip *at eye* (the inverse of DXF 71 bit 16) | VIEW/VPORT 71 in AutoCAD's DXF of the samples |
| Anonymous block names (R13+) | — | DWG stores `*D`, `*T`, `*U`, and `*PAPER_SPACE` for every layout block, without the number AutoCAD shows; DXF needs unique names, so numbers are generated (AutoCAD's own numbering differs between its saves) | Block records of all samples |
| XRECORD angles (§20.4.104) | Values follow the DXF group code | Codes 50–58 are radians in DWG and degrees in DXF | XRECORD 760 in `example_2018.dwg` (1.0 vs 57.2958) |
 | `MS` size, then `MC` handle-stream size | The `MS` size does not count the `MC`. The body (and the object CRC range) ends `size` bytes after the `MC`. | All R2010–R2018 samples |
| Header bit size (§9) | `RL` "Size in bits", R2007 only | Present in all R2007+ headers (and classes, §5.8). It gives the start of the handle stream, as for objects. | All R2007–R2018 samples |
| Magic sequence table (§4.1) | "the 0x6c bytes … XOR … with the following magic number sequence" | The printed table has only 0x5C bytes. The generator code given right after it produces the full sequence. | Decrypted file headers pass their CRC-32 |
| Classes prefix, R2004+ (§10.2 vs §5.8) | §10.2: `BS` max class number, `RC 0`, `RC 0`, `B`. §5.8: `BL` max class number, `B` | Bit-identical when the number is ≥ 256, which class numbers always are (≥ 500). `BS+RC+RC` is used. | — |

## Notes on the spec

- §2.14.1's "8-bit CRC" is CRC-16/ARC (a 16-bit result).
- §5.12's "mirrored" CRC-64 table is the reflected CRC-64/Jones polynomial
  (`0x95AC9329AC4BC9B5`), not reflected ECMA-182. The "normal" table is ECMA-182.
  Both are generated at compile time and checked against the printed tables.

## ACIS SAB → SAT (DXF before R2013)

| What | Spec | Reality | Where |
|---|---|---|---|
| Solids in R2007–R2010 DWG files, and R2013+ (data storage) | "ACIS data version 2: an ACIS file" | A binary ASM/ACIS file (`ACIS BinaryFile` or `ASM BinaryFile4`, version 21200 and up in the samples) in the object itself, or in the AcDs record of R2013+ files. DXF before R2013 needs text, so `dxf::sab` converts: pointers `$n`, booleans as the word of their field (`forward`/`reversed`, `single`/`double`, `in`/`out`, `forward_v`/`reverse_v`, `no_rotate`/`rotate`, `F`), `I`/`F value` range limits, enumeration values (tag 0x15) as names where SAT has them (`open`/`closed`/`periodic`, `none`/`low`/`high`/`both`, `full`, `UNEXTENDED`/`EXTENDED_G1`, `EXTEND_213`). One grammar describes every record and runs in both directions; a value the grammar does not expect makes the conversion fail, so a solid is never written with a guessed word. Checked against the ODA File Converter (ACAD2010 DXF) on 320 solids of the sample set, and against `Toro.sat` (Autodesk Inventor, ACIS 7: 2092 records go SAT → SAB → SAT unchanged). The words of the planes, cones, spheres, tori, ellipses, `int_int_cur`, `exact_int_cur`, `par_int_cur`, `blend_int_cur`, `exp_par_cur`, `exact_spl_sur`, `cyl_spl_sur`, `rb_blend_spl_sur`, `off_int_cur`, `sum_spl_sur`, `rot_spl_sur`, `pipe_spl_sur`, generic attributes (`keep`/`keep_kept`/`ignore`/`copy`), `ref`, transforms and the NURBS bodies are the ODA's. Of 27 207 binary solids 27 068 convert. | `Toro.sat`, ODA File Converter output of `camion-3d-02.dwg`, `fuente.dwg`, `Moto tron.dwg`, `Boat-3D.dwg` |
| `surf1` | | The ODA writes the two booleans that end a `par_int_cur` (`T F` or `T T` in the data) and the one that ends a `blend_int_cur` as the single word `surf1`; the second boolean is not in the text. Reading `surf1` gives `T F`, so a `T T` curve comes back as `T F` (0.6 % of the solids). | `fuente.dwg`, `Moto tron.dwg`, `antiguedad.dwg` |
| ODA writes a different ACIS version | | The ODA's SAT is version 21500 with tolerant coedges, edges and vertices turned into plain ones, no `int` after a coedge's partner and no `calc`/`conv` in `eye_refinement`. Ours keeps the version of the source (22300 and so on) and the fields that version has; the words are the same. A transform whose rotation is the identity keeps its `rotate` where the ODA writes `no_rotate`. | `camion-3d-02.dwg` |
| Not converted | | The subtypes `skin_spl_sur` (law strings), `sweep_spl_sur`, `loft_spl_sur`, `cl_loft_spl_sur`, `ortho_spl_sur`, `off_spl_sur`, `proj_int_cur`, `srf_srf_v_bl_spl_sur`, the old `cylsur`, a `true` first logical of `exact_spl_sur`, and enumeration values with no known name (0.5 % of the solids). Such solids stay out of DXF before R2013 and are reported. | `submarino.dwg`, `antiguedad.dwg`, `life buoy.dwg` |

## Second file header, unknown block (R14–R2000)

| What | Spec | Reality | Where |
|---|---|---|---|
| The bytes after the four zero bits | "unknown bytes" | AutoCAD writes `10 84 74 78 01 06`; the files in the nextgis/dwg_samples repository (R14 and R2000) write `10 7d a4 74 01 06` (R2000) and `10 7d a4 74 01 05` (R14). The block ends with `01` and the version code; the byte before is not always `78`. | `line_2000.dwg`, `line_R14.dwg` of github.com/nextgis/dwg_samples |

## Table cells and splines found with the Autodesk sample drawings

| What | Spec | Reality | Where |
|---|---|---|---|
| Cell alignment override (§20.4.96.1) | `RS` | A bitshort (`BS`): `01` + one byte. An `RS` reads garbage and desynchronises the rest of the table. | `blocks_and_tables_-_imperial.dwg` (R2007), cell "ESTIMATED COST OF DOORS" |
| SPLINE flags (R2013+, §20.4.40) | "method fit points = 1 … use knot parameter = 8" | The ODA writes 9 (fit points + knot parameter, parameter 0 = chord) for a fit-point spline and rejects 1; control-point splines have knot parameter 15. | `visualization_-_conference_room.dwg` converted to R2018 |

## Entity colour with a colour-book reference (§2.11)

From R2004 an entity colour with both flags 0x8000 and 0x4000 (a colour-book
colour) stores no RGB `BL` after the `BS`: the linetype scale follows
immediately. The RGB value lives in the AcDbColor object the handle refers to.
With only 0x8000 (a true colour) the `BL` is there. Seen in R2018 3DSOLIDs
coloured from a PANTONE book; reading a `BL` anyway shifted every later field.
