"""Provision only the staff realm using an internal installer request function."""
from urllib.error import HTTPError

REALM = "/crbyok-staff"


def service(req, path, name, secret, role):
    def find(client):
        return req(path + "/clients?clientId=" + client)
    existing = find(name)
    if not existing:
        req(path + "/clients", "POST", dict(
            clientId=name, secret=secret, enabled=True, serviceAccountsEnabled=True,
            standardFlowEnabled=False, directAccessGrantsEnabled=False, implicitFlowEnabled=False))
        existing = find(name)
    if len(existing) != 1 or not existing[0].get("serviceAccountsEnabled"):
        raise ValueError("Unexpected service client")
    base = path + "/clients/" + existing[0]["id"]
    scope = next(x for x in req(path + "/client-scopes") if x["name"] == "kc-admin-api")
    req(base + "/default-client-scopes/" + scope["id"], "PUT")
    user = req(base + "/service-account-user")["id"]
    manager = find("realm-management")[0]["id"]
    mapping = req(path + "/clients/" + manager + "/roles/" + role)
    req(path + "/users/" + user + "/role-mappings/clients/" + manager, "POST", [mapping])


def provision(req, settings):
    path = REALM
    try:
        realm = req(path)
    except HTTPError as err:
        if err.code != 404:
            raise
        req("", "POST", dict(realm=path[1:], enabled=False, attributes={"installerId": settings["id"]}))
        realm = req(path)
    if realm.get("attributes", {}).get("installerId") != settings["id"]:
        raise ValueError("Staff realm belongs to another installation")
    if not req(path + "/clients?clientId=site-console"):
        req(path + "/clients", "POST", dict(
            clientId="site-console", publicClient=False, secret=settings["console"],
            redirectUris=[settings["callback"].removesuffix("/auth/callback")+"/console/auth/callback"],
            enabled=True, standardFlowEnabled=True, directAccessGrantsEnabled=False,
            implicitFlowEnabled=False, serviceAccountsEnabled=False, fullScopeAllowed=False,
            attributes={"pkce.code.challenge.method":"S256"},
            protocolMappers=[dict(name="staff-amr",protocol="openid-connect",protocolMapper="oidc-amr-mapper",
                                  config={"id.token.claim":"true","access.token.claim":"true"})]))
    auth = path + "/authentication"
    if not any(x["alias"] == "staff-login" for x in req(auth + "/flows")):
        req(auth + "/flows/browser/copy","POST",{"newName":"staff-login"})
    seen=set()
    for step in req(auth + "/flows/staff-login/executions"):
        amr={"auth-otp-form":"otp","auth-username-password-form":"pwd"}.get(step.get("providerId"))
        if amr:
            seen.add(amr)
            if not step.get("authenticationConfig"):
                req(auth + "/executions/" + step["id"] + "/config","POST",
                    {"alias":amr,"config":{"default.reference.value":amr,"default.reference.maxAge":"300"}})
    if seen != {"pwd","otp"}:
        raise ValueError("Missing staff login methods")
    otp=next(x for x in req(auth+"/required-actions") if x["alias"]=="CONFIGURE_TOTP")
    req(auth+"/required-actions/CONFIGURE_TOTP","PUT",{**otp,"enabled":True,"defaultAction":True})
    if "staff-invites" in settings:
        service(req,path,"staff-invites",settings["staff-invites"],"manage-users")
    service(req,path,"remote-events",settings["staff-events"],"view-events")
    req(path,"PUT",dict(enabled=True,browserFlow="staff-login",registrationAllowed=False,verifyEmail=True,
        resetPasswordAllowed=False,bruteForceProtected=True,loginTheme="crbyok",internationalizationEnabled=True,
        supportedLocales=["zh-CN","en"],defaultLocale="zh-CN",smtpServer=settings["smtp"],
        eventsEnabled=True,adminEventsEnabled=True,eventsExpiration=2592000,adminEventsDetailsEnabled=False,
        passwordPolicy="length(14) and digits(1) and upperCase(1) and lowerCase(1)"))
