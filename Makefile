LOCAL_TAURI_SIGNING_KEY := $(CURDIR)/.tauri/crbyok.local.key
SDK_SMOKE_VENV := $(CURDIR)/.venv-sdk-smoke

.PHONY: check control-contract dev-web dev-server dev-desktop build-web build-desktop e2e sdk-smoke soak

check:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace --all-targets
	$(MAKE) control-contract
	npm --prefix apps/desktop run check

# Builds the frontend and the development server, then drives the real UI in
# Chromium against a temporary data root. Run `npx playwright install chromium`
# once inside apps/desktop first.
e2e:
	npm --prefix apps/desktop run e2e

# Fails when protocols/control/v2/openapi.json or the generated TypeScript
# client differ from the contract types in crates/control-api.
control-contract:
	cargo run --quiet -p control-api --bin control-api-generate -- --check

# Drives the official OpenAI and Anthropic SDKs against a real server process.
# Needs network only the first time, to install the SDKs.
sdk-smoke:
	@test -x "$(SDK_SMOKE_VENV)/bin/python" || python3 -m venv "$(SDK_SMOKE_VENV)"
	@"$(SDK_SMOKE_VENV)/bin/pip" install --quiet -r support/sdk-smoke/requirements.txt
	@cargo build --package crbyok-server --bin crbyok-server
	@"$(SDK_SMOKE_VENV)/bin/python" support/sdk-smoke/run_sdk_smoke.py \
		--server target/debug/crbyok-server

# Duration-bounded conversation ownership/commit soak. Override the length with
# CRBYOK_SOAK_SECONDS; the release gate uses 1800.
soak:
	CRBYOK_SOAK_SECONDS=$${CRBYOK_SOAK_SECONDS:-1800} \
		cargo test --package crbyok-server --test soak -- --ignored --nocapture

dev-web:
	npm --prefix apps/desktop run dev:web

dev-server:
	CRBYOK_CONSOLE_DIR=apps/desktop/dist cargo run --package crbyok-server --bin crbyok-server

dev-desktop:
	npm --prefix apps/desktop run tauri:dev

build-web:
	npm --prefix apps/desktop run build

ifeq ($(OS),Windows_NT)
$(LOCAL_TAURI_SIGNING_KEY):
	@powershell -NoProfile -Command "New-Item -ItemType Directory -Force -Path '$(dir $@)' | Out-Null; & '$(CURDIR)/apps/desktop/node_modules/.bin/tauri.cmd' signer generate --ci --write-keys '$@'"

build-desktop: $(LOCAL_TAURI_SIGNING_KEY)
	@node -e "const { spawnSync } = require('node:child_process'); const result = spawnSync(process.execPath, ['node_modules/@tauri-apps/cli/tauri.js', 'build', '--bundles', 'nsis'], { cwd: 'apps/desktop', stdio: 'inherit', env: { ...process.env, TAURI_SIGNING_PRIVATE_KEY: process.argv[1], TAURI_SIGNING_PRIVATE_KEY_PASSWORD: '' } }); process.exit(result.status ?? 1)" "$(LOCAL_TAURI_SIGNING_KEY)"
else
$(LOCAL_TAURI_SIGNING_KEY):
	@install -d -m 700 "$(dir $@)"
	@apps/desktop/node_modules/.bin/tauri signer generate --ci --write-keys "$@" >/dev/null
	@chmod 600 "$@" "$@.pub"

build-desktop: $(LOCAL_TAURI_SIGNING_KEY)
	TAURI_SIGNING_PRIVATE_KEY="$(LOCAL_TAURI_SIGNING_KEY)" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" npm --prefix apps/desktop run tauri:build
endif
