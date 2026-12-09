---
name: Refactoring zxbs
description: Restructure zxbs Rust code, split functions, move code between modules, or change internal APIs while preserving content hashing, caching, task scheduling, and test behavior. Use for non-behavioral cleanup and preparation work.
---

# Refactoring zxbs

Read `AGENTS.md` and the stage comments starting at `src/main.rs` before editing.
`zxbs` is a content-hash build system: a "harmless" refactor can silently
change cache keys, task edges, or warm-build behavior.

Do not run git commands or touch `.git`; leave changes in the working tree. Do
not add dependencies. Treat unfamiliar uncommitted edits as user work.

## Before editing

1. Identify the stage and module you are touching:
   `main -> cache::load -> base_hash -> scan -> directory -> plan -> build ->
   cache::finish -> tracer`.
2. Run the relevant baseline tests so a later failure is attributable:
   `cargo test --test <module>` (for example `--test plan` or `--test scan`).
3. Find every caller, including tests and fuzz targets:
   `rg '<item>' src tests fuzz`.
4. Check whether the item is part of a public surface used by tests or the
   `fuzz` crate. `src/lib.rs` exports every module, and tests call "private"
   functions directly.

## Invariants a pure refactor must not change

- **Stage boundaries.** `src/plan.rs` must not read files, run tools, or create
  directories. Hashing and IO belong to `scan`/`base_hash`; subprocesses belong
  to `src/command.rs`; on-disk cache formats belong to `src/cache.rs`.
- **Cache identity.** The same project and flags must produce the same deep
  hashes. Do not reorder hash inputs, remove a domain marker, or change
  `hash_ordered`/`UnorderedHashCombiner`/`mix_hashes` composition while calling
  the change a refactor. `cache_state.item()` is stateful (it records new
  entries), so also preserve which hashes are queried and in what order unless
  the change is intentional.
- **Task graph shape.** Every output has exactly one producer, every task input
  is produced by another task, and a `CacheLoad` carries the same inputs as the
  production task it replaces. A refactor should keep the exact task and
  artifact counts in `tests/plan.rs` and `tests/end_to_end.rs`.
- **Panic-free parsers.** Complex parsing/validation keeps the project shape:
  a `try_*` function returning `Result<_, String>` or `Result<_, ()>`, plus a
  thin panicking wrapper. Tests and fuzz targets rely on both.
- **Iterative graph code.** Cycle checks, topological passes, and deep-hash
  construction use explicit stacks/queues. Never introduce recursive DFS.
- **Artifact writes.** Cache copies and the `clang-scan-deps` cache write run on
  `CopyPool`, publish with a temporary file plus rename, and must not move to
  `ThreadPool` or direct `std::fs::write`/`copy`.
- **Lifetimes and interning.** `Config`, interned `Str`s, and the `Tracer` are
  deliberately leaked to `'static`. Planner helpers use the `Params` /
  `Params::reborrow` pattern because the struct contains several `&mut` fields.
- **Error text.** `#[should_panic(expected = "...")]` tests match substrings of
  panic messages. Renaming a message can break a test even when behavior is
  correct; update both deliberately.
- **Observable build output.** `Command::print()`, `Command::kind()`, and the
  tracer color mapping are asserted in `tests/command.rs` and
  `tests/tracer.rs`. Keep new or moved commands consistent with both.

## Safe mechanical refactors

- **Split a panicking function.** Move the body into `try_*`, return `Result`,
  and make the old function call `try_*` and panic on the error. Add error-path
  tests for `try_*`; keep the success path tested through the wrapper.
- **Move code between modules.** Update `src/lib.rs`, all `use` paths, the
  module map in `AGENTS.md`, and any `tests/` or `fuzz/` imports. Private items
  that become cross-module need `pub(crate)` or `pub`.
- **Rename internal items.** Search `src`, `tests`, and `fuzz` first. Public
  names are de facto API for the test and fuzz crates.
- **Deduplicate planner code.** Preserve task output/input sets, cache lookup
  order, and the exact number of tasks. `plan_asm_build` is the shared pattern
  for emitting an artifact plus its optional `--emit-asm` companion.
- **Change a signature.** Prefer a thin adapter over a broad mechanical edit,
  and keep `'static`/interned types where the surrounding code already uses
  them.
- **Move a cache or hash helper.** Keep byte layout, endianness, magic
  constants, and checksum coverage identical. Layout changes are features, not
  refactors.

## Separate behavior from structure

If a refactor also fixes behavior or changes output, do the mechanical move
first and verify it, then make the behavior change. This keeps a warm-cache
regression distinguishable from a compile error. Update tests, counts, README,
and AGENTS.md in the same change only when behavior changes.

## Verification

Run from the repository root:

```bash
cargo fmt
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release
```

A refactor that touches parsers, graph code, cache/WAL formats, deep hashes, the
scheduler, or the tracer should also be fuzzed (`cd fuzz && cargo hfuzz build`,
then `cargo hfuzz run <target>`), or the missing fuzz run should be reported.
For the full checklist, see the `code-review` skill and `AGENTS.md`.
