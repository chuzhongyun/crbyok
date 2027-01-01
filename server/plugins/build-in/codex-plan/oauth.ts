import type { PluginContext } from "crbyok:plugin";
import type {
  OAuth2AuthorizationCodeAddMethod,
  ResourcePatch,
  ResourceSnapshot,
} from "crbyok:resource";

const ISSUER = "https://auth.openai.com";
export const API = "https://api.openai.com/v1";
const DYNAMIC = "dynamic_agent_client";
const DIRECT = "chatgpt.tokens.use.direct";
const SCOPE = "openid profile email offline_access resource.invoke " + DIRECT;
const RECONNECT = "请重新授权 ChatGPT 账号 / Reconnect your ChatGPT account";
const NEED_PLAN = "请在授权时允许使用 ChatGPT 套餐 / Enable ChatGPT plan usage during sign-in";
const INVALID_REFRESH = new Set([
  "invalid_grant",
  "invalid_refresh_token",
  "token_expired",
  "refresh_token_expired",
  "refresh_token_invalidated",
  "refresh_token_reused",
]);

type Registration = { clientId: string; subject: string; email: string };
type Account = Registration & {
  accessToken: string;
  refreshToken: string;
  idToken: string;
  scopes: string[];
  expiresAtMs: number;
};

export function account(record: ResourceSnapshot): Account {
  const data = record.privateData as Account;
  if (!data?.clientId || !data.subject || data.clientId === DYNAMIC) throw new Error(RECONNECT);
  return data;
}

function enabled(data: Account) {
  return data.scopes?.includes(DIRECT) && data.scopes.includes("resource.invoke");
}


function bytes(value: string) {
  if (!/^[A-Za-z0-9_-]+$/.test(value)) throw new Error("Invalid ID token");
  return Uint8Array.from(
    atob(value.replaceAll("-", "+").replaceAll("_", "/")),
    (c) => c.charCodeAt(0),
  );
}

function decode(value: string) {
  return JSON.parse(new TextDecoder().decode(bytes(value)));
}

// The native runtime forbids npm and remote imports. Verify with Web Crypto,
// selecting the key exclusively from the issuer's published JWKS.
async function identity(
  context: PluginContext,
  token: string,
  clientId: string,
  nonce?: string,
): Promise<Registration> {
  const parts = token.split(".");
  if (parts.length !== 3) throw new Error("Invalid OpenAI ID token");
  const [header, payload, signature] = parts;
  const { alg, kid } = decode(header);
  if (alg !== "RS256" || typeof kid !== "string" || !kid) {
    throw new Error("Invalid OpenAI signing key");
  }
  const result = await context.network.fetch(ISSUER + "/.well-known/jwks.json");
  if (result.status !== 200) throw new Error("OpenAI JWKS unavailable");
  const keys: (JsonWebKey & { kid?: string })[] = JSON.parse(result.body).keys;
  const jwk = keys.find((k) =>
    k.kid === kid && k.kty === "RSA" && (!k.use || k.use === "sig") && (!k.alg || k.alg === alg)
  );
  if (!jwk) throw new Error("Unknown OpenAI signing key");
  const algorithm = { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" };
  const key = await crypto.subtle.importKey("jwk", jwk, algorithm, false, ["verify"]);
  if (
    !await crypto.subtle.verify(
      algorithm,
      key,
      bytes(signature),
      new TextEncoder().encode(header + "." + payload),
    )
  ) {
    throw new Error("OpenAI ID token signature verification failed");
  }
  const c = decode(payload);
  const now = Date.now() / 1000;
  const audience = Array.isArray(c.aud) ? c.aud : [c.aud];
  if (
    c.iss !== ISSUER || !audience.includes(clientId) ||
    (audience.length > 1 && c.azp !== clientId) ||
    (c.azp !== undefined && c.azp !== clientId) || !Number.isFinite(c.exp) || c.exp <= now ||
    (c.nbf !== undefined && (!Number.isFinite(c.nbf) || c.nbf > now)) ||
    (nonce !== undefined && c.nonce !== nonce) || typeof c.sub !== "string" || !c.sub
  ) {
    throw new Error("OpenAI ID token claims did not match this sign-in");
  }
  return { clientId, subject: c.sub, email: typeof c.email === "string" ? c.email : "" };
}

async function post(context: PluginContext, endpoint: string, params: Record<string, string>) {
  return await context.network.fetch(ISSUER + "/api/accounts/oauth/" + endpoint, {
    method: "POST",
    headers: { "content-type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams(params).toString(),
  });
}

class TokenError extends Error {
  constructor(readonly code: string, status: number) {
    super("ChatGPT OAuth HTTP " + status + (code ? " (" + code + ")" : ""));
  }
}

async function exchange(
  context: PluginContext,
  clientId: string,
  params: Record<string, string>,
  previous?: Account,
  nonce?: string,
): Promise<Account> {
  const response = await post(context, "token", { client_id: clientId, resource: API, ...params });
  let body;
  try {
    body = JSON.parse(response.body);
  } catch {
    throw new TokenError("", response.status);
  }
  if (response.status !== 200 || body.error) {
    const code = body.error?.code ?? body.error;
    throw new TokenError(
      typeof code === "string" && /^[a-z_]{1,64}$/.test(code) ? code : "",
      response.status,
    );
  }
  const valid = (v: unknown): v is string => typeof v === "string" && v.length > 0;
  if (
    !valid(body.access_token) || !valid(body.token_type) ||
    body.token_type.toLowerCase() !== "bearer" ||
    !Number.isFinite(body.expires_in) || body.expires_in <= 0 ||
    (!previous && !valid(body.id_token))
  ) {
    throw new Error("Incomplete OpenAI OAuth response");
  }
  const registration = valid(body.id_token)
    ? await identity(context, body.id_token, clientId, nonce)
    : previous!;
  if (previous && registration.subject !== previous.subject) {
    throw new Error("ChatGPT account changed during refresh");
  }
  const scopes = typeof body.scope === "string" ? body.scope.split(/\s+/) : previous?.scopes ?? [];
  return {
    ...registration,
    email: registration.email || previous?.email || "",
    accessToken: body.access_token,
    refreshToken: valid(body.refresh_token) ? body.refresh_token : "",
    idToken: body.id_token ?? previous?.idToken ?? "",
    scopes,
    expiresAtMs: Date.now() + body.expires_in * 1000,
  };
}

function state(data: Account) {
  return enabled(data)
    ? { status: "ready" as const }
    : { status: "invalid" as const, message: NEED_PLAN };
}

type Pending = { nonce: string; clientId: string; subject: string; redirectUri: string };
export const login: OAuth2AuthorizationCodeAddMethod = {
  type: "oauth2.authorization-code",
  id: "chatgpt-plan",
  displayName: {
    "zh-CN": "使用 ChatGPT 继续",
    "en-US": "Continue with ChatGPT",
    "pt-BR": "Continuar com o ChatGPT",
  },
  description: {
    "zh-CN": "在浏览器中授权 CR BYOK 使用你的 ChatGPT 套餐。用量计入所选账号或工作区。",
    "en-US": "Authorize CR BYOK in your browser. Usage counts against the selected ChatGPT plan.",
    "pt-BR": "Autorize o CR BYOK no navegador. O uso conta para o plano do ChatGPT selecionado.",
  },
  callback: { path: "/auth/callback" },
  async begin({ redirectUri, state, codeChallenge, hostId, resource }) {
    const previous = resource ? account(resource) : null;
    const nonce = crypto.randomUUID();
    const url = new URL(ISSUER + "/api/accounts/authorize");
    url.search = new URLSearchParams({
      client_id: previous?.clientId ?? DYNAMIC,
      ext_agent_host_id: hostId,
      response_type: "code",
      redirect_uri: redirectUri,
      scope: SCOPE,
      resource: API,
      state,
      nonce,
      code_challenge_method: "S256",
      code_challenge: codeChallenge,
    }).toString();
    if (!previous) url.searchParams.set("agent_name_hint", "CR BYOK");
    else {
      // Never expose an ID token in the URL delivered to the desktop UI.
      if (previous.email) url.searchParams.set("login_hint", previous.email);
      if (!enabled(previous)) url.searchParams.set("prompt", "consent");
    }
    return {
      session: {
        nonce,
        clientId: previous?.clientId ?? "",
        subject: previous?.subject ?? "",
        redirectUri,
      },
      authorizationUrl: url.href,
      expiresAtMs: Date.now() + 600000,
    };
  },
  async complete(session, input, context) {
    const pending = session as Pending;
    const clientId = input.clientId ?? pending.clientId;
    if (
      !pending.nonce || pending.redirectUri !== input.redirectUri || !clientId ||
      clientId === DYNAMIC ||
      !/^[a-zA-Z0-9._-]{1,256}$/.test(clientId) ||
      (pending.clientId && pending.clientId !== clientId)
    ) {
      throw new Error("Missing or mismatched ChatGPT registration");
    }
    const data = await exchange(
      context,
      clientId,
      {
        grant_type: "authorization_code",
        code: input.code,
        code_verifier: input.codeVerifier,
        redirect_uri: input.redirectUri,
      },
      undefined,
      pending.nonce,
    );
    if (pending.subject && data.subject !== pending.subject) {
      throw new Error("ChatGPT account did not match the selected registration");
    }
    return [{
      key: JSON.stringify([clientId, data.subject]),
      privateData: data,
      state: state(data),
    }];
  },
};

export async function refresh(
  record: ResourceSnapshot,
  context: PluginContext,
): Promise<ResourcePatch> {
  const data = account(record);
  if (!enabled(data)) return { state: state(data) };
  if (data.expiresAtMs > Date.now() + 120000 && record.state.status === "ready") return {};
  if (!data.refreshToken) return { state: { status: "invalid", message: RECONNECT } };
  try {
    const renewed = await exchange(context, data.clientId, {
      grant_type: "refresh_token",
      refresh_token: data.refreshToken,
    }, data);
    return { privateData: renewed, state: state(renewed) };
  } catch (error) {
    if (!(error instanceof TokenError && INVALID_REFRESH.has(error.code))) throw error;
    const { clientId, subject, email, scopes } = data;
    return {
      privateData: { clientId, subject, email, scopes },
      state: { status: "invalid", message: RECONNECT },
    };
  }
}

export async function revoke(record: ResourceSnapshot, context: PluginContext) {
  const data = account(record);
  if (!data.refreshToken) return;
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      const response = await post(context, "revoke", {
        token: data.refreshToken,
        token_type_hint: "refresh_token",
        client_id: data.clientId,
      });
      if (response.status === 200) return;
      if (response.status < 500) break;
    } catch {
      if (context.signal.aborted) break;
    }
    if (!attempt) await new Promise((resolve) => setTimeout(resolve, 500));
  }
  throw new Error("Could not verify revocation. Disconnect CR BYOK in ChatGPT settings.");
}
