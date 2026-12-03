# External API SDK smoke test

Stage 0 requires the OpenAI and Anthropic official SDKs to work against the
gateway, not just byte-level unit tests. `run_sdk_smoke.py` starts a real
`crbyok-server` binary with a temporary data root and a local upstream fixture,
then drives both SDKs over real HTTP.

## Run it locally

```sh
python3 -m venv .venv-sdk-smoke
.venv-sdk-smoke/bin/pip install -r support/sdk-smoke/requirements.txt
cargo build -p crbyok-server --bin crbyok-server
.venv-sdk-smoke/bin/python support/sdk-smoke/run_sdk_smoke.py \
    --server target/debug/crbyok-server
```

The script prints one line per check and exits non-zero on the first failure.

## What it covers

- `models.list` through the OpenAI SDK.
- `chat.completions` complete and streaming.
- `responses.create` complete and streaming, including the terminal
  `response.completed` event.
- `messages.create` and `messages.stream` through the Anthropic SDK.
- Rejected API keys surface as `AuthenticationError` (401).
- Upstream requests carry the model's own credential, never the gateway key,
  and keep the protocol-specific header (`authorization` vs `x-api-key`).

The fixture upstream is a small Python `http.server`; nothing outside the
machine is contacted.

## Not covered here

Cursor Agent traffic (Connect/Bidi/RunSSE) is covered by `server/tests/`
instead, because those are not reachable through the public SDKs.
