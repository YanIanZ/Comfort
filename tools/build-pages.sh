#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
output="$PWD/dist/pages"
rustdoc_target="$PWD/target/pages-rustdoc"
mkdir -p "$output/api"

mdbook build docs --dest-dir "$output"
cargo doc --locked --workspace --all-features --no-deps --target-dir "$rustdoc_target"
cp -R "$rustdoc_target/doc/." "$output/api/"
touch "$output/.nojekyll"

test -f "$output/index.html"
test -f "$output/api/comfort/index.html"
printf '%s\n' "$output"
