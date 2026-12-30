"""Real Nginx/TLS in front of isolated request recorders. Only bind loopback."""
import http.client
import json
import socket
import ssl
import subprocess
import sys
import threading
import time
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class Upstream(BaseHTTPRequestHandler):
    def do_GET(self):
        self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if self.path.startswith("/auth/callback"):
            self.send_response(303)
            self.send_header("Location","/#login-required")
            self.end_headers()
            return
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps([self.server.service, self.headers.get("Cookie"),
                                     self.headers.get("Authorization"), self.headers.get("Forwarded"),
                                     self.headers.get("X-Forwarded-For")]).encode())

    do_PATCH = do_DELETE = do_POST = do_GET

    def log_message(self, *args):
        pass


with ExitStack() as stack:
    root = Path(sys.argv[1])
    conf = (root / "site.conf").read_text()
    conf = conf.replace("/srv/tls/identity", str(root)).replace("/srv/tls", str(root))
    conf = conf.replace("/srv/web", str(Path("../../apps/web-remote/dist").resolve()))
    for port, name in [(9783,"console"),(9781, "relay"), (9782, "account"), (8080, "identity")]:
        srv = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Upstream))
        srv.service = name
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        stack.callback(srv.shutdown)
        conf = conf.replace("127.0.0.1:"+str(port), "127.0.0.1:"+str(srv.server_port))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    conf = conf.replace("listen 8443 ", f"listen 127.0.0.1:{port} ")
    (root / "logs").mkdir()
    (root / "nginx.conf").write_text("pid nginx.pid; error_log stderr; events {} http { default_type text/html;\n"+conf+"\n}")
    cmd = ["nginx","-p",str(root)+"/","-c",str(root/"nginx.conf")]
    subprocess.run(cmd+["-t"],check=True)
    nginx = subprocess.Popen(cmd+["-g","daemon off;"])
    stack.callback(nginx.wait)
    stack.callback(nginx.terminate)
    for _ in range(100):
        try:
            socket.create_connection(("127.0.0.1", port),timeout=1).close()
            break
        except OSError:
            time.sleep(0.03)
    def check(method,path,status,expected=None,host="remote",body=None):
        client = http.client.HTTPSConnection("127.0.0.1",port,timeout=3,context=ssl._create_unverified_context())
        client.request(method,path,body=body,headers={
            "Host":host+".example.invalid:8443", "Cookie":"other=private; __Host-crbyok_session="+"a"*64+"; __Host-crbyok_console="+"b"*64+"; __Host-crbyok_login="+"c"*64+"; __Host-crbyok_console_login="+"d"*64, "Authorization":"Bearer test",
            "Forwarded":"for=test","X-Forwarded-For":"test"})
        r = client.getresponse()
        data=r.read()
        client.close()
        assert r.status==status,(method,path,r.status)
        assert len(r.getheader("X-Request-Id",""))==32, (path,"request id")
        if path=="/missing-page":
            assert b'Page not found' in data
        if status==404 and path.startswith(("/assets/","/console/api/","/internal/")):
            assert b'Page not found' not in data and b'<div id="app"' not in data
        if expected:
            assert json.loads(data)==expected,(path,data)
        if path.startswith("/auth/callback?code"):
            assert r.getheader("Location").endswith("/#login-required")
        if host=="remote":
            assert r.getheader("Cache-Control")=="no-store"
    user_cookies="__Host-crbyok_session="+"a"*64+"; __Host-crbyok_login="+"c"*64
    staff_cookies="__Host-crbyok_console="+"b"*64+"; __Host-crbyok_console_login="+"d"*64
    check("GET","/console/api/v1/me",200,["console",staff_cookies,None,None,None])
    check("GET","/console/api/v1/users/search?email=x",404)
    check("GET","/console/api/v1/me?redirect=x",400)
    check("GET","/console/api/v1/computers",404)
    check("GET","/console/auth/logout",404)
    check("GET","/console/auth/callback?code=abc&state=def",200,["console",staff_cookies,None,None,None])
    for path in ("/account", "/console", "/console/users/", "/account/profile/"):
        check("GET",path,308)
    check("GET","/console/not-a-page/",404)
    check("GET","/realms/crbyok-staff/login-actions/restart?skip_logout=true",200,host="id")
    check("POST","/realms/crbyok-staff/login-actions/restart",405,host="id")
    check("GET","/realms/crbyok-staff/login-actions/restart-auth",404,host="id")
    check("GET","/realms/crbyok-staff/account",404,host="id")
    check("GET","/realms/crbyok-staff/protocol/openid-connect/registrations",404,host="id")
    check("GET","/realms/crbyok-staff/protocol/openid-connect/auth",200,host="id")
    check("GET","/api/v1/security-events?kind=login",200)
    check("GET","/api/v1/security-events?kind=login&kind=test",400)
    check("GET","/",200)
    check("POST","/",405)
    check("GET","/missing-page",404)
    for ext in ("js","css","wasm"):
        check("GET","/assets/no-such-file."+ext,404)
    for name in ("profile","security","sessions","access","activity","privacy","review"):
        check("GET","/account/"+name,200)
        check("GET","/account/"+name+"/",308)
    for name in ("users","cases","site","security","staff","audit","health","approvals"):
        check("GET","/console/"+name,200)
        check("GET","/console/"+name+"/",308)
    check("GET","/account/profile",200)
    check("GET","/account/unknown",404)
    check("GET","/account/sessions?token=no",400)
    check("PATCH","/api/v1/account/profile",200,["account",user_cookies,None,None,None])
    check("DELETE","/api/v1/sessions/1234",200)
    check("POST","/api/v1/computers/1234/browser-requests",200)
    check("POST","/api/v1/browser-requests/1234/finish",200)
    check("GET","/api/v1/browser-requests/1234/finish",405)
    check("POST","/api/v1/browser-requests/1234/finish?redirect=bad",400)
    check("GET","/auth/restore?redirect=bad",400)
    check("GET","/auth/restore?locale=zh-CN",200)
    for path in ["/health","/metrics","/internal/v1/relay","/internal/v1/identity","/__byok-api__/","/control/v2","/auth/foo"]:
        check("GET",path,404)
    for path in ["/v1/browser","/v1/desktop","/v1/presence"]:
        check("GET",path+"?token=bad",400)
        check("POST",path,405)
        check("GET",path,200,["account" if path.endswith("presence") else "relay",None,None,None,None])
    check("POST","/api/v1/desktop/bindings",200,["account",None,"Bearer test",None,None])
    check("POST","/api/v1/browsers/register",200,["account",user_cookies,None,None,None],body="X"*4096)
    check("GET","/api/v1/me",200,["account",user_cookies,None,None,None])
    check("GET","/api/v1/browsers/register",405)
    check("POST","/auth/logout",200,["account",user_cookies,None,None,None])
    check("GET","/auth/login?remember=true",200,["account",user_cookies,None,None,None])
    check("GET","/auth/login?redirect=bad",400)
    check("GET","/auth/callback?code=test&state=test&iss=test",303)
    check("GET","/auth/callback?next=bad",400)
    check("GET","/admin/realms/crbyok",404,host="id")
    check("GET","/realms/crbyok/.well-known/openid-configuration",200,host="id")
    print("Nginx TLS routing, callback cleanup, body size, credential stripping and private routes verified")
