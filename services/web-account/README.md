# Web account service

This service owns the official Web identity directory. It requires PostgreSQL and a dedicated Keycloak realm. Native mobile pairing never calls it.

## Local integration tests

Run from the repository root with JDK 21, Python 3, Node, Chromium from the Web project's Playwright version, PostgreSQL tools, Rust, the wasm32 target and the pinned wasm-bindgen CLI.

```sh
bash deploy/web-remote/scripts/test-account-stack.sh identity
bash deploy/web-remote/scripts/test-account-stack.sh account
```

The runner uses random loopback ports and an isolated mail sink. The PostgreSQL cluster accepts connections through its private temporary Unix socket only. The optional ACCOUNT_TEST_ARCHIVES directory can contain kc.tgz and mp.tgz. Both are verified against the pinned digests before extraction.

For the release integration suite, put Nginx, OpenSSL and PostgreSQL backup tools on PATH. Build the site first. The suite starts the release binaries and a temporary TLS proxy, restores an account database copy and exercises identity deletion in the disposable realm.

```sh
npm --prefix apps/web-remote run build
bash deploy/web-remote/scripts/test-account-stack.sh all
```

## Trust boundary

- Configure OIDC_ISSUER with the exact realm issuer and WEB_ORIGIN with the canonical HTTPS site origin. The confidential OIDC_WEB_ID client owns the exact /auth/callback redirect and OIDC_WEB_SECRET. OIDC_DESKTOP_ID is a separate public client using system browser login with a loopback callback. Use authorization code flow with S256. Disable direct grants for these clients.
- Both clients need a consistent subject, verified email, auth_time, and signed amr values pwd and otp. Require recent authentication for enrollment. Map the Web audience into desktop access tokens. Check the audience, authorized party, expiry, email and factors during introspection. Never accept a raw ID token as a desktop bearer credential.
- The isolated realm in deploy/web-remote/tests/realm.py demonstrates the reset policy. An email reset requires the existing OTP. Recovery of lost factors and replacement of the account trust identity are separate operations. Never copy temporary administrator credentials or the development realm to a live installation.
- ACCOUNT_LISTEN must be loopback behind the trusted TLS proxy. DATABASE_URL must identify a dedicated account database. The cloud service must never connect to the desktop configuration database. Keep deployment secrets in the process secret store.
- Before admitting traffic after restoring a backup, run the built web-account binary with the freeze-restored argument on the restored database. This freezes active accounts and invalidates sessions, pending challenges and dependent connections. Do not reopen the service until revocation history and device ownership have been reconciled.

Production deployment requires a reviewed desktop origin, separate Keycloak clients and independent validation. See [the deployment guide](../../deploy/web-remote/README.md).

## Security events

The account process consumes both Keycloak event feeds through KEYCLOAK_PRIVATE_ORIGIN with the read-only remote-events client and EVENT_CLIENT_SECRET. EVENT_CURSOR points to a required absolute millisecond checkpoint. Seed it once on installation, preserve it during upgrades, and never run two writers. The loopback /live endpoint checks HTTP liveness. /ready requires a completed reconciliation started within the last 30 seconds. Outages suspend remote access while logout and revocation remain available.

The event worker uses Keycloak event and admin-event history, an overlapping time window and a durable cursor. Configure read-only view-events and the kc-admin-api client scope. The server records event IDs and ignores provider changes preceding account creation or already covered by a trust reset.

## Deletion

Run the separate cleanup-identities worker with its own database role, private Keycloak origin, dedicated issuer and remote-cleanup client. It processes committed account deletions only. The public service does not need a provider admin credential. A provider deletion may be retried after a lost acknowledgement. A subject tombstone remains to prevent an old identity from reactivating. Do not start the worker when restoring a backup until the deletion history has been reconciled.
