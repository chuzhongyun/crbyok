import json
import os
from urllib.parse import urlencode
from urllib.request import Request, urlopen

kc = os.environ["KC_BASE"]


def admin():
    data = urlencode(
        {
            "client_id": "admin-cli",
            "grant_type": "password",
            "username": "fixture",
            "password": os.environ["KC_BOOTSTRAP_ADMIN_PASSWORD"],
        }
    ).encode()
    token = json.load(
        urlopen(kc + "/realms/master/protocol/openid-connect/token", data, timeout=10)
    )["access_token"]

    def request(path, method="GET", body=None):
        req = Request(
            kc + "/admin/realms" + path,
            None if body is None else json.dumps(body).encode(),
            method=method,
            headers={
                "Authorization": "Bearer " + token,
                "Content-Type": "application/json",
            },
        )
        with urlopen(req, timeout=20) as resp:
            data = resp.read()
            return json.loads(data) if data else None

    return request


def configure():
    req = admin()
    realm = os.environ["TEST_REALM"]
    smtp = {
        "host": os.environ.get("SMTP_HOST", "127.0.0.1"),
        "from": "test@example.test",
        "port": os.environ["SMTP_PORT"],
    }
    clients = [
        {
            "clientId": name,
            "enabled": True,
            "publicClient": name == "desktop",
            "secret": os.environ["TEST_CLIENT_SECRET"] if name == "web" else None,
            "protocolMappers": [
                {
                    "name": "amr",
                    "protocol": "openid-connect",
                    "protocolMapper": "oidc-amr-mapper",
                    "config": {
                        "id.token.claim": "true",
                        "access.token.claim": "true",
                        "introspection.token.claim": "true",
                    },
                }
            ]
            + (
                [
                    {
                        "name": "account-audience",
                        "protocol": "openid-connect",
                        "protocolMapper": "oidc-audience-mapper",
                        "config": {
                            "included.client.audience": "web",
                            "access.token.claim": "true",
                            "introspection.token.claim": "true",
                        },
                    }
                ]
                if name == "desktop"
                else []
            ),
            "standardFlowEnabled": True,
            "directAccessGrantsEnabled": False,
            "redirectUris": [os.environ[name.upper() + "_CALLBACK"]]
            + (
                [os.environ["WEB_CALLBACK"].replace("/callback", "/auth/callback")]
                if name == "web"
                else []
            )
            + ([os.environ["TEST_SITE"] + "/auth/callback"]
               if name == "web" and os.environ.get("TEST_SITE") else []),
            "attributes": {"pkce.code.challenge.method": "S256"},
        }
        for name in ("web", "desktop")
    ]
    req(
        "",
        "POST",
        {
            "realm": realm,
            "enabled": True,
            "loginTheme": "crbyok",
            "internationalizationEnabled": True,
            "supportedLocales": ["zh-CN", "en"],
            "defaultLocale": "zh-CN",
            "registrationAllowed": True,
            "registrationEmailAsUsername": True,
            "resetPasswordAllowed": True,
            "verifyEmail": True,
            "smtpServer": smtp,
            "eventsEnabled": True,
            "adminEventsEnabled": True,
            "clients": clients,
        },
    )
    path = "/" + realm
    scope = next(item for item in req(path + "/client-scopes") if item["name"] == "kc-admin-api")
    manager = req(path + "/clients?clientId=realm-management")[0]["id"]
    clients = [("remote-events", "EVENT_CLIENT_SECRET", "view-events")]
    if os.environ.get("TEST_SITE"):
        clients.append(("remote-cleanup", "CLEANUP_CLIENT_SECRET", "manage-users"))
    for name, secret, role_name in clients:
        req(path + "/clients", "POST", {
            "clientId": name, "secret": os.environ[secret],
            "enabled": True, "serviceAccountsEnabled": True,
            "standardFlowEnabled": False, "directAccessGrantsEnabled": False,
        })
        client = req(path + "/clients?clientId=" + name)[0]["id"]
        req(path + "/clients/" + client + "/default-client-scopes/" + scope["id"], "PUT")
        reader = req(path + "/clients/" + client + "/service-account-user")["id"]
        role = req(path + "/clients/" + manager + "/roles/" + role_name)
        req(path + "/users/" + reader + "/role-mappings/clients/" + manager, "POST", [role])
    for action in req(path + "/authentication/required-actions"):
        if action["alias"] == "UPDATE_EMAIL":
            req(path + "/authentication/required-actions/UPDATE_EMAIL","PUT",
                {**action,"enabled":True,"defaultAction":False,"config":{**(action.get("config") or {}),"forceEmailVerification":"true"}})
        if action["alias"] == "CONFIGURE_TOTP":
            req(
                path + "/authentication/required-actions/CONFIGURE_TOTP",
                "PUT",
                {**action, "defaultAction": True},
            )
    auth = path + "/authentication"
    req(auth + "/flows/browser/copy", "POST", {"newName": "strong"})
    for ex in req(auth + "/flows/strong/executions"):
        amr = {"auth-otp-form": "otp", "auth-username-password-form": "pwd"}.get(
            ex.get("providerId")
        )
        if amr:
            req(
                auth + "/executions/" + ex["id"] + "/config",
                "POST",
                {
                    "alias": amr,
                    "config": {
                        "default.reference.value": amr,
                        "default.reference.maxAge": "300",
                    },
                },
            )
    # The default reset flow would also let the mailbox holder replace MFA.
    req(auth + "/flows/reset%20credentials/copy", "POST", {"newName": "secure-reset"})
    flow = auth + "/flows/secure-reset/executions"
    req(flow + "/execution", "POST", {"provider": "auth-otp-form"})
    for action in req(flow):
        if action["level"] != 0:
            continue
        if action.get("providerId") == "auth-otp-form":
            req(flow, "PUT", {**action, "requirement": "REQUIRED"})
        elif action.get("authenticationFlow"):
            req(flow, "PUT", {**action, "requirement": "DISABLED"})
    req(path, "PUT", {"browserFlow": "strong", "resetCredentialsFlow": "secure-reset"})
    if os.environ.get("TEST_CONSOLE"):
        import sys
        from pathlib import Path
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"scripts"))
        import staff
        staff.provision(req,{"id":realm,"callback":os.environ["TEST_SITE"]+"/auth/callback",
            "console":os.environ["CONSOLE_SECRET"],"staff-invites":os.environ["STAFF_INVITE_SECRET"],"staff-events":os.environ["STAFF_EVENT_SECRET"],"smtp":smtp})
        staff.service(req,path,"remote-directory",os.environ["DIRECTORY_CLIENT_SECRET"],"view-users")
        staff_email="site-owner@example.test"
        req(staff.REALM+"/users","POST",dict(username=staff_email,email=staff_email,emailVerified=True,firstName="Staff",lastName="Fixture",enabled=True,
            requiredActions=["CONFIGURE_TOTP"],credentials=[dict(type="password",value=os.environ["TEST_STAFF_PASSWORD"],temporary=False)]))
        owner=req(staff.REALM+"/users?username="+staff_email)[0]["id"]
        Path(os.environ["TEST_CONSOLE"]).write_text(owner)
    return req, path


if __name__ == "__main__":
    import sys

    if sys.argv[1] == "create":
        configure()
    else:
        req = admin()
        path = "/" + os.environ["TEST_REALM"]
        if sys.argv[1] == "verify":
            history = sorted(req(path + "/events"), key=lambda e: e["time"])
            events = {event["type"] for event in history}
            # 26.8.3 emits UPDATE_PASSWORD and UPDATE_CREDENTIAL on reset
            # as well as on initial setup. Verify a second update after the mail.
            resets = [e for e in history if e["type"] == "SEND_RESET_PASSWORD"]
            if len(resets) != 1:
                raise RuntimeError("Expected one reset email")
            reset = resets[0]
            changes = [
                e["time"]
                for e in history
                if e["type"] == "UPDATE_PASSWORD" and e.get("userId") == reset["userId"]
            ]
            if len(changes) != 2 or not changes[0] < reset["time"] < changes[1]:
                raise RuntimeError("No verified password update after reset")
            if sum(e["type"] == "UPDATE_TOTP" for e in history) != 1:
                raise RuntimeError("Account recovery replaced MFA")
            required = {
                "REGISTER",
                "VERIFY_EMAIL",
                "UPDATE_TOTP",
                "UPDATE_PASSWORD",
                "LOGIN",
                "SEND_RESET_PASSWORD",
            }
            if required - events:
                raise RuntimeError("Missing events: " + str(required - events))
            print("Registration, email, OTP, login and reset events verified")
        elif sys.argv[1] in ("disable", "remove-test-otp"):
            uid = next(e["userId"] for e in req(path + "/events") if e["type"] == "REGISTER")
            target = path + "/users/" + uid
            if sys.argv[1] == "disable":
                req(target, "PUT", {"enabled": False})
            else:
                credential = next(c["id"] for c in req(target + "/credentials") if c["type"] == "otp")
                req(target + "/credentials/" + credential, "DELETE")
        elif sys.argv[1] == "deleted":
            search = urlencode({"email": os.environ["TEST_REALM"] + "@example.test", "exact": "true"})
            if req(path + "/users?" + search):
                raise RuntimeError("Isolated identity was not removed")
        elif sys.argv[1] == "drop":
            req(path, "DELETE")
