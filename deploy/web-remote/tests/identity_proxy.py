"""Render real local HTTPS and edge-only fixtures without touching public DNS."""
from pathlib import Path
import os
import secrets
import sys

sys.path.insert(0, str(Path("deploy/web-remote/scripts").resolve()))
from routes import single_site

root, site, account, relay, console, kc, origin = sys.argv[1:]
mode = os.environ["TEST_TOPOLOGY"]
if mode not in ("single-tls", "single-cdn", "dual-tls", "dual-cdn"):
    raise ValueError("Unknown fixture topology")
dual = mode.startswith("dual")
edge = mode.endswith("cdn")
web = "localhost" if dual else "127.0.0.1"
auth = "127.0.0.1"
base = Path("deploy/web-remote/nginx.conf").read_text()
conf = base if dual else single_site(base)
for name, value in {
    "WEB_DOMAIN": web, "WEB_HOST": web + ":" + site,
    "IDENTITY_DOMAIN": auth, "IDENTITY_HOST": auth + ":" + site,
    "ACCOUNT_PORT": account, "WEB_RELAY_PORT": relay,
    "HTTPS_PORT": "443" if edge else site,
}.items():
    conf = conf.replace("${" + name + "}", value)
conf = conf.replace("127.0.0.1:8080", "127.0.0.1:" + kc)
conf = conf.replace("127.0.0.1:9783", "127.0.0.1:" + console)
conf = conf.replace("/srv/web", str(Path("apps/web-remote/dist").resolve()))
if edge:
    sys.path.insert(0, str(Path("docs/web-remote-baota").resolve()))
    from setup import origin_conf
    token = secrets.token_hex(32)
    conf = origin_conf(dict(port=443, origin_port=int(origin), web=web,
                            auth=auth, edges=["127.0.0.1/32"]), conf)
    guard = Path(root, "origin.guard")
    guard.write_text('if ($http_x_crbyok_origin != "' + token + '") { return 403; }\n')
    conf = conf.replace("/etc/nginx/conf.d/origin.guard", str(guard))
    conf = conf.replace("listen " + origin + ";", "listen 127.0.0.1:" + origin + ";")
    conf = conf.replace("X-Forwarded-Port 443;", "X-Forwarded-Port " + site + ";")
    conf += f"""
server {{
    listen 127.0.0.1:{site} ssl;
    ssl_certificate {root}/fullchain.pem;
    ssl_certificate_key {root}/privkey.pem;
    access_log off;
    error_log /dev/null;
    location / {{
        proxy_pass http://127.0.0.1:{origin};
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header X-CRBYOK-Origin "{token}";
        proxy_set_header X-Forwarded-Proto https;
        proxy_set_header X-Forwarded-For $remote_addr;
    }}
}}
"""
else:
    conf = conf.replace("listen " + site + " ssl;", "listen 127.0.0.1:" + site + " ssl;")
    conf = conf.replace("/srv/tls/identity", root).replace("/srv/tls", root)
Path(root, "nginx.conf").write_text(
    "pid nginx.pid; error_log stderr; events {} http { default_type text/html;\n" + conf + "\n}"
)
