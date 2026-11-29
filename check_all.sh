#!/usr/bin/env bash

# Fail early if one of the commands fail
set -euo pipefail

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
