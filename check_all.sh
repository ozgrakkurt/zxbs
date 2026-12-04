#!/usr/bin/env bash

# Fail early if one of the commands fail
set -euo pipefail

# The toolchain is pinned to nightly in rust-toolchain.toml and
# .cargo/config.toml enables -Z panic-abort-tests, so the tests below are built
# with panic=abort like the release build.

# release.sh runs this script with fuzz tests skipped.
cargo update
cargo fmt --check
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release

cargo +nightly update --manifest-path=./fuzz/Cargo.toml
cargo +nightly fmt --check --manifest-path=./fuzz/Cargo.toml
cargo +nightly clippy --all-targets --all-features --manifest-path=./fuzz/Cargo.toml

if [[ "${SKIP_FUZZ_TESTS:-0}" != "1" ]]; then
    make fuzz
fi
