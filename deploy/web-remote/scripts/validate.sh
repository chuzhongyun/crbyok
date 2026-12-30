#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
for file in scripts/*.sh; do bash -n "$file"; done
python3 scripts/render.py config.example.toml "$scratch"
cmp "$scratch/compose.env" .env.example
for service in relay account accounts-db identity-db identity cleanup console; do
  touch "$scratch/$service.env"
done
# Only empty files under the temporary directory are ever resolved here.
export SECRETS_DIR="$scratch"
docker compose --env-file .env.example -f docker-compose.yml config --format json >"$scratch/model.json"
python3 - "$scratch" <<'PY'
import json,sys
from pathlib import Path
scratch=Path(sys.argv[1])
services=json.loads((scratch/"model.json").read_text())["services"]
assert set(services)==set("account site relay identity accounts-db identity-db cleanup console".split())
assert services["console"]["command"]==["site-console"]
assert not set(services["console"]["environment"]).intersection({"EVENT_CLIENT_SECRET","RELAY_SECRET","CLEANUP_CLIENT_SECRET","OIDC_WEB_SECRET"})
assert "node:" not in str(services) and "EVENT_SIGNING_KEY" not in str(services)
assert services["account"]["environment"]["EVENT_CURSOR"]=="/state/cursor"
assert [k for k,s in services.items() if s.get("ports")]==["relay"]
assert [int(p["target"]) for p in services["relay"]["ports"]]==[8443]
for name in ["account","site","identity","cleanup","console"]:
    assert services[name]["network_mode"]=="service:relay"
assert services["relay"]["environment"]["WEB_RELAY_LOCAL_PROXY"]=="1"
assert all(v["read_only"] for v in services["site"]["volumes"])
for name in ("accounts-db","identity-db"):
    assert list(services[name]["networks"])==["data"]
c=(scratch/"site.conf").read_text()
assert c.count("{")==c.count("}")
for token in ("access_log /dev/stderr route_error if=$failed_request;", "error_log /dev/null;", "ssl_protocols TLSv1.2 TLSv1.3;",
              'Cache-Control "no-store"', "frame-ancestors 'none'", "script-src 'self' 'wasm-unsafe-eval';",
              "wss://remote.example.invalid:8443", "X-Real-IP $remote_addr;", "if ($is_args)",
              "proxy_set_header Upgrade $http_upgrade;", "proxy_read_timeout 120s;",
              "proxy_pass http://127.0.0.1:9781;", "location ~ ^/v1/(browser|desktop)$",
              "location = /auth/callback", "location = /v1/presence", "proxy_pass http://127.0.0.1:9782;"):
    assert token in c,token
for token in ("/metrics","/health","unsafe-inline","proxy_pass https:","control/v2","localhost:","/internal/"):
    assert token not in c,token
dist=Path("../../apps/web-remote/dist")
assert len(list(dist.glob("assets/*.wasm")))==2
assert not list(dist.rglob("*.map"))
assert '<script type="module" crossorigin src="/assets/' in (dist/"index.html").read_text()
print("Compose network, rendered configuration and assets verified")
PY
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=remote.example.invalid \
    -keyout "$scratch/privkey.pem" -out "$scratch/fullchain.pem" 2>/dev/null
python3 scripts/proxy-test.py "$scratch"
