import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { LinkSessionSummary as Row } from "@crbyok/remote-ui";
import { changes, eventKey } from "../session/activity";

export function useWorkNotifications(rows: Row[], connection?: number) {
  const previous = useRef(new Map<string, string>());
  const approvals = useRef(new Map<string, string>());
  const [unread, set] = useState(new Set<string>());
  useLayoutEffect(() => {
    if (connection === undefined) return;
    const pending = new Set(
      rows
        .filter((r) => r.pending_approvals > 0 || r.state === "awaiting_input")
        .map((r) => r.session_id),
    );
    for (const id of approvals.current.keys())
      if (!pending.has(id)) approvals.current.delete(id);
    const before = previous.current;
    set((old) => changes(before, rows, old));
    previous.current = new Map(rows.map((r) => [r.session_id, eventKey(r)]));
  }, [rows, connection]);
  // Summary frames only carry a count. A hydrated session can distinguish replacements.
  const interactions = useCallback((id: string, token: string) => {
    const prior = approvals.current.get(id);
    approvals.current.set(id, token);
    if (prior !== undefined && prior !== token)
      set((old) => new Set(old).add(id));
  }, []);
  const seen = useCallback((id: string, key: string, token?: string) => {
    if (token !== undefined && approvals.current.get(id) !== token) return;
    if (document.hidden || previous.current.get(id) !== key) return;
    set((old) => {
      if (!old.has(id)) return old;
      const next = new Set(old);
      next.delete(id);
      return next;
    });
  }, []);
  return { unread, seen, interactions };
}
