#!/usr/bin/env python3
"""Compare `behin-dwg header` output with LibreDWG's `dwgread -O JSON` HEADER block.

usage: compare-header.py OURS.txt LIBREDWG.json
Only variables whose names match are compared; prints mismatches and a summary.
"""
import json, re, sys

ours = {}
for line in open(sys.argv[1]):
    name, _, val = line.rstrip("\n").partition("\t")
    ours[name] = val
ref = json.load(open(sys.argv[2]))["HEADER"]

def nums(s):
    s = re.sub(r"Point[23]|Bool|Byte|Short|LongLong|Long|Double", "", str(s))
    return [float(x) for x in re.findall(r"-?\d+(?:\.\d+)?(?:e[-+]?\d+)?", s)]

def matches(o, r):
    if isinstance(r, str):
        return f'Text("{r}")' == o or (r == "" and o == 'Text("")')
    if isinstance(r, list) and len(r) == 4 and all(isinstance(x, int) for x in r):
        # LibreDWG handle: [code, size, value, absolute]
        m = re.search(r"code: (\d+), value: (\d+)", o)
        return bool(m) and int(m.group(1)) == r[0] and int(m.group(2)) == r[2]
    if isinstance(r, dict):  # colour
        idx = r.get("index", r.get("rgb"))
        return idx is None or (nums(o) and nums(o)[0] == idx)
    rn = nums(json.dumps(r))
    on = nums(o)
    if o.startswith("Bool("):
        on = [1.0 if "true" in o else 0.0]
    return len(rn) <= len(on) and all(abs(a - b) <= 1e-9 * max(1, abs(a)) for a, b in zip(rn, on))

common = sorted(set(ours) & set(ref))
bad = [n for n in common if not matches(ours[n], ref[n])]
for n in bad:
    print(f"MISMATCH {n}: ours={ours[n]} ref={json.dumps(ref[n])}")
if "-v" in sys.argv:
    print("ours-only:", sorted(set(ours) - set(ref)))
    print("ref-only:", sorted(set(ref) - set(ours)))
print(f"{len(common) - len(bad)}/{len(common)} matching; ours-only={len(set(ours)-set(ref))} ref-only={len(set(ref)-set(ours))}")
