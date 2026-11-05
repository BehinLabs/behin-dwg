#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["fonttools==4.68.0"]
# ///
"""Merge font folders and archives into the one archive the Android app ships.

    android/merge-fonts.py --out android/app/fonts.zip SOURCE...

Each SOURCE is a folder or an archive (zip, rar, 7z: extracted with 7z, trying
--password for encrypted ones). Earlier sources win name clashes, so put the
current fonts.zip first. What is kept:

- SHX fonts that parse (shapes 1.0/1.1, unifont 1.0, bigfont 1.0), and
  TrueType/OpenType fonts (.ttf, .otf, .ttc) that fontTools opens.
- One file per name (case ignored): a later file of the same name is a
  duplicate when its bytes are the same, and a clash otherwise (reported,
  dropped).
- Of files with the same bytes whose names normalise alike (`SAS_____.SHX`,
  `SAS.SHX`), the first: the renderer finds the others' names through it.

The archive holds `shx/<name>`, `ttf/<name>` and `fonts-index.tsv` (kind,
name, sha256, size, source, notice). With --nonfree FILE, the fonts whose
notice names a commercial vendor are written below the marker line of FILE
(the list `-Pfonts=free` leaves out); the lines above it are kept.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import logging
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
from dataclasses import dataclass
from pathlib import Path

from fontTools.ttLib import TTCollection, TTFont, TTLibError

log = logging.getLogger("merge-fonts")

SHX_EXT = {".shx"}
TTF_EXT = {".ttf", ".otf", ".ttc"}
MARKER = "# --- Detected by merge-fonts.py from the fonts' notices: rewritten below this line ---"

# A notice naming one of these, or reserving all rights, is a commercial font,
# unless it also names a free licence. A notice that names neither (most
# Persian SHX fonts) is not judged: list such fonts by hand above the marker.
VENDORS = re.compile(
    r"autodesk|microsoft|monotype|linotype|bitstream|adobe|apple computer|apple inc|"
    r"agfa|\bitc\b|international typeface|font bureau|hoefler|berthold|paratype|"
    r"ascender|bigelow|elsner|urw|type solutions|tiro typeworks|dalton maag|"
    r"typodermic|larabie|fontfabric|borna rayaneh|\bparsa\b|\bipt\b|"
    r"eastern language systems|mrtsoft|sinasoft|macfarsi|shyfonts|fontmesa|"
    r"high-logic|persian halls|oriental newspaper|all rights reserved",
    re.IGNORECASE,
)
FREE = re.compile(
    r"open font license|\bofl\b|scripts\.sil\.org|gnu general public|\bgpl\b|"
    r"apache license|public domain|bitstream vera|liberation|creative commons|"
    r"font exception|distribute freely",
    re.IGNORECASE,
)


@dataclass
class Font:
    kind: str  # "shx" or "ttf"
    name: str  # file name as shipped
    data: bytes
    sha256: str
    source: str  # "archive:path inside it"
    notice: str


def norm(name: str) -> str:
    """As the renderer's `norm_font_name`: letters and digits of the stem."""
    stem = name.lower().rsplit(".", 1)[0]
    return "".join(c for c in stem if c.isalnum())


def shx_kind(data: bytes) -> str | None:
    """The SHX file kind when the file is one that parses, else None."""
    end = data.find(b"\x1a")
    if end < 0 or end > 64:
        return None
    magic = data[:end].decode("latin-1").strip()
    body = end + 1
    try:
        if magic.startswith("AutoCAD-86 shapes"):
            (count,) = struct.unpack_from("<H", data, body + 4)
            at = body + 6
            lengths = [struct.unpack_from("<HH", data, at + i * 4)[1] for i in range(count)]
            return "shapes" if at + count * 4 + sum(lengths) <= len(data) and count > 0 else None
        if magic.startswith("AutoCAD-86 unifont"):
            count, head = struct.unpack_from("<IH", data, body)
            return "unifont" if count > 0 and body + 6 + head <= len(data) else None
        if magic.startswith("AutoCAD-86 bigfont"):
            return "bigfont" if len(data) > body + 8 else None
    except struct.error:
        return None
    return None


def shx_notice(data: bytes) -> str:
    head = data[:700].decode("latin-1")
    texts = re.findall(r"[\x20-\x7e]{4,}", head)
    for t in texts:
        if re.search(r"copyright|\(c\)|copr\.|autodesk", t, re.IGNORECASE):
            return t.strip()
    return texts[1].strip() if len(texts) > 1 else ""


def ttf_notice(data: bytes, name: str) -> str | None:
    """The font's copyright, manufacturer and licence, or None when it does not open."""
    try:
        if data[:4] == b"ttcf":
            fonts = TTCollection(io.BytesIO(data)).fonts
        else:
            fonts = [TTFont(io.BytesIO(data), lazy=True)]
        parts: list[str] = []
        for f in fonts:
            if "cmap" not in f or "glyf" not in f and "CFF " not in f and "CFF2" not in f:
                log.info("%s: no cmap or outlines", name)
                return None
            names = f["name"] if "name" in f else None
            for nid in (0, 7, 8, 13):
                rec = names.getDebugName(nid) if names else None
                if rec and rec not in parts:
                    parts.append(rec)
        return " | ".join(" ".join(p.split()) for p in parts)[:300]
    except (TTLibError, struct.error, KeyError, AssertionError, ValueError, IndexError) as e:
        log.info("%s: not a readable font: %s", name, e)
        return None


def extract(archive: Path, into: Path, password: str | None) -> None:
    if archive.suffix.lower() == ".zip":
        with zipfile.ZipFile(archive) as z:
            for info in z.infolist():
                target = (into / info.filename).resolve()
                if not target.is_relative_to(into.resolve()):
                    raise SystemExit(f"{archive}: unsafe path {info.filename}")
            try:
                z.extractall(into, pwd=password.encode() if password else None)
                return
            except (RuntimeError, NotImplementedError) as e:
                log.info("%s: %s; trying 7z", archive, e)
    seven = shutil.which("7z")
    if not seven:
        raise SystemExit(f"{archive}: needs 7z to extract")
    cmd = [seven, "x", "-y", f"-o{into}", f"-p{password or ''}", str(archive)]
    r = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if r.returncode != 0:
        raise SystemExit(f"{archive}: 7z failed ({r.returncode}): {r.stderr.strip() or r.stdout[-500:]}")


def files_of(source: Path, password: str | None, scratch: Path) -> list[tuple[str, Path]]:
    if source.is_dir():
        root = source
    else:
        root = Path(tempfile.mkdtemp(dir=scratch))
        extract(source, root, password)
    out = []
    for p in sorted(root.rglob("*"), key=lambda p: str(p).lower()):
        if p.is_file() and not p.is_symlink() and p.suffix.lower() in SHX_EXT | TTF_EXT:
            out.append((str(p.relative_to(root)), p))
    return out


def safe_name(name: str) -> bool:
    return bool(name) and not name.startswith(".") and all(c >= " " and c not in "/\\\t" for c in name)


def merge(sources: list[Path], password: str | None) -> tuple[list[Font], dict[str, int], list[str]]:
    kept: dict[tuple[str, str], Font] = {}  # (kind, lower name) -> font
    by_bytes: dict[tuple[str, str, str], Font] = {}  # (kind, sha, norm) -> font
    stats = {"seen": 0, "invalid": 0, "duplicate": 0, "alias": 0, "clash": 0, "unsafe": 0}
    clashes: list[str] = []
    with tempfile.TemporaryDirectory() as scratch:
        for src in sources:
            for rel, path in files_of(src, password, Path(scratch)):
                stats["seen"] += 1
                name = path.name
                origin = f"{src.name}:{rel}"
                if not safe_name(name):
                    stats["unsafe"] += 1
                    log.warning("unsafe name, left out: %s", origin)
                    continue
                data = path.read_bytes()
                kind = "shx" if path.suffix.lower() in SHX_EXT else "ttf"
                if kind == "shx":
                    notice = shx_notice(data) if shx_kind(data) else None
                else:
                    notice = ttf_notice(data, origin)
                if notice is None:
                    stats["invalid"] += 1
                    log.info("not a font, left out: %s", origin)
                    continue
                sha = hashlib.sha256(data).hexdigest()
                key = (kind, name.lower())
                if (old := kept.get(key)) is not None:
                    if old.sha256 == sha:
                        stats["duplicate"] += 1
                    else:
                        stats["clash"] += 1
                        clashes.append(f"{kind}/{name}: kept {old.source}, dropped {origin}")
                    continue
                alias = (kind, sha, norm(name))
                if alias in by_bytes:
                    stats["alias"] += 1
                    continue
                font = Font(kind, name, data, sha, origin, notice)
                kept[key] = font
                by_bytes[alias] = font
    return list(kept.values()), stats, clashes


def nonfree(fonts: list[Font]) -> list[str]:
    """Names (SHX without extension, TrueType with) whose notice names a vendor."""
    out = []
    for f in fonts:
        if VENDORS.search(f.notice) and not FREE.search(f.notice):
            out.append(f.name.rsplit(".", 1)[0] if f.kind == "shx" else f.name)
    return sorted(out, key=str.lower)


def write_nonfree(path: Path, names: list[str], fonts: list[Font]) -> None:
    head = path.read_text().split(MARKER, 1)[0].rstrip("\n") if path.exists() else ""
    manual = {line.split("#", 1)[0].strip().lower() for line in head.splitlines() if line.split("#", 1)[0].strip()}
    notice = {(f.name.rsplit(".", 1)[0] if f.kind == "shx" else f.name): f.notice for f in fonts}
    lines = [head, "", MARKER]
    for n in names:
        if n.lower() not in manual:
            lines.append(f"{n}  # {notice[n][:90]}")
    path.write_text("\n".join(lines).lstrip("\n") + "\n")


def write_archive(out: Path, fonts: list[Font]) -> None:
    fonts = sorted(fonts, key=lambda f: (f.kind, f.name.lower()))
    tmp = out.with_suffix(".zip.tmp")
    index = ["kind\tname\tsha256\tsize\tsource\tnotice"]
    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for f in fonts:
            info = zipfile.ZipInfo(f"{f.kind}/{f.name}", date_time=(2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, f.data)
            clean = lambda s: s.replace("\t", " ").replace("\n", " ")  # noqa: E731
            index.append("\t".join([f.kind, f.name, f.sha256, str(len(f.data)), clean(f.source), clean(f.notice)]))
        info = zipfile.ZipInfo("fonts-index.tsv", date_time=(2026, 1, 1, 0, 0, 0))
        z.writestr(info, "\n".join(index) + "\n", zipfile.ZIP_DEFLATED)
    tmp.replace(out)


def main() -> int:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    ap.add_argument("sources", nargs="+", type=Path, help="folders or archives, highest priority first")
    ap.add_argument("--out", type=Path, required=True, help="the merged archive to write")
    ap.add_argument("--password", help="for encrypted archives")
    ap.add_argument("--nonfree", type=Path, help="the exclusion list to update (fonts-nonfree.txt)")
    ap.add_argument("-v", "--verbose", action="store_true")
    args = ap.parse_args()
    logging.basicConfig(level=logging.INFO if args.verbose else logging.WARNING, format="%(message)s")
    for s in args.sources:
        if not s.exists():
            log.error("no such source: %s", s)
            return 1
    if any(s.resolve() == args.out.resolve() for s in args.sources):
        # Read before it is replaced: the archive is written to a temp file first.
        log.info("%s is both a source and the output; it is read first", args.out)
    fonts, stats, clashes = merge(args.sources, args.password)
    if not fonts:
        log.error("no fonts found")
        return 1
    write_archive(args.out, fonts)
    shx = sum(f.kind == "shx" for f in fonts)
    print(f"{args.out}: {shx} SHX + {len(fonts) - shx} TrueType fonts")
    print("  " + ", ".join(f"{k} {v}" for k, v in stats.items()))
    for c in clashes:
        print(f"  clash: {c}")
    if args.nonfree:
        names = nonfree(fonts)
        write_nonfree(args.nonfree, names, fonts)
        print(f"{args.nonfree}: {len(names)} fonts with a commercial notice")
    return 0


if __name__ == "__main__":
    sys.exit(main())
