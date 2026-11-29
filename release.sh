#!/usr/bin/env bash

# Build a size-optimized, completely static musl release binary for AMD Zen 4.
#
# Normal `cargo build --release` uses the precompiled glibc standard library,
# which contains the backtrace and symbolizer machinery even with
# `panic = "abort"`. Rebuilding std with `backtrace-trace-only` removes the
# backtrace/symbolization code while keeping panic messages.
#
# This requires nightly, the rust-src component and the musl target:
#   rustup component add rust-src --toolchain nightly
#   rustup target add x86_64-unknown-linux-musl --toolchain nightly
#
# Before building, this runs check_all.sh with fuzz tests skipped.
#
# Extra cargo arguments are passed through, for example:
#   ./release.sh --timings
#
# Set TARGET_CPU to build for a different CPU, for example:
#   TARGET_CPU=x86-64-v3 ./release.sh
set -euo pipefail

TARGET="${TARGET:-x86_64-unknown-linux-musl}"
TARGET_CPU="${TARGET_CPU:-znver4}"

if ! rustup target list --installed --toolchain nightly | grep -qx "$TARGET"; then
    echo "error: the nightly toolchain does not have the target $TARGET installed" >&2
    echo "run: rustup target add $TARGET --toolchain nightly" >&2
    exit 1
fi

# Run the same validation as check_all.sh, but skip the time-consuming fuzz runs.
SKIP_FUZZ_TESTS=1 bash ./check_all.sh

# `crt-static` and a static relocation model produce a regular non-PIE
# executable with no dynamic loader or shared library dependencies, and
# force-unwind-tables=no avoids generating unwind tables that are only useful
# for unwinding/backtraces.
RUSTFLAGS="${RUSTFLAGS:-} -Cpanic=abort -Ctarget-cpu=$TARGET_CPU -Ctarget-feature=+crt-static -Crelocation-model=static -Cforce-unwind-tables=no"
export RUSTFLAGS

exec cargo +nightly build --release --locked \
    -Z build-std=std,panic_abort \
    -Z build-std-features=backtrace-trace-only \
    --target "$TARGET" "$@"
