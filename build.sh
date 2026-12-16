#!/usr/bin/env bash
# Builds dist/monty.wasm.gz from an upstream Monty release tag plus this shim crate.
# Needs rustc 1.98+ with the wasm32-wasip1 target.
set -euo pipefail
TAG="${MONTY_TAG:-v1.7.0}"
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
git clone --quiet --depth 1 --branch "$TAG" https://github.com/pydantic/monty.git "$WORK/monty"
mkdir -p "$WORK/monty/crates/monty-core-wasm" "$HERE/dist"
cp -R "$HERE/Cargo.toml" "$HERE/src" "$WORK/monty/crates/monty-core-wasm/"
perl -0pi -e 's|"crates/monty-wasm-runtime",|"crates/monty-wasm-runtime",\n    "crates/monty-core-wasm",|' "$WORK/monty/Cargo.toml"
(cd "$WORK/monty" && cargo build --release --target wasm32-wasip1 -p monty-core-wasm)
gzip -9n -c "$WORK/monty/target/wasm32-wasip1/release/monty_core_wasm.wasm" > "$HERE/dist/monty.wasm.gz"
