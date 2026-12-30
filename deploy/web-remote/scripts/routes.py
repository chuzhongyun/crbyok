def single_site(template):
    # Keep a single source for the route allowlists. Keycloak must have its own
    # response headers: the workbench policy intentionally forbids form submissions.
    web, identity = template.split("# Public identity origin.")
    route = identity.split("    # Identity routes\n")[1].splitlines()[0]
    fallback = "    # Identity routes are inserted here on a single-origin deployment."
    end = "    location / { return 404; }"
    assert web.count(fallback) == identity.count(route) == 1
    location = route + identity.split(route)[1].split(end)[0]
    location = location.replace(route, route + """
            client_max_body_size 32k;
            client_body_timeout 15s;
            add_header X-Request-Id $request_id always;
            add_header Retry-After $retry_seconds always;
            add_header Strict-Transport-Security "max-age=31536000" always;
            add_header Referrer-Policy "no-referrer" always;
            add_header X-Content-Type-Options "nosniff" always;
            proxy_set_header Cookie $identity_cookie;""")
    # __Host- cookies have Path=/. Remove the Web and console cookies at the proxy
    # boundary, retaining the identity provider's own cookies in any order.
    maps = ""
    source = "$http_cookie"
    for field in ("case","console_login","console","login", "session"):
        target = "$without_" + field
        maps += r"""map SOURCE TARGET {
        default SOURCE;
        "~^(?<before_FIELD>(?:[^;]*; *)*?)__Host-crbyok_FIELD=[^;]*(?:; *)?(?<after_FIELD>.*)$" "$before_FIELD$after_FIELD";
    }
    """.replace("SOURCE", source).replace("TARGET", target).replace("FIELD", field)
        source = target
    maps += r"""map $without_session $identity_cookie {
        default $without_session;
        ~__Host-crbyok_(case|console_login|console|login|session)= "";
    }
    """
    return maps + web.replace(fallback, location + fallback)
