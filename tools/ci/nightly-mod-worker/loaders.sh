#!/usr/bin/env bash
# Build the loader from each exact revision. If the previous loader predates
# this probe or uses another toolchain, leave baseline evidence missing.
set -euo pipefail
root=$1
head=$(cat "$root/candidate")
base=$(cat "$root/baseline")
build_loader() {
    local src=$1 dest=$2
    cargo build --manifest-path "$src/Cargo.toml" --locked --profile fast -p horizon-mod-wasm --example catalog_load || return 1
    cp "$src/target/fast/examples/catalog_load" "$dest/catalog_load"
}
build_loader . "$root/mirror/$head"
cp "$root/horizon-wasm-std.wasm" "$root/mirror/$head/"
before="$root/previous"
mkdir -p "$before"
git archive "$(cat "$root/baseline.sha")" | tar -x -C "$before"
mkdir -p "$before/crates/horizon-mod-wasm/examples"
cp crates/horizon-mod-wasm/examples/catalog_load.rs "$before/crates/horizon-mod-wasm/examples/"
if cmp -s tools/ci/rust-version "$before/tools/ci/rust-version" && build_loader "$before" "$root/mirror/$base"; then
    (cd "$before" && cargo run --locked -p cargo-horizon-mod -- wasm-std "$root/mirror/$base/horizon-wasm-std.wasm") ||
        echo "::warning::Baseline Wasm std unavailable."
else
    echo "::warning::Baseline Wasm loader unavailable."
fi
