#!/usr/bin/env bash
set -euo pipefail

target=${1:?pass the Rust target triple}
suffix=${2:-}
build_dir=target/release-qualification
export CARGO_BUILD_BUILD_DIR="$build_dir/intermediates"

if [[ "$target" == x86_64-pc-windows-msvc ]]; then
    # MSVC otherwise places the link time in the PE header.
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C link-arg=/Brepro"
fi

mkdir -p dist
for build in first repeat; do
    # Keep compiler input paths identical while discarding all earlier outputs.
    cargo clean --target-dir "$build_dir"
    for entry in minimal-server:minimal https-gateway:gateway; do
        package="comfort-example-${entry%:*}"
        binary="$build_dir/$target/release/$package$suffix"
        output="dist/comfort-${entry#*:}-$target"
        CARGO_BUILD_SBOM=true cargo auditable build -Z sbom --release --locked \
            --target "$target" --target-dir "$build_dir" -p "$package"
        if [[ "$build" == first ]]; then
            cp "$binary" "$output$suffix"
        else
            cmp "$binary" "$output$suffix"
            auditable2cdx "$output$suffix" > "$output.cdx.json"
        fi
    done
done

cd dist
files=("comfort-minimal-$target$suffix" "comfort-minimal-$target.cdx.json"
       "comfort-gateway-$target$suffix" "comfort-gateway-$target.cdx.json")
if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "${files[@]}" > SHA256SUMS.txt
    sha256sum -c SHA256SUMS.txt
else
    shasum -a 256 "${files[@]}" > SHA256SUMS.txt
    shasum -a 256 -c SHA256SUMS.txt
fi
