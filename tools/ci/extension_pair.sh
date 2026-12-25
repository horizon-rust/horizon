#!/usr/bin/env bash
# Builds the wasm mod of crates/horizon-mod-wasm/tests/extension-pair and the shared std, then runs the test that
# loads it beside a native mod.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
# Both wasm builds use this pin. Install it once before either can start rustup.
rustup toolchain install "$(cat tools/ci/rust-version)" --profile minimal --target wasm32-unknown-unknown --component rust-src --component rustfmt
cargo +stable build --locked -p cargo-horizon-mod
tool=${CARGO_TARGET_DIR:-$root/target}/debug/cargo-horizon-mod
std=$(mktemp -d)/horizon-wasm-std.wasm
# The test, std and fixture each have their own target folder. Reap all three
# before running the test, including when one of the builds failed.
cargo +stable test --locked -p horizon-mod-wasm --test extension_pair --no-run &
compile=$!
RUSTUP_TOOLCHAIN=stable "$tool" horizon-mod wasm-std "$std" &
stdlib=$!
status=0
# The staged workspace misses the root profile's optimizations for the API
# generator. Speed up its host build scripts without changing the guest profile.
(cd crates/horizon-mod-wasm/tests/extension-pair &&
  CARGO_PROFILE_HORIZON_WASM_BUILD_OVERRIDE_OPT_LEVEL=1 RUSTUP_TOOLCHAIN=stable "$tool" horizon-mod build --wasm) || status=$?
wait "$stdlib" || status=$?
wait "$compile" || status=$?
if [ "$status" -ne 0 ]; then exit "$status"; fi
HORIZON_WASM_EXTENSION_PAIR=$root/crates/horizon-mod-wasm/tests/extension-pair/target/horizon-mod/extension_wasm.hmod \
  HORIZON_WASM_STD=$std \
  cargo +stable test --locked -p horizon-mod-wasm --test extension_pair -- --nocapture 2>&1 | tee "$std.log"
# The test returns early, and so passes, when it is not given the two files.
! grep -q "^skipping:" "$std.log"
