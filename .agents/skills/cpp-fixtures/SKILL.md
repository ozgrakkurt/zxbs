---
name: Authoring C++ fixtures
description: Add or modify the C++ source trees used by zxbs integration tests in tests/make_folders/mod.rs. Use when a test needs a new project shape, module graph, dependency, assembly file, binary, test, or fuzz target.
---

# Authoring C++ fixtures

Fixtures are generated in `tests/make_folders/mod.rs` by functions such as
`make_baselib(&Path)` and `make_chain(&Path)`. They are not checked-in source
directories. A fixture is compiled for real by `tests/end_to_end.rs`,
`tests/plan.rs`, and `tests/scan.rs`.

Read the target constraints in `AGENTS.md` ("C++ target constraints") and the
project layout in `README.md` before writing a fixture.

## Layout

```text
<src>/<entry>/
├── deps                 # optional newline-separated direct entry names
├── mod/<entry>.cppm     # required root module
├── mod/<sub>.cppm       # optional submodules
├── lib/<name>.cc        # optional, archived into lib<entry>.a
├── asm/<name>.s         # optional, archived into lib<entry>.a
├── bin/<name>.cc        # optional executable
├── test/<name>.cc       # optional test executable
└── fuzz/<name>.cc       # optional fuzz executable
```

Every name must match `^[a-z][a-z0-9_]*$`. File names contain exactly one `.`
and the expected extension (`.cc`, `.cppm`, `.s`).

## Module rules

- `mod/<entry>.cppm` provides `export module <entry>;` and must import every
  submodule of that entry. Fixtures normally use `export import :<sub>;`.
- `mod/<sub>.cppm` provides `export module <entry>:<sub>;`. It may
  `import :<sibling>;` and import the root module of a **direct** dependency.
  It may not import its own entry's root module.
- A `.cc` file is either an ordinary translation unit or a module
  implementation unit (`module <entry>;`). It must not provide a module
  interface. It may import its own entry's root module and the root modules of
  direct dependencies, but not transitive dependencies.
- `deps` lists direct entry dependencies, one per line. Do not list the entry
  itself and do not duplicate a dependency.
- The root module must import every submodule, and the entry graph and module
  graph must be acyclic.

## Language and runtime constraints

- No libc, standard library, standard headers, or user macros. The target is
  `x86_64-linux-none`; exceptions and RTTI are disabled.
- The project must provide the runtime pieces its code causes the compiler to
  emit: `_start`, `memcpy`, `memcmp`, `strlen`, and similar. The `base` fixture
  supplies `_start` in `asm/start.s`; keep new fixtures linked against a library
  that provides the pieces they need.
- Use `__builtin_trap()` for failed fixture assertions so a broken test exits
  unsuccessfully.
- Test executables must be deterministic and exit `0` on success; successful
  tests are cached. Print nothing unless a test failure needs the output.
- Functions are not inlined across source files unless marked `inline`.
- A test receives `ZX_TEST=1` and `ZX_PARENT_PID`; a fuzz target receives
  `ZX_FUZZ_PATH`, `ZX_FUZZ_TIME`, and `ZX_PARENT_PID`. Do not rely on a
  particular parent process behavior beyond those variables.

## Fuzz fixtures

`--fuzz` adds `-DZX_FUZZ` and clang sanitizer coverage to **every** C++ file:
`trace-pc-guard`, `trace-cmp`, `trace-div`, `indirect-calls`, and
`stack-depth`. There is no compiler runtime, so the linked program must define
the matching callbacks. `make_baselib` defines all of them, including
`__sanitizer_cov_trace_pc_guard_init`, the `cmp`/`const_cmp` variants,
`trace_switch`, `trace_div4/8`, `trace_pc_indir`, and
`__sanitizer_cov_stack_depth`. Reuse that library or provide the same set in a
fixture that is built with `--fuzz`.

A fuzz fixture should reference each enabled instrumentation kind so a missing
callback becomes a link error rather than an unexercised path. Fuzz runs are
never cached and the target writes no stamp.

## Assembly fixtures

`.s` files are plain assembly; they do not go through the C preprocessor or the
module system. The `start.s` in `make_baselib` is the working `_start` example:
it sets up the stack, calls `main`, and exits with the returned status.

## Writing the fixture function

1. Choose a shape that is not already covered; reuse `make_baselib`,
   `make_iolib`, `make_myapp`, `make_diamond`, `make_util_app`, or `make_chain`
   when possible.
2. Create `src/<entry>` and only the folders you need. Write each file with
   `std::fs::write` and always write a `deps` file, even when empty.
3. Add `#[allow(dead_code)]` if the function is only used by some integration
   test binaries (each test binary compiles the whole module).
4. Import the function in `tests/scan.rs`, `tests/plan.rs`, or
   `tests/end_to_end.rs` and call it from a `TempDir`.
5. Recompute exact task/artifact counts in `tests/plan.rs` and
   `tests/end_to_end.rs` if the new tree is used there.

## Verification

```bash
cargo test --test scan
cargo test --test plan
cargo test --test end_to_end
```

If the fixture participates in `--fuzz`, also run `cargo test --test end_to_end
--all-features` (or the specific `test_fuzz_instrumentation` test) so the
sanitizer callbacks and link step are exercised. A fixture that only passes
without `--fuzz` is incomplete.
