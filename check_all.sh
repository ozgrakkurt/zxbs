#!/usr/bin/env bash

# Fail early if one of the commands fail
set -euo pipefail

# The toolchain is pinned to nightly in rust-toolchain.toml and
# .cargo/config.toml enables -Z panic-abort-tests, so the tests below are built
# with panic=abort like the release build.

# Seconds to fuzz each target for. Override with `FUZZ_TIME=60 ./check_all.sh`.
FUZZ_TIME="${FUZZ_TIME:-2}"

cargo update
cargo fmt --check
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release

cargo +nightly update --manifest-path=./fuzz/Cargo.toml
cargo +nightly fmt --check --manifest-path=./fuzz/Cargo.toml
cargo +nightly clippy --all-targets --all-features --manifest-path=./fuzz/Cargo.toml

# Run every fuzz target in parallel, but keep each target single threaded: one
# target fanning out over all cores times several targets would oversubscribe
# the machine. `cargo hfuzz` has to run from the fuzz crate root because it
# picks the nearest Cargo.toml as the crate to build.
fuzz_targets=()
for fuzz_target in fuzz/fuzz_targets/*.rs; do
    fuzz_target="${fuzz_target##*/}"
    fuzz_targets+=("${fuzz_target%.rs}")
done

(
    cd fuzz
    export HFUZZ_RUN_ARGS="-n 1 --run_time ${FUZZ_TIME} --exit_upon_crash --exit_code_upon_crash 1"
    printf '%s\n' "${fuzz_targets[@]}" | parallel -j0 cargo +nightly hfuzz run {}
)
