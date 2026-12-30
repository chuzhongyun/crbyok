import init, {
  generate_identity,
  signing_public,
} from "./generated/remote_crypto";
import { saveIdentity, removeIdentity } from "./identity";
import {
  request,
  device,
  scope,
  uuid,
  withKey,
  type Me,
  type Computer,
  HttpError,
} from "./account";
import { wait, exclusively } from "./reconnect";

interface Status {
  id: string;
  browser: string;
  binding: string;
  noise: number[];
  signing: number[];
  desktop_proof: number[];
  nonce: number[];
  policy: number;
  generation: number;
  expires_ms: number;
  state:
    | "pending"
    | "rejected"
    | "approved"
    | "expired"
    | "consumed"
    | "cancelled";
  decision: number[] | null;
  proof: number[] | null;
}
export type Check = { code: string; expires: number };
async function prepare(me: Me, id: string) {
  if (!me.root) throw new Error("invalid");
  await init();
  const pair = generate_identity(),
    secret = crypto.getRandomValues(new Uint8Array(96));
  try {
    secret.set(pair.subarray(0, 32));
    secret.set(me.root, 64);
    await saveIdentity(scope(me, id), secret, pair.slice(32));
  } finally {
    pair.fill(0);
    secret.fill(0);
  }
}
async function inspect(me: Me, browser: string, pc: Computer, row: Status) {
  if (
    row.browser !== browser ||
    row.binding !== pc.id ||
    row.policy !== pc.policy ||
    !Number.isSafeInteger(row.expires_ms) ||
    !Number.isSafeInteger(row.generation)
  )
    throw new Error("invalid");
  return withKey(me, browser, async (d, _, seed) => {
    const peer = device(
      me,
      pc.id,
      Uint8Array.from(row.noise),
      Uint8Array.from(row.signing),
      true,
    );
    try {
      if (!peer.verify(Uint8Array.from(row.desktop_proof)))
        throw new Error("invalid");
      const a = d.attempt(
        peer,
        uuid(row.id),
        Uint8Array.from(row.nonce),
        BigInt(row.generation),
        BigInt(row.policy),
        BigInt(row.expires_ms),
      );
      try {
        const commitment = a.commitment();
        if (row.state === "approved" || row.state === "rejected") {
          if (
            !row.decision ||
            !a.verify(row.state === "approved", Uint8Array.from(row.decision))
          )
            throw new Error("invalid");
          if (
            row.state === "approved" &&
            (!row.proof ||
              !d.verify_grant(peer, uuid(row.id), Uint8Array.from(row.proof)))
          )
            throw new Error("invalid");
        }
        return {
          code: a.code(),
          commitment,
          response:
            row.state === "approved"
              ? Array.from(d.respond(seed, commitment))
              : undefined,
        };
      } finally {
        a.free();
      }
    } finally {
      peer.free();
    }
  });
}
export class UncertainEnrollment extends Error {}
export async function apply(
  me: Me,
  pc: Computer,
  label: string,
  signal: AbortSignal,
  display: (v: Check) => void,
) {
  if (
    !me.root ||
    !me.recent ||
    !pc.can_request ||
    !pc.online ||
    pc.paused ||
    me.scope === "account"
  )
    throw new Error("invalid");
  await exclusively("enrollment-" + me.account_id, async () => {
    const local: Me = { ...me, scope: "per_binding" };
    const browser = me.browser_id ?? crypto.randomUUID();
    let path = "",
      finishing = false;
    try {
      if (!me.browser_id) await prepare(local, browser);
      const input = await withKey(
        local,
        browser,
        async (_d, _, seed, noise) => ({
          browser,
          label,
          noise: Array.from(noise),
          signing: Array.from(signing_public(seed)),
        }),
      );
      signal.throwIfAborted();
      const start = await request<Status>(
        "computers/" + pc.id + "/browser-requests",
        me,
        input,
        signal,
      );
      uuid(start.id);
      path = "browser-requests/" + start.id;
      const initial = await inspect(local, browser, pc, start);
      if (start.state !== "pending") throw new Error("invalid");
      display({ code: initial.code, expires: start.expires_ms });
      while (Date.now() < start.expires_ms) {
        await wait(1100, signal);
        if (document.hidden) continue;
        let row: Status;
        try {
          row = await request<Status>(path, undefined, undefined, signal);
        } catch (e) {
          if (
            !signal.aborted &&
            (!(e instanceof HttpError) || e.status === 503)
          )
            continue;
          throw e;
        }
        if (row.id !== start.id) throw new Error("invalid");
        if (row.state === "pending") continue;
        const checked = await inspect(local, browser, pc, row);
        if (checked.commitment.some((v, i) => initial.commitment[i] !== v))
          throw new Error("invalid");
        if (row.state !== "approved" || !checked.response)
          throw new Error(row.state);
        signal.throwIfAborted();
        finishing = true;
        // Do not remove the local key on an ambiguous response. The server may have rotated the cookie.
        try {
          await request(path + "/finish", me, { response: checked.response });
        } catch (error) {
          if (
            error instanceof HttpError &&
            [400, 401, 403, 404, 409, 422, 429].includes(error.status)
          ) {
            finishing = false;
            throw error;
          }
          throw new UncertainEnrollment();
        }
        return;
      }
      throw new Error("expired");
    } finally {
      if (!finishing) {
        if (path)
          void request(path, me, undefined, undefined, "DELETE").catch(
            () => {},
          );
        if (!me.browser_id) await removeIdentity(scope(local, browser));
      }
    }
  });
}
