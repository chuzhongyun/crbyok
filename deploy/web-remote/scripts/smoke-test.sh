#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
export TMPDIR="$scratch" CRBYOK_DATA_DIR="$scratch/data" WEB_RELAY_SMOKE=1
cargo build --locked --release -p web-relay
cargo build --locked -p web-relay -p crbyok-server --example noise_peer --example remote_web_fixture
cd apps/web-remote
npm run build
./node_modules/.bin/playwright test tests/e2e/handshake.spec.ts tests/e2e/reconnect.spec.ts --workers=1
