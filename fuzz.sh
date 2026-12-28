#!/usr/bin/env bash

# Fail early if one of the commands fail
set -euo pipefail

# Seconds to fuzz each target for. Override with `ZXBS_FUZZ_SECS=60 ./fuzz.sh`.
ZXBS_FUZZ_SECS="${ZXBS_FUZZ_SECS:-2}"

cargo update --manifest-path=./fuzz/Cargo.toml
cargo fmt --manifest-path=./fuzz/Cargo.toml
cargo clippy --all-targets --all-features --manifest-path=./fuzz/Cargo.toml

# Run every fuzz target with GNU parallel, keeping at most one fuzzer per CPU:
# one target fanning out over all cores times several targets would
# oversubscribe the machine. `cargo fuzz` has to run from the fuzz crate root
# because it picks the nearest Cargo.toml as the crate to build.
fuzz_targets=()
for fuzz_target in fuzz/fuzz_targets/*.rs; do
    fuzz_target="${fuzz_target##*/}"
    fuzz_targets+=("${fuzz_target%.rs}")
done

(
    cd fuzz

    # `cargo fuzz run <target>` builds before running, and Cargo serializes
    # builds that share a target directory with a lock. Building every target
    # in one invocation keeps that compilation parallel.
    cargo fuzz build

    host_triple="$(rustc -v -V | sed -n 's/^host: //p')"
    if [[ -z "${host_triple}" ]]; then
        echo "Failed to determine the host target triple from rustc -v -V" >&2
        exit 1
    fi
    target_dir="${CARGO_TARGET_DIR:-target}"
    num_threads="$(nproc)"

    log_dir="$(mktemp -d)"
    trap 'rm -rf "${log_dir}"' EXIT

    export ZXBS_FUZZ_SECS host_triple target_dir log_dir

    # Parallel runs commands through a shell, so a `bash -c` script kept in a
    # shell variable would lose its quoting. Use an exported function instead.
    # LibFuzzer logs every mutation, so its output goes to a per-target log
    # file and is only printed when the target fails.
    run_fuzz_target() {
        local target="$1"
        local corpus="corpus/${target}"
        local artifacts="artifacts/${target}"
        local log="${log_dir}/${target}.log"
        mkdir -p "${corpus}" "${artifacts}"

        # Running the binary directly keeps each fuzzer single threaded, unlike
        # libFuzzer's -jobs/-workers mode which forks multiple workers.
        if ! ASAN_OPTIONS="detect_leaks=0:detect_odr_violation=0:${ASAN_OPTIONS:-}" \
                "${target_dir}/${host_triple}/release/${target}" \
                    "${corpus}" \
                    -artifact_prefix="${artifacts}/" \
                    -max_total_time="${ZXBS_FUZZ_SECS}" \
                    >"${log}" 2>&1; then
            echo "Fuzzing '${target}' failed. Output:" >&2
            tail -n 100 "${log}" >&2 || true
            return 1
        fi
    }
    export -f run_fuzz_target

    printf '%s\n' "${fuzz_targets[@]}" | parallel -j "${num_threads}" run_fuzz_target {}

    printf 'Ran these fuzz targets for %s seconds each:\n' "${ZXBS_FUZZ_SECS}"
    for target in "${fuzz_targets[@]}"; do
        printf -- '- %s\n' "${target}"
    done
)
