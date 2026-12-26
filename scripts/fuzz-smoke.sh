#!/usr/bin/env bash
# Comfort Framework fuzz smoke runner (D3/D6).
# Runs each fuzz target for a bounded number of executions with a seed corpus.
# Reports per-target result and exits nonzero on any crash or timeout.
set -u

cd "$(dirname "$0")/../fuzz"

runs="${FUZZ_RUNS:-2000}"
timeout_sec="${FUZZ_TIMEOUT_SEC:-120}"
status=0

for target in fuzz_targets/*.rs; do
    name="$(basename "$target" .rs)"
    printf '\n=== %s (%s runs) ===\n' "$name" "$runs"
    cargo build --bin "$name" 2>/dev/null
    bin="target/debug/$name"
    if [ ! -x "$bin" ]; then
        printf '[FAIL] %s: binary not found\n' "$name"
        status=1
        continue
    fi
    mkdir -p "corpus/$name"
    start=$(date +%s)
    if "$bin" "-runs=$runs" "-timeout=$timeout_sec" "corpus/$name" >/dev/null 2>&1; then
        end=$(date +%s)
        printf '[PASS] %s (%ss)\n' "$name" "$((end - start))"
    else
        code=$?
        printf '[FAIL] %s (exit %d)\n' "$name" "$code"
        status=$code
    fi
    # Preserve any crash artifacts as regression corpus entries.
    if ls crash-* >/dev/null 2>&1; then
        mkdir -p "artifacts/$name"
        mv crash-* "artifacts/$name/" 2>/dev/null
        printf '[INFO] crash inputs archived under fuzz/artifacts/%s\n' "$name"
    fi
done

printf '\n=== SUMMARY ===\n'
if [ "$status" -eq 0 ]; then
    printf 'All fuzz targets passed %s runs each.\n' "$runs"
else
    printf 'Fuzz smoke run failed with exit code %d.\n' "$status"
fi
exit "$status"
