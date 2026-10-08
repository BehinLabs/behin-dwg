# Spec deviations and open questions

This file records every place where the implementation departs from, or must
interpret, the *Open Design Specification for .dwg files*. List the sample file that
shows each deviation once one is confirmed.

## Open: to verify against real files

| Topic | Spec says | Current implementation | Notes |
|---|---|---|---|
| `BLL` length prefix (§2.4) | Length is a `3B` (1–3 bits, so only 0, 2, 6 or 7 bytes) | Follows the spec (`BitReader::bll`) | LibreDWG reads a fixed 3-bit length, which allows 0–7 bytes. Check against R2010+ graphic sizes and the R2013 `REQUIREDVERSIONS` header value. |
| `DWGCODEPAGE` numbering (§3.2.5) | Only says it's a raw short | Index table in `text.rs` (30 = ANSI_1252) | Numbering follows AutoCAD/LibreDWG convention. DOS codepages (437, 850, …) and Johab fall back to windows-1252 because encoding_rs lacks them. |
| `TU` terminator (R2007+) | Not stated | Read: trailing NULs stripped. Write: one NUL is added and counted in the length, unless the string is empty | Not yet checked against R2007+ files. |

## Confirmed deviations

| Topic | Spec says | Reality | Evidence |
|---|---|---|---|
| `T` string terminator | Not stated | It depends on the writer. AutoCAD R14 and R2000 files count a trailing NUL in the length; `example_r13.dwg` doesn't. `Ctx::t_nul` records which style a file uses so it can be written back unchanged. | `example_r13.dwg` vs `example_r14.dwg` / `example_2000.dwg` headers |
| Object map chunk size (§23.1) | "cut off at a maximum length of 2032" | AutoCAD closes a chunk after the pair that takes the pairs past 2030 bytes, so chunks hold 2031–2033 bytes of pairs. | All four R13–R2000 samples |
| R13 header tail (§9) | The four "unknown short" fields are listed as R14+ | `example_r13.dwg` has 84 bits after the last listed variable, probably those shorts. They're kept as opaque trailing bits. | `example_r13.dwg` |
| Classes prefix, R2004+ (§10.2 vs §5.8) | §10.2: `BS` max class number, `RC 0`, `RC 0`, `B`. §5.8: `BL` max class number, `B` | Bit-identical when the number is ≥ 256, which class numbers always are (≥ 500). `BS+RC+RC` is used. | — |

## Notes on the spec

- §2.14.1's "8-bit CRC" is CRC-16/ARC (a 16-bit result).
- §5.12's "mirrored" CRC-64 table is the reflected CRC-64/Jones polynomial
  (`0x95AC9329AC4BC9B5`), not reflected ECMA-182. The "normal" table is ECMA-182.
  Both are generated at compile time and checked against the printed tables.
