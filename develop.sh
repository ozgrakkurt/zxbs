#!/usr/bin/env bash

# Fail early if one of the commands fail
set -euo pipefail

# The toolchain is pinned to nightly in rust-toolchain.toml and
# .cargo/config.toml enables -Z panic-abort-tests, so the tests below are built
# with panic=abort like the release build.

cargo update
cargo fmt
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release

# Run the fuzz crate checks and all fuzz targets with the default FUZZ_TIME.
./fuzz.sh
