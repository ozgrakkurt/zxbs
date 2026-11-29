#!/usr/bin/env bash

# Fail early if one of the commands fail
set -euo pipefail

cargo update
cargo fmt --check
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release

cargo +nightly update --manifest-path=./fuzz/Cargo.toml
cargo +nightly fmt --check --manifest-path=./fuzz/Cargo.toml
cargo +nightly clippy --all-targets --all-features --manifest-path=./fuzz/Cargo.toml
make fuzz

RUSTFLAGS="-C target-cpu=native" cargo install --path . --locked
