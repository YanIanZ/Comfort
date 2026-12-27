#!/usr/bin/env bash
# Comfort Framework developer quality gate (D6).
# Runs fmt check, clippy, workspace tests, doc tests, and example builds.
# Fails fast on the first failing stage; every stage reports its exit code.
set -u

cd "$(dirname "$0")/.."

status=0

step() {
    local name="$1"; shift
    printf '\n=== %s ===\n' "$name"
    if "$@"; then
        printf '[PASS] %s\n' "$name"
    else
        code=$?
        printf '[FAIL] %s (exit %d)\n' "$name" "$code"
        status=$code
        return 1
    fi
}

step "cargo fmt --check" cargo fmt --all --check || true
step "cargo clippy --workspace" cargo clippy --workspace --all-targets -- -D warnings || true
step "cargo test --workspace" cargo test --workspace || true
step "cargo test --doc" cargo test --workspace --doc || true
step "cargo doc" cargo doc --no-deps || true
step "examples build" cargo build --examples || true

printf '\n=== SUMMARY ===\n'
if [ "$status" -eq 0 ]; then
    printf 'All quality gates passed.\n'
else
    printf 'Quality gate failed with exit code %d.\n' "$status"
fi
exit "$status"
