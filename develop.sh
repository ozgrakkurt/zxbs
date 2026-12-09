#!/usr/bin/env bash

# Fail early if one of the commands fail
set -euo pipefail

# The toolchain is pinned to nightly in rust-toolchain.toml and
# .cargo/config.toml enables -Z panic-abort-tests, so the tests below are built
# with panic=abort like the release build.

# Seconds to fuzz each target for. Override with `FUZZ_TIME=60 ./develop.sh`.
FUZZ_TIME="${FUZZ_TIME:-2}"

cargo update
cargo fmt
cargo clippy --all-targets --all-features
cargo test --all-targets --all-features
cargo test --all-targets --all-features --release

cargo update --manifest-path=./fuzz/Cargo.toml
cargo fmt --manifest-path=./fuzz/Cargo.toml
cargo clippy --all-targets --all-features --manifest-path=./fuzz/Cargo.toml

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

    # `cargo hfuzz run <target>` runs `cargo build --bin <target>` before
    # executing the fuzzer, and Cargo serializes builds that share a target
    # directory with a lock. Building every target in one invocation keeps that
    # compilation parallel and lets the fuzzers start together.
    cargo hfuzz build

    export HFUZZ_RUN_ARGS="-n 1 --run_time ${FUZZ_TIME} --exit_upon_crash --exit_code_upon_crash 1"

    # `cargo hfuzz run` would still rebuild each target under the Cargo lock,
    # staggering their start. Invoke the honggfuzz driver directly with the same
    # arguments `cargo hfuzz run` uses after building.
    hfuzz_target="${CARGO_TARGET_DIR:-hfuzz_target}"
    host_triple="$(rustc -v -V | sed -n 's/^host: //p')"
    if [[ -z "${host_triple}" ]]; then
        echo "Failed to determine the host target triple from rustc -v -V" >&2
        exit 1
    fi
    export hfuzz_target host_triple

    # Parallel runs commands through a shell, so a `bash -c` script kept in a
    # shell variable would lose its quoting. Use an exported function instead.
    # Honggfuzz logs every mutation, so its output goes to a per-target log file
    # and is only printed when the target fails.
    run_fuzz_target() {
        local target="$1"
        local workspace="${HFUZZ_WORKSPACE:-hfuzz_workspace}/${target}"
        local input="${HFUZZ_INPUT:-${workspace}/input}"
        local log="${workspace}/honggfuzz.log"
        mkdir -p "${input}"

        if ! ASAN_OPTIONS="detect_odr_violation=0:${ASAN_OPTIONS:-}" \
             TSAN_OPTIONS="report_signal_unsafe=0:${TSAN_OPTIONS:-}" \
                "${hfuzz_target}/honggfuzz" \
                    -W "${workspace}" \
                    -f "${input}" \
                    -P \
                    ${HFUZZ_RUN_ARGS} \
                    -- "${hfuzz_target}/${host_triple}/release/${target}" \
                    >"${log}" 2>&1; then
            echo "Fuzzing '${target}' failed. Output: ${log}" >&2
            tail -n 100 "${log}" >&2 || true
            return 1
        fi
    }
    export -f run_fuzz_target

    printf '%s\n' "${fuzz_targets[@]}" | parallel -j0 run_fuzz_target {}

    printf 'Ran these fuzz targets for %s seconds each:\n' "${FUZZ_TIME}"
    for target in "${fuzz_targets[@]}"; do
        printf -- '- %s\n' "${target}"
    done
)
