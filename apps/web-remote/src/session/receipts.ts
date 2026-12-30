import type { Client } from "../connection/client";
export type Receipt = { session_id: string; turn_id: string };
export function confirmed(
  value: unknown,
  sid: string | null,
): value is Receipt {
  const r = value as Receipt;
  return (
    typeof r?.session_id === "string" &&
    !!r.session_id &&
    (!sid || r.session_id === sid) &&
    typeof r.turn_id === "string" &&
    !!r.turn_id
  );
}
export async function lookup(
  client: Pick<Client, "request">,
  operation: string,
  sid: string | null,
) {
  const result = await client
    .request("receipt", { operation })
    .catch(() => null);
  return confirmed(result, sid) ? result : null;
}
