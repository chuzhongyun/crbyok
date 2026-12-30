import type { LinkSessionSummary as Row } from "@crbyok/remote-ui";
import { belongs } from "./target";

export function sessions(rows: Row[], workspace?: string) {
  const unique = new Map<string, Row>();
  for (const row of rows) {
    if (
      row.client !== "cursor" ||
      (workspace !== undefined && !belongs(row, workspace))
    )
      continue;
    const prev = unique.get(row.session_id);
    if (!prev || prev.updated_at_ms < row.updated_at_ms)
      unique.set(row.session_id, row);
  }
  return [...unique.values()].sort(
    (a, b) =>
      Number(!!b.pinned) - Number(!!a.pinned) ||
      b.updated_at_ms - a.updated_at_ms ||
      a.session_id.localeCompare(b.session_id),
  );
}

export function activity(row: Row) {
  if (row.pending_approvals > 0 || row.state === "awaiting_input")
    return "pending";
  if (row.state === "running" || row.tasks?.length) return "running";
  switch (row.last_outcome) {
    case "completed":
      return "completed";
    case "interrupted":
      return "interrupted";
    case "failed":
      return "failed";
    default:
      return "idle";
  }
}
export function eventKey(row: Row) {
  const kind = activity(row);
  return JSON.stringify([
    row.session_id,
    kind,
    row.completed_turn_id ?? null,
    kind === "pending" ? row.pending_approvals : 0,
  ]);
}
export function changes(
  previous: Map<string, string>,
  rows: Row[],
  unread: Set<string>,
) {
  const next = new Set<string>();
  for (const row of rows) {
    const id = row.session_id;
    if (row.archived) continue;
    const key = eventKey(row);
    const changed = previous.has(id)
      ? previous.get(id) !== key
      : previous.size > 0;
    if (
      (changed && !["idle", "running"].includes(activity(row))) ||
      (unread.has(id) && previous.get(id) === key)
    )
      next.add(id);
  }
  return next;
}

export function interactionKey(
  items: ReadonlyArray<{ turn_id: string; interaction_id: string }>,
) {
  return JSON.stringify(
    items.map((i) => JSON.stringify([i.turn_id, i.interaction_id])).sort(),
  );
}
