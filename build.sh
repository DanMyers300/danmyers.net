#!/usr/bin/env bash
# Builds the site into dist/. Needs: rustup target wasm32-unknown-unknown,
# and `cargo install wasm-bindgen-cli --version 0.2.130` (must match Cargo.toml).
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown
rm -rf dist && mkdir -p dist/pkg
wasm-bindgen --target web --no-typescript --out-dir dist/pkg \
  target/wasm32-unknown-unknown/release/danmyers_cube.wasm
if command -v wasm-opt >/dev/null; then
  wasm-opt -Os dist/pkg/danmyers_cube_bg.wasm -o dist/pkg/danmyers_cube_bg.wasm
fi
cp web/* dist/
echo "Built dist/ ($(du -sh dist | cut -f1)). Preview: python3 -m http.server -d dist 8080"
