#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
if [[ "$(wasm-bindgen --version)" != "wasm-bindgen 0.2.127" ]]; then
  printf '%s\n' 'wasm-bindgen-cli 0.2.127 is required' >&2
  exit 1
fi
RUSTFLAGS='--cfg getrandom_backend="wasm_js"' cargo build -p remote-web-crypto --target wasm32-unknown-unknown
wasm-bindgen target/wasm32-unknown-unknown/debug/remote_web_crypto.wasm --target web --out-dir apps/web-remote/src/connection/generated --out-name remote_crypto

cargo build -p remote-web-wasm --target wasm32-unknown-unknown
wasm-bindgen target/wasm32-unknown-unknown/debug/remote_web_wasm.wasm --target web --out-dir apps/web-remote/src/connection/generated --out-name remote_mirror
