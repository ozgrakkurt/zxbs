# ZX Build System

This project is written to build [zx](https://github.com/ozgrakkurt/zx). It is not intended to be used for other projects.
I do expect the source code and the documentation here to be useful for people who are interested in build systems or want to implement build systems themselves.

I also wrote a [blog post about this project](https://ozgurakkurt.com/blog/cpp-build-system/).

This is a build system for C++ projects that:

- Use [C++ modules](https://clang.llvm.org/docs/StandardCPlusPlusModules.html) instead of header files.
- Don't depend on any external code.
- Don't depend on standard library, libc or any headers.
- Target x86_64 linux using clang.

## Build From Source

Both the host and the target are required to be `x86_64-linux` with a CPU that has feature-set at least equal to `znver4`.

The build is done using `-march=native` for both the rust implementation here and the C++ project when `zxbs` builds it. So the code
is always expected to be only run on the machine that built it.

Install by building the binary locally with `release.sh`.

Runtime requirements:
```
clang++
clang-scan-deps
llvm-ar
clang-format
lld
```

These requirements can be installed by doing something like this on most linux distros:
```bash
sudo pacman -S clang llvm lld
```

Build requirements:
```
nightly toolchain
rust-src component
musl target
cargo-fuzz
gnu parallel
```

These can be installed with:
```bash
rustup install nightly
rustup component add rust-src --toolchain nightly
rustup target add x86_64-unknown-linux-musl --toolchain nightly
cargo +nightly install cargo-fuzz

sudo pacman -S parallel # Or use sudo apt install parallel
```

Then the binary can be built by running:
```bash
./release.sh
```
This script runs tests and creates an optimized binary at `target/x86_64-unknown-linux-musl/release/zxbs`.

Then the binary can be copied to some location in $PATH with a command like this (assuming ~/.local/bin is in $PATH):
```bash
cp target/x86_64-unknown-linux-musl/release/zxbs ~/.local/bin/zxbs
```

## CLI

The form of the command is:

```bash
zxbs [flags] <subcommand> [subcommand-args]
```

*Warning*: The flags CAN'T come after the subcommand or the subcommand-args, everything has to be in the specified order.

Available flags are:
- `--cxx=<clang_command_name>` defaults to `clang++`.
- `--ar=<archiver>` defaults to `llvm-ar`.
- `--clang-scan-deps=<clang_scan_deps_command_name>` defaults to `clang-scan-deps`.
- `--clang-format=<clang_format_command_name>` defaults to `clang-format`.
- `--linker=<linker>`. Linker executable. Defaults to `ld.lld`.
- `--opt-level=<level>`. This is directly passed to the c++ compiler via the `-O` flag. Defaults to `0`.
- `--[no-]dev-mode`. Enables or disables the `-DZX_DEV` definition passed into the c++ code. Defaults to enabled. Intended to toggle extra assertions and safeguards.
- `--[no-]debug-info`. Enables or disables debug info generation via c++ compiler flags like `-g`. Defaults to enabled. This also toggles frame pointer omittance and the `-DZX_DEBUG_INFO` macro.
- `--[no-]fuzz`. Enables or disables compiler instrumentation for fuzzing. `test` subcommand also runs the fuzz targets if this flag is enabled. Defaults to disabled.
- `--fuzz-secs=<seconds>`. Time hint in seconds passed to each fuzz target as `ZX_FUZZ_SECS`. `zxbs` does not enforce it. Requires `--fuzz`. Defaults to `2`.
- `--src-dir=<path>`. Path to the source directory. Defaults to `src`.
- `--build-dir=<path>`. Path to build output directory. Defaults to `build`.
- `--[no-]time-trace`. Enables or disables the build time profiling. Disabled by default.
- `--[no-]emit-asm`. Enables or disables generating annotated assembly files. Disabled by default.

Available subcommands are:
- `run <entry_name:binary_name> [target_arg]*` -> Builds everything and runs the indicated binary target. The [target_arg]* list is passed through to the binary that is being run.
- `test` -> Builds everything and runs all tests. Fuzz targets are built too, and are run as well when `--fuzz` is enabled.
- `build` -> Just builds everything.
- `fmt` -> Formats all of the source files using clang-format.
- `clean` -> Deletes the build folder. This includes all build artifacts, the cache and fuzz files.

## Project Structure

A project consists of `.cc`, `.cppm` and `deps` files organized into a fixed directory structure.

Symlinks are not supported in the source tree or in the build, cache and fuzz directories. `zxbs` reports an error if it encounters one.

C++ module files use the `.cppm` extension.

Regular C++ files use the `.cc` extension.

Dependencies between parts (entries) of the project are specified with `deps` files.

- A project consists of entries.
- An entry consists of module (`mod`), library (`lib`), assembly (`asm`), test (`test`), fuzz (`fuzz`) and binary (`bin`) folders.
- An entry may have a `deps` file which includes a newline separated list of names of entries that this entry depends on.
- Module folder consists of `.cppm` files. Each file is expected to export a submodule named `<entry_name>:<module_file_name>`.
- Module folder is expected to contain a module file named `<entry_name>.cppm` which is expected to define the root module `<entry_name>`. The root module is expected to import all submodules of that entry.
- Library folder consists of `.cc` files. Each file is compiled into an object file (`.o`) and these files are archived to create a static library file (`.a`).
- Assembly folder consists of `.s` files. Each file is compiled into an object file (`.o`) and archived into the entry's static library together with the library files.
- Assembly files are plain assembly: they don't go through the C++ preprocessor or the module system.
- Test folder consists of `.cc` files. Each file is compiled into an object file (`.o`) and linked to an executable file.
- Fuzz folder consists of `.cc` files. Each file is compiled into an object file (`.o`) and linked to an executable file. Fuzz executables are built by the normal build pipeline, but only run by the `test` subcommand with the `--fuzz` flag.
- Binary folder consists of `.cc` files. Each file is compiled into an object file (`.o`) and linked into an executable file.

### Source Directory

```text
<src-dir>/
└── <entry_name>/
    ├── deps                       # optional
    ├── mod/
    │   ├── <entry_name>.cppm      # root module, required
    │   └── <submodule_name>.cppm
    ├── lib/                       # optional
    │   └── <impl_file>.cc
    ├── asm/                       # optional
    │   └── <asm_file>.s
    ├── bin/                       # optional
    │   └── <binary_target_name>.cc
    ├── test/                      # optional
    │   └── <test_name>.cc
    └── fuzz/                      # optional
        └── <fuzz_target_name>.cc
```

### Output Directory

```text
<build-dir>/
├── out/
│   ├── mod/
│   │   ├── <entry_name>.pcm
│   │   ├── <entry_name>.o
│   │   ├── <entry_name>-<module_name>.pcm
│   │   └── <entry_name>-<module_name>.o
│   ├── entry/
│   │   └── <entry_name>/
│   │       ├── lib/
│   │       │   ├── <impl_file>.o
│   │       │   └── lib<entry_name>.a
│   │       ├── asm/
│   │       │   └── <asm_file>.o
│   │       ├── bin/
│   │       │   ├── <binary_target_name>.o
│   │       │   └── <binary_target_name>
│   │       ├── test/
│   │       │   ├── <test_name>.o
│   │       │   ├── <test_name>
│   │       │   └── @stamp@/
│   │       │       └── <test_name>
│   │       └── fuzz/
│   │           ├── <fuzz_target_name>.o
│   │           └── <fuzz_target_name>
│   └── time_trace.json          # with --time-trace
├── fuzz/                        # persistent per-fuzz-target directories
│   └── <entry_name>/
│       └── <fuzz_target_name>/  # exposed as $ZX_FUZZ_PATH
├── cache/                       # persistent cache
└── lock                         # directory lock
```

## Dependencies

The two main outputs of an entry are the static library (`.a`) file and the root module interface.

If an entry `A` depends on another entry `B`, all `.cc` and `.cppm` files of `A` can `import B;`.

Imports of this form are *not* allowed: `import B:submodule;`. The module `B` should re-export all submodules of `B` intended to be public, so `import B:submodule` form should never be needed.

Every executable output (binary, test or fuzz target) of `A` will be linked with all static library archives that are in the dependency chain. This includes the transitive dependencies
that come from `B`. It also includes static library output of `A`.

`.cc` files are allowed to `import A;` or `import B;`. They are not allowed to import transitive dependencies.

`.cppm` files are allowed to import other submodules of `A` using `import :<other_submodule_name>;`.

Both `.cc` and `.cppm` files are allowed to import direct dependencies of `A` using `import <entry_name>;`.

## Tests

The `test` subcommand runs all tests. With `--fuzz` it also runs all fuzz targets.

Tests are expected to be regular binary files, the build system checks if the executable returns status code `0` to decide if a test succeeded.

Tests run with the `ZX_TEST=1` and `ZX_PARENT_PID` environment variables set. `ZX_PARENT_PID` is the process ID of the `zxbs` process.

Successful tests are cached. So tests are expected to always be deterministic. Meaning they should always produce the same result.

If a test fails, the build system will log the `STDERR` of the test executable into its own `STDERR` and exit with failure.

## Fuzz Targets

Fuzz targets are `.cc` files under the `fuzz` folder of an entry. They are compiled and linked into fuzz executables.

Fuzz executables are built by the `test`, `build`, and `run` subcommands, but they are only run by the `test` subcommand with the `--fuzz` flag. Use `zxbs --fuzz test` to build and run all fuzz targets.

`--fuzz` also enables clang's [sanitizer coverage](https://clang.llvm.org/docs/SanitizerCoverage.html) so the fuzz engine can access coverage information.

It enables the `trace-pc-guard` instrumentation:
```
-fsanitize-coverage=trace-pc-guard
```
The C++ code must provide the matching sanitizer coverage callbacks.

Fuzz targets receive a time hint through the `ZX_FUZZ_SECS` environment variable, in seconds. The fuzz engine is expected
to stop near that time so a `test` run takes roughly the configured duration, but `zxbs` does not enforce or check the limit.

`ZX_FUZZ_SECS` is passed from `zxbs` to the C++ fuzz target binary. It can be configured using the `zxbs --fuzz-secs=<number of seconds>` flag.

Fuzz targets run with the `ZX_FUZZ=1` environment variable set to mark the run as a fuzz run.

Fuzz targets also have access to the `ZX_FUZZ_PATH` environment variable which points to a folder that is unique for that fuzz target
and is persisted across runs. This folder can be used for saving crashing inputs or a fuzz corpus to be used on later runs.

Fuzz binaries run with the `ZX_PARENT_PID` environment variable set to the process ID of the `zxbs` process.

`zxbs clean` deletes the fuzz folders.

Fuzz target runs are never cached. Every `test` invocation with the `--fuzz` flag runs every fuzz target again.

*Warning*: Fuzz targets are run in parallel but don't forget that they aren't all run in parallel. Only X number of fuzz tests are running at given time and
X might be a smaller number than the total number of fuzz tests. This means doing something like --fuzz-secs=99999999 will just run some of the tests forever and
not run some of them.

Recommended way to implement continuous fuzzing is to write a script that has a loop that clones the C++ repo and runs a 5-10 second fuzz run.

## Binaries

Binaries are run using the `run` subcommand as explained in the `CLI` section.

Binaries run with the `ZX_PARENT_PID` environment variable set to the process ID of the `zxbs` process.

## No Libc

The compiler is configured to not link libc so the c++ project is expected to provide implementations for `_start`, `memcpy`, `memcmp`, `strlen` and similar functions.

It is possible to avoid implementing some of these functions if the project doesn't make clang generate calls to them. For example it is fairly easy to avoid the need for
a `memmove` implementation.

## Assembly Sources

An entry may have an `asm` folder containing `.s` files. Each file is compiled with the configured `--cxx` driver using assembly-specific flags and
the resulting object file is archived into the entry's static library. The build system definitions (`ZX_DEV` and
`ZX_DEBUG_INFO`) are passed to assembly compilation too.

## Assembly Output

The `--emit-asm` flag can be used to generate annotated assembly output (`.s`) files in the build directory next to `.o` files.

This flag makes the build system generate an `.s` file for each binary target, test, fuzz target and library implementation (`.cc`) file.

These files are intended to be helpful in debugging performance or code size issues or other issues that require assembly output inspection.

This flag is intended to be used with debug information (`--debug-info`), it doesn't put source location annotations into the assembly file if debug information is
disabled.

## Benchmarking

There is no special benchmarking support in the build system. Binary targets should be sufficient for implementing some benchmarks and just printing the information to `STDOUT/STDERR` like
regular binaries.

The console output of binaries are directed to the console output of the build system so this output should be easily visible in the terminal.

## Build Profiling

Build profiling is enabled via the `--time-trace` flag. It outputs a JSON file to the build directory. This JSON file can be viewed using `chrome://tracing` page on a chromium based browser.
Or it can be viewed in other compatible tools like `perfetto UI`.

The profile file is located at `<build-dir>/out/time_trace.json`.

This profiling is essential for keeping the build times of the C++ project low. It is also essential for developing this build system as we want to keep the builds fast.

## Caching

All build artifacts and successful test results are cached. Fuzz target runs are not cached. The caching system is purely content-hash based so changing a file back to an old state
won't cause recompilations if that file was already compiled in that state before.

Cache is stored in the build directory and is cleaned when `zxbs clean` command is run. It has a size limit so unused files will be removed over time.

The build-system works fairly hard to avoid cache corruption on crash but it can still happen as we don't use fsync or direct-io. It might be a good idea to run `zxbs clean` to delete the cache
and the fuzz state files in case of an inexplicable error.

## Compiler Flags

There is no way to configure the compiler other than specifying the flags documented in the `CLI` section.

It is recommended to just inspect how flag sets are formed in `src/config.rs` to understand what specific flags are passed.

## Formatting

Formatting uses a fixed `clang-format` config that uses 4-spaces for indentation and is based on `LLVM` style.

All `.cc` and `.cppm` files are formatted when running the `fmt` subcommand.

## Function Inlining Across Source Files

Functions are *NOT* inlined automatically across files when using C++ modules. It is required to put `inline` on the function definition in order for the function to be inlineable across
source files.

## Header Files and Macros

This build system does *NOT* support headers or macros in any form except the ones defined by the build system and the compiler.

The build system doesn't detect or react to header dependencies and there is no way to export macros across module files.

## Development of `zxbs`

The rest of this document describes how the `zxbs` project is developed.

This document mostly explains the workflow. Implementation is explained in source code comments starting from `src/main.rs`.

There are three scripts that implement the development flow:
```bash
# This script runs update/fmt/clippy/fuzz on the fuzz folder.
# Fuzz tests are run with parallelism.
# Each fuzz test gets about 2 seconds to run.
# The runtime per fuzz test can be configured using `ZXBS_FUZZ_SECS=<number_of_seconds> ./fuzz.sh`, it defaults to 2.
./fuzz.sh

# This script runs update/fmt/clippy/test on the project and also runs the ./fuzz.sh script.
./develop.sh

# This script runs develop.sh and then does a release build of zxbs.
./release.sh
```

### LLM Usage

The tests are 90% vibe-coded. The implementation is 100% throughly reviewed/understood and 90% written by me.

I initially wrote the tests myself but I hate writing tests and found that the LLMs do an OK job.

Probably should do a full review and make LLMs re-write the tests in a better way, but I didn't have time to do that yet.

LLMs are also heavily used for doing review, basically every commit goes through LLM reviews.

### Nightly

Everything in this repo uses `nightly`. This is configured in `./rust-toolchain.toml`.

### `abort == panic`

Tests are configured to abort on panic using the nightly feature flag `-Z panic-abort-tests`. This
is configured in `./cargo/config.toml`.

We do this because this is the behavior of the released binary and we want the tests to have the same behavior.

Not doing this can cause tests to hang instead of exiting with error because we use internal thread pools that expect
`abort == panic` to not hang in case of an error.

### Writing Tests

All tests are written in the top level `tests/` folder. There are no unit tests.

We export everything from `src/lib.rs` in order to make it possible for "private" functions to be tested.

Tests should run very fast (practically instant), there shouldn't be long running or flaky tests.

It is ok to do IO in tests but it should be simple, deterministic and be done in a temporary folder. Tests should also make sure to at least try deleting the
created files, so running the tests don't bloat the filesystem on the host computer.

Most functions in the codebase are panicking and don't return a `Result`. If a function is sufficiently complex, it should be refactored to have an
implementation part that does return a Result and a panicking wrapper that is used elsewhere in the project. The `Result`-returning part can be tested nicely.

### Fuzz Targets

The repository's Rust fuzz targets are located in the top-level `fuzz` folder. Run them from the `fuzz` directory with `cargo fuzz`, for example `cargo fuzz run fuzz_parsers`.

The fuzz targets are built with `panic = "abort"` (see `fuzz/Cargo.toml`) so fuzzing sees the same aborting behavior as release builds.

Run fuzz tests using `./fuzz.sh`.
