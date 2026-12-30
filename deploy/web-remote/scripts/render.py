"""Render a Compose environment and a standalone Nginx server block."""
import re
import sys
import tomllib
from pathlib import Path

config = tomllib.loads(Path(sys.argv[1]).read_text())
out = Path(sys.argv[2])
domain = config["domain"]
identity=config["identity_domain"]
account=config["account_port"]
https, relay = config["https_port"], config["relay_port"]
if not re.fullmatch(r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}", domain):
    raise ValueError("expected a lowercase dedicated DNS name")
single = config.get("single_domain", False)
if single != (identity == domain) or not re.fullmatch(r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}",identity):
    raise ValueError("invalid identity domain selection")
if not (all(type(p) is int and 1 <= p <= 65535 for p in (https, relay,account))
        and min(account,relay) >= 1024 and len({https,relay,account,8080,9000,9783})==6):
    raise ValueError("invalid or conflicting ports")
host = domain if https == 443 else f"{domain}:{https}"
values = dict(WEB_DOMAIN=domain, WEB_HOST=host, HTTPS_PORT=https,
              WEB_RELAY_PORT=relay, ACCOUNT_PORT=account, IDENTITY_DOMAIN=identity, IDENTITY_HOST=identity if https==443 else f"{identity}:{https}", SECRETS_DIR=config["secrets_dir"], DIST_DIR=config["dist_dir"], CERT_DIR=config["cert_dir"])
for name in ("DIST_DIR", "CERT_DIR","SECRETS_DIR"):
    if not re.fullmatch(r"[a-zA-Z0-9._/-]+", values[name]) or values[name] in ("/", ".", ".."):
        raise ValueError("use dedicated directories without spaces")
if not Path(values["SECRETS_DIR"]).is_absolute() or ".." in Path(values["SECRETS_DIR"]).parts:
    raise ValueError("secrets_dir must be an absolute private directory")
template = Path(__file__).resolve().parents[1] / "nginx.conf"
conf = template.read_text()
if single:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from routes import single_site
    conf = single_site(conf)
for key, value in values.items():
    conf = conf.replace("${" + key + "}", str(value))
if "${" in conf:
    raise ValueError("unresolved template variable")
out.mkdir(parents=True, exist_ok=True)
(out / "site.conf").write_text(conf)
(out / "compose.env").write_text("".join(f"{k}={v}\n" for k, v in values.items()))
