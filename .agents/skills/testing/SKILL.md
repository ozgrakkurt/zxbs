---
name: Testing zxbs
description: Write or update zxbs integration tests, shared temp-directory helpers, and C++ fixtures. Use when adding coverage, fixing a bug with a regression test, or updating exact task/artifact counts after a build-system change.
---

# Testing zxbs

Read `AGENTS.md` ("Tests, formatting, and verification") and
`README.md` ("Writing Tests"). Tests are integration tests in `tests/`; there
are no unit tests in `src/`.

## Test layout and helpers

- `tests/*.rs` are separate integration test binaries. A test file that needs
  temp directories starts with `mod tmp_dir;` and uses
  `tests/tmp_dir/mod.rs::TempDir`.
- `tests/tmp_dir/mod.rs` creates unique directories under `/tmp/zxbs-tests` and
  removes them on `Drop`. Do not use fixed paths or a shared build directory.
- `tests/make_folders/mod.rs` is a module of functions that write C++ source
  trees, not a directory of checked-in fixtures. Add a `make_<name>(&Path)`
  function there and import it from the tests that need it.
- `src/lib.rs` re-exports every module so tests (and fuzz targets) can call
  functions that are private to a module. Do not add `#[cfg(test)]` unit tests
  to `src/`.

## Standard test skeleton

Most scan/plan/end-to-end tests follow the same pipeline:

1. `TempDir::new()`, then create `<temp>/src`.
2. Build a fixture tree with a `tests/make_folders` function.
3. Build a `HashMap<String, Option<String>>` of flags and call
   `Config::parse_config`; `Box::leak` the result to get `&'static Config`.
4. Create a `ThreadPool`.
5. `cache::load(cfg.cache_path, &thread_pool, timestamp())`.
6. `scan::scan(...)`, optionally `directory::setup_build_directories`, then
   `plan::plan(...)`, optionally `Build::build()`, then `cache::finish(...)`.
7. Assert on the returned `BuildInfo`, `Vec<Task>`, or files under
   `cfg.build_path`.

Useful conventions:

- Scan and plan tests usually pass `base_hash = 0`; end-to-end tests call
  `calculate_base_hash` so the cold build and warm rebuild share cache keys.
- `CopyPool` is created once per test binary through a `OnceLock`; the
  panic-abort harness runs each test in its own process, so a static pool is
  safe and avoids leaking threads per test.
- `PARENT_PID` is a fixed value in plan tests; only its propagation matters.
- The fixture functions write a `deps` file even when it is empty.

## What to test

- Prefer a `try_*` implementation for malformed-input and error-path tests. Its
  panicking wrapper is tested on success or with
  `#[should_panic(expected = "...")]`.
- Panic-message substrings are part of the contract. Match the shortest stable
  part of the message.
- One test should prove the new behavior would fail before the change, not just
  exercise the happy path.
- For warm-cache work, keep both paths: a cold build that produces artifacts
  and a second run where every command is `CacheLoad`. In the warm plan, assert
  that every cache-load input is produced by another task and that at least one
  dependency edge exists (see `tests/end_to_end.rs`).
- For cache/WAL changes, cover recovery, ignored corruption, and cleanup;
  `tests/cache.rs` is the reference.
- For graph changes, cover cycles, missing dependencies, and valid topological
  order; `tests/scan.rs` and `tests/build.rs` are the references.

## Exact counts must be maintained

`tests/plan.rs` and `tests/end_to_end.rs` assert exact task and artifact counts.
Do not bump a constant until the new breakdown is understood.

- `tests/plan.rs`: `NUM_TASKS` (97), `NUM_STORED_ARTIFACTS` (54), plus the
  per-entry arithmetic comment above them.
- `tests/end_to_end.rs` `test_smoke`: `NUM_ARTIFACTS` (54) for the warm run and
  an exact cold task count (97).
- `tests/end_to_end.rs` `test_asm_output`: `43 + 2 * objects.len()` cold and
  `24 + objects.len()` warm.
- Tests that assert a filtered task list (for example "no `RunTest` tasks") must
  be checked separately; a global count change can hide a missing task kind.

A task count changes when a command, output, `CacheStore`, `CacheLoad`, or
assembly companion is added or removed. A pure refactor must keep the counts
identical.

## C++ fixtures

Fixtures must compile for real. Follow the `cpp-fixtures` skill; the highlights
are: no libc/stdlib/headers/macros, module layout and root-module imports are
validated, runtime pieces (`_start`, `memcpy`, `memcmp`, `strlen`) must be
provided, and `--fuzz` builds need the sanitizer coverage callbacks.

Use `__builtin_trap()` in fixture code for failed assertions so a broken fixture
exits unsuccessfully instead of silently passing.

## Running tests

From the repository root:

```bash
cargo test --test plan
cargo test --test end_to_end
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release
```

Target one test with `cargo test --test plan test_name`. The pinned nightly
toolchain and `.cargo/config.toml` are required because tests run with
`panic = "abort"`; `tests/panic_abort.rs` catches a stable-toolchain override.

Tests must stay fast, deterministic, and self-cleaning. No sleeps, network
access, or long-running fixture programs. Do not run `cargo update` unless the
task is specifically about lockfiles.
