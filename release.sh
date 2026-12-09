#!/usr/bin/env bash

# Build a size-optimized, completely static musl release binary for the native
# CPU. The binary may use instructions that other machines do not support.
#
# Normal `cargo build --release` uses the precompiled glibc standard library,
# which contains the backtrace and symbolizer machinery even with
# `panic = "abort"`. Rebuilding std with `backtrace-trace-only` removes the
# backtrace/symbolization code while keeping panic messages.
#
# The repository pins nightly in rust-toolchain.toml. This additionally
# requires the rust-src component and the musl target. rustfmt and clippy come
# with rustup's default profile; they are still checked below because
# develop.sh formats and lints the fuzz crate with them.
#   rustup component add rust-src --toolchain nightly
#   rustup target add x86_64-unknown-linux-musl --toolchain nightly
#
# Before building, this runs develop.sh, including the fuzz targets. The fuzz
# pass uses the default runtime configured in develop.sh, so it additionally
# needs cargo-hfuzz ("cargo install honggfuzz"), GNU parallel, and honggfuzz's
# build dependencies (binutils, libunwind and liblzma development files).
#
# Extra cargo arguments are passed through, for example:
#   ./release.sh --timings
set -euo pipefail

TARGET=x86_64-unknown-linux-musl

if ! rustup target list --installed --toolchain nightly | grep -qx "$TARGET"; then
    echo "error: the nightly toolchain does not have the target $TARGET installed" >&2
    echo "run: rustup target add $TARGET --toolchain nightly" >&2
    exit 1
fi

for component in rust-src rustfmt clippy; do
    if ! rustup component list --installed --toolchain nightly | grep -q "^$component"; then
        echo "error: the nightly toolchain does not have the $component component installed" >&2
        echo "run: rustup component add $component --toolchain nightly" >&2
        exit 1
    fi
done

# Run the development cycle from develop.sh, including the fuzz runs.
bash ./develop.sh

# `crt-static` and a static relocation model produce a regular non-PIE
# executable with no dynamic loader or shared library dependencies, and
# force-unwind-tables=no avoids generating unwind tables that are only useful
# for unwinding/backtraces.
RUSTFLAGS="${RUSTFLAGS:-} -Cpanic=abort -Ctarget-cpu=native -Ctarget-feature=+crt-static -Crelocation-model=static -Cforce-unwind-tables=no"
export RUSTFLAGS

# Fat LTO lets LLVM optimize across crate and std boundaries in the final
# binary. Enable it here instead of in Cargo.toml so the regular release test
# build stays fast.
exec cargo build --release --locked \
    --config 'profile.release.lto="fat"' \
    -Z build-std=std,panic_abort \
    -Z build-std-features=backtrace-trace-only \
    --target "$TARGET" "$@"
