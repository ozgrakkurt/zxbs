---
name: Extending the zxbs build system
description: Add a CLI flag, subcommand, CommandKind, build task/output, cache format, or pipeline stage to zxbs. Use when the change alters what the build system does rather than merely restructuring existing code.
---

# Extending the zxbs build system

Read `AGENTS.md` (pipeline, invariants, review checklist) and
`README.md` (user-visible flags and layout) first. Pick the closest existing
pattern and mirror its touch points; do not invent a parallel mechanism.

## Adding a CLI flag

Files: `src/config.rs`, `README.md`, `tests/config.rs`, and the base hash when
the flag affects output.

1. Parse it in `Config::parse_config`:
   - boolean: `parse_bool_arg`, giving `--flag` and `--no-flag`;
   - string: `parse_str_arg`;
   - integer: `parse_u64_arg`.
2. Add the field to `Config`. Remember that parsed strings are leaked to
   `'static`.
3. If it changes compiler or linker output, put it in `cxxflags`/`asmflags`/
   `ldflags` (hashed automatically) or add it explicitly to
   `base_hash::hash_flags()`. If it only affects planning, test execution, or
   profiling, it usually must **not** enter the base hash.
4. Reject nonsensical combinations in `parse_config` (see `--fuzz-time` without
   `--fuzz`) and keep duplicate/unknown flags panicking.
5. Document it in the README flag list and its default.
6. Add cases to `tests/config.rs`: default, positive, negative, missing value,
   invalid value, and any conflict.
7. Update the literal `Config { ... }` constructions in
   `fuzz/fuzz_targets/fuzz_graph.rs` and `fuzz/fuzz_targets/fuzz_deep_hash.rs`.

Flags are only parsed before the subcommand. Do not add a user config file.

## Adding a subcommand

Files: `src/config.rs`, `src/main.rs`, `src/plan.rs`, `tests/config.rs`,
`tests/plan.rs`, `README.md`.

1. Add a `Subcommand` variant and parse it in `parse_subcommand`; enforce its
   argument count.
2. Handle it in `main.rs`: short-circuit before the build lock if it does not
   touch build output (like `fmt`), or after the lock if it does (like `clean`).
3. If it reaches `plan`, either support it there or make `plan` reject it
   explicitly, as `Fmt`/`Clean` do.
4. Update the CLI section of the README and the subcommand tests.

## Adding a CommandKind

Files: `src/command.rs`, `src/tracer.rs`, `tests/command.rs`,
`tests/tracer.rs`, `fuzz/fuzz_targets/fuzz_tracer.rs`.

1. Add a struct with `print()`, `run()`, and any constructor/helper it needs.
2. Add a variant to `Command`, `CommandKind`, and the `print`/`run`/`kind`
   match arms.
3. Any external tool must write a random temporary path and then rename it into
   place. Do not call `std::process::Command` from `plan` or `build`.
4. Give the kind a color in `command_kind_to_color` and update the expected
   colors in `tests/tracer.rs` and the `KINDS` array in `fuzz_tracer.rs`.
5. Add the command to `make_commands()` in `tests/command.rs` with its exact
   `print()` string and kind.
6. If the command produces an artifact, add the planning and cache wiring
   below; if it is run-only (like `RunFuzz`), it gets no output, no stamp, and
   no cache entry.

## Adding a task, output, or cache entry

Files: `src/plan.rs`, `src/cache.rs` (only if the format changes),
`src/build.rs` (only if `Task` changes), `tests/plan.rs`,
`tests/end_to_end.rs`, `fuzz/fuzz_targets/fuzz_build.rs`.

1. Name the artifact path under `config.build_path`; intern it with
   `interner.insert`.
2. Give the output exactly one producer. Every `Task.inputs` entry must be an
   output of another task; source files are read directly by commands and are
   not graph inputs.
3. If cacheable:
   - compute a deep hash from the real dependencies plus a deterministic
     domain marker (`hash_bytes(b"...")`) so artifacts cannot collide;
   - query with `cache_state.item(deep_hash, timestamp)`;
   - on a hit, emit a `CacheLoad` with the **same inputs** as the production
     task and the returned `expected_hash`;
   - on a miss, emit the production command plus a `CacheStore` task whose input
     is the artifact and whose `outputs` is empty.
4. Add any new per-artifact vectors to `DeepHashes`, initialize them in
   `DeepHashes::new`, and fill them in the relevant `construct_*` function.
5. If `Task` itself gains a field, update the literals in `tests/build.rs` and
   `fuzz/fuzz_targets/fuzz_build.rs`.
6. Recompute the exact arithmetic in `tests/plan.rs` (`NUM_TASKS`,
   `NUM_STORED_ARTIFACTS`, per-entry comment) and in `tests/end_to_end.rs`
   (`NUM_ARTIFACTS`, cold/warm task counts). Verify the breakdown; do not just
   bump the numbers.
7. Keep the warm-cache test meaningful: every cache load must depend on a
   produced input, and the fully cached run must contain only `CacheLoad`
   commands.
8. Add or extend a plan test that inspects the new task's inputs, outputs,
   command fields, and deep hash.

## Changing an on-disk cache format

Files: `src/cache.rs`, `tests/cache.rs`, `fuzz/fuzz_targets/fuzz_wal.rs`.

- The state file and WAL layouts are documented next to their serializers.
  Bump `STATE_FILE_MAGIC` or `WAL_FILE_MAGIC` for any layout change and decide
  deliberately what happens to old files.
- Keep checksums covering all preceding bytes. Malformed WAL contents are
  ignored during recovery; a malformed state file is a hard error.
- Recovered cache files must still match the recorded output hash and size.
- Cached artifacts are named by their deep hash and written through `CopyPool`
  with a temp file plus rename. The state file also uses temp + rename.
- Update `tests/cache.rs` for the round trip, ignored corruption, eviction, and
  cleanup behavior.
- Update `fuzz_wal` if it serializes/deserializes the changed structure.

## Adding a pipeline stage or module

Files: `src/main.rs`, `src/lib.rs`, `AGENTS.md`, `README.md` (if user-visible).

1. Add the module and export it from `src/lib.rs`; tests and fuzz targets rely
   on that export.
2. Place the stage in `main.rs` in dependency order. `fmt` short-circuits
   before the build lock; `clean` is handled immediately after acquiring it.
3. Leak long-lived data (`Config`, `Interner`, `Tracer`) only if it needs a
   `'static` lifetime; keep the existing lifetime style.
4. Add the stage's top-level timing to `top_level_timings` if it belongs in the
   profile.
5. Update the pipeline and module map in `AGENTS.md`; update the README only if
   users can observe the change.

## Which fuzz target to extend

- Parsers, names, deps files, p1689 JSON: `fuzz_parsers`.
- Entry/module cycle checks and library ordering: `fuzz_graph`.
- Deep-hash construction: `fuzz_deep_hash`.
- Cache pruning/cleanup: `fuzz_prune`.
- State/WAL bytes: `fuzz_wal`.
- Scheduler/task graph: `fuzz_build`.
- Trace JSON: `fuzz_tracer`.

Run the affected target after the change. `AGENTS.md` requires fuzzing when
changing parser, graph, cache/WAL, deep-hash, scheduler, or tracer logic.

## Final verification

```bash
cargo fmt
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release
```

Also check the warm-cache path manually or through `tests/end_to_end.rs`, and
confirm no new dependencies, no async runtime, and no unrelated files were
added.
