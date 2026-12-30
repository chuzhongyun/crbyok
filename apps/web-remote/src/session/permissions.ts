import {
  canKeep,
  canUndo,
  type LinkFileChange,
  type LinkPendingInteraction,
  type SessionView,
} from "@crbyok/remote-ui";
import type { Grant } from "../connection/protocol";
export function reviewAllowed(
  grant: Grant,
  view: SessionView,
  tasks: number,
  targets: LinkFileChange[],
  undo: boolean,
) {
  return (
    grant.review &&
    view.hydrated &&
    view.state === "idle" &&
    !view.active_turn_id &&
    !tasks &&
    !view.pending_interactions.length &&
    !view.queued_turns?.length &&
    targets.every((t) =>
      view.file_changes?.some(
        (f) => f.path === t.path && f.revision === t.revision,
      ),
    ) &&
    (undo
      ? canUndo(targets) &&
        targets.every(
          (f) =>
            !f.diff.endsWith("…(truncated)") &&
            (f.kind !== "added" || f.matches_cursor),
        )
      : canKeep(targets))
  );
}
export function canAnswer(
  grant: Grant,
  view: SessionView,
  p: LinkPendingInteraction,
) {
  return (
    grant.approvals &&
    view.hydrated &&
    view.state === "awaiting_input" &&
    !!p.turn_id &&
    !!p.interaction_id &&
    p.kind !== "desktop" &&
    (!view.active_turn_id || view.active_turn_id === p.turn_id) &&
    view.pending_interactions.some(
      (x) => x.interaction_id === p.interaction_id && x.turn_id === p.turn_id,
    )
  );
}
