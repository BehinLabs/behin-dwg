# Spec deviations and open questions

This file records every place where the implementation departs from, or must
interpret, the *Open Design Specification for .dwg files*. List the sample file that
shows each deviation once one is confirmed.

## Open: to verify against real files

| Topic | Spec says | Current implementation | Notes |
|---|---|---|---|
| `BLL` length prefix (§2.4) | Length is a `3B` (1–3 bits, so only 0, 2, 6 or 7 bytes) | Follows the spec (`BitReader::bll`) | LibreDWG reads a fixed 3-bit length, which allows 0–7 bytes. Check against R2010+ graphic sizes and the R2013 `REQUIREDVERSIONS` header value. |
| `DWGCODEPAGE` numbering (§3.2.5) | Only says it's a raw short | Index table in `text.rs` (30 = ANSI_1252) | Numbering follows AutoCAD/LibreDWG convention. DOS codepages (437, 850, …) and Johab fall back to windows-1252 because encoding_rs lacks them. |
| `T` / `TU` terminators | Not stated | Read: trailing NULs stripped. Write: one NUL is added and counted in the length, unless the string is empty | Unedited objects are copied as raw bytes, so this only affects re-encoded objects. |

## Notes on the spec

- §2.14.1's "8-bit CRC" is CRC-16/ARC (a 16-bit result).
- §5.12's "mirrored" CRC-64 table is the reflected CRC-64/Jones polynomial
  (`0x95AC9329AC4BC9B5`), not reflected ECMA-182. The "normal" table is ECMA-182.
  Both are generated at compile time and checked against the printed tables.
