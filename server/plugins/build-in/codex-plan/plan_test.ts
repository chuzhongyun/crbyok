import type { NetworkResponse, PluginContext } from "crbyok:plugin";
import type { ResourceSnapshot } from "crbyok:resource";
import { account, API, login, refresh, revoke } from "./oauth.ts";
import plugin from "./main.ts";
import { strict as assert } from "node:assert";

const issuer = "https://auth.openai.com";
const start = {
  redirectUri: "http://127.0.0.1:22345/auth/callback",
  hostId: "urn:uuid:" + crypto.randomUUID(),
  codeChallenge: "challenge",
  state: "unique",
  resource: null,
};
const complete = {
  redirectUri: start.redirectUri,
  code: "valid",
  codeVerifier: "verifier",
  clientId: "oaiapp_example",
};
const scope = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
function context(
  fetch: PluginContext["network"]["fetch"],
  stream?: PluginContext["network"]["stream"],
): PluginContext {
  return {
    network: {
      fetch,
      stream: stream ?? (() => {
        throw new Error("unexpected stream");
      }),
    },
    signal: new AbortController().signal,
  };
}
function response(body: unknown, status = 200): NetworkResponse {
  return { status, headers: {}, body: JSON.stringify(body) };
}
const noNet = context(() => {
  throw new Error("unexpected HTTP request");
});
const credentials = {
  subject: "test",
  clientId: complete.clientId,
  email: "user@example.org",
  scopes: scope.split(" "),
  accessToken: "example-token",
  refreshToken: "refresh",
  idToken: "example-id",
  expiresAtMs: Date.now() + 3600000,
};
const resource: ResourceSnapshot = {
  id: "r",
  key: "k",
  type: "chatgpt-plan",
  privateData: credentials,
  state: { status: "ready" },
};

function url64(data: Uint8Array) {
  return btoa(String.fromCharCode(...data)).replaceAll("+", "-").replaceAll("/", "_").replace(
    /=+$/,
    "",
  );
}
const encoder = new TextEncoder();
const encode = (v: unknown) => url64(encoder.encode(JSON.stringify(v)));

Deno.test("dynamic registration, signed identity, plan consent and saved registration checks", async () => {
  const begun = await login.begin(start, noNet);
  const url = new URL(begun.authorizationUrl);
  assert.equal(url.origin + url.pathname, issuer + "/api/accounts/authorize");
  const q = url.searchParams;
  for (
    const [name, value] of Object.entries({
      client_id: "dynamic_agent_client",
      resource: API,
      scope,
      agent_name_hint: "CR BYOK",
      ext_agent_host_id: start.hostId,
      code_challenge_method: "S256",
      state: start.state,
      redirect_uri: start.redirectUri,
    })
  ) {
    assert.equal(q.get(name), value);
  }
  await assert.rejects(
    login.complete(begun.session, { ...complete, clientId: null }, noNet),
    /registration/,
  );
  await assert.rejects(
    login.complete(begun.session, { ...complete, clientId: "dynamic_agent_client" }, noNet),
    /registration/,
  );
  const pair = await crypto.subtle.generateKey(
    {
      name: "RSASSA-PKCS1-v1_5",
      hash: "SHA-256",
      modulusLength: 2048,
      publicExponent: new Uint8Array([1, 0, 1]),
    },
    true,
    ["sign", "verify"],
  );
  const jwk = await crypto.subtle.exportKey("jwk", pair.publicKey);
  const mocked = (
    nonce: string | null,
    claims: Record<string, unknown> = {},
    granted = scope,
    tamper = false,
  ) =>
    context(async (url, init) => {
      if (url === issuer + "/.well-known/jwks.json") {
        return response({ keys: [{ ...jwk, kid: "test" }] });
      }
      assert.equal(url, issuer + "/api/accounts/oauth/token");
      assert.deepEqual(Object.fromEntries(new URLSearchParams(init?.body)), {
        client_id: complete.clientId,
        grant_type: "authorization_code",
        code: "valid",
        code_verifier: "verifier",
        resource: API,
        redirect_uri: start.redirectUri,
      });
      const raw = encode({ kid: "test", alg: "RS256" }) + "." +
        encode({
          iss: issuer,
          sub: "test",
          aud: complete.clientId,
          nonce,
          exp: Date.now() / 1000 + 3600,
          ...claims,
        });
      const signature = new Uint8Array(
        await crypto.subtle.sign("RSASSA-PKCS1-v1_5", pair.privateKey, encoder.encode(raw)),
      );
      if (tamper) signature[0] ^= 1;
      return response({
        id_token: raw + "." + url64(signature),
        token_type: "Bearer",
        access_token: "access",
        refresh_token: "refresh",
        scope: granted,
        expires_in: 3600,
      });
    });
  const nonce = q.get("nonce");
  const [ok] = await login.complete(begun.session, complete, mocked(nonce));
  assert.equal(ok.state?.status, "ready");
  assert.equal(account({ ...resource, ...ok }).subject, "test");
  for (
    const invalid of [{ iss: "wrong" }, { aud: "wrong" }, { nonce: "wrong" }, { exp: 0 }, {
      sub: "",
    }]
  ) {
    await assert.rejects(login.complete(begun.session, complete, mocked(nonce, invalid)), /claims/);
  }
  await assert.rejects(
    login.complete(begun.session, complete, mocked(nonce, {}, scope, true)),
    /signature/,
  );
  const [denied] = await login.complete(begun.session, complete, mocked(nonce, {}, "openid email"));
  assert.equal(denied.state?.status, "invalid");
  const again = await login.begin({ ...start, resource }, noNet);
  const later = new URL(again.authorizationUrl).searchParams;
  assert.equal(later.get("client_id"), complete.clientId);
  assert.notEqual(later.get("nonce"), nonce);
  assert.equal(later.get("agent_name_hint"), null);
  assert(!again.authorizationUrl.includes(credentials.idToken));
  await assert.rejects(
    login.complete(again.session, { ...complete, clientId: "other" }, noNet),
    /registration/,
  );
  await assert.rejects(
    login.complete(again.session, complete, mocked(later.get("nonce"), { sub: "different" })),
    /selected registration/,
  );
  const [same] = await login.complete(
    again.session,
    { ...complete, clientId: null },
    mocked(later.get("nonce")),
  );
  assert.equal(same.key, ok.key);
});

Deno.test("rotates once, retains account binding, clears unusable tokens and revokes on removal", async () => {
  assert.deepEqual(await refresh(resource, noNet), {});
  const expired = { ...resource, privateData: { ...credentials, expiresAtMs: 0 } };
  const renewed = await refresh(
    expired,
    context(async (url, init) => {
      assert.equal(url, issuer + "/api/accounts/oauth/token");
      assert.deepEqual(Object.fromEntries(new URLSearchParams(init?.body)), {
        grant_type: "refresh_token",
        resource: API,
        refresh_token: "refresh",
        client_id: complete.clientId,
      });
      return response({
        access_token: "rotated",
        refresh_token: "replacement",
        expires_in: 3600,
        token_type: "bearer",
      });
    }),
  );
  const next = { ...resource, privateData: renewed.privateData! };
  assert.equal(account(next).accessToken, "rotated");
  assert.equal(account(next).refreshToken, "replacement");
  assert.deepEqual(await refresh(next, noNet), {});
  await assert.rejects(
    refresh(expired, context(async () => response({ error: "service_unavailable" }, 503))),
    /503/,
  );
  const failed = await refresh(
    expired,
    context(async () => response({ error: "invalid_grant" }, 400)),
  );
  assert.equal(failed.state?.status, "invalid");
  assert(!JSON.stringify(failed.privateData).includes("Token"));
  assert.equal(
    account({ ...resource, privateData: failed.privateData! }).clientId,
    complete.clientId,
  );
  await revoke(
    next,
    context(async (url, init) => {
      assert.equal(url, issuer + "/api/accounts/oauth/revoke");
      assert.equal(new URLSearchParams(init?.body).get("token"), "replacement");
      return response({});
    }),
  );
  assert(!JSON.stringify(plugin.resources![0].present(resource)).includes("example-token"));
});

Deno.test("the plugin only handles account authorization", () => {
  assert.deepEqual(plugin.providers, []);
});
