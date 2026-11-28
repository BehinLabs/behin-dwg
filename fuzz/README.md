# Fuzzing

Four [libFuzzer](https://llvm.org/docs/LibFuzzer.html) targets check that no
input makes the library panic, hang or allocate without bound, and that the
encoders round-trip.

| Target     | Input | Checks |
|------------|-------|--------|
| `drawing`  | a whole `.dwg` file | `Drawing::from_bytes`, `preview`, `data_storage`, `to_bytes`; whatever is written must parse again |
| `lz_r18`   | bytes | R2004 LZ77: decompressing arbitrary bytes never panics; `compress` → `decompress` gives the input back |
| `lz_r21`   | bytes | the same for the R2007 LZ77 |
| `sections` | selector byte + bytes | SummaryInfo, AppInfo, FileDepList, Security, ObjFreeSpace, AuxHeader, Template, DataStorage, Preview, EED and proxy graphics parsers; graphics must re-encode exactly |

## Requirements

- A nightly toolchain: `rustup toolchain install nightly`
- Optionally [`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz)
  (`cargo install cargo-fuzz`). `run.sh` does not need it: it passes the same
  coverage-instrumentation flags itself.
- For a useful `drawing` corpus, fetch the sample files first:
  `tests/fetch-corpus.sh`.

## Running

```sh
fuzz/run.sh                                  # every target, 10 minutes each
SECONDS_PER_TARGET=60 fuzz/run.sh lz_r18     # one target, one minute
fuzz/run.sh drawing -- -max_total_time=3600 -jobs=4 -workers=4
fuzz/run.sh --replay                         # re-run saved failures after a fix
```

With cargo-fuzz installed, the usual commands also work from the repository
root, e.g. `cargo +nightly fuzz run drawing fuzz/corpus/drawing`.

- New interesting inputs accumulate in `fuzz/corpus/<target>/`.
- Crashes, OOMs and timeouts are saved as `fuzz/artifacts/<target>-crash-<sha1>`
  (and `-oom-`, `-timeout-`). Logs are in `fuzz/artifacts/<target>.log`.
- To debug a failure: `fuzz/target/instr/<host>/release/<target> <artifact>`
  prints the panic message; add `RUST_BACKTRACE=1` for a backtrace.

Everything under `fuzz/target`, `fuzz/corpus` and `fuzz/artifacts` is ignored by
git.

## Fixed so far

| Found by | Problem | Fix |
|----------|---------|-----|
| `lz_r21` | `decompress` rejected empty input even when 0 bytes were expected | empty → empty |
| `drawing` | R21 back-reference with offset 0 indexed past the output | rejected as invalid |
| `sections` | negative DataStorage segment offset overflowed an addition | unsigned, saturating offsets |

A stable-toolchain mutation test (`crates/behin-dwg/tests/robustness.rs`) also runs
with `cargo test`; it mutates and truncates the corpus files and fails on any
panic.
