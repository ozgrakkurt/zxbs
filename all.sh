#!/usr/bin/env bash
set -euo pipefail

cargo fmt --check
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release

cargo +nightly fmt --check --manifest-path=./fuzz/Cargo.toml
cargo +nightly clippy --all-targets --all-features --manifest-path=./fuzz/Cargo.toml
make fuzz

RUSTFLAGS="-C target-cpu=native" cargo install --path . --locked
