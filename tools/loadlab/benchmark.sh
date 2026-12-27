#!/bin/sh
# Linux and macOS. Run from any directory. Linux uses loopback source aliases.
set -eu
cd "$(dirname "$0")/../.."
command -v cargo >/dev/null
command -v python3 >/dev/null
case $(uname -s) in
 Linux) limit=1000 ;;
 Darwin) limit=8 ;;
 *) echo "Use benchmark.ps1 on Windows" >&2; exit 2 ;;
esac
cargo build --locked --release -p comfort-loadlab --bins
bins=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
if [ "$#" -eq 0 ]; then
    set -- "$limit" 10 "target/lab-$(date +%Y%m%d%H%M%S)"
fi
if [ "$(uname -s)" = Linux ]; then
    need=$(($1+512))
    if [ "$(ulimit -Sn)" -lt "$need" ]; then ulimit -Sn "$need"; fi
    exec unshare -Urn sh -c 'ip link set lo up && exec python3 tools/loadlab/lab.py "$@"' lab "$@" --bin-dir "$bins/release"
fi
exec python3 tools/loadlab/lab.py "$@" --bin-dir "$bins/release"
