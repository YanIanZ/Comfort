#!/usr/bin/env bash
# Run from the repository root on Linux after building the release binaries.
set -euo pipefail
umask 077
if [[ $# != 2 || ! -f tools/loadlab/lab.py || $(uname -s) != Linux ]]; then
    echo 'Usage: bash tools/loadlab/soak5k.sh screen|reconnect|soak NEW_OUTPUT_DIRECTORY' >&2
    exit 2
fi
case "$1" in
    screen) seconds=30; reconnect=0 ;;
    reconnect) seconds=30; reconnect=20 ;;
    soak) seconds=86400; reconnect=0 ;;
    *) echo 'Expected screen, reconnect or soak' >&2; exit 2 ;;
esac
bins=${CARGO_TARGET_DIR:-target}/release
for exe in loadlab-server loadlab-generator; do
    test -x "$bins/$exe" || { echo "Missing $bins/$exe" >&2; exit 1; }
done
for cmd in ip unshare python3 sha256sum timeout; do command -v "$cmd" >/dev/null; done
ulimit -Sn 8192
out=$2
mkdir -- "$out"
record_exit() {
    local rc=$?
    date -u +%FT%TZ > "$out/finished.utc"
    echo "$rc" > "$out/exit-code"
}
trap record_exit EXIT
date -u +%FT%TZ > "$out/started.utc"
sha256sum "$bins/loadlab-server" "$bins/loadlab-generator" tools/loadlab/lab.py "$0" > "$out/SHA256SUMS"
{
    uname -srmo
    echo "mode=$1 seconds=$seconds cpus=$(nproc) descriptors=$(ulimit -Sn)"
    grep Cpus_allowed_list /proc/self/status
    cat /proc/loadavg
} > "$out/environment.txt"

# Only loopback exists in this namespace. Do not fall back to the host network.
timeout --kill-after=30s "$((seconds + 150))" unshare -Urn sh -ec '
    ip link set lo up
    exec python3 tools/loadlab/lab.py "$@"
' lab 5000 "$seconds" "$out/run" --bin-dir "$bins" --generators 2 \
    --spacing-us 5000 --sizes 24,64,256 --rate 5 --reconnect-every "$reconnect"

python3 - "$out/run/summary.json" "$seconds" "$reconnect" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as stream:
    report = json.load(stream)
seconds, reconnect = map(int, sys.argv[2:])
expected = 5000 // reconnect if reconnect else 0
checks = {
    "loadlab": report["pass"] is True,
    "hold": report["sessions"] == report["completed"] == 5000 and report["seconds"] == seconds,
    "cadence": report["ticks"] * 100 >= seconds * 20 * 99,
    "traffic": report["offered"] == 5000 * seconds * 5 and report["responses"] * 100 >= report["offered"] * 95,
    "coverage": report["min_active"] == 5000 or reconnect > 0,
    "reconnects": report["reconnections"] == expected,
    "latency": report["p99_us"] < 40000,
    "server_rss": 0 < report["peak_rss_kib"] <= 384 * 1024,
    "recovery": report["connected"] == report["departed"] == 5000 + expected,
}
for field in ("errors", "auth_errors", "drops", "admission_rejections", "invalid",
              "left", "players_left", "ListenDrops", "ListenOverflows"):
    checks[field] = report[field] == 0
failed = [name for name, passed in checks.items() if not passed]
if failed:
    raise SystemExit("Failed checks: " + ", ".join(failed))
print("Verified", seconds, "seconds and", expected, "reconnections")
PY
