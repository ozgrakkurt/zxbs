---
name: Reviewing zxbs changes
description: Review a zxbs diff for hashing, cache, task-graph, concurrency, CLI, test, and documentation correctness. Use when asked to review a change, approve a patch, or audit an LLM-written modification before it is kept.
---

# Reviewing zxbs changes

Read `AGENTS.md` first; its "Review checklist" is the baseline. This skill
turns that checklist into a review procedure. Review the change against the
behavior it claims, not against the author's description.

Do not run mutating git commands or edit `.git`. Read the working-tree diff.

## Procedure

1. Identify which stages and modules the diff touches
   (`main`, `cache`, `base_hash`, `scan`, `plan`, `build`, `command`,
   `directory`, `copy_pool`, `tracer`, `format`, `config`).
2. Read the surrounding implementation, not just the changed lines. A change in
   `plan.rs` often depends on a hash built in `scan.rs`.
3. Recompute the expected task/artifact arithmetic when a task, output, cache
   store, or command is added or removed.
4. Run the targeted tests and, when possible, the full debug/release suites.
5. Report findings by severity with `file:line`, the invariant at risk, and a
   minimal fix. Put open questions and unrun verification after the findings.

## Blocking checks

### Hashing and cache correctness

- Does every output-affecting flag reach `cxxflags`/`asmflags`/`ldflags`, or get
  added to `base_hash::hash_flags()`? A flag that changes output but is not in
  the base hash causes stale-cache bugs.
- Are hash inputs unchanged for unchanged behavior? Look for reordered
  `hash_ordered` buffers, dropped domain markers (`b"object"`, `b"assembly"`,
  `b"entry pcm"`, `b"clang-scan-deps-marker"`, `b"stamp"`), or a different
  `mix_hashes` composition.
- Do new artifacts have a deep hash derived from all real dependencies,
  including imported modules and dependent entries?
- Is `hash_ordered` used for sequences and `UnorderedHashCombiner` only for
  genuinely order-independent sets?
- Does the cache-lookup path still record new entries exactly once?
- For warm builds, does every `CacheLoad` carry the same inputs as the
  production task it replaces? Are those inputs produced by another task?
- Does every artifact-producing task have a `CacheStore` unless it came from
  cache? Is every output produced exactly once?

### On-disk formats

- Changing a state or WAL layout requires bumping `STATE_FILE_MAGIC` or
  `WAL_FILE_MAGIC` and deliberately handling old data. Silent reinterpretation
  is a blocking bug.
- Malformed WAL contents are ignored; a malformed state file is a hard error.
  Check that recovery still verifies the cached file hash and size.
- State-file writes and cache artifacts still use a temporary file plus rename.
- Cache file names remain deep hashes in hex.
- `cleanup` still rejects unexpected files/directories instead of deleting
  something it does not understand.

### Stage boundaries and IO

- `src/plan.rs` contains no filesystem or subprocess IO. If a task needs file
  contents, they are hashed in scan.
- All build subprocesses go through `src/command.rs`. External tools write to a
  random temporary path and `zxbs` renames the result.
- Cache loads/stores and the `clang-scan-deps` cache write go through
  `CopyPool`, not `ThreadPool` and not direct `std::fs::copy`/`write`.
- Artifact writes are not direct. Test stamps are the one intentional direct
  artifact write (the output directory is recreated next build); WAL files are
  metadata and may be written directly, while the state file uses temp + rename.
- `fmt` does not take the build lock and does not delete build output; `clean`
  takes the lock and removes only the build/cache/fuzz directories.

### Concurrency and graph code

- Graph traversals remain iterative; no recursive DFS on user/fuzz input.
- Thread-pool tasks do not spawn more tasks; pipelines use `JoinSet`.
- Concurrency is still capped by `available_parallelism()` for build tasks.
- `CopyPool` workers still detach their descriptor tables, and no writable
  artifact descriptor is opened on a shared thread.
- Static-library lists still place dependencies after their dependents.

### Errors, parsers, and CLI

- Parsers and validators keep a panic-free `try_*` form, and fuzz targets can
  still exercise them with arbitrary bytes.
- Panics occur where the codebase expects them (build-path errors), with useful
  messages. Do not demand `Result` everywhere.
- New flags are parsed only before the subcommand, reject duplicates/unknown
  flags, and use `--[no-]name` for booleans.
- A new `Config` field is also added to the literal `Config` constructions in
  `fuzz/fuzz_targets/fuzz_graph.rs` and `fuzz/fuzz_targets/fuzz_deep_hash.rs`.
- A new `Task` field is also added to the literal `Task` constructions in
  `tests/build.rs` and `fuzz/fuzz_targets/fuzz_build.rs`.

### Commands and tracing

- A new `Command`/`CommandKind` has `print()`, `run()`, and `kind()`, plus a
  color in `src/tracer.rs` and an entry in `tests/tracer.rs`.
- `tests/command.rs` still lists every command with its expected print string
  and kind.
- `Tracer::print_json` still sends string fields through `write_json_string`.
- Top-level timings still use thread id `0`; task slots stay offset by one.

### Tests and docs

- Exact counts in `tests/plan.rs` and `tests/end_to_end.rs` are consistent with
  the new task arithmetic, not just bumped until green.
- Warm-cache tests still assert dependency edges and no recompilation.
- New tests are deterministic, fast, use `tests/tmp_dir`, and clean up.
- There are no unit tests in `src/`; tests stay in `tests/`.
- C++ fixtures respect the no-libc/no-headers/module rules and provide runtime
  pieces and sanitizer callbacks when built with `--fuzz`.
- User-visible changes update `README.md`; architectural changes update
  `AGENTS.md` (module map, pipeline, invariants).
- No new Rust dependencies, no async runtime, and no unrelated files.

### Fuzz coverage

If the diff touches parsers, entry/module graph checks, cache/WAL bytes,
pruning, deep hashes, the scheduler, or tracer JSON, check whether the matching
target in `fuzz/fuzz_targets/` needs updating and whether it was run. `AGENTS.md`
lists the targets.

## Review questions worth asking

- Can I still get a fully warm rebuild after the change?
- If I edit one source file, does exactly the expected subgraph rebuild?
- If I flip one output-affecting flag, does the base hash change?
- Can a cache load run before its input is produced?
- Can a cache store run for an artifact that was never produced?
- Is there a path where an output is produced twice or never?
- Could a forked compiler inherit a writable artifact descriptor?
- Does malformed cache data panic where it should be ignored, or vice versa?

## Verification to run

```bash
cargo fmt
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release
```

Targeted tests are useful while reviewing (`cargo test --test plan`,
`--test end_to_end`, `--test cache`). If fuzzing was required by the change and
was not run, state that explicitly. Never claim the suites passed unless they
were run in this review.
