---
name: Benchmarking zxbs
description: Measure zxbs build performance, compare before/after changes with wall-clock timings and --time-trace profiles, and benchmark C++ code built by zxbs. Use when a change claims to make builds faster or when investigating a build-time regression.
---

# Benchmarking zxbs

`zxbs` has no benchmark harness. Build performance is measured by running the
real binary on a stable source tree and reading wall-clock time plus the
`--time-trace` profile. C++ benchmarks are ordinary `bin/` targets.

## Ground rules

- Benchmark a release build of `zxbs`: `cargo build --release`, then use
  `target/release/zxbs`.
- Keep the source tree, toolchain, machine, and flags identical between
  variants. Change one variable at a time.
- Separate **cold** (empty cache) from **warm** (fully cached) runs. They
  exercise different code paths and must be reported separately.
- Give each `zxbs` binary its own `--build-dir`. The base hash includes the
  contents of `/proc/self/exe`, so switching binaries invalidates the cache.
- Do not use `./release.sh` or `./develop.sh` for measurement: they update
  lockfiles, run fuzzing, and build with fat LTO. Time only the `zxbs`
  invocation you care about.
- Run several iterations and report the median plus the spread. A single run on
  a busy machine is not a measurement.

## Wall-clock protocol

Use a scratch build directory and a stable source directory:

```bash
BIN=./target/release/zxbs
BUILD=/tmp/zxbs-bench/build
SRC=/path/to/stable/project

# Cold: remove cache and outputs, then build once.
$BIN --build-dir="$BUILD" --src-dir="$SRC" clean
/usr/bin/time -f 'wall=%e s  maxrss=%M KB' \
    $BIN --build-dir="$BUILD" --src-dir="$SRC" build

# Warm: build again with the same binary, source, and build directory.
/usr/bin/time -f 'wall=%e s  maxrss=%M KB' \
    $BIN --build-dir="$BUILD" --src-dir="$SRC" build
```

For A/B comparisons, repeat the full cold/warm cycle for each binary in the
same session, alternating the order, and keep separate build directories.
`hyperfine` is convenient if installed, but it is not a repository dependency:

```bash
hyperfine --warmup 1 "$BIN --build-dir=$BUILD --src-dir=$SRC build"
```

## Time trace

`--time-trace` writes `<build-dir>/out/time_trace.json` after `cache::finish`:

```bash
$BIN --time-trace --build-dir="$BUILD" --src-dir="$SRC" build
```

Open the JSON in `chrome://tracing` or Perfetto UI. The trace contains:

- Top-level stage events on thread id `0`:
  `CacheState Load`, `Base Hash`, `Scan`, `Directory Setup`, `Plan`, `Build`,
  `CacheState Finish`.
- One `ph: "X"` event per task. `ts`/`dur` are microseconds from the start of
  the run, `tid` is the build slot plus one, `cat` is the `CommandKind`, and
  `name` is `<entry>:<part>`.

Useful summaries when `jq` is available:

```bash
J=/tmp/zxbs-bench/build/out/time_trace.json

# Stage timings.
jq '[.traceEvents[] | select(.tid == 0) | {name, dur}]' "$J"

# Slowest individual tasks.
jq '[.traceEvents[] | select(.tid != 0)]
    | sort_by(-.dur) | .[:20][] | {name, cat, dur}' "$J"

# Task counts by command kind.
jq -r '.traceEvents[] | select(.tid != 0) | .cat' "$J" | sort | uniq -c

# Number of distinct build slots that ran at least one task.
jq '[.traceEvents[] | select(.tid != 0) | .tid] | unique | length' "$J"
```

The `dur` values let you tell whether a regression is in scanning
(`clang-scan-deps`, content hashing), planning, compilation/linking, or cache
copying. Scan time is usually dominated by `clang-scan-deps`; the scan result
cache is keyed by base hash, source path, file contents, and a domain marker.

## Interpreting results

- **Cold build:** scan plus compile/link. Compare task counts and per-category
  time, not just the total.
- **Warm build:** should be almost entirely `CacheLoad`; a `Compile*` or
  `LinkBinary` event means a cache key or dependency edge changed.
- **`Plan`:** should be pure CPU and independent of file count growth beyond
  the graph size. It must never appear as IO-bound.
- **`CacheState Finish` / `CacheLoad`:** copy-heavy runs are sensitive to the
  cache size and storage. `CopyPool` work is IO-bound.
- A change that adds a task without changing output should show up as extra
  task time and a changed exact count in `tests/plan.rs` and
  `tests/end_to_end.rs`.

## Benchmarking C++ code

There is no special benchmark target. Add `bin/<name>.cc` to an entry, print
measurements to stdout, and build with a release-like configuration:

```bash
$BIN --opt-level=3 --no-debug-info --no-dev-mode \
    --build-dir="$BUILD" --src-dir="$SRC" build

# Execution-only timing:
"$BUILD/out/entry/<entry>/bin/<name>"
```

`run <entry>:<name>` inherits stdio, so program output stays visible, but it
also performs the normal scan/plan/build work. For pure runtime numbers, invoke
the built binary directly. `--emit-asm` can help inspect generated code, but it
is not a timing tool.

## Reporting

Include the commands, the source revision or working-tree state, CPU model,
tool versions (`clang++ --version`, `rustc --version`), cold vs warm, number of
runs, median/spread, and the trace path. If fuzzing or the full test suite was
not run, say so.
