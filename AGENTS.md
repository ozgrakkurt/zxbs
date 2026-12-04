# AGENTS.md

This file is for coding agents working in the `zxbs` repository. Read `README.md` first for user-facing behavior; this file covers how to change the implementation without breaking the build pipeline or its cache.

## What this project is

`zxbs` is a Rust build system for C++23 projects that use C++ modules. The projects it builds:

- Target `x86_64-linux` with clang.
- Do not use libc, the standard library, headers, or external code.
- Use a fixed source layout: entries containing `mod/`, `lib/`, `asm/`, `bin/`, `test/`, and an optional `deps` file.
- Use `.cppm` for module interface files and `.cc` for regular source files.

The build system itself is a normal Cargo project: Rust edition 2024, nightly pinned by `rust-toolchain.toml`, `panic = "abort"` in every profile (tests included, via `-Z panic-abort-tests` in `.cargo/config.toml`), very few dependencies, and no async runtime. The runtime dependencies are `nojson`, `xxhash-rust`, `crossbeam-channel`, `rand`, and `libc` (used to arm `PR_SET_PDEATHSIG` when spawning child processes). Concurrency is implemented with `thread_pool::ThreadPool` and `JoinSet`.

## Ground rules

- The human maintainer owns version control. Do not run git commands (`commit`, `branch`, `checkout`, `reset`, `stash`, `worktree`, etc.) or modify `.git`. Leave changes in the working tree.
- Agents may be asked to write experimental code in `src/` to try an idea. That is allowed; the human decides what is kept. Do not assume agent-written `src/` code will be committed.
- Do not add Rust dependencies without asking. `Cargo.toml` explains the policy: dependencies must be few, trusted, and hard to implement in-tree. Do not add async.
- Do not hand-edit or delete generated/untracked build data unless the task is specifically about it: `target/`, `fuzz/target/`, any build directory (`<build-dir>/`, default `build/`), and `fuzz/corpus`, `fuzz/artifacts`, `fuzz/coverage`. Running builds and tests will update these normally.
- Only change what the task needs. Treat unfamiliar uncommitted changes as user work.
- Keep `README.md` in sync for user-visible changes: CLI flags and defaults, project layout, directory layout, behavior, requirements, and workflow.
- Do not add unit tests inside `src/`. Regular tests live in `tests/` and fuzz targets live in `fuzz/fuzz_targets/`; `src/lib.rs` exports the modules so private functions can still be tested.
- Follow the existing error style: most build-path code panics with a useful message, while parsing/validation logic has a panic-free `try_*` variant returning `Result<_, String>` or `Result<_, ()>`. Complex code should have a `Result`-returning implementation plus a thin panicking wrapper.
- Comments explain *why* and record non-obvious invariants. Update them when behavior changes. The implementation walkthrough starts at `src/main.rs`.

## Pipeline

`src/main.rs` runs these stages in order:

1. `Config::parse_cli()` produces `Config` and `Subcommand`. CLI flags must come before the subcommand.
2. Create a `ThreadPool` with 128 threads. The pool is intentionally larger than the CPU count because some work is IO-heavy.
3. `fmt` short-circuits before taking the build lock; it does not touch build output.
4. Acquire the build-directory file lock for every other subcommand, including `clean`.
5. `clean` removes `<build-dir>/out`, `<build-dir>/cache`, and `<build-dir>/fuzz`, then returns. The lock file itself remains, and the process still holds it.
6. Leak `Config`, `Interner`, and `Tracer` to `'static`. This is intentional for a short-lived process.
7. `cache::load()` reads the cache state file and replays/validates WAL files.
8. `base_hash::calculate_base_hash()` hashes build flags, source path, tool versions, and the `zxbs` executable.
9. `scan::scan()` hashes source files, validates the source tree, runs `clang-scan-deps` (cached), and produces `BuildInfo`.
10. `BuildInfo::check_subcommand()` verifies that the requested entry/target exists.
11. `directory::setup_build_directories()` deletes and recreates `<build-dir>/out` and creates the persistent fuzz directories; the cache persists.
12. `plan::plan()` computes deep hashes and emits `Vec<Task>`.
13. `build::Build::build()` executes the task dependency graph with concurrency equal to the CPU count.
14. `cache::finish()` prunes the existing cache before merging new entries (so new work is never evicted), writes the state file, and deletes unreferenced cache files, stale `.tmp` files in the cache, and WAL files.
15. With `--time-trace`, write `<build-dir>/out/time_trace.json` after `cache::finish()`.

## Module map

| File | Responsibility |
| --- | --- |
| `src/main.rs` | Stage orchestration and top-level timings. |
| `src/config.rs` | CLI parsing, `Config`/`Subcommand`, fixed compiler and linker flags. |
| `src/base_hash.rs` | Build-wide hash covering flags, source path, tool versions, and the executable. |
| `src/scan.rs` | Source-tree scan, basic hashes, name/layout validation, module graph, `clang-scan-deps` cache. |
| `src/plan.rs` | Deep hashes, task planning, static-library link order. |
| `src/cache.rs` | Cache state/WAL formats, load/finish, LRU pruning, stale temp cleanup. |
| `src/command.rs` | Concrete build commands (compile module/object/assembly, archive, link, run, cache load/store). |
| `src/build.rs` | Generic task-graph scheduler. |
| `src/thread_pool.rs` | Thread pool and `JoinSet` pipelining. |
| `src/directory.rs` | Parallel directory creation and removal. |
| `src/hash.rs` | `u128` xxh3 hashing, map/set aliases, ordered and unordered combiners. |
| `src/interner.rs` | Interned `Str` handles for names and paths. |
| `src/lock.rs` | Exclusive build-directory lock. |
| `src/format.rs` | Source scan and `clang-format` runner for `zxbs fmt`. |
| `src/tracer.rs` | `chrome://tracing`-compatible JSON generation. |
| `src/common.rs` | `run_command` subprocess spawning with a parent-death signal, name/filename validation, and unique temporary path generation. |
| `src/timestamp.rs` | Unix timestamp in microseconds. |

## Non-negotiable invariants

### No IO in the plan stage

`src/plan.rs` must only inspect in-memory `BuildInfo` and `CacheState`. It must not read source files, run tools, or create directories. If a task needs file contents, hash them during scan or do the work inside a `Command` during build.

### Hashing and cache correctness

- A *basic hash* is `hash_ordered(&[source_path_bytes, file_contents])`.
- A *deep hash* aggregates the base hash, the source's basic hash, the deep hashes of imported modules/entries, and deterministic domain markers. `clang-scan-deps` results are cached under `mix_hashes(mix_hashes(base_hash, basic_hash), hash_bytes(b"clang-scan-deps-marker"))`.
- Module object hashes are the module PCM hash mixed with `b"object"`. `.cc` object hashes are the source basic hash mixed with the entry PCM hash. Emitted assembly hashes mix the object hash with `b"assembly"`. Assembly source object hashes mix the base hash and the source basic hash with `b"assembly source object"`. Executable hashes mix the object hash with the link base hash. Test stamp hashes mix the executable hash with `b"stamp"`.
- Use `hash_ordered()` for sequences and `UnorderedHashCombiner` for order-independent sets. Use `mix_hashes()` for pairs. Mix a fixed marker when combining domains so hashes cannot collide across artifact kinds.
- `Hash` is `u128` (xxh3-128). Prefer `crate::hash::{HashMap, HashSet}` for hot maps and sets.
- Any configuration that changes compiler or linker output must be represented in `cxxflags`/`asmflags`/`ldflags` (they are hashed automatically) or explicitly added to `base_hash::hash_flags()`. Adding an output-affecting flag without updating the hash causes stale-cache bugs.
- Every artifact-producing task needs a matching `CacheStore` task unless it was loaded from cache. A `CacheLoad` task must carry the same `inputs` as the production task it replaces so the dependency graph still orders correctly.
- The build asserts that every output is produced exactly once and that all tasks finish. Preserve those invariants when adding tasks.
- Cache file names are deep hashes. `CacheStore` writes the cache file and a WAL file; `CacheLoad` verifies the expected output hash.
- `cache.rs` documents the cached-file, state-file, and WAL formats. The state file and WAL entries carry checksums: a malformed state file is a hard error, malformed WAL file contents are ignored during recovery, and recovered cached files must match the recorded output hash and size. If you change an on-disk layout, bump the relevant magic constant and think through compatibility; do not silently reinterpret old data.
- `CacheLoad` copies through a separate `cp` process on purpose. The comment in `copy_file_with_cp` explains the `ETXTBSY`/inherited-file-descriptor problem; do not replace it with `std::fs::copy`.

### Task graph and commands

- `Task` paths are interned `Str` indices. Every entry in a task's `inputs` must be produced by another task; source files are read directly by `Command`s and are not graph inputs. `Build` panics if no task can start, if an output is produced twice, or if not all tasks finish.
- All subprocess work for build tasks goes through `src/command.rs`; `scan`, `base_hash`, and `format` call their own tools directly. Every subprocess is spawned through `common::run_command`, which arms `PR_SET_PDEATHSIG` so children die with `zxbs`; do not call `Command::output`/`status` directly. Add new build behavior as a `Command` variant with `print()`, `run()`, and `kind()` rather than calling subprocesses directly from `plan` or `build`.
- `CompileModule` compiles a `.cppm` into both PCM and object in one clang invocation because it is roughly as fast as producing the PCM alone. Do not split that without measuring.
- Assembly output is a separate compiler invocation because clang cannot emit an object file and explicit assembly in one run. `--emit-asm` covers library, binary, and test `.cc` files; module object files are deliberately excluded. Plain `.s` files from an entry's `asm/` folder are compiled by `CompileAsmToObject` and archived with the entry's library objects.
- `ArchiveLib` intentionally accepts an empty input list. `LinkBinary` uses the library list returned by `collect_lib_path_list`, which must list dependencies *after* their dependents for static linking.
- `RunTest` passes `ZX_FUZZ_PATH`, buffers output, logs failures to stderr, exits `zxbs` with the test's status code on failure, and writes a 16-byte stamp on success. `RunBinary` inherits stdio so long-running programs and benchmarks remain visible.
- Adding a `CommandKind` also requires updating the color mapping in `src/tracer.rs` and the expected colors in `tests/tracer.rs`.
- `Tracer::print_json` builds JSON by hand; string fields must go through `write_json_string`, and `fuzz_tracer` verifies the result parses.

### Graph algorithms and parsers

- Keep graph traversals iterative (explicit stacks/queues), as the existing cycle checks and topological passes do. Recursive DFS risks stack overflow and is not acceptable for fuzzed input.
- `try_*` parsers and validators must reject malformed input without panicking. Fuzz targets exercise p1689 JSON, deps files, state/WAL bytes, cache pruning, graph algorithms, deep hashes, the build scheduler, and the tracer.
- `check_name()` accepts a lowercase ASCII letter first, followed by lowercase letters, digits, or underscores. File names must contain exactly one `.` and use the expected extension.
- The scan stage validates: entry folder contents, `deps` references, root module presence, root-module imports of every submodule, the module name provided by each `.cppm`, module dependency cycles, entry dependency cycles, and that imports only reference allowed direct dependencies.

### Concurrency and lifetimes

- `Config` and interned strings are leaked to get `'static` lifetimes. Functions commonly take `&'static Config` and `&'static str`. Do not remove leaking without a broad, deliberate refactor.
- The thread pool does not support recursive spawning; tasks submitted to it should not submit more tasks. Pipeline stages through `JoinSet` instead, as `directory.rs` and `scan.rs` demonstrate.
- `JoinSet` type-erases its result channel through `ErasedResult` so crossbeam's channel is not monomorphized for every result type. Keep the boxed payload and `downcast` in `join_next` when touching that code.
- Build concurrency is capped at `std::thread::available_parallelism()`, but the tasks still run on the shared 128-thread pool.
- The build lock is held for the whole build/test/run/clean operation. `fmt` deliberately does not take it and must not delete build output.

## C++ target constraints (important for fixtures)

The integration tests in `tests/end_to_end.rs` and `tests/plan.rs` compile C++ fixtures for real, and `tests/scan.rs` runs `clang-scan-deps` over them. Fixture code in `tests/make_folders/` must respect these rules:

- Layout is `<src>/<entry>/mod/<entry>.cppm` (required root module) plus optional `lib/`, `asm/`, `bin/`, `test/` folders and a `deps` file.
- Every `.cppm` must provide exactly one module interface: `<entry>` for the root module or `<entry>:<submodule>` otherwise. The root module must import every submodule of its entry.
- `.cc` files may be ordinary translation units or module implementation units (`module <entry>;`), but must not provide a module interface.
- `deps` is a newline-separated list of direct entry dependencies. Duplicates and self-dependencies are rejected.
- A `.cc` file may import its own entry's root module and the root modules of direct dependencies. It may not import transitive dependencies or `B:submodule` from another entry.
- A `.cppm` file may import sibling submodules with `import :name;` and the root modules of direct dependencies, but not its own entry's root module.
- Targets are built with `--target=x86_64-linux-none`, `-nostdlib++`, `-nostdlib`, and `-nostdinc`. There are no standard headers and no macros except build-system/compiler definitions such as `ZX_DEV`, `ZX_DEBUG_INFO`, `ZX_FUZZ`, and `ZX_FUZZ_UNLIMITED`.
- Programs must provide required runtime pieces themselves (`_start`, `memcpy`, `memcmp`, `strlen`, and similar as needed).
- A test is successful when its executable exits with status `0`. Tests must be deterministic because successful runs are cached.
- Fuzz tests are ordinary test `.cc` files gated by `ZX_FUZZ`. They must terminate within a bounded time unless `ZX_FUZZ_UNLIMITED` is defined. `ZX_FUZZ_PATH` points to a persistent per-test directory for corpora/crash inputs.
- Functions are not inlined across source files unless marked `inline`; headers and exported macros are not supported.

## CLI and configuration changes

- Flags are parsed only before the subcommand. Boolean flags use the `--[no-]name` form.
- Unknown or duplicate flags panic; do not silently ignore them.
- When adding a flag:
  1. Parse it in `Config::parse_config`.
  2. Add the field to `Config`.
  3. If it affects compiler/linker output, put it in `cxxflags`/`ldflags` or explicitly hash it in `base_hash.rs`.
  4. Update `README.md` and the relevant tests.
- `--fuzz-unlimited` is intentionally restrictive: it requires `--fuzz`, and `test` without a specific target is rejected because unlimited fuzz tests could starve other tests.
- Compiler and linker flags are fixed in `src/config.rs`; there is no user config file. The README is the source of truth for the public flag list and defaults.

## Tests, formatting, and verification

Default verification for a change:

```bash
cargo fmt
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release
```

Run these from the repository root. Both debug and release suites matter because the profiles use `panic = "abort"`. The nightly toolchain is pinned by `rust-toolchain.toml` and `.cargo/config.toml` enables `-Z panic-abort-tests`, which is required for test harnesses to abort; `tests/panic_abort.rs` fails if the suite is ever built without it.

- There are no unit tests in `src/`. Tests are integration tests in `tests/`; filesystem tests use `tests/tmp_dir::TempDir`, and C++ integration fixtures come from `tests/make_folders/`.
- Tests must be fast, deterministic, and self-cleaning. IO is allowed, but use temporary directories and try to remove created files. Avoid network access, sleeps, and long-running work.
- Prefer testing `try_*` implementations for error paths and panicking wrappers for success paths.
- `tests/plan.rs` and `tests/end_to_end.rs` assert exact task and artifact counts. If you add a command, output, or cache store, update those constants and the explanatory comments.
- `tests/end_to_end.rs` exercises a cold build and a fully cached warm rebuild. Keep both paths working; a change that breaks warm-cache dependency edges is a regression.
- Do not run `cargo update` unless the task is specifically about dependency or lockfile updates.
- `./check_all.sh` is the maintainer's full validation script: it runs `cargo update`, `cargo fmt --check`, clippy, debug and release tests, then the nightly fuzz-folder checks (`cargo +nightly update --manifest-path=./fuzz/Cargo.toml`, `cargo +nightly fmt --check --manifest-path=./fuzz/Cargo.toml`, and clippy) and `make fuzz` unless `SKIP_FUZZ_TESTS=1`. It mutates both lockfiles and needs the pinned nightly with the `rustfmt` and `clippy` components plus `parallel`. Do not run it unless the task asks for full validation.
- `./release.sh` runs `check_all.sh` with `SKIP_FUZZ_TESTS=1`, then builds the static musl release binary with nightly `-Z build-std=std,panic_abort`, `backtrace-trace-only`, and fat LTO (`--config 'profile.release.lto="fat"'`). It requires the pinned nightly toolchain with the `rust-src`, `rustfmt`, and `clippy` components, and the target selected by `TARGET` (default `x86_64-unknown-linux-musl`). `TARGET_CPU` defaults to `znver4`; the GitHub release workflow runs it on every push to `main`. Do not run it unless the task asks for a release build.
- Fuzz targets live in `fuzz/` with a separate manifest and are not part of default verification. Run them only when requested or when changing parser/graph/cache/WAL, deep-hash, build-scheduler, or tracer logic, and say so if they were not run. The fuzz folder has its own format and clippy commands.
- `make fuzz` runs every fuzz target in parallel for `FUZZ_TIME` seconds (30 by default) and requires GNU `parallel` and `cargo-fuzz`.
- Both the host and the target must be `x86_64-linux`. Building and testing require the pinned nightly toolchain from `rust-toolchain.toml` (tests use `-Z panic-abort-tests`). Host requirements for the full test suite are the runtime tools listed in the README: `clang++`, `clang-scan-deps`, `llvm-ar`, `clang-format`, and `lld`. `check_all.sh` and `release.sh` additionally need nightly's `rustfmt` and `clippy` components, and `release.sh` needs its `rust-src` component and the selected target installed.

## Review checklist

Before finishing, confirm:

- The change respects the stage boundaries, especially “no IO in plan”.
- New outputs have unique producers, dependency edges, `CacheStore`/`CacheLoad` pairing, and deep-hash coverage.
- New configuration that affects output is in the base hash.
- On-disk cache/WAL changes bump the format marker and handle old data deliberately; malformed WAL file contents are ignored while a malformed state file remains a hard error.
- Graph traversals remain iterative and `try_*` input handling remains panic-free.
- `README.md` reflects user-visible changes, including CLI flags, release behavior, and runtime requirements.
- Task/artifact counts and comments in `tests/plan.rs` and `tests/end_to_end.rs` are updated, along with tracer colors in `tests/tracer.rs` when a `CommandKind` changes.
- Formatting, clippy, and the debug/release test suites pass; fuzzing was run if the task required it. Test and fuzz builds still use `panic = "abort"` (`tests/panic_abort.rs` and the profiles in `fuzz/Cargo.toml`).
- No git operations, dependency additions, or unrelated file changes were made.
