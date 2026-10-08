#!/usr/bin/env bash
# Run the fuzz targets. Usage:
#   fuzz/run.sh [target...] [-- extra libFuzzer flags]
#   fuzz/run.sh                       # all targets, 10 minutes each
#   fuzz/run.sh drawing -- -max_total_time=3600
#   SECONDS_PER_TARGET=60 fuzz/run.sh lz_r18 lz_r21
#   fuzz/run.sh --replay              # re-run every saved crash, report fixed/still crashing
#
# Uses `cargo fuzz` when installed; otherwise builds with the same coverage
# instrumentation flags directly (needs a nightly toolchain: `rustup toolchain
# install nightly`). Crashes are written to fuzz/artifacts/, the growing input
# corpus to fuzz/corpus/<target>/ (seeded from ../corpus/libredwg for `drawing`).
set -euo pipefail
cd "$(dirname "$0")"

ALL=(drawing lz_r18 lz_r21 sections)
SECONDS_PER_TARGET=${SECONDS_PER_TARGET:-600}
TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
BIN=target/instr/$TRIPLE/release

replay=0
targets=()
extra=()
while [ $# -gt 0 ]; do
  case $1 in
    --replay) replay=1 ;;
    --) shift; extra=("$@"); break ;;
    *) targets+=("$1") ;;
  esac
  shift
done
[ ${#targets[@]} -eq 0 ] && targets=("${ALL[@]}")

build() {
  RUSTFLAGS="-Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4 \
-Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Cllvm-args=-sanitizer-coverage-pc-table \
-Cllvm-args=-sanitizer-coverage-trace-compares --cfg fuzzing -Cdebug-assertions -Coverflow-checks" \
    cargo +nightly build --release --target "$TRIPLE" --target-dir target/instr
}

mkdir -p artifacts
for t in "${ALL[@]}"; do mkdir -p "corpus/$t"; done
if [ -d ../corpus/libredwg ]; then cp -n ../corpus/libredwg/*.dwg corpus/drawing/ 2>/dev/null || true; fi

build

if [ $replay = 1 ]; then
  shopt -s nullglob
  status=0
  for c in artifacts/*-crash-* artifacts/*-oom-* artifacts/*-timeout-*; do
    t=$(basename "$c" | sed -E 's/-(crash|oom|timeout)-.*//')
    if "$BIN/$t" -rss_limit_mb=4096 "$c" >/dev/null 2>&1; then echo "fixed:          $c"; else echo "still failing:  $c"; status=1; fi
  done
  exit $status
fi

for t in "${targets[@]}"; do
  echo "== $t (${SECONDS_PER_TARGET}s)"
  args=(-max_total_time="$SECONDS_PER_TARGET" -rss_limit_mb=4096 -timeout=20 -artifact_prefix="artifacts/$t-")
  [ "$t" = drawing ] && args+=(-max_len=600000)
  "$BIN/$t" "${args[@]}" "${extra[@]}" "corpus/$t" 2>&1 | tee "artifacts/$t.log" | grep -E 'DONE|Done|ERROR|panicked|Test unit written' || true
done
ls artifacts | grep -E -- '-(crash|oom|timeout)-' && echo "Failures saved in fuzz/artifacts (replay: fuzz/run.sh --replay)" || echo "No failures."
