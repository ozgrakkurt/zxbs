---
name: Fuzzing zxbs
description: Run, extend, and triage the Rust honggfuzz targets for zxbs parsers, graphs, cache/WAL data, deep hashes, the scheduler, and tracer JSON. Use when changing panic-free input handling or when AGENTS.md requires a fuzz run.
---

# Fuzzing zxbs

The Rust fuzz targets live in the top-level `fuzz/` crate and use `honggfuzz`.
They are separate from the C++ `fuzz/` folders in fixture projects. The crate
builds with `panic = "abort"` (see `fuzz/Cargo.toml`) so a broken invariant
aborts just like a release build.

Read `AGENTS.md` ("Tests, formatting, and verification" and "Fuzzing") and
`README.md` ("Fuzz Targets") first.

## Targets

| Target | What it exercises |
| --- | --- |
| `fuzz_parsers` | `check_name`, `try_parse_file_name`, `try_parse_deps_file`, `try_parse_subcommand_arg`, `try_parse_p1689`; valid-input round trips. |
| `fuzz_graph` | Entry and module cycle checks, `collect_lib_path_list` ordering, and subcommand validation. |
| `fuzz_deep_hash` | Deep-hash construction over generated module/entry graphs. |
| `fuzz_prune` | `cache::prune_state` LRU eviction and `cache::cleanup` file deletion. |
| `fuzz_wal` | WAL/state serialization, deserialization, checksums, and byte-flip detection. |
| `fuzz_build` | The scheduler with random DAGs, shuffled tasks, and concurrency 1-8. |
| `fuzz_tracer` | Trace JSON generation, escaping, and parseability. |

## Running

Prerequisites: `cargo-hfuzz` (`cargo install honggfuzz`) matching the
`honggfuzz` version in `fuzz/Cargo.lock`, plus honggfuzz's build dependencies
(a C compiler, GNU Make, BFD, libunwind, and liblzma development files). The
pinned nightly toolchain is used automatically.

```bash
# Build every target once.
cd fuzz
cargo hfuzz build

# Run one target (stops when interrupted; honggfuzz reports a crash).
cargo hfuzz run fuzz_parsers
```

`./develop.sh` builds all targets and runs them in parallel, one honggfuzz
worker per target, for `FUZZ_TIME` seconds (2 by default):

```bash
FUZZ_TIME=60 ./develop.sh
```

That script also runs `cargo update`, formatting, clippy, and both test suites,
so do not use it when you only need a quick fuzz pass.

Generated data lives under `fuzz/`:

- `fuzz/corpus/<target>/` - seed corpus;
- `fuzz/artifacts/<target>/` - crash inputs;
- `fuzz/hfuzz_workspace/<target>/honggfuzz.log` - driver log and working input.

Do not hand-edit corpus, artifacts, or workspace files; they are generated
build data.

## Adding a fuzz target

1. Create `fuzz/fuzz_targets/fuzz_<name>.rs` following the existing pattern:

   ```rust
   use honggfuzz::fuzz;

   fn main() {
       loop {
           fuzz!(|data: &[u8]| {
               // Call panic-free code with arbitrary bytes.
           });
       }
   }
   ```

2. Register it in `fuzz/Cargo.toml` as a `[[bin]]` with `test = false`,
   `doc = false`, and `bench = false`, like the other targets.
3. Reuse the public API exported by `src/lib.rs`; tests and fuzz targets can
   call items that are private to a module.
4. Feed arbitrary bytes to every `try_*` parser. Rejection is a `Result`, not a
   panic. Add assertions for round trips and invariants that must hold.
5. Bound the work: use `Unstructured` plus `choose_index` for sizes and counts,
   keep task/graph sizes small, and initialize expensive statics with
   `OnceLock` (see `fuzz_build` and `fuzz_prune`). Avoid unbounded allocation.
6. Keep filesystem IO out of targets except where the target is specifically
   about cache files (`fuzz_prune` uses a unique temp directory).
7. Run `cargo fmt --manifest-path=./fuzz/Cargo.toml` and
   `cargo clippy --all-targets --all-features --manifest-path=./fuzz/Cargo.toml`.

## When fuzzing is required

Run the relevant target when changing:

- parser/validator code (`try_parse_p1689`, deps files, names, subcommand
  arguments) -> `fuzz_parsers`;
- entry/module cycle checks or library ordering -> `fuzz_graph`;
- deep-hash construction or domain markers -> `fuzz_deep_hash`;
- cache pruning, eviction, or cleanup -> `fuzz_prune`;
- state/WAL layout or recovery -> `fuzz_wal`;
- task scheduler or task graph -> `fuzz_build`;
- tracer output -> `fuzz_tracer`.

Fuzzing is not part of default verification, but `AGENTS.md` expects it for
those areas. If it was not run, say so explicitly.

## Triage

1. Find the crashing input in `fuzz/artifacts/<target>/` (or the log under
   `fuzz/hfuzz_workspace/<target>/`).
2. Reproduce the failure through the same `try_*`/public function with the
   artifact bytes.
3. Convert it into a deterministic integration test in `tests/` whenever
   possible, so the regression is covered by the normal suite.
4. Fix the panic/invariant violation without weakening the `try_*` contract.
   Arbitrary bytes must be rejected or handled, never cause an unexpected
   panic.
5. Rerun the target for a meaningful duration and the normal test suites.

## Related

- `testing` for regression tests and exact counts;
- `code-review` for the review checklist;
- `extending-build-system` for which target to extend after a change.
