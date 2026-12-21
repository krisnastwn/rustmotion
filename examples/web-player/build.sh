#!/usr/bin/env sh
# Build the demo to WebAssembly and copy the player script next to index.html.
set -e
cd "$(dirname "$0")"
rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/web_player_demo.wasm demo.wasm
cp ../../player/rustmotion-player.js .
echo "Built demo.wasm. Serve this folder, e.g.: python3 -m http.server 8000  →  http://localhost:8000"
