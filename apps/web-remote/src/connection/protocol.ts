import { LINK_PROTOCOL_VERSION as protocol } from "@crbyok/remote-ui";
import { decodeWire } from "./wire";
export interface Grant {
  roots: string[];
  messages: boolean;
  approvals: boolean;
  review: boolean;
}
export const encode = (value: unknown) =>
  new TextEncoder().encode(JSON.stringify(value));
export const decode = (data: Uint8Array) =>
  decodeWire(new TextDecoder("utf-8", { fatal: true }).decode(data));

export function authorization(data: Uint8Array, policy: number) {
  const r = decode(data) as {
    kind: string;
    protocol: number;
    policy: number;
    grant: Grant;
  };
  if (
    r?.kind !== "connected" ||
    r.protocol !== protocol ||
    r.policy !== policy ||
    !Number.isSafeInteger(policy) ||
    policy < 1 ||
    !Array.isArray(r.grant?.roots) ||
    !r.grant.roots.length ||
    !r.grant.roots.every((v) => typeof v === "string" && v.trim() === v && v) ||
    ![r.grant.messages, r.grant.review, r.grant.approvals].every(
      (v) => typeof v === "boolean",
    )
  )
    throw new Error("invalid");
  return r.grant;
}
