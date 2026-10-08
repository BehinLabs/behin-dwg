#!/usr/bin/env bash
# Download public sample drawings into ./corpus (git-ignored). Run manually.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p corpus/libredwg
base=https://raw.githubusercontent.com/LibreDWG/libredwg/master/test/test-data
for v in r13 r14 2000 2004 2007 2010 2013 2018; do
  for name in example_$v sample_$v; do
    for ext in dwg dxf; do
      out=corpus/libredwg/$name.$ext
      [ -s "$out" ] && continue
      if curl -fsL -o "$out.part" "$base/$name.$ext"; then mv "$out.part" "$out"; echo "got $name.$ext"; else rm -f "$out.part"; fi
    done
  done
done
