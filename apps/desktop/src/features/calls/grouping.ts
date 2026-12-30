import type { CallSummary } from "../../api/generated";
import { resolveCallClient } from "./callSource";

export function groupCalls(calls: CallSummary[], by: string) {
  const groups = new Map<string, CallSummary[]>(),
    seen = new Set<string>();
  for (const call of calls) {
    if (seen.has(call.call_id)) continue;
    seen.add(call.call_id);
    const client = resolveCallClient(call).kind;
    const id =
      by === "session"
        ? call.conversation_id
        : by === "request"
          ? call.run_id || call.routing?.request_id
          : by === "round"
            ? call.routing?.request_id
            : "";
    const key =
      id && id.trim() && id !== "unknown"
        ? JSON.stringify([
            client,
            by,
            by === "request" ? call.conversation_id : by === "round" ? call.run_id : "",
            id,
          ])
        : "single:" + call.call_id;
    const batch = groups.get(key);
    if (batch) batch.push(call);
    else groups.set(key, [call]);
  }
  return Array.from(groups.values());
}

export function actualCalls(calls: CallSummary[]) {
  return calls.filter((c) => !c.routing?.test && resolveCallClient(c).kind !== "model_test");
}
