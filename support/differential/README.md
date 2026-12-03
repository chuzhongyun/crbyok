# Differential replay harness

`docs/2.0-plan.md` Stage 0 requires a "v1 vs v2 differential replay harness"
with `v1.0.5` as the test oracle, and section 6 requires comparing "observable
frames, provider requests, tool actions, and terminal logical state" after
normalizing timestamps, UUIDs and ports.

## How it works

```
scenarios/*.json          → replayed against one server build
      │
      ▼
harness/server.py         → starts the binary on a fresh data root
harness/upstream.py       → local provider fixture; records what was sent
harness/normalize.py      → timestamps, ports, UUIDs, model hashes, temp paths
harness/proto.py          → protobuf responses decoded to field structure
      │
      ▼
recorded/<build>/*.json   → normalized observation per scenario
      │
      ▼
--compare                 → structural diff, gated by allowed_differences.json
```

`recorded/v1-oracle/` is committed, so a v2 build can be checked without a v1
binary at hand.

## Recording

```sh
# v1 oracle (needs the 1.0.5 release archive unpacked somewhere)
python3 support/differential/run_differential.py \
    --record v1-oracle "/path/to/Cursor BYOK.app/Contents/MacOS/cursor-server"

# current workspace
cargo build -p crbyok-server --bin crbyok-server
python3 support/differential/run_differential.py \
    --record v2-candidate target/debug/crbyok-server
```

Each scenario gets a fresh data root and a fresh server process, so one
scenario can never observe another's state.

## Comparing

```sh
python3 support/differential/run_differential.py --compare v1-oracle v2-candidate
```

Exit status is 0 when every difference is excused by
`allowed_differences.json`, 1 when any difference is unexplained. Each excused
difference is printed with the rule that covered it, so a growing allowlist is
visible in the output rather than buried.

## Adding an allowed difference

Only for a reviewed decision, never to make a red run green. Each entry needs:

- `id`: a stable slug, printed in the comparison output;
- `matches.path_suffix`: the exact JSON path endings it covers — a rule about
  `.api_key` cannot hide a changed streaming event;
- `v1` / `v2`: what each build does;
- `reason`: why the change is intended, naming the commit;
- `approved_by`: the document in `docs/` that records the decision.

## Adding a scenario

Drop a JSON file in `scenarios/`. Fields:

| field | meaning |
|---|---|
| `description` | why this scenario exists |
| `models` | models to create before the requests |
| `enable_external_api` / `external_api_key` | turn on `/byok/v1/*` |
| `requests` | `{method, path, headers, body}` in order |

Add a scenario when a behavior a later stage rewrites is not yet covered. A
stage that removes a route should fail this harness first.

## Limits

- The Agent Run stream (RunSSE/Bidi with real tool calls) is not replayed here:
  it needs a scripted Cursor client, and `server/tests/` covers it against the
  same frozen frames. Extending the harness to it is the natural next step.
- The comparison normalizes away message ids and timestamps, so it cannot catch
  a bug where an id is reused incorrectly. Those belong in Rust tests.
