import init, {
  AccountDevice,
  generate_identity,
  signing_public,
} from "./generated/remote_crypto";
import {
  loadIdentity,
  saveIdentity,
  identityIds,
  removeIdentity,
} from "./identity";
import { wait } from "./reconnect";
import { negotiate } from "./negotiate";
import { connectNoise } from "./noise";

export interface Me {
  issuer: string;
  account_id: string;
  browser_id: string | null;
  scope?: "account" | "per_binding" | null;
  epoch: number;
  root: number[] | null;
  csrf: string;
  recent: boolean;
}
export interface Computer {
  rtc?: boolean;
  id: string;
  label: string;
  policy: number;
  allowed?: boolean;
  grant?: string | null;
  can_request?: boolean;
  online: boolean;
  paused: boolean;
  last_seen: string | null;
}
interface Challenge {
  id: string;
  nonce: number[];
  account_id: string;
  epoch: number;
  root: number[];
}
export class HttpError extends Error {
  constructor(public status: number) {
    super(String(status));
  }
}
export async function request<T>(
  path: string,
  me?: Me,
  body?: unknown,
  signal?: AbortSignal,
  method = me ? "POST" : "GET",
): Promise<T> {
  const r = await fetch(path.startsWith("/auth/") ? path : "/api/v1/" + path, {
    method,
    cache: "no-store",
    redirect: "error",
    credentials: "same-origin",
    headers: me
      ? { "X-CSRF-Token": me.csrf, "Content-Type": "application/json" }
      : {},
    body: JSON.stringify(body),
    signal: signal
      ? AbortSignal.any([signal, AbortSignal.timeout(12000)])
      : AbortSignal.timeout(12000),
  });
  if (!r.ok) throw new HttpError(r.status);
  return (r.status === 204 ? undefined : await r.json()) as T;
}
function bytes(s: string, n: number) {
  if (s.length !== n * 2 || !/^[0-9a-f]+$/.test(s)) throw new Error("invalid");
  return Uint8Array.from(s.match(/../g)!, (v) => parseInt(v, 16));
}
export function uuid(s: string) {
  return bytes(s.replaceAll("-", ""), 16);
}
export function scope(me: Me, id: string) {
  return JSON.stringify([
    location.origin,
    me.issuer,
    me.account_id,
    me.epoch,
    id,
    ...(me.scope === "per_binding" ? ["per_binding_v1"] : []),
  ]);
}
export function device(
  me: Me,
  id: string,
  noise: Uint8Array,
  signing: Uint8Array,
  desktop = false,
) {
  if (!me.root || !Number.isSafeInteger(me.epoch) || me.epoch < 1)
    throw new Error("invalid");
  return new AccountDevice(
    uuid(me.account_id),
    BigInt(me.epoch),
    Uint8Array.from(me.root),
    desktop,
    uuid(id),
    noise,
    signing,
  );
}
function validate(me: Me, c: Challenge) {
  if (
    c.account_id !== me.account_id ||
    me.epoch !== c.epoch ||
    JSON.stringify(c.root) !== JSON.stringify(me.root)
  )
    throw new Error("invalid");
}
export async function withKey<T>(
  me: Me,
  id: string,
  fn: (
    d: AccountDevice,
    privateKey: Uint8Array,
    seed: Uint8Array,
    noise: Uint8Array,
  ) => Promise<T>,
) {
  await init();
  const saved = await loadIdentity(scope(me, id));
  if (!saved) throw new Error("storage");
  const secret = saved.privateKey;
  let d: AccountDevice | undefined;
  try {
    if (!me.root || me.root.some((x, i) => secret[64 + i] !== x))
      throw new Error("invalid");
    const seed = secret.slice(32, 64);
    d = device(me, id, saved.publicKey, signing_public(seed));
    if (
      me.scope === "per_binding"
        ? secret.length !== 96
        : !d.verify(secret.slice(96))
    )
      throw new Error("invalid");
    try {
      return await fn(d, secret.subarray(0, 32), seed, saved.publicKey);
    } finally {
      seed.fill(0);
    }
  } finally {
    d?.free();
    secret.fill(0);
  }
}
export async function enroll(me: Me, file: File, label: string) {
  if (!me.recent || !me.root || file.size > 256) throw new Error("invalid");
  await init();
  const c = await request<Challenge>("browsers/challenge", me);
  validate(me, c);
  const key = generate_identity(),
    seed = crypto.getRandomValues(new Uint8Array(32)),
    signing = signing_public(seed);
  const d = device(me, c.id, key.slice(32), signing);
  const data = new Uint8Array(await file.arrayBuffer());
  const secret = new Uint8Array(160);
  try {
    const proof = d.register_browser(data, key.slice(0, 32), seed);
    secret.set(key.slice(0, 32));
    secret.set(seed, 32);
    secret.set(c.root, 64);
    secret.set(proof, 96);
    await saveIdentity(scope(me, c.id), secret, key.slice(32));
    await withKey(me, c.id, async () => true);
    await request("browsers/register", me, {
      id: c.id,
      epoch: c.epoch,
      label,
      root: c.root,
      noise: Array.from(key.slice(32)),
      signing: Array.from(signing),
      proof: Array.from(proof),
      response: Array.from(d.respond(seed, Uint8Array.from(c.nonce))),
    });
  } finally {
    key.fill(0);
    seed.fill(0);
    secret.fill(0);
    data.fill(0);
    d.free();
  }
}
export async function restore(me: Me, signal: AbortSignal) {
  if (me.browser_id) return withKey(me, me.browser_id, async () => true);
  if (!me.root || !me.recent) return false;
  const ids = await identityIds();
  if (!ids.length) return false;
  const list = await request<{ id: string; scope: Me["scope"] }[]>(
    "browsers",
    undefined,
    undefined,
    signal,
  );
  const match = list.find((v) =>
    ids.includes(scope({ ...me, scope: v.scope }, v.id)),
  );
  if (!match) return false;
  await withKey({ ...me, scope: match.scope }, match.id, async (d, _, seed) => {
    const c = await request<Challenge>(
      "browsers/challenge",
      me,
      undefined,
      signal,
    );
    validate(me, c);
    await request(
      "browsers/resume",
      me,
      {
        challenge: c.id,
        browser_id: match.id,
        response: Array.from(d.respond(seed, Uint8Array.from(c.nonce))),
      },
      signal,
    );
  });
  return true;
}
export async function forget(me: Me) {
  if (me.browser_id) await removeIdentity(scope(me, me.browser_id));
}
interface Ticket {
  attempt?: string | null;
  scope?: Me["scope"];
  grant?: string | null;
  grant_proof?: string;
  pending?: boolean;
  binding: string;
  policy: number;
  noise: string;
  signing: string;
  proof: string;
  route: string;
  ticket: string;
  id: string;
}
export async function dial(
  me: Me,
  pc: Computer,
  signal: AbortSignal,
  direct = false,
) {
  return withKey(me, me.browser_id!, async (d, privateKey, seed) => {
    const c = await request<Challenge>(
      "browsers/challenge",
      me,
      undefined,
      signal,
    );
    validate(me, c);
    const { id } = await request<{ id: string }>(
      "computers/" + pc.id + "/connections",
      me,
      {
        direct,
        challenge: c.id,
        response: Array.from(d.respond(seed, Uint8Array.from(c.nonce))),
      },
      signal,
    );
    const cancel = () => {
      void request(
        "connections/" + id,
        me,
        undefined,
        undefined,
        "DELETE",
      ).catch(() => {});
    };
    signal.addEventListener("abort", cancel, { once: true });
    try {
      for (let i = 0; i < 70; i++) {
        const t = await request<Ticket>(
          "connections/" + id + "/claim",
          me,
          undefined,
          signal,
        );
        if (t.pending) {
          await wait(350, signal);
          continue;
        }
        if (t.id !== id || t.binding !== pc.id || t.policy !== pc.policy)
          throw new Error("invalid");
        const noise = bytes(t.noise, 32);
        const peer = device(me, pc.id, noise, bytes(t.signing, 32), true);
        try {
          if (!peer.verify(bytes(t.proof, 64))) throw new Error("invalid");
          if (me.scope === "per_binding") {
            if (
              t.scope !== "per_binding" ||
              !t.grant ||
              t.grant !== pc.grant ||
              !t.grant_proof ||
              !d.verify_grant(peer, uuid(t.grant), bytes(t.grant_proof, 64))
            )
              throw new Error("invalid");
          } else if (t.grant || t.scope === "per_binding")
            throw new Error("invalid");
          const prologue = d.prologue(peer, uuid(id), BigInt(t.policy));
          if (t.attempt && !direct) throw new Error("invalid");
          const dataPrologue = t.attempt
            ? d.data_prologue(
                peer,
                uuid(id),
                BigInt(t.policy),
                uuid(t.attempt),
                t.grant ? uuid(t.grant) : new Uint8Array(16),
              )
            : null;
          const control = await connectNoise(
            "wss://" + location.host + "/v1/browser",
            privateKey,
            noise,
            prologue,
            t,
            signal,
          );
          if (!dataPrologue || !t.attempt) return control;
          return await negotiate(
            control,
            { id, policy: t.policy, attempt: t.attempt },
            privateKey,
            noise,
            dataPrologue,
            signal,
          );
        } finally {
          peer.free();
        }
      }
      throw new Error("offline");
    } catch (e) {
      if (!signal.aborted) cancel();
      throw e;
    } finally {
      signal.removeEventListener("abort", cancel);
    }
  });
}
